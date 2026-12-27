// FloorBurstAppTests.swift — Multiplatform Unit Tests (Deep Links, Controls, 3-Language i18n, Lobby Presets & FFI Demo)
// Memory: mem_1ChjK5XawJnDTwUYUY7sL2, mem_1Chjegd5HWXea5vRG2XbaW, mem_1Chm3iF2iSpTkDCF1KBjW3

import SceneKit
import XCTest
@testable import FloorBurst

final class FloorBurstAppTests: XCTestCase {
    private func makeIsolatedDefaults(_ label: String) -> UserDefaults {
        let suite = "tech.anycreative.floorburst.tests.\(label).\(UUID().uuidString)"
        let defaults = UserDefaults(suiteName: suite)!
        defaults.removePersistentDomain(forName: suite)
        return defaults
    }

    @MainActor
    func testDeepLinkParsesDemoLiveFieldSigilAndRejectsRoomHash() {
        XCTAssertEqual(
            DiveDeepLink.parse(url: URL(string: "floorburst://demo")!),
            .demo
        )
        XCTAssertEqual(
            DiveDeepLink.parse(url: URL(string: "floorburst://dive?host=192.168.1.20:7880&name=mako")!),
            .live(host: "192.168.1.20:7880", field: nil, joinToken: nil, displayName: "mako")
        )
        // Fullwidth tilde normalization + Hub Slice F3 field + token deep link
        var comps = URLComponents(string: "floorburst://dive")!
        comps.queryItems = [
            URLQueryItem(name: "field", value: "@chronista〜party20270707"),
            URLQueryItem(name: "host", value: "203.0.113.10:7880"),
            URLQueryItem(name: "token", value: "eyJhbGciOiJFZERTQSJ9.payload.sig")
        ]
        XCTAssertEqual(
            DiveDeepLink.parse(url: comps.url!),
            .live(
                host: "203.0.113.10:7880",
                field: "@chronista~party20270707",
                joinToken: "eyJhbGciOiJFZERTQSJ9.payload.sig",
                displayName: nil
            )
        )
        // Field-only deep link (`floorburst://dive?field=@chronista~party20270707`)
        XCTAssertEqual(
            DiveDeepLink.parse(url: URL(string: "floorburst://dive?field=@chronista~party20270707")!),
            .live(host: nil, field: "@chronista~party20270707", joinToken: nil, displayName: nil)
        )
        // `#` is reserved for Rooms and must be rejected
        if case .success = FieldAddress.normalize("#hq") {
            XCTFail("Expected #hq Room sigil to be rejected")
        }
        var badComps = URLComponents(string: "floorburst://dive")!
        badComps.queryItems = [URLQueryItem(name: "field", value: "@chronista#events")]
        XCTAssertNil(DiveDeepLink.parse(url: badComps.url!))
        XCTAssertNil(DiveDeepLink.parse(url: URL(string: "https://chronista.club")!))
        XCTAssertNil(DiveDeepLink.parse(url: URL(string: "floorburst://dive")!))

        let engine = FloorBurstEngine(defaults: makeIsolatedDefaults("room-hash"))
        engine.targetField = "@chronista#events"
        engine.connectLive()
        XCTAssertEqual(engine.mode, .idle)
        XCTAssertNotNil(engine.errorMessage)

        // Sequential deep links must never leak a prior volatile join_token or stale targetField
        engine.handleDeepLink(URL(string: "floorburst://dive?field=@chronista~vip")!)
        engine.joinToken = "eyJhbGciOiJFZERTQSJ9.secret.sig"
        XCTAssertEqual(engine.targetField, "@chronista~vip")

        engine.handleDeepLink(URL(string: "floorburst://dive?field=~hq")!)
        XCTAssertEqual(engine.targetField, "~hq")
        XCTAssertEqual(engine.joinToken, "", "Omitted token in a new deep link must clear prior volatile joinToken")

        engine.joinToken = "eyJhbGciOiJFZERTQSJ9.secret2.sig"
        engine.handleDeepLink(URL(string: "floorburst://dive?host=127.0.0.1:1")!)
        XCTAssertEqual(engine.targetField, "", "Omitted field in a host-only deep link must reset stale targetField")
        XCTAssertEqual(engine.joinToken, "", "Host-only deep link must never auto-forward prior bearer joinToken")
        engine.stopSession()
    }

    @MainActor
    func testSceneCoordinatorRefreshesDiverHandleAndPersonaColorAcrossIdleToLiveTransition() {
        let defaults = makeIsolatedDefaults("diver-refresh")
        let engine = FloorBurstEngine(defaults: defaults)
        guard let idleFrame = engine.idlePreviewFrame else {
            return XCTFail("Expected idle preview frame")
        }
        let coordinator = ClubSceneCoordinator(avatarMesh: engine.avatarMesh)
        var controls = DiverControls()

        // 1. Apply Lobby idle preview (`diver_id: 1`, `"you (demo)"`, `#36d6ff`)
        coordinator.apply(frame: idleFrame, controls: controls)
        XCTAssertEqual(coordinator.diverVisuals[1]?.displayName, "you (demo)")
        XCTAssertEqual(coordinator.diverVisuals[1]?.color, "#36d6ff")

        // 2. Transition to Live frame reusing `diver_id: 1` with Creo ID `@mako` and `#f98f3a`
        let liveDiver = EvaluatedDiver(
            diver_id: 1,
            display_name: "@mako",
            identity_kind: "creo_id",
            pos: [0.0, 0.0, 2.0],
            yaw_deg: 0.0,
            color: "#f98f3a",
            is_self: true
        )
        let liveFrame = EvaluatedSceneFrame(
            field: "@chronista~party20270707",
            club_name: idleFrame.club_name,
            owner: idleFrame.owner,
            ambient: idleFrame.ambient,
            playhead_time_us: 100_000,
            elapsed_sec: 0.1,
            tempo_bpm: 120.0,
            beat: 0.5,
            beat_phase: 0.5,
            energy: nil,
            cue: nil,
            active_camera: idleFrame.active_camera,
            entities: idleFrame.entities,
            divers: [liveDiver],
            follow_self: false
        )
        controls.syncFrame(own: liveDiver, frameFollowSelf: false)
        coordinator.apply(frame: liveFrame, controls: controls)

        XCTAssertEqual(coordinator.diverVisuals[1]?.displayName, "@mako")
        XCTAssertEqual(coordinator.diverVisuals[1]?.identityKind, "creo_id")
        XCTAssertEqual(coordinator.diverVisuals[1]?.color, "#f98f3a")
        XCTAssertNil(coordinator.diverVisuals[2], "Departed idle preview divers must be evicted")

        let diverNode = coordinator.scene.rootNode.childNode(withName: "diver-1", recursively: false)
        let labelText = (diverNode?.childNode(withName: "label", recursively: false)?.geometry as? SCNText)?.string as? String
        XCTAssertEqual(labelText, "@mako")
    }

