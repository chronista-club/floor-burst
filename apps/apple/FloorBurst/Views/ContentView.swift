// ContentView.swift — Multiplatform Dive Lobby, 3-Language Live Switcher & Spatial Controls (macOS & visionOS)
// Memory: mem_1ChjK5XawJnDTwUYUY7sL2, mem_1Chjegd5HWXea5vRG2XbaW, mem_1Chm3iF2iSpTkDCF1KBjW3

import SwiftUI
import UniformTypeIdentifiers

struct ContentView: View {
    @ObservedObject var engine: FloorBurstEngine
    @ObservedObject var l10n: LocalizationStore
    @State private var showingKdlImporter = false

    #if os(visionOS)
    @Environment(\.openImmersiveSpace) private var openImmersiveSpace
    @Environment(\.dismissImmersiveSpace) private var dismissImmersiveSpace
    @State private var immersiveActive = false
    #endif

    init(engine: FloorBurstEngine) {
        self.engine = engine
        self.l10n = engine.localization
    }

    var body: some View {
        ZStack {
            ClubSceneView(engine: engine)
                .ignoresSafeArea()

            VStack(spacing: 0) {
                if engine.mode != .idle {
                    topHudBar
                        .padding(.horizontal, 16)
                        .padding(.top, 12)
                }

                Spacer()

                if engine.mode != .idle && !engine.showLobbySheet {
                    bottomControlsRow
                        .padding(.horizontal, 20)
                        .padding(.bottom, 18)
                }
            }

            if engine.mode == .idle || engine.showLobbySheet {
                Color.black.opacity(0.46)
                    .ignoresSafeArea()
                    .onTapGesture {
                        if engine.mode != .idle {
                            engine.showLobbySheet = false
                        }
                    }

                lobbyCard
                    .padding(24)
            }
        }
        .preferredColorScheme(.dark)
        .fileImporter(
            isPresented: $showingKdlImporter,
            allowedContentTypes: [.plainText, .data],
            allowsMultipleSelection: false
        ) { result in
            if case .success(let urls) = result, let first = urls.first {
                engine.customClubURL = first
            }
        }
    }

    private func presetTitle(_ preset: DemoClubPreset) -> String {
        switch preset {
        case .autoSwap: l10n.t(.presetAutoSwapTitle)
        case .underground: l10n.t(.presetUndergroundTitle)
        case .starlightArena: l10n.t(.presetArenaTitle)
        }
    }

    private func presetSubtitle(_ preset: DemoClubPreset) -> String {
        switch preset {
        case .autoSwap: l10n.t(.presetAutoSwapSubtitle)
        case .underground: l10n.t(.presetUndergroundSubtitle)
        case .starlightArena: l10n.t(.presetArenaSubtitle)
        }
    }

    private var languageMenu: some View {
        Menu {
            ForEach(AppLanguage.allCases) { lang in
                Button {
                    l10n.language = lang
                } label: {
                    if l10n.language == lang {
                        Label(lang.displayName, systemImage: "checkmark")
                    } else {
                        Text(lang.displayName)
                    }
                }
            }
        } label: {
            HStack(spacing: 4) {
                Image(systemName: "globe")
                Text(l10n.language.shortCode)
                    .font(.system(size: 11.5, weight: .bold, design: .monospaced))
            }
            .padding(.horizontal, 6)
            .padding(.vertical, 3)
        }
        .menuStyle(.borderlessButton)
        .fixedSize()
        .accessibilityLabel(l10n.t(.languageMenuLabel))
    }

