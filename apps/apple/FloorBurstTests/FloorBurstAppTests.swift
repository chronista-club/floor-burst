// FloorBurstAppTests.swift — Multiplatform Unit Tests (Deep Links, Controls, FFI Avatar & Demo)
// Memory: mem_1ChjK5XawJnDTwUYUY7sL2, mem_1Chjegd5HWXea5vRG2XbaW

import XCTest
@testable import FloorBurst

final class FloorBurstAppTests: XCTestCase {
    func testDeepLinkParsesDemoAndLiveUrls() {
        XCTAssertEqual(
            DiveDeepLink.parse(url: URL(string: "floorburst://demo")!),
            .demo
        )
        XCTAssertEqual(
            DiveDeepLink.parse(url: URL(string: "floorburst://dive?host=192.168.1.20:7880&name=mako")!),
            .live(host: "192.168.1.20:7880", displayName: "mako")
        )
        XCTAssertNil(DiveDeepLink.parse(url: URL(string: "https://chronista.club")!))
        XCTAssertNil(DiveDeepLink.parse(url: URL(string: "floorburst://dive")!))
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
    func testEngineLoadsRoundedTetrahedronMeshAndRunsBuiltInDemo() async throws {
        let engine = FloorBurstEngine()
        XCTAssertEqual(engine.avatarMesh?.vertices.count, 258)
        XCTAssertEqual(engine.avatarMesh?.indices.count, 512 * 3)

        engine.startBuiltInDemo(followSelf: true)
        XCTAssertEqual(engine.mode, .builtInDemo)
        try await Task.sleep(for: .milliseconds(120))
        XCTAssertNotNil(engine.latestFrame, "Built-in demo must evaluate scene frames")
        XCTAssertEqual(engine.latestFrame?.divers?.count, 3, "Built-in demo must spawn 3 Divers")
        engine.stopSession()
        XCTAssertEqual(engine.mode, .idle)
    }
}