    func testDiverControlsPreserveManualCameraAndMoveWithinFloorBounds() {
        var controls = DiverControls()
        let own = EvaluatedDiver(
            diver_id: 1,
            display_name: "mako",
            identity_kind: "guest",
            pos: [-1.5, 0, 3.0],
            yaw_deg: -16.0,
            color: "#36d6ff",
            is_self: true
        )
        controls.syncFrame(own: own, frameFollowSelf: true)
        XCTAssertTrue(controls.followSelf)

        controls.toggleCamera()
        XCTAssertFalse(controls.followSelf)
        controls.syncFrame(own: own, frameFollowSelf: true)
        XCTAssertFalse(controls.followSelf, "Manual camera choice must override frame default")

        let nudged = controls.nudge(dx: 0, dz: -1, seconds: 0.1)
        XCTAssertNotNil(nudged)
        XCTAssertLessThan(nudged!.0.z, 3.0)
    }

    @MainActor
    func testLocalizationDefaultsToEnglishAndSwitchesLiveAcrossEnJaDe() {
        let defaults = makeIsolatedDefaults("i18n")
        let store = LocalizationStore(defaults: defaults)
        XCTAssertEqual(store.language, .en, "Initial default language must be English (.en)")

        for lang in AppLanguage.allCases {
            for key in L10nKey.allCases {
                let text = LocalizationStore.translate(key, language: lang)
                XCTAssertFalse(text.isEmpty, "Missing translation for \(key) in \(lang)")
            }
        }

        let enDive = store.t(.startBuiltInDemo)
        store.language = .ja
        let jaDive = store.t(.startBuiltInDemo)
        store.language = .de
        let deDive = store.t(.startBuiltInDemo)
        XCTAssertNotEqual(enDive, jaDive)
        XCTAssertNotEqual(enDive, deDive)
        XCTAssertNotEqual(jaDive, deDive)

        let reloaded = LocalizationStore(defaults: defaults)
        XCTAssertEqual(reloaded.language, .de, "Selected language must persist across app launches")
    }

    @MainActor
    func testLobbyIdlePreviewRecentServersAndLiveDemoVenueSwitching() async throws {
        let defaults = makeIsolatedDefaults("engine")
        let engine = FloorBurstEngine(defaults: defaults)
        XCTAssertEqual(engine.avatarMesh?.vertices.count, 258)
        XCTAssertEqual(engine.avatarMesh?.indices.count, 512 * 3)

        // Idle preview renders 3D Club stage on cold launch without opening audio session
        XCTAssertEqual(engine.mode, .idle)
        XCTAssertNotNil(engine.idlePreviewFrame)
        XCTAssertEqual(engine.renderedFrame?.club_name, "mako-underground")
        engine.demoPreset = .starlightArena
        XCTAssertEqual(engine.renderedFrame?.club_name, "starlight-arena")

        // Server destination presets & recent history persistence
        engine.recordRecentServer("192.168.1.50:7880")
        engine.recordRecentServer("club.example.net:7880")
        engine.selectServerDestination("192.168.1.50:7880")
        engine.displayName = "mako"

        let reloaded = FloorBurstEngine(defaults: defaults)
        XCTAssertEqual(reloaded.serverAddress, "192.168.1.50:7880")
        XCTAssertEqual(reloaded.displayName, "mako")
        XCTAssertEqual(reloaded.recentServers, ["club.example.net:7880", "192.168.1.50:7880"])
        reloaded.removeRecentServer("192.168.1.50:7880")
        XCTAssertEqual(reloaded.recentServers, ["club.example.net:7880"])

        // Built-in Club Demo live venue preset switching
        engine.startBuiltInDemo(followSelf: true, preset: .starlightArena)
        XCTAssertEqual(engine.mode, .builtInDemo)
        try await Task.sleep(for: .milliseconds(100))
        XCTAssertEqual(engine.latestFrame?.club_name, "starlight-arena")
        XCTAssertEqual(engine.latestFrame?.divers?.count, 3, "Built-in demo must spawn 3 Divers")

        engine.demoPreset = .underground
        try await Task.sleep(for: .milliseconds(40))
        XCTAssertEqual(engine.latestFrame?.club_name, "mako-underground")

        engine.stopSession()
        XCTAssertEqual(engine.mode, .idle)
        XCTAssertFalse(engine.controls.followSelf, "Stopping session must reset camera override for clean Lobby preview")
        XCTAssertNil(engine.controls.position, "Stopping session must reset local floor position override")
        XCTAssertNotNil(engine.renderedFrame, "Returning to Lobby keeps idle 3D preview visible")
    }
}
