// FloorBurstViewer.swift — Mac / Vision Pro Native 3D Viewer (SceneKit + Metal Shader Modifiers + ModelIO)
//
// 特定の会場・ステージを一切ハードコードせず、`BurstViewer` から届く `EvaluatedSceneFrame` (JSON line) に従って
// 3D モデル (.usdz / .obj / primitive)、カスタム Metal シェーダ (.metal)、ライト、カメラワークを動的に構築・更新する。
// Memory: `mem_1ChYxmkNXSRVAmEz8e89oC`, `mem_1ChYxxosvCqYLVQsM9dS2z`

import AppKit
import Foundation
import ModelIO
import SceneKit
import SceneKit.ModelIO
import simd

struct AmbientSpec: Decodable {
    let color: String
    let fog_density: Double
}

struct EvaluatedCamera: Decodable {
    let id: String
    let pos: [Double]
    let target: [Double]
    let fov: Double
}

struct EvaluatedEntity: Decodable {
    let id: String
    let asset: String?
    let primitive: String
    let size: [Double]
    let pos: [Double]
    let rot: [Double]
    let scale: [Double]
    let shader_kind: String
    let metal_path: String?
    let color: String
    let emissive_intensity: Double
    let light_kind: String?
    let light_intensity: Double
}

struct EvaluatedDiver: Decodable {
    let diver_id: UInt64
    let display_name: String
    let identity_kind: String
    let pos: [Double]
    let yaw_deg: Double
    let color: String
    let is_self: Bool
}

struct AvatarMesh: Decodable {
    let vertices: [[Double]]
    let normals: [[Double]]
    let indices: [UInt32]

    func geometry() -> SCNGeometry? {
        guard !vertices.isEmpty, vertices.count == normals.count, indices.count % 3 == 0,
              vertices.allSatisfy({ $0.count == 3 && $0.allSatisfy(\.isFinite) }),
              normals.allSatisfy({ $0.count == 3 && $0.allSatisfy(\.isFinite) }),
              indices.allSatisfy({ Int($0) < vertices.count }) else { return nil }
        let positions = vertices.map { SCNVector3($0[0], $0[1], $0[2]) }
        let directions = normals.map { SCNVector3($0[0], $0[1], $0[2]) }
        return SCNGeometry(sources: [SCNGeometrySource(vertices: positions), SCNGeometrySource(normals: directions)],
                           elements: [SCNGeometryElement(indices: indices, primitiveType: .triangles)])
    }
}

struct AvatarMeshMessage: Decodable {
    let kind: String
    let mesh: AvatarMesh
}

struct EnergySignal: Decodable {
    let rms: Double
    let peak: Double
}

struct CueSignal: Decodable {
    let kind: String
    let label: String
    let at_time_us: Int64?
}

struct EvaluatedSceneFrame: Decodable {
    let club_name: String
    let owner: String
    let ambient: AmbientSpec
    let playhead_time_us: Int64
    let elapsed_sec: Double?
    let tempo_bpm: Double?
    let beat: Double
    let beat_phase: Double
    let energy: EnergySignal?
    let cue: CueSignal?
    let active_camera: EvaluatedCamera
    let entities: [EvaluatedEntity]
    let divers: [EvaluatedDiver]?
    let follow_self: Bool?
}

// Memory: mem_1Chabj6D7EXF5maDguFD2U, mem_1ChaorEGt2HqhwC65GagKc, mem_1Chc6NFZiiBVWEyFavb9Eg
func effectiveFieldOfView(stageFov: Double, followSelf: Bool) -> CGFloat {
    followSelf ? 55.0 : CGFloat(stageFov)
}

func formatTimelineBannerSegment(tempoBpm: Double?, beat: Double, elapsedSec: Double?) -> String {
    if tempoBpm != nil {
        return String(format: "BEAT: %5.2f", beat + 1.0)
    }
    return String(format: "TIME: %4.1fs [FREE]", max(elapsedSec ?? 0.0, 0.0))
}

func activeCueBadge(cue: CueSignal?, playheadTimeUs: Int64) -> String? {
    guard let cue = cue else { return nil }
    if let at = cue.at_time_us {
        let (delta, overflow) = playheadTimeUs.subtractingReportingOverflow(at)
        if overflow || delta < 0 || delta > 2_000_000 {
            return nil
        }
    }
    return cue.label.isEmpty ? cue.kind : cue.label
}