    private var topHudBar: some View {
        let frame = engine.latestFrame
        let clubTitle = frame.map { "\($0.club_name) (@\($0.owner))" } ?? l10n.t(.syncingField)
        let timelineText = frame.map {
            formatTimelineBannerSegment(tempoBpm: $0.tempo_bpm, beat: $0.beat, elapsedSec: $0.elapsed_sec)
        } ?? "TIME 0.0s"
        let cueBadge = frame.flatMap { activeCueBadge(cue: $0.cue, playheadTimeUs: $0.playhead_time_us) }

        return HStack(spacing: 10) {
            Circle()
                .fill(engine.mode == .builtInDemo ? Color.cyan : Color.green)
                .frame(width: 9, height: 9)

            if let field = frame?.field, !field.isEmpty {
                Text(field)
                    .font(.system(size: 11.5, weight: .bold, design: .monospaced))
                    .foregroundStyle(.orange)
                    .padding(.horizontal, 7)
                    .padding(.vertical, 2)
                    .background(Color.orange.opacity(0.16), in: Capsule())
            }

            Text(clubTitle)
                .font(.system(size: 13, weight: .bold, design: .monospaced))
                .lineLimit(1)

            Divider().frame(height: 16)

            Text(timelineText)
                .font(.system(size: 12.5, weight: .semibold, design: .monospaced))
                .foregroundStyle(.secondary)

            if let cueBadge {
                Text("CUE: \(cueBadge)")
                    .font(.system(size: 11.5, weight: .bold, design: .monospaced))
                    .padding(.horizontal, 8)
                    .padding(.vertical, 3)
                    .background(Color.pink.opacity(0.28), in: Capsule())
            }

            Spacer(minLength: 8)

            if engine.mode == .builtInDemo {
                Menu {
                    ForEach(DemoClubPreset.allCases) { preset in
                        Button {
                            engine.demoPreset = preset
                        } label: {
                            if engine.demoPreset == preset {
                                Label(presetTitle(preset), systemImage: "checkmark")
                            } else {
                                Label(presetTitle(preset), systemImage: preset.symbolName)
                            }
                        }
                    }
                } label: {
                    Label(presetTitle(engine.demoPreset), systemImage: engine.demoPreset.symbolName)
                        .font(.system(size: 12, weight: .semibold))
                }
                .buttonStyle(.bordered)
            }

            Button {
                engine.toggleFollowCamera()
            } label: {
                Label(
                    engine.controls.followSelf
                        ? l10n.t(.followCameraButton)
                        : "\(frame?.active_camera.id ?? "Stage") [C]",
                    systemImage: engine.controls.followSelf ? "person.fill.viewfinder" : "video.fill"
                )
                .font(.system(size: 12, weight: .semibold))
            }
            .buttonStyle(.bordered)

            Button {
                engine.isMuted.toggle()
            } label: {
                Image(systemName: engine.isMuted ? "speaker.slash.fill" : "speaker.wave.2.fill")
            }
            .buttonStyle(.bordered)
            .accessibilityLabel(engine.isMuted ? l10n.t(.unmuteAudioLabel) : l10n.t(.muteAudioLabel))

            #if os(visionOS)
            Button {
                Task {
                    if immersiveActive {
                        await dismissImmersiveSpace()
                        immersiveActive = false
                    } else {
                        let res = await openImmersiveSpace(id: "club-immersive")
                        if case .opened = res {
                            immersiveActive = true
                        }
                    }
                }
            } label: {
                Label(
                    immersiveActive ? l10n.t(.spatialClubExit) : l10n.t(.spatialClubEnter),
                    systemImage: "visionpro"
                )
                .font(.system(size: 12, weight: .semibold))
            }
            .buttonStyle(.borderedProminent)
            #endif

            languageMenu

            Button {
                engine.showLobbySheet = true
            } label: {
                Label(l10n.t(.diveMenuButton), systemImage: "slider.horizontal.3")
                    .font(.system(size: 12, weight: .medium))
            }
            .buttonStyle(.bordered)
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 9)
        .background(.ultraThinMaterial, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
    }

    private var bottomControlsRow: some View {
        HStack(alignment: .bottom) {
            if let energy = engine.latestFrame?.energy {
                HStack(spacing: 6) {
                    Image(systemName: "waveform")
                        .font(.caption)
                        .foregroundStyle(.cyan)
                    ProgressView(value: min(max(energy.rms * 1.8, 0.0), 1.0))
                        .frame(width: 90)
                        .tint(.cyan)
                }
                .padding(.horizontal, 12)
                .padding(.vertical, 8)
                .background(.ultraThinMaterial, in: Capsule())
            }

            Spacer()

            VStack(spacing: 4) {
                Button {
                    engine.nudgeMove(dx: 0, dz: -1)
                } label: {
                    Image(systemName: "chevron.up")
                        .frame(width: 30, height: 26)
                }
                .buttonStyle(.bordered)

                HStack(spacing: 4) {
                    Button {
                        engine.nudgeMove(dx: -1, dz: 0)
                    } label: {
                        Image(systemName: "chevron.left")
                            .frame(width: 30, height: 26)
                    }
                    .buttonStyle(.bordered)

                    Button {
                        engine.nudgeMove(dx: 0, dz: 1)
                    } label: {
                        Image(systemName: "chevron.down")
                            .frame(width: 30, height: 26)
                    }
                    .buttonStyle(.bordered)

                    Button {
                        engine.nudgeMove(dx: 1, dz: 0)
                    } label: {
                        Image(systemName: "chevron.right")
                            .frame(width: 30, height: 26)
                    }
                    .buttonStyle(.bordered)
                }
            }
            .padding(8)
            .background(.ultraThinMaterial, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        }
    }

    private var lobbyCard: some View {
        VStack(alignment: .leading, spacing: 16) {
            HStack(alignment: .top) {
                VStack(alignment: .leading, spacing: 4) {
                    Text("FloorBurst")
                        .font(.system(size: 28, weight: .bold, design: .rounded))
                    Text(l10n.t(.tagline))
                        .font(.subheadline)
                        .foregroundStyle(.secondary)
                }
                Spacer()
                HStack(spacing: 10) {
                    #if os(visionOS)
                    if immersiveActive {
                        Button {
                            Task {
                                await dismissImmersiveSpace()
                                immersiveActive = false
                            }
                        } label: {
                            Label(l10n.t(.spatialClubExit), systemImage: "visionpro")
                                .font(.caption.weight(.semibold))
                        }
                        .buttonStyle(.borderedProminent)
                    }
                    #endif

                    languageMenu
                        .padding(.horizontal, 6)
                        .padding(.vertical, 4)
                        .background(Color.white.opacity(0.08), in: Capsule())

                    if engine.mode != .idle {
                        Button {
                            engine.showLobbySheet = false
                        } label: {
                            Image(systemName: "xmark.circle.fill")
                                .font(.title2)
                                .foregroundStyle(.secondary)
                        }
                        .buttonStyle(.plain)
                    }
                }
            }

            Divider()

            // Section 1: Standalone Built-in Club Showcase (Guideline 4.2 & Instant Experience)
            VStack(alignment: .leading, spacing: 10) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(l10n.t(.instantShowcaseHeader))
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(.primary)
                    Text(l10n.t(.instantShowcaseSubtitle))
                        .font(.caption2)
                        .foregroundStyle(.secondary)
                }

                HStack(spacing: 8) {
                    ForEach(DemoClubPreset.allCases) { preset in
                        let selected = engine.demoPreset == preset
                        Button {
                            engine.demoPreset = preset
                        } label: {
                            VStack(alignment: .leading, spacing: 4) {
                                HStack(spacing: 5) {
                                    Image(systemName: preset.symbolName)
                                        .foregroundStyle(selected ? Color.cyan : Color.secondary)
                                    Text(presetTitle(preset))
                                        .font(.caption.weight(.bold))
                                        .lineLimit(1)
                                }
                                Text(presetSubtitle(preset))
                                    .font(.caption2)
                                    .foregroundStyle(.secondary)
                                    .lineLimit(1)
                            }
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .padding(10)
                            .background(
                                RoundedRectangle(cornerRadius: 10, style: .continuous)
                                    .fill(selected ? Color.cyan.opacity(0.18) : Color.white.opacity(0.05))
                            )
                            .overlay(
                                RoundedRectangle(cornerRadius: 10, style: .continuous)
                                    .strokeBorder(selected ? Color.cyan.opacity(0.85) : Color.white.opacity(0.10), lineWidth: 1)
                            )
                        }
                        .buttonStyle(.plain)
                    }
                }

                HStack(spacing: 10) {
                    Button {
                        engine.startBuiltInDemo(followSelf: false)
                    } label: {
                        Label(l10n.t(.startBuiltInDemo), systemImage: "play.fill")
                            .frame(maxWidth: .infinity)
                            .padding(.vertical, 5)
                    }
                    .buttonStyle(.borderedProminent)
                    .tint(.cyan)

                    Button {
                        engine.startBuiltInDemo(followSelf: true)
                    } label: {
                        Label(l10n.t(.followSelfDemo), systemImage: "person.fill.viewfinder")
                            .padding(.vertical, 5)
                    }
                    .buttonStyle(.bordered)
                }
            }

            Divider()

            // Section 2: Live Remote / Local Field Server Destinations
            VStack(alignment: .leading, spacing: 10) {
                Text(l10n.t(.liveServerHeader))
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(.secondary)

                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 6) {
                        let isLocal = engine.serverAddress.trimmingCharacters(in: .whitespacesAndNewlines) == FloorBurstEngine.defaultLocalServer
                        Button {
                            engine.selectServerDestination(FloorBurstEngine.defaultLocalServer)
                        } label: {
                            Label(l10n.t(.destinationLocalField), systemImage: "desktopcomputer")
                                .font(.caption2.weight(.semibold))
                                .padding(.horizontal, 10)
                                .padding(.vertical, 5)
                                .background(
                                    Capsule().fill(isLocal ? Color.accentColor.opacity(0.28) : Color.white.opacity(0.07))
                                )
                        }
                        .buttonStyle(.plain)

                        if !engine.recentServers.isEmpty {
                            Text(l10n.t(.recentServersLabel))
                                .font(.caption2)
                                .foregroundStyle(.secondary)
                                .padding(.leading, 4)

                            ForEach(engine.recentServers, id: \.self) { saved in
                                let active = engine.serverAddress.trimmingCharacters(in: .whitespacesAndNewlines) == saved
                                HStack(spacing: 4) {
                                    Button {
                                        engine.selectServerDestination(saved)
                                    } label: {
                                        Text(saved)
                                            .font(.system(size: 11, weight: .medium, design: .monospaced))
                                    }
                                    .buttonStyle(.plain)

                                    Button {
                                        engine.removeRecentServer(saved)
                                    } label: {
                                        Image(systemName: "xmark")
                                            .font(.system(size: 9, weight: .bold))
                                            .foregroundStyle(.secondary)
                                    }
                                    .buttonStyle(.plain)
                                }
                                .padding(.horizontal, 9)
                                .padding(.vertical, 5)
                                .background(
                                    Capsule().fill(active ? Color.accentColor.opacity(0.28) : Color.white.opacity(0.07))
                                )
                            }
                        }
                    }
                }

                HStack(spacing: 10) {
                    TextField(l10n.t(.serverPlaceholder), text: $engine.serverAddress)
                        .textFieldStyle(.roundedBorder)
                        .autocorrectionDisabled()

                    TextField(l10n.t(.guestNamePlaceholder), text: $engine.displayName)
                        .textFieldStyle(.roundedBorder)
                        .autocorrectionDisabled()
                        .frame(maxWidth: 190)
                }

                HStack(spacing: 10) {
                    TextField(l10n.t(.fieldAddressPlaceholder), text: $engine.targetField)
                        .textFieldStyle(.roundedBorder)
                        .autocorrectionDisabled()

                    SecureField(l10n.t(.joinTokenPlaceholder), text: $engine.joinToken)
                        .textFieldStyle(.roundedBorder)
                        .autocorrectionDisabled()
                        .frame(maxWidth: 210)
                }

                HStack(spacing: 10) {
                    Button {
                        showingKdlImporter = true
                    } label: {
                        Label(
                            engine.customClubURL?.lastPathComponent ?? l10n.t(.fallbackKdlDefault),
                            systemImage: "doc.badge.gearshape"
                        )
                        .font(.caption)
                    }
                    .buttonStyle(.bordered)

                    if engine.customClubURL != nil {
                        Button(l10n.t(.resetAction)) {
                            engine.customClubURL = nil
                        }
                        .font(.caption)
                        .buttonStyle(.plain)
                        .foregroundStyle(.secondary)
                    }

                    Spacer()

                    if case .connecting = engine.mode {
                        HStack(spacing: 6) {
                            ProgressView()
                                .controlSize(.small)
                            Text(l10n.t(.connectingStatus))
                                .font(.caption)
                                .foregroundStyle(.secondary)
                        }
                    }

                    Button {
                        engine.connectLive()
                    } label: {
                        Label(l10n.t(.diveInAction), systemImage: "arrow.right.circle.fill")
                            .padding(.horizontal, 8)
                            .padding(.vertical, 4)
                    }
                    .buttonStyle(.borderedProminent)
                    .disabled({
                        if case .connecting = engine.mode { return true }
                        return false
                    }())
                }
            }

            if let err = engine.errorMessage {
                Text(err)
                    .font(.caption)
                    .foregroundStyle(.red)
                    .padding(8)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(Color.red.opacity(0.12), in: RoundedRectangle(cornerRadius: 8))
            }

            if engine.mode != .idle {
                HStack {
                    Text(l10n.t(.controlsHint))
                        .font(.caption2)
                        .foregroundStyle(.secondary)
                    Spacer()
                    Button(role: .destructive) {
                        engine.stopSession()
                    } label: {
                        Text(l10n.t(.disconnectAction))
                            .font(.caption.weight(.semibold))
                    }
                    .buttonStyle(.bordered)
                }
            }
        }
        .frame(maxWidth: 580)
        .padding(24)
        .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 20, style: .continuous))
        .shadow(color: .black.opacity(0.45), radius: 24, y: 12)
    }
}
