// ClubSceneView.swift — Multiplatform SceneKit View (macOS NSViewRepresentable + visionOS UIViewRepresentable)
// Memory: mem_1ChjK5XawJnDTwUYUY7sL2, mem_1Chjegd5HWXea5vRG2XbaW

import SceneKit
import SwiftUI

#if os(macOS)
import AppKit

final class InteractiveFloorSCNView: SCNView {
    weak var engine: FloorBurstEngine?

    override var acceptsFirstResponder: Bool { true }

    override func mouseDown(with event: NSEvent) {
        window?.makeFirstResponder(self)
        super.mouseDown(with: event)
    }

    override func keyDown(with event: NSEvent) {
        guard !event.modifierFlags.contains(.command), let engine else {
            super.keyDown(with: event)
            return
        }
        if engine.controls.keyDown(event.keyCode, repeatKey: event.isARepeat) {
            return
        }
        super.keyDown(with: event)
    }

    override func keyUp(with event: NSEvent) {
        if let engine, engine.controls.keyUp(event.keyCode) {
            return
        }
        super.keyUp(with: event)
    }

    override func resignFirstResponder() -> Bool {
        engine?.controls.heldKeys.removeAll()
        return super.resignFirstResponder()
    }
}

struct ClubSceneView: NSViewRepresentable {
    @ObservedObject var engine: FloorBurstEngine

    func makeCoordinator() -> ClubSceneCoordinator {
        ClubSceneCoordinator(avatarMesh: engine.avatarMesh)
    }

    func makeNSView(context: Context) -> InteractiveFloorSCNView {
        let view = InteractiveFloorSCNView(frame: .zero)
        view.engine = engine
        view.scene = context.coordinator.scene
        view.pointOfView = context.coordinator.cameraNode
        view.antialiasingMode = .multisampling4X
        view.preferredFramesPerSecond = 60
        view.isPlaying = true
        return view
    }

    func updateNSView(_ nsView: InteractiveFloorSCNView, context: Context) {
        nsView.engine = engine
        context.coordinator.apply(frame: engine.renderedFrame, controls: engine.controls)
    }
}

#else
import UIKit

struct ClubSceneView: UIViewRepresentable {
    @ObservedObject var engine: FloorBurstEngine

    func makeCoordinator() -> ClubSceneCoordinator {
        ClubSceneCoordinator(avatarMesh: engine.avatarMesh)
    }

    func makeUIView(context: Context) -> SCNView {
        let view = SCNView(frame: .zero)
        view.scene = context.coordinator.scene
        view.pointOfView = context.coordinator.cameraNode
        view.antialiasingMode = .multisampling4X
        view.preferredFramesPerSecond = 60
        view.isPlaying = true
        return view
    }

    func updateUIView(_ uiView: SCNView, context: Context) {
        context.coordinator.apply(frame: engine.renderedFrame, controls: engine.controls)
    }
}
#endif