struct MoveEvent: Encodable {
    let kind = "move"
    let pos: [Double]
    let yaw_deg: Double
    enum CodingKeys: String, CodingKey { case kind, pos, yaw_deg }
}

struct DiverControls {
    var followSelf = false
    var hasLocalInput = false
    var hasLocalCameraToggle = false
    var position: SIMD3<Double>?
    var yaw = 0.0
    var held = Set<UInt16>()
    static let movementKeys: Set<UInt16> = [0, 1, 2, 13, 123, 124, 125, 126]
    mutating func syncFrame(own: EvaluatedDiver?, frameFollowSelf: Bool?) {
        if !hasLocalCameraToggle, let follow = frameFollowSelf {
            followSelf = follow
        }
        if let own = own, own.pos.count == 3, position == nil || !hasLocalInput {
            position = SIMD3(own.pos[0], own.pos[1], own.pos[2])
            yaw = own.yaw_deg
        }
    }
    mutating func keyDown(_ code: UInt16, repeatKey: Bool) -> Bool {
        if code == 8 {
            if !repeatKey {
                hasLocalCameraToggle = true
                followSelf.toggle()
            }
            return true
        }
        guard Self.movementKeys.contains(code) else { return false }
        hasLocalInput = true
        held.insert(code)
        return true
    }
    mutating func keyUp(_ code: UInt16) -> Bool {
        held.remove(code)
        return Self.movementKeys.contains(code) || code == 8
    }
    mutating func step(_ seconds: Double) -> MoveEvent? {
        guard var p = position else { return nil }
        let dx = (held.contains(2) || held.contains(124) ? 1.0 : 0.0) - (held.contains(0) || held.contains(123) ? 1.0 : 0.0)
        let dz = (held.contains(1) || held.contains(125) ? 1.0 : 0.0) - (held.contains(13) || held.contains(126) ? 1.0 : 0.0)
        let distance = sqrt(dx*dx + dz*dz)
        guard distance > 0 else { return nil }
        let dt = min(max(seconds, 0), 0.1)
        p += SIMD3(dx/distance, 0, dz/distance) * (2.4 * dt)
        p.x = min(max(p.x, -20), 20)
        p.z = min(max(p.z, -20), 20)
        let targetYaw = atan2(-dx, -dz) * 180 / Double.pi
        let delta = atan2(sin((targetYaw-yaw)*Double.pi/180), cos((targetYaw-yaw)*Double.pi/180)) * 180 / Double.pi
        yaw += delta * (1 - exp(-dt * 14))
        yaw = atan2(sin(yaw*Double.pi/180), cos(yaw*Double.pi/180)) * 180 / Double.pi
        position = p
        return MoveEvent(pos: [p.x, 0, p.z], yaw_deg: yaw)
    }
}

func colorFromHex(_ hex: String) -> NSColor {
    var cleaned = hex.trimmingCharacters(in: .whitespacesAndNewlines)
    if cleaned.hasPrefix("#") {
        cleaned.removeFirst()
    }
    var rgb: UInt64 = 0
    Scanner(string: cleaned).scanHexInt64(&rgb)
    let r = CGFloat((rgb >> 16) & 0xFF) / 255.0
    let g = CGFloat((rgb >> 8) & 0xFF) / 255.0
    let b = CGFloat(rgb & 0xFF) / 255.0
    return NSColor(calibratedRed: r, green: g, blue: b, alpha: 1.0)
}

final class FloorView: SCNView {
    var controls = DiverControls()
    override var acceptsFirstResponder: Bool { true }
    override func keyDown(with event: NSEvent) {
        if !event.modifierFlags.contains(.command), controls.keyDown(event.keyCode, repeatKey: event.isARepeat) { return }
        super.keyDown(with: event)
    }
    override func keyUp(with event: NSEvent) {
        if controls.keyUp(event.keyCode) { return }
        super.keyUp(with: event)
    }
    override func resignFirstResponder() -> Bool {
        controls.held.removeAll()
        return super.resignFirstResponder()
    }
}

final class ViewerController: NSObject {
    let window: NSWindow
    let scnView: FloorView
    let scene: SCNScene
    let cameraNode: SCNNode
    let lookAtNode: SCNNode
    let hudLabel: NSTextField

    var avatarGeometry: SCNGeometry?
    var diverNodes: [UInt64: SCNNode] = [:]
    var lastFrameTime = ProcessInfo.processInfo.systemUptime
    var lastPoseTime = 0.0
    var focusObserver: NSObjectProtocol?

