// FloorBurstEngine.swift — @MainActor session manager & RT lock-free AVAudioSourceNode bridge
// Memory: mem_1ChjK5XawJnDTwUYUY7sL2, mem_1Chjegd5HWXea5vRG2XbaW

import AVFAudio
import Combine
import Foundation
import simd

private struct ConnectError: Error, Sendable {
    let message: String
}

/// Retains `FbAudioReader *` for the exact lifetime of `AVAudioSourceNode`'s RT render closure.
/// Freed automatically only after `AVAudioEngine` detaches & releases the source node.
private final class AudioReaderBox: @unchecked Sendable {
    private(set) var ptr: OpaquePointer?

    init(_ ptr: OpaquePointer) {
        self.ptr = ptr
    }

    /// Reclaims ownership before `AVAudioEngine` starts if hardware initialization throws.
    func reclaimBeforeStart() -> OpaquePointer? {
        let taken = ptr
        ptr = nil
        return taken
    }

    deinit {
        if let ptr {
            fb_audio_reader_free(ptr)
        }
    }
}

/// Defined at file scope (outside `@MainActor`) so Swift 6 NEVER injects a MainActor
/// isolation assertion into Objective-C `AVAudioSourceNodeRenderBlock` on CoreAudio's RT IO thread.
private func makeRealtimeAudioSourceNode(
    format: AVAudioFormat,
    readerPtr: OpaquePointer,
    outputLatencyUs: Int64
) -> (AVAudioSourceNode, AudioReaderBox) {
    let readerBox = AudioReaderBox(readerPtr)
    let node = AVAudioSourceNode(format: format) { _, timestamp, frameCount, audioBufferList -> OSStatus in
        let requiredBytes = frameCount * UInt32(MemoryLayout<Float>.size)
        let buffers = UnsafeMutableAudioBufferListPointer(audioBufferList)
        for i in 0..<buffers.count {
            if let data = buffers[i].mData, buffers[i].mDataByteSize > 0 {
                memset(data, 0, Int(buffers[i].mDataByteSize))
            }
        }
        guard let activeReader = readerBox.ptr else {
            return noErr
        }
        let left: UnsafeMutablePointer<Float>? =
            (buffers.count > 0 && buffers[0].mDataByteSize >= requiredBytes)
            ? buffers[0].mData?.assumingMemoryBound(to: Float.self)
            : nil
        let right: UnsafeMutablePointer<Float>? =
            (buffers.count > 1 && buffers[1].mDataByteSize >= requiredBytes)
            ? buffers[1].mData?.assumingMemoryBound(to: Float.self)
            : nil
        let hostTicks = timestamp.pointee.mFlags.contains(.hostTimeValid)
            ? timestamp.pointee.mHostTime
            : 0
        _ = fb_audio_reader_render_planar_f32(
            activeReader,
            hostTicks,
            outputLatencyUs,
            left,
            right,
            frameCount
        )
        return noErr
    }
    return (node, readerBox)
}

/// Defined at file scope (outside `@MainActor`) so Objective-C `Timer` block invocation
/// safely hops onto `@MainActor` without actor-check traps.
private func makePollTimer(interval: TimeInterval, onFire: @escaping @Sendable () -> Void) -> Timer {
    Timer(timeInterval: interval, repeats: true) { _ in
        onFire()
    }
}

public enum SessionMode: Equatable, Sendable {
    case idle
    case connecting(String)
    case builtInDemo
    case live(server: String)
}

@MainActor
public final class FloorBurstEngine: ObservableObject {
    public static let defaultLocalServer = "127.0.0.1:7880"
    public static let lastServerKey = "floorburst.lastServerAddress"
    public static let lastDisplayNameKey = "floorburst.lastDisplayName"
    public static let lastTargetFieldKey = "floorburst.lastTargetField"
    public static let recentServersKey = "floorburst.recentServers"

    public let localization: LocalizationStore

    @Published public var mode: SessionMode = .idle
    @Published public var serverAddress: String {
        didSet {
            defaults.set(serverAddress, forKey: Self.lastServerKey)
        }
    }
    @Published public var targetField: String {
        didSet {
            defaults.set(targetField, forKey: Self.lastTargetFieldKey)
        }
    }
    /// Short-lived Chronista Hub EdDSA bearer token — kept strictly in volatile memory, never written to UserDefaults.
    @Published public var joinToken: String = ""
    @Published public var displayName: String {
        didSet {
            defaults.set(displayName, forKey: Self.lastDisplayNameKey)
        }
    }
    @Published public var recentServers: [String]
    @Published public var demoPreset: DemoClubPreset = .autoSwap {
        didSet {
            if let ptr = sessionPtr, mode == .builtInDemo {
                fb_session_set_demo_club_preset(ptr, demoPreset.rawValue)
            }
            refreshIdlePreview()
        }
    }
    @Published public var customClubURL: URL?
    @Published public var isMuted: Bool = false {
        didSet {
            audioEngine?.mainMixerNode.outputVolume = isMuted ? 0.0 : 1.0
        }
    }
    @Published public var latestFrame: EvaluatedSceneFrame?
    @Published public private(set) var idlePreviewFrame: EvaluatedSceneFrame?
    @Published public var controls = DiverControls()
    @Published public var errorMessage: String?
    @Published public var showLobbySheet: Bool = true

