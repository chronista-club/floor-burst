// ContentView.swift — Multiplatform Dive Lobby, Live HUD & Spatial Controls (macOS & visionOS)
// Memory: mem_1ChjK5XawJnDTwUYUY7sL2, mem_1Chjegd5HWXea5vRG2XbaW

import SwiftUI
import UniformTypeIdentifiers

struct ContentView: View {
    @ObservedObject var engine: FloorBurstEngine
    @State private var showingKdlImporter = false

    #if os(visionOS)
    @Environment(\.openImmersiveSpace) private var openImmersiveSpace
    @Environment(\.dismissImmersiveSpace) private var dismissImmersiveSpace
    @State private var immersiveActive = false
    #endif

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
                Color.black.opacity(0.55)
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

    private var topHudBar: some View {
        let frame = engine.latestFrame
        let clubTitle = frame.map { "\($0.club_name) (@\($0.owner))" } ?? "Syncing Field…"
        let timelineText = frame.map {
            formatTimelineBannerSegment(tempoBpm: $0.tempo_bpm, beat: $0.beat, elapsedSec: $0.elapsed_sec)
        } ?? "TIME 0.0s"
        let cueBadge = frame.flatMap { activeCueBadge(cue: $0.cue, playheadTimeUs: $0.playhead_time_us) }

        return HStack(spacing: 12) {
            Circle()
                .fill(engine.mode == .builtInDemo ? Color.cyan : Color.green)
                .frame(width: 9, height: 9)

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

            Button {
                engine.toggleFollowCamera()
            } label: {
                Label(
                    engine.controls.followSelf ? "Follow [C]" : "\(frame?.active_camera.id ?? "Stage") [C]",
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
            .accessibilityLabel(engine.isMuted ? "Unmute Audio" : "Mute Audio")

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
                Label(immersiveActive ? "Exit Spatial" : "Spatial Club", systemImage: "visionpro")
                    .font(.system(size: 12, weight: .semibold))
            }
            .buttonStyle(.borderedProminent)
            #endif

            Button {
                engine.showLobbySheet = true
            } label: {
                Label("Dive Menu", systemImage: "slider.horizontal.3")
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
        VStack(alignment: .leading, spacing: 18) {
            HStack(alignment: .firstTextBaseline) {
                VStack(alignment: .leading, spacing: 4) {
                    Text("FloorBurst")
                        .font(.system(size: 28, weight: .bold, design: .rounded))
                    Text("Make your club. Perform. Dive in together.")
                        .font(.subheadline)
                        .foregroundStyle(.secondary)
                }
                Spacer()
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

            Divider()

            VStack(alignment: .leading, spacing: 10) {
                Text("Instant Showcase (Offline / Zero Server Setup)")
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(.secondary)

                HStack(spacing: 10) {
                    Button {
                        engine.startBuiltInDemo(followSelf: false)
                    } label: {
                        Label("Try Built-in Club Demo", systemImage: "sparkles.tv.fill")
                            .frame(maxWidth: .infinity)
                            .padding(.vertical, 4)
                    }
                    .buttonStyle(.borderedProminent)
                    .tint(.cyan)

                    Button {
                        engine.startBuiltInDemo(followSelf: true)
                    } label: {
                        Label("Follow-Self Demo", systemImage: "person.fill.viewfinder")
                            .padding(.vertical, 4)
                    }
                    .buttonStyle(.bordered)
                }
            }

            Divider()

            VStack(alignment: .leading, spacing: 10) {
                Text("Dive into a Live Club Server (24-bit / 48kHz QUIC Sync)")
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(.secondary)

                HStack(spacing: 10) {
                    TextField("Server (e.g. 127.0.0.1:7880)", text: $engine.serverAddress)
                        .textFieldStyle(.roundedBorder)
                        .autocorrectionDisabled()

                    TextField("Guest Name (optional)", text: $engine.displayName)
                        .textFieldStyle(.roundedBorder)
                        .autocorrectionDisabled()
                        .frame(maxWidth: 190)
                }

                HStack(spacing: 10) {
                    Button {
                        showingKdlImporter = true
                    } label: {
                        Label(
                            engine.customClubURL?.lastPathComponent ?? "Fallback KDL (Default)",
                            systemImage: "doc.badge.gearshape"
                        )
                        .font(.caption)
                    }
                    .buttonStyle(.bordered)

                    if engine.customClubURL != nil {
                        Button("Reset") {
                            engine.customClubURL = nil
                        }
                        .font(.caption)
                        .buttonStyle(.plain)
                        .foregroundStyle(.secondary)
                    }

                    Spacer()

                    if case .connecting = engine.mode {
                        ProgressView()
                            .controlSize(.small)
                    }

                    Button {
                        engine.connectLive()
                    } label: {
                        Label("Dive In", systemImage: "arrow.right.circle.fill")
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
                    Text("Controls: WASD / Arrows or on-screen pad to move · C or camera button to toggle view")
                        .font(.caption2)
                        .foregroundStyle(.secondary)
                    Spacer()
                    Button(role: .destructive) {
                        engine.stopSession()
                    } label: {
                        Text("Disconnect")
                            .font(.caption.weight(.semibold))
                    }
                    .buttonStyle(.bordered)
                }
            }
        }
        .frame(maxWidth: 540)
        .padding(24)
        .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 20, style: .continuous))
        .shadow(color: .black.opacity(0.45), radius: 24, y: 12)
    }
}