    var currentClubName: String = ""
    var entityNodes: [String: SCNNode] = [:]
    var entityMaterials: [String: SCNMaterial] = [:]
    var shaderCache: [String: String] = [:]
    var assetCache: [String: SCNGeometry] = [:]
    var snapshotPath: String?
    var snapshotTaken: Bool = false
    var framesDir: String?
    var framesReceived: Int = 0

    init(snapshotPath: String?, framesDir: String?) {
        self.snapshotPath = snapshotPath
        self.framesDir = framesDir
        let rect = NSRect(x: 120, y: 120, width: 1120, height: 720)
        window = NSWindow(
            contentRect: rect,
            styleMask: [.titled, .closable, .resizable, .miniaturizable],
            backing: .buffered,
            defer: false
        )
        window.title = "floor-burst — Pluggable Club 3D Viewer (24-bit / 48kHz CoreAudio Sync)"
        window.backgroundColor = NSColor(calibratedRed: 0.02, green: 0.03, blue: 0.07, alpha: 1.0)

        scnView = FloorView(frame: rect)
        scnView.autoresizingMask = [.width, .height]
        scnView.antialiasingMode = .multisampling4X
        scnView.preferredFramesPerSecond = 60
        scnView.isPlaying = true

        scene = SCNScene()
        scnView.scene = scene

        // Ambient light
        let ambientNode = SCNNode()
        let ambientLight = SCNLight()
        ambientLight.type = .ambient
        ambientLight.intensity = 350
        ambientLight.color = NSColor(calibratedRed: 0.35, green: 0.42, blue: 0.65, alpha: 1.0)
        ambientNode.light = ambientLight
        scene.rootNode.addChildNode(ambientNode)

        // Key directional light
        let dirNode = SCNNode()
        let dirLight = SCNLight()
        dirLight.type = .directional
        dirLight.intensity = 650
        dirNode.light = dirLight
        dirNode.eulerAngles = SCNVector3(-0.7, 0.4, 0.0)
        scene.rootNode.addChildNode(dirNode)

        lookAtNode = SCNNode()
        scene.rootNode.addChildNode(lookAtNode)

        cameraNode = SCNNode()
        cameraNode.camera = SCNCamera()
        cameraNode.camera?.zNear = 0.1
        cameraNode.camera?.zFar = 200.0
        cameraNode.camera?.wantsHDR = true
        cameraNode.camera?.bloomIntensity = 1.1
        cameraNode.camera?.bloomThreshold = 0.35
        cameraNode.camera?.bloomBlurRadius = 14.0
        let constraint = SCNLookAtConstraint(target: lookAtNode)
        constraint.isGimbalLockEnabled = true
        cameraNode.constraints = [constraint]
        scene.rootNode.addChildNode(cameraNode)
        scnView.pointOfView = cameraNode

        hudLabel = NSTextField(labelWithString: "Waiting for field stream...")
        hudLabel.font = NSFont.monospacedSystemFont(ofSize: 13, weight: .semibold)
        hudLabel.textColor = NSColor(calibratedRed: 0.88, green: 0.94, blue: 1.0, alpha: 0.95)
        hudLabel.backgroundColor = NSColor(calibratedRed: 0.03, green: 0.05, blue: 0.12, alpha: 0.78)
        hudLabel.drawsBackground = true
        hudLabel.frame = NSRect(x: 18, y: rect.height - 54, width: rect.width - 36, height: 32)
        hudLabel.autoresizingMask = [.width, .minYMargin]
        scnView.addSubview(hudLabel)

        super.init()

        window.contentView = scnView
        window.makeKeyAndOrderFront(nil)
        window.makeFirstResponder(scnView)
        focusObserver = NotificationCenter.default.addObserver(forName: NSWindow.didResignKeyNotification, object: window, queue: .main) { [weak self] _ in
            self?.scnView.controls.held.removeAll()
        }
        NSApplication.shared.activate(ignoringOtherApps: true)
    }