    public var renderedFrame: EvaluatedSceneFrame? {
        latestFrame ?? idlePreviewFrame
    }

    public let avatarMesh: AvatarMesh?

    private let defaults: UserDefaults
    private var localizationCancellable: AnyCancellable?
    private var sessionPtr: OpaquePointer?
    private var sessionGeneration: UInt64 = 0
    private var audioEngine: AVAudioEngine?
    private var sourceNode: AVAudioSourceNode?
    private var audioHardwareRunning = false
    private var pollTimer: Timer?
    private var lastTickTime = ProcessInfo.processInfo.systemUptime
    private var lastPoseSentTime = 0.0
    private let decoder = JSONDecoder()

    public init(defaults: UserDefaults = .standard, localization: LocalizationStore? = nil) {
        self.defaults = defaults
        self.localization = localization ?? LocalizationStore(defaults: defaults)
        let savedAddr = defaults.string(forKey: Self.lastServerKey)?.trimmingCharacters(in: .whitespacesAndNewlines)
        self.serverAddress = (savedAddr?.isEmpty == false) ? savedAddr! : Self.defaultLocalServer
        self.targetField = defaults.string(forKey: Self.lastTargetFieldKey) ?? ""
        self.displayName = defaults.string(forKey: Self.lastDisplayNameKey) ?? ""
        self.recentServers = (defaults.stringArray(forKey: Self.recentServersKey) ?? [])
            .filter { !$0.isEmpty && $0 != Self.defaultLocalServer }

        if let raw = fb_avatar_mesh_json() {
            defer { fb_string_free(raw) }
            let json = String(cString: raw)
            self.avatarMesh = json.data(using: .utf8).flatMap { try? JSONDecoder().decode(AvatarMesh.self, from: $0) }
        } else {
            self.avatarMesh = nil
        }
        self.localizationCancellable = self.localization.objectWillChange.sink { [weak self] _ in
            self?.objectWillChange.send()
        }
        refreshIdlePreview()
    }

    public func selectServerDestination(_ address: String) {
        let cleaned = address.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !cleaned.isEmpty else { return }
        serverAddress = cleaned
    }

    public func recordRecentServer(_ address: String) {
        let cleaned = address.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !cleaned.isEmpty, cleaned != Self.defaultLocalServer else { return }
        var updated = recentServers.filter { $0.caseInsensitiveCompare(cleaned) != .orderedSame }
        updated.insert(cleaned, at: 0)
        if updated.count > 5 {
            updated = Array(updated.prefix(5))
        }
        recentServers = updated
        defaults.set(updated, forKey: Self.recentServersKey)
    }

    public func removeRecentServer(_ address: String) {
        recentServers.removeAll { $0.caseInsensitiveCompare(address) == .orderedSame }
        defaults.set(recentServers, forKey: Self.recentServersKey)
    }

    private func refreshIdlePreview() {
        let resPath = Bundle.main.resourceURL?.path
        let raw: UnsafeMutablePointer<CChar>? = Self.withOptionalCString(resPath) { cRes in
            fb_preview_club_frame_json(cRes, demoPreset.rawValue)
        }
        guard let raw else { return }
        defer { fb_string_free(raw) }
        let str = String(cString: raw)
        if let data = str.data(using: .utf8),
           let frame = try? decoder.decode(EvaluatedSceneFrame.self, from: data)
        {
            idlePreviewFrame = frame
        }
    }

    public func startBuiltInDemo(followSelf: Bool = false, preset: DemoClubPreset? = nil) {
        if let preset {
            demoPreset = preset
        }
        stopSession()
        errorMessage = nil
        controls = DiverControls()

        let resPath = Bundle.main.resourceURL?.path
        let ptr: OpaquePointer? = if let resPath {
            resPath.withCString { cRes in
                fb_session_start_demo(cRes, followSelf)
            }
        } else {
            fb_session_start_demo(nil, followSelf)
        }

        guard let ptr else {
            errorMessage = localization.t(.demoStartError)
            mode = .idle
            return
        }
        fb_session_set_demo_club_preset(ptr, demoPreset.rawValue)
        sessionPtr = ptr
        mode = .builtInDemo
        showLobbySheet = false
        startAudioAndFrameLoop(for: ptr)
    }