    func loadGeometry(for ent: EvaluatedEntity) -> SCNGeometry {
        let sx = CGFloat(ent.size.count > 0 ? ent.size[0] : 1.0)
        let sy = CGFloat(ent.size.count > 1 ? ent.size[1] : 1.0)
        let sz = CGFloat(ent.size.count > 2 ? ent.size[2] : 1.0)

        if let assetPath = ent.asset {
            if let cached = assetCache[assetPath] {
                return cached.copy() as! SCNGeometry
            }
            let url = URL(fileURLWithPath: assetPath)
            if FileManager.default.fileExists(atPath: url.path) {
                let mdlAsset = MDLAsset(url: url)
                if mdlAsset.count > 0, let obj = mdlAsset.object(at: 0) as? MDLMesh {
                    let geom = SCNGeometry(mdlMesh: obj)
                    assetCache[assetPath] = geom
                    return geom.copy() as! SCNGeometry
                }
            }
        }

        switch ent.primitive {
        case "plane":
            let box = SCNBox(width: sx, height: max(sy, 0.08), length: sz, chamferRadius: 0.0)
            return box
        case "cylinder":
            return SCNCylinder(radius: sx * 0.5, height: sy)
        case "sphere":
            return SCNSphere(radius: sx * 0.5)
        case "torus":
            return SCNTorus(ringRadius: sx * 0.5, pipeRadius: max(sy, 0.08))
        default:
            return SCNBox(width: sx, height: sy, length: sz, chamferRadius: 0.06)
        }
    }

    func applyFrame(_ frame: EvaluatedSceneFrame) {
        let now = ProcessInfo.processInfo.systemUptime
        let dt = min(max(now - lastFrameTime, 0), 0.1)
        lastFrameTime = now
        framesReceived += 1
        let divers = frame.divers ?? []
        scnView.controls.syncFrame(own: divers.first(where: { $0.is_self }), frameFollowSelf: frame.follow_self)
        let frameDt = (framesDir != nil) ? (1.0 / 60.0) : dt
        let movement = scnView.controls.step(frameDt)
        // Repeat the last pose at 10 Hz so losing the final unreliable packet
        // cannot leave other viewers permanently short of the stopping position.
        if let p = scnView.controls.position, movement != nil || now - lastPoseTime >= 0.1 {
            let event = movement ?? MoveEvent(pos: [p.x, 0, p.z], yaw_deg: scnView.controls.yaw)
            if let data = try? JSONEncoder().encode(event), let line = String(data: data, encoding: .utf8) {
                print(line)
                fflush(stdout)
                lastPoseTime = now
            }
        }
        updateDivers(divers, beatPhase: frame.beat_phase, energyRms: frame.energy?.rms ?? 0.0)
        let bg = colorFromHex(frame.ambient.color)
        scene.background.contents = bg
        let timeSegment = formatTimelineBannerSegment(tempoBpm: frame.tempo_bpm, beat: frame.beat, elapsedSec: frame.elapsed_sec)
        let cueSegment = activeCueBadge(cue: frame.cue, playheadTimeUs: frame.playhead_time_us).map { "   |   CUE: \($0)" } ?? ""
        window.title = "floor-burst — Club: \(frame.club_name) (Owner: \(frame.owner)) | \(timeSegment)"
        hudLabel.stringValue = String(
            format: "  CLUB: %@ (@%@)   |   %@%@   |   CAM: %@   |   PLAYHEAD: %lld us (24-bit/48kHz CoreAudio)",
            frame.club_name,
            frame.owner,
            timeSegment,
            cueSegment,
            scnView.controls.followSelf ? "follow-self [Follow | Press C]" : "\(frame.active_camera.id) [Stage | Press C]",
            frame.playhead_time_us
        )

        // Rebuild scene nodes if club changed or entity set changed
        let incomingIds = Set(frame.entities.map { $0.id })
        let existingIds = Set(entityNodes.keys)
        if frame.club_name != currentClubName || incomingIds != existingIds {
            for (_, node) in entityNodes {
                node.removeFromParentNode()
            }
            entityNodes.removeAll()
            entityMaterials.removeAll()
            currentClubName = frame.club_name

            for ent in frame.entities {
                let geom = loadGeometry(for: ent)
                let mat = SCNMaterial()
                mat.lightingModel = .physicallyBased
                mat.metalness.contents = 0.65
                mat.roughness.contents = 0.25

                if let metalPath = ent.metal_path {
                    let source: String
                    if let cached = shaderCache[metalPath] {
                        source = cached
                    } else if let loaded = try? String(contentsOfFile: metalPath, encoding: .utf8) {
                        shaderCache[metalPath] = loaded
                        source = loaded
                    } else {
                        source = ""
                    }
                    if !source.isEmpty {
                        mat.shaderModifiers = [.surface: source]
                    }
                }

                geom.materials = [mat]
                let node = SCNNode(geometry: geom)

                if let lightKind = ent.light_kind {
                    let light = SCNLight()
                    switch lightKind {
                    case "spot":
                        light.type = .spot
                        light.spotInnerAngle = 15
                        light.spotOuterAngle = 55
                    case "directional":
                        light.type = .directional
                    default:
                        light.type = .omni
                    }
                    node.light = light
                }

                scene.rootNode.addChildNode(node)
                entityNodes[ent.id] = node
                entityMaterials[ent.id] = mat
            }
        }

        // Update camera rig at playhead_time_us
        let cam = frame.active_camera
        if cam.pos.count >= 3 && cam.target.count >= 3 {
            if scnView.controls.followSelf, let own = scnView.controls.position {
                let yaw = scnView.controls.yaw * Double.pi / 180
                let behind = SIMD3(sin(yaw)*4.2, 2.2, cos(yaw)*4.2)
                let target = own + SIMD3(-sin(yaw)*1.2, 0.5, -cos(yaw)*1.2)
                let alpha: Float = (framesReceived == 1) ? 1.0 : Float(1 - exp(-frameDt * 8))
                cameraNode.simdPosition += (SIMD3<Float>(own + behind) - cameraNode.simdPosition) * alpha
                lookAtNode.simdPosition += (SIMD3<Float>(target) - lookAtNode.simdPosition) * alpha
            } else {
                cameraNode.position = SCNVector3(cam.pos[0], cam.pos[1], cam.pos[2])
                lookAtNode.position = SCNVector3(cam.target[0], cam.target[1], cam.target[2])
            }
            cameraNode.camera?.fieldOfView = effectiveFieldOfView(stageFov: cam.fov, followSelf: scnView.controls.followSelf)
        }

        // Update each entity's transform, color, light, and Metal shader uniforms
        for ent in frame.entities {
            guard let node = entityNodes[ent.id], let mat = entityMaterials[ent.id] else {
                continue
            }
            if ent.pos.count >= 3 {
                node.position = SCNVector3(ent.pos[0], ent.pos[1], ent.pos[2])
            }
            if ent.rot.count >= 3 {
                let degToRad = Double.pi / 180.0
                node.eulerAngles = SCNVector3(
                    ent.rot[0] * degToRad,
                    ent.rot[1] * degToRad,
                    ent.rot[2] * degToRad
                )
            }
            if ent.scale.count >= 3 {
                node.scale = SCNVector3(ent.scale[0], ent.scale[1], ent.scale[2])
            }

            let baseColor = colorFromHex(ent.color)
            mat.diffuse.contents = baseColor
            let glowFactor = CGFloat(min(max(ent.emissive_intensity * 0.45, 0.1), 2.5))
            mat.emission.contents = NSColor(
                calibratedRed: min(baseColor.redComponent * glowFactor, 1.0),
                green: min(baseColor.greenComponent * glowFactor, 1.0),
                blue: min(baseColor.blueComponent * glowFactor, 1.0),
                alpha: 1.0
            )
            mat.setValue(NSNumber(value: Float(frame.beat_phase)), forKey: "beatPhase")
            mat.setValue(NSNumber(value: Float(ent.emissive_intensity)), forKey: "pulseEnergy")

            if let light = node.light {
                light.color = baseColor
                light.intensity = CGFloat(ent.light_intensity * 350.0)
            }
        }

        // Capture snapshot or video frame with burned-in HUD banner
        let needSnapshot = (snapshotPath != nil && !snapshotTaken && framesReceived >= 15)
        let needVideoFrame = (framesDir != nil)
        if needSnapshot || needVideoFrame {
            if let png = renderSnapshotWithHUD(frame: frame) {
                if needSnapshot, let snapPath = snapshotPath {
                    snapshotTaken = true
                    try? png.write(to: URL(fileURLWithPath: snapPath))
                }
                if needVideoFrame, let dir = framesDir {
                    let fileURL = URL(fileURLWithPath: dir)
                        .appendingPathComponent(String(format: "frame_%05d.png", framesReceived))
                    try? png.write(to: fileURL)
                }
            }
        }
    }