    public func connectLive() {
        let addr = serverAddress.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !addr.isEmpty else {
            errorMessage = localization.t(.emptyServerError)
            return
        }

        let rawField = targetField.trimmingCharacters(in: .whitespacesAndNewlines)
        var canonicalField: String?
        if !rawField.isEmpty {
            if rawField.contains("#") {
                errorMessage = localization.t(.roomHashFieldError)
                return
            }
            switch FieldAddress.normalize(rawField) {
            case .success(let normalized):
                canonicalField = normalized
                if targetField != normalized {
                    targetField = normalized
                }
            case .failure:
                errorMessage = localization.t(.invalidFieldAddressError)
                return
            }
        }
        let tokenToUse = joinToken.trimmingCharacters(in: .whitespacesAndNewlines)

        recordRecentServer(addr)
        stopSession()
        let generation = sessionGeneration
        errorMessage = nil
        controls = DiverControls()

        let name = displayName.trimmingCharacters(in: .whitespacesAndNewlines)
        let resPath = Bundle.main.resourceURL?.path
        let fieldOpt = canonicalField
        let tokenOpt = tokenToUse.isEmpty ? nil : tokenToUse

        // Copy any user-picked security-scoped KDL synchronously on @MainActor into our Sandbox tmp dir
        // so overlapping background connection tasks never race on start/stopAccessingSecurityScopedResource().
        var stagedCustomPath: String?
        if let customURL = customClubURL {
            let scoped = customURL.startAccessingSecurityScopedResource()
            defer {
                if scoped {
                    customURL.stopAccessingSecurityScopedResource()
                }
            }
            do {
                let kdlData = try Data(contentsOf: customURL)
                let tmpURL = FileManager.default.temporaryDirectory
                    .appendingPathComponent("floorburst-custom-\(generation).kdl")
                try kdlData.write(to: tmpURL, options: .atomic)
                stagedCustomPath = tmpURL.path
            } catch {
                errorMessage = "\(localization.t(.kdlReadErrorPrefix)): \(error.localizedDescription)"
                mode = .idle
                showLobbySheet = true
                return
            }
        }

        mode = .connecting(addr)
        let tempPathToClean = stagedCustomPath

        Task {
            let result = await Task.detached(priority: .userInitiated) { () -> Result<UInt, ConnectError> in
                defer {
                    if let tempPathToClean {
                        try? FileManager.default.removeItem(atPath: tempPathToClean)
                    }
                }
                var errOut: UnsafeMutablePointer<CChar>?

                let rawSession = addr.withCString { cAddr in
                    name.withCString { cName in
                        Self.withOptionalCString(fieldOpt) { cField in
                            Self.withOptionalCString(tokenOpt) { cToken in
                                Self.withOptionalCString(resPath) { cRes in
                                    Self.withOptionalCString(tempPathToClean) { cCustom in
                                        fb_session_connect_live_auth(
                                            cAddr,
                                            cField,
                                            cToken,
                                            name.isEmpty ? nil : cName,
                                            cRes,
                                            cCustom,
                                            40,
                                            &errOut
                                        )
                                    }
                                }
                            }
                        }
                    }
                }

                if let rawSession {
                    return .success(UInt(bitPattern: rawSession))
                }
                if let errOut {
                    defer { fb_string_free(errOut) }
                    return .failure(ConnectError(message: String(cString: errOut)))
                }
                return .failure(ConnectError(message: "Failed to connect to \(addr)"))
            }.value

            // Guard against stale completion if user switched or retried sessions while connecting
            guard self.sessionGeneration == generation, self.mode == .connecting(addr) else {
                if case .success(let rawBits) = result, let stale = OpaquePointer(bitPattern: rawBits) {
                    fb_session_free(stale)
                }
                return
            }

            switch result {
            case .success(let rawBits):
                guard let ptr = OpaquePointer(bitPattern: rawBits) else {
                    self.mode = .idle
                    return
                }
                self.sessionPtr = ptr
                self.mode = .live(server: addr)
                self.showLobbySheet = false
                self.startAudioAndFrameLoop(for: ptr)
            case .failure(let err):
                self.errorMessage = err.message
                self.mode = .idle
                self.showLobbySheet = true
            }
        }
    }