    func updateDivers(_ divers: [EvaluatedDiver], beatPhase: Double, energyRms: Double) {
        let incoming = Set(divers.map { $0.diver_id })
        for id in Array(diverNodes.keys) where !incoming.contains(id) {
            diverNodes.removeValue(forKey: id)?.removeFromParentNode()
        }
        guard let geometry = avatarGeometry else { return }
        for diver in divers where diver.pos.count == 3 {
            let root: SCNNode
            if let existing = diverNodes[diver.diver_id] { root = existing }
            else {
                root = SCNNode()
                let body = SCNNode(geometry: geometry.copy() as? SCNGeometry)
                body.name = "body"
                let material = SCNMaterial()
                material.lightingModel = .physicallyBased
                let avatarColor = colorFromHex(diver.color)
                material.diffuse.contents = avatarColor
                // SceneKit emission intensity comes from RGB, not alpha.
                material.emission.contents = NSColor(calibratedRed: avatarColor.redComponent * 0.08,
                                                     green: avatarColor.greenComponent * 0.08,
                                                     blue: avatarColor.blueComponent * 0.08, alpha: 1)
                material.metalness.contents = 0.58
                material.roughness.contents = 0.22
                body.geometry?.materials = [material]
                root.addChildNode(body)

                let text = SCNText(string: diver.display_name, extrusionDepth: 0.002)
                text.font = NSFont.systemFont(ofSize: 12, weight: diver.is_self ? .bold : .medium)
                text.flatness = 0.25
                let labelMaterial = SCNMaterial()
                labelMaterial.diffuse.contents = NSColor.white
                labelMaterial.emission.contents = NSColor(white: 0.45, alpha: 1)
                labelMaterial.lightingModel = .constant
                text.materials = [labelMaterial]
                let label = SCNNode(geometry: text)
                let bounds = text.boundingBox
                label.pivot = SCNMatrix4MakeTranslation((bounds.max.x + bounds.min.x)/2, bounds.min.y, 0)
                label.scale = SCNVector3(0.018, 0.018, 0.018)
                label.position = SCNVector3(0, 0.72, 0)
                label.constraints = [SCNBillboardConstraint()]
                root.addChildNode(label)
                scene.rootNode.addChildNode(root)
                diverNodes[diver.diver_id] = root
            }
            let p = diver.is_self ? (scnView.controls.position ?? SIMD3(diver.pos[0], diver.pos[1], diver.pos[2])) : SIMD3(diver.pos[0], diver.pos[1], diver.pos[2])
            let hoverAmp = 0.045 + min(max(energyRms, 0.0), 1.0) * 0.04
            root.position = SCNVector3(p.x, p.y + 0.46 + hoverAmp * sin(beatPhase * 2 * Double.pi), p.z)
            let yaw = diver.is_self ? scnView.controls.yaw : diver.yaw_deg
            root.childNode(withName: "body", recursively: false)?.eulerAngles.y = CGFloat(yaw * Double.pi / 180)
        }
    }

    func renderSnapshotWithHUD(frame: EvaluatedSceneFrame) -> Data? {
        let snap = scnView.snapshot()
        let targetSize = NSSize(width: 1120, height: 720)
        let composed = NSImage(size: targetSize)
        composed.lockFocus()
        snap.draw(
            in: NSRect(origin: .zero, size: targetSize),
            from: NSRect(origin: .zero, size: snap.size),
            operation: .copy,
            fraction: 1.0
        )

        // Sleek translucent HUD bar at top
        let hudRect = NSRect(x: 20, y: targetSize.height - 54, width: targetSize.width - 40, height: 36)
        NSColor(calibratedRed: 0.03, green: 0.05, blue: 0.13, alpha: 0.84).setFill()
        let path = NSBezierPath(roundedRect: hudRect, xRadius: 6, yRadius: 6)
        path.fill()

        let borderColor = colorFromHex(frame.entities.first?.color ?? "#00d4ff")
        borderColor.withAlphaComponent(0.7).setStroke()
        path.lineWidth = 1.5
        path.stroke()

        let hudTimeSegment = formatTimelineBannerSegment(tempoBpm: frame.tempo_bpm, beat: frame.beat, elapsedSec: frame.elapsed_sec)
        let hudText = String(
            format: "FLOOR-BURST  |  CLUB: %@ (@%@)  |  %@  |  CAM: %@  |  24-bit / 48kHz CoreAudio Sync",
            frame.club_name,
            frame.owner,
            hudTimeSegment,
            scnView.controls.followSelf ? "follow-self [C]" : "\(frame.active_camera.id) [C]"
        )
        let paragraph = NSMutableParagraphStyle()
        paragraph.lineBreakMode = .byTruncatingTail
        let attrs: [NSAttributedString.Key: Any] = [
            .font: NSFont.monospacedSystemFont(ofSize: 12.2, weight: .bold),
            .foregroundColor: NSColor(calibratedRed: 0.92, green: 0.97, blue: 1.0, alpha: 1.0),
            .paragraphStyle: paragraph
        ]
        let textRect = NSRect(x: 34, y: targetSize.height - 46, width: targetSize.width - 68, height: 22)
        (hudText as NSString).draw(in: textRect, withAttributes: attrs)

        composed.unlockFocus()

        guard let tiff = composed.tiffRepresentation,
              let rep = NSBitmapImageRep(data: tiff) else {
            return nil
        }
        return rep.representation(using: .png, properties: [:])
    }
}

// Memory: mem_1ChaRYA6npD2rGb3zUmGsi
final class ViewerAppDelegate: NSObject, NSApplicationDelegate {
    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        true
    }
}

#if VIEWER_LIFECYCLE_TESTS
var controls = DiverControls()
precondition(controls.keyDown(8, repeatKey: false) && controls.followSelf, "C toggles Follow Self")
_ = controls.keyDown(8, repeatKey: true)
precondition(controls.followSelf, "C auto-repeat must not toggle repeatedly")
_ = controls.keyDown(8, repeatKey: false)
precondition(!controls.followSelf, "C returns to Stage")
controls.position = SIMD3(0, 0, 3)
precondition(controls.keyDown(13, repeatKey: false), "W is consumed without beeping")
let forwardMove = controls.step(0.1)!
precondition(abs(forwardMove.pos[2] - 2.76) < 1e-9, "W moves toward stage -Z")
_ = controls.keyUp(13)
precondition(controls.step(0.1) == nil, "keyup stops movement")
_ = controls.keyDown(126, repeatKey: false)
_ = controls.keyDown(124, repeatKey: false)
let beforeDiagonal = controls.position!
_ = controls.step(0.1)
precondition(abs(simd_length(controls.position! - beforeDiagonal) - 0.24) < 1e-9, "diagonal speed is normalized")
controls.position = SIMD3(20, 0, -20)
_ = controls.step(0.1)
precondition(controls.position!.x <= 20 && controls.position!.z >= -20, "floor bounds")
precondition(!controls.keyDown(99, repeatKey: false), "unhandled keys keep platform behavior")
let moveData = try JSONEncoder().encode(forwardMove)
let moveJSON = try JSONSerialization.jsonObject(with: moveData) as! [String: Any]
precondition(moveJSON["kind"] as? String == "move", "stdout protocol has a move discriminator")
let meshFixture = AvatarMesh(vertices: [[0,0,0],[1,0,0],[0,1,0]], normals: [[0,0,1],[0,0,1],[0,0,1]], indices: [0,1,2])
let smoothGeometry = meshFixture.geometry()!
precondition(smoothGeometry.sources(for: .normal).first?.vectorCount == 3, "explicit smooth normals reach SceneKit")
precondition(smoothGeometry.elements.first?.primitiveCount == 1, "triangle indices reach SceneKit")
let invalidMesh = AvatarMesh(vertices: [[0,0,0]], normals: [[0,0,1]], indices: [0,1,2])
precondition(invalidMesh.geometry() == nil, "invalid mesh indices are rejected")
let lifecycleDelegate: NSApplicationDelegate = ViewerAppDelegate()
precondition(lifecycleDelegate.applicationShouldTerminateAfterLastWindowClosed?(NSApplication.shared) == true,
             "Closing the last viewer window must terminate its process")