    public func handleDeepLink(_ url: URL) {
        guard let link = DiveDeepLink.parse(url: url) else { return }
        switch link {
        case .demo:
            joinToken = ""
            startBuiltInDemo(followSelf: false)
        case .live(let host, let field, let token, let name):
            // Treat every incoming deep link as a clean navigation intent so a prior
            // volatile bearer join_token or targetField is never leaked to a new host.
            targetField = field ?? ""
            joinToken = token ?? ""
            if let name {
                displayName = name
            }
            if let host {
                serverAddress = host
                connectLive()
            } else {
                // Field-only deep link (`floorburst://dive?field=@owner~slug`) pre-fills target field in Lobby
                showLobbySheet = true
            }
        }
    }

    public func stopSession() {
        sessionGeneration &+= 1
        pollTimer?.invalidate()
        pollTimer = nil

        if let engine = audioEngine {
            engine.stop()
            if let node = sourceNode {
                engine.detach(node)
            }
        }
        sourceNode = nil
        audioEngine = nil
        audioHardwareRunning = false

        if let ptr = sessionPtr {
            sessionPtr = nil
            fb_session_free(ptr)
        }
        latestFrame = nil
        controls = DiverControls()
        mode = .idle
    }

    public func toggleFollowCamera() {
        controls.toggleCamera()
    }

    public func nudgeMove(dx: Double, dz: Double) {
        guard let ptr = sessionPtr else { return }
        if let (pos, yaw) = controls.nudge(dx: dx, dz: dz) {
            fb_session_send_pose(ptr, Float(pos.x), 0, Float(pos.z), Float(yaw))
            lastPoseSentTime = ProcessInfo.processInfo.systemUptime
        }
    }

    private func startAudioAndFrameLoop(for ptr: OpaquePointer) {
        audioHardwareRunning = startAudioEngine(for: ptr)
        lastTickTime = ProcessInfo.processInfo.systemUptime

        let timer = makePollTimer(interval: 1.0 / 60.0) { [weak self] in
            Task { @MainActor [weak self] in
                self?.tickFrame()
            }
        }
        RunLoop.main.add(timer, forMode: .common)
        pollTimer = timer
        tickFrame()
    }

    private func startAudioEngine(for session: OpaquePointer) -> Bool {
        #if os(visionOS)
        let audioSession = AVAudioSession.sharedInstance()
        try? audioSession.setCategory(.playback, mode: .default, policy: .default)
        try? audioSession.setActive(true)
        #endif

        guard let format = AVAudioFormat(
            commonFormat: .pcmFormatFloat32,
            sampleRate: 48_000,
            channels: 2,
            interleaved: false
        ),
        let readerPtr = fb_session_take_audio_reader(session)
        else {
            return false
        }

        let engine = AVAudioEngine()
        #if os(visionOS)
        let latencySec = AVAudioSession.sharedInstance().outputLatency
        #else
        let latencySec = engine.outputNode.presentationLatency
        #endif
        let outputLatencyUs = Int64(max(latencySec, 0.010) * 1_000_000.0)
        let (node, readerBox) = makeRealtimeAudioSourceNode(
            format: format,
            readerPtr: readerPtr,
            outputLatencyUs: outputLatencyUs
        )

        engine.attach(node)
        engine.connect(node, to: engine.mainMixerNode, format: format)
        engine.mainMixerNode.outputVolume = isMuted ? 0.0 : 1.0

        do {
            try engine.start()
            self.audioEngine = engine
            self.sourceNode = node
            return true
        } catch {
            engine.detach(node)
            if let reclaimed = readerBox.reclaimBeforeStart() {
                fb_session_restore_audio_reader(session, reclaimed)
            }
            return false
        }
    }

    private func tickFrame() {
        guard let ptr = sessionPtr else { return }
        let now = ProcessInfo.processInfo.systemUptime
        let dt = min(max(now - lastTickTime, 0), 0.1)
        lastTickTime = now

        if !audioHardwareRunning {
            fb_session_advance_muted_clock(ptr)
        }

        let moved = controls.step(dt)
        if let pos = controls.position, moved != nil || (controls.hasLocalInput && now - lastPoseSentTime >= 0.1) {
            fb_session_send_pose(ptr, Float(pos.x), 0, Float(pos.z), Float(controls.yaw))
            lastPoseSentTime = now
        }

        guard let rawJson = fb_session_poll_frame_json(ptr) else { return }
        defer { fb_string_free(rawJson) }
        let str = String(cString: rawJson)
        guard let data = str.data(using: .utf8),
              let frame = try? decoder.decode(EvaluatedSceneFrame.self, from: data)
        else {
            return
        }
        controls.syncFrame(
            own: frame.divers?.first(where: { $0.is_self }),
            frameFollowSelf: frame.follow_self
        )
        latestFrame = frame
    }

    private nonisolated static func withOptionalCString<R>(
        _ value: String?,
        _ body: (UnsafePointer<CChar>?) -> R
    ) -> R {
        if let value {
            return value.withCString { body($0) }
        }
        return body(nil)
    }
}