var frameDriven = DiverControls()
let ownBeat0 = EvaluatedDiver(diver_id: 1, display_name: "demo-0001", identity_kind: "guest", pos: [-1.5, 0, 3.0], yaw_deg: -16, color: "#36d6ff", is_self: true)
let ownBeat4 = EvaluatedDiver(diver_id: 1, display_name: "demo-0001", identity_kind: "guest", pos: [0.0, 0, 2.5], yaw_deg: -3, color: "#36d6ff", is_self: true)
frameDriven.syncFrame(own: ownBeat0, frameFollowSelf: true)
precondition(frameDriven.followSelf && frameDriven.position == SIMD3(-1.5, 0, 3.0) && frameDriven.yaw == -16, "frame-driven followSelf and pose initialize")
frameDriven.syncFrame(own: ownBeat4, frameFollowSelf: true)
precondition(frameDriven.position == SIMD3(0.0, 0, 2.5) && frameDriven.yaw == -3, "non-interactive recording updates self pose every frame")
_ = frameDriven.keyDown(8, repeatKey: false)
precondition(!frameDriven.followSelf, "manual C overrides frame-driven followSelf")
frameDriven.syncFrame(own: ownBeat0, frameFollowSelf: true)
precondition(!frameDriven.followSelf, "manual C choice is preserved across subsequent frames")
_ = frameDriven.keyDown(13, repeatKey: false)
_ = frameDriven.step(0.1)
let localPosAfterStep = frameDriven.position!
frameDriven.syncFrame(own: ownBeat0, frameFollowSelf: nil)
precondition(frameDriven.position == localPosAfterStep, "local WASD pose is never overwritten by echoed server pose")
precondition(effectiveFieldOfView(stageFov: 38.0, followSelf: true) == 55.0, "Follow-Self keeps steady 55 deg FOV")
precondition(effectiveFieldOfView(stageFov: 38.0, followSelf: false) == 38.0, "Stage camera preserves blueprint FOV")
let longestHud = "FLOOR-BURST  |  CLUB: starlight-arena (@knight-order)  |  TIME: 99.9s [FREE]  |  CAM: follow-self [C]  |  24-bit / 48kHz CoreAudio Sync" as NSString
let hudWidth = longestHud.size(withAttributes: [.font: NSFont.monospacedSystemFont(ofSize: 12.2, weight: .bold)]).width
precondition(hudWidth <= 1120 - 68, "HUD banner fits on a single line without wrapping")
precondition(formatTimelineBannerSegment(tempoBpm: nil, beat: 0.0, elapsedSec: 12.4) == "TIME: 12.4s [FREE]", "Free-Time omits fake beat counter")
precondition(formatTimelineBannerSegment(tempoBpm: 128.0, beat: 3.0, elapsedSec: 1.5) == "BEAT:  4.00", "Tempo mode formats 1-based beat")
precondition(activeCueBadge(cue: CueSignal(kind: "drop", label: "Drop", at_time_us: 1_000_000), playheadTimeUs: 2_500_000) == "Drop", "Recent cue badge is active")
precondition(activeCueBadge(cue: CueSignal(kind: "drop", label: "Drop", at_time_us: 1_000_000), playheadTimeUs: 4_000_000) == nil, "Expired cue badge clears after 2s")
precondition(activeCueBadge(cue: CueSignal(kind: "drop", label: "Drop", at_time_us: 2_000_000), playheadTimeUs: 1_500_000) == nil, "Future cue badge is not shown prematurely")
precondition(activeCueBadge(cue: CueSignal(kind: "drop", label: "Drop", at_time_us: Int64.max), playheadTimeUs: Int64.min) == nil, "Extreme cue timestamp subtraction does not trap")
print("Viewer contract tests passed: controls, geometry normals, and lifecycle")
#else
let app = NSApplication.shared
app.setActivationPolicy(.regular)
let appDelegate = ViewerAppDelegate()
app.delegate = appDelegate

var snapshotArg: String? = nil
var framesDirArg: String? = nil
let args = CommandLine.arguments
if let idx = args.firstIndex(of: "--snapshot"), idx + 1 < args.count {
    snapshotArg = args[idx + 1]
}
if let idx = args.firstIndex(of: "--record-frames-dir"), idx + 1 < args.count {
    framesDirArg = args[idx + 1]
}

let controller = ViewerController(snapshotPath: snapshotArg, framesDir: framesDirArg)
let decoder = JSONDecoder()

// Read EvaluatedSceneFrame JSON lines from stdin on a background queue
DispatchQueue.global(qos: .userInteractive).async {
    while let line = readLine() {
        let trimmed = line.trimmingCharacters(in: .whitespacesAndNewlines)
        if trimmed.isEmpty { continue }
        if trimmed == "QUIT" {
            DispatchQueue.main.async {
                NSApplication.shared.terminate(nil)
            }
            return
        }
        if let data = trimmed.data(using: .utf8) {
            if let message = try? decoder.decode(AvatarMeshMessage.self, from: data), message.kind == "avatar_mesh" {
                DispatchQueue.main.async { controller.avatarGeometry = message.mesh.geometry() }
            } else if let frame = try? decoder.decode(EvaluatedSceneFrame.self, from: data) {
                DispatchQueue.main.async { controller.applyFrame(frame) }
            }
        }
    }
    DispatchQueue.main.async {
        NSApplication.shared.terminate(nil)
    }
}

app.run()

#endif
