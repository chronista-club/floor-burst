// ClubSceneCoordinator.swift — Cross-platform (macOS & visionOS) SceneKit + Metal Shader + ModelIO renderer
// Memory: mem_1ChjK5XawJnDTwUYUY7sL2, mem_1Chjegd5HWXea5vRG2XbaW

import Foundation
import ModelIO
import SceneKit
import SceneKit.ModelIO
import simd

#if os(macOS)
import AppKit
typealias PlatformColor = NSColor
typealias PlatformFont = NSFont
#else
import UIKit
typealias PlatformColor = UIColor
typealias PlatformFont = UIFont
#endif

func platformColor(fromHex hex: String, scale: CGFloat = 1.0) -> PlatformColor {
    var cleaned = hex.trimmingCharacters(in: .whitespacesAndNewlines)
    if cleaned.hasPrefix("#") {
        cleaned.removeFirst()
    }
    var rgb: UInt64 = 0
    Scanner(string: cleaned).scanHexInt64(&rgb)
    let r = min(CGFloat((rgb >> 16) & 0xFF) / 255.0 * scale, 1.0)
    let g = min(CGFloat((rgb >> 8) & 0xFF) / 255.0 * scale, 1.0)
    let b = min(CGFloat(rgb & 0xFF) / 255.0 * scale, 1.0)
    return PlatformColor(red: r, green: g, blue: b, alpha: 1.0)
}

struct DiverVisualKey: Equatable {
    let displayName: String
    let identityKind: String
    let color: String
    let isSelf: Bool
}

@MainActor
final class ClubSceneCoordinator {
    let scene = SCNScene()
    let cameraNode = SCNNode()
    let lookAtNode = SCNNode()

    private var avatarGeometry: SCNGeometry?
    private var diverNodes: [UInt64: SCNNode] = [:]
    private(set) var diverVisuals: [UInt64: DiverVisualKey] = [:]
    private var currentClubName = ""
    private var entityNodes: [String: SCNNode] = [:]
    private var entityMaterials: [String: SCNMaterial] = [:]
    private var shaderCache: [String: String] = [:]
    private var assetCache: [String: SCNGeometry] = [:]
    private var framesApplied = 0
    private var lastApplyTime = ProcessInfo.processInfo.systemUptime

    init(avatarMesh: AvatarMesh?) {
        self.avatarGeometry = avatarMesh?.makeSceneKitGeometry()
        scene.background.contents = platformColor(fromHex: "#050711")

        let ambientNode = SCNNode()
        let ambientLight = SCNLight()
        ambientLight.type = .ambient
        ambientLight.intensity = 350
        ambientLight.color = PlatformColor(red: 0.35, green: 0.42, blue: 0.65, alpha: 1.0)
        ambientNode.light = ambientLight
        scene.rootNode.addChildNode(ambientNode)

        let dirNode = SCNNode()
        let dirLight = SCNLight()
        dirLight.type = .directional
        dirLight.intensity = 650
        dirNode.light = dirLight
        dirNode.simdEulerAngles = SIMD3<Float>(-0.7, 0.4, 0.0)
        scene.rootNode.addChildNode(dirNode)

        lookAtNode.simdPosition = SIMD3<Float>(0, 1.4, -2.5)
        scene.rootNode.addChildNode(lookAtNode)

        let cam = SCNCamera()
        cam.zNear = 0.1
        cam.zFar = 200.0
        cam.wantsHDR = true
        cam.bloomIntensity = 1.1
        cam.bloomThreshold = 0.35
        cam.bloomBlurRadius = 14.0
        cameraNode.camera = cam
        cameraNode.simdPosition = SIMD3<Float>(0, 5.2, 11.5)
        let constraint = SCNLookAtConstraint(target: lookAtNode)
        constraint.isGimbalLockEnabled = true
        cameraNode.constraints = [constraint]
        scene.rootNode.addChildNode(cameraNode)
    }

    func apply(frame: EvaluatedSceneFrame?, controls: DiverControls) {
        guard let frame else { return }
        let now = ProcessInfo.processInfo.systemUptime
        let dt = min(max(now - lastApplyTime, 0.0), 0.1)
        lastApplyTime = now
        framesApplied += 1

        scene.background.contents = platformColor(fromHex: frame.ambient.color)
        updateDivers(frame.divers ?? [], beatPhase: frame.beat_phase, energyRms: frame.energy?.rms ?? 0.0, controls: controls)

        let incomingIds = Set(frame.entities.map(\.id))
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
                    let source = loadShaderSource(at: metalPath)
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

        let cam = frame.active_camera
        if cam.pos.count >= 3 && cam.target.count >= 3 {
            if controls.followSelf, let own = controls.position {
                let yaw = controls.yaw * Double.pi / 180.0
                let behind = SIMD3(sin(yaw) * 4.2, 2.2, cos(yaw) * 4.2)
                let target = own + SIMD3(-sin(yaw) * 1.2, 0.5, -cos(yaw) * 1.2)
                let alpha: Float = (framesApplied == 1) ? 1.0 : Float(1.0 - exp(-dt * 8.0))
                cameraNode.simdPosition += (SIMD3<Float>(own + behind) - cameraNode.simdPosition) * alpha
                lookAtNode.simdPosition += (SIMD3<Float>(target) - lookAtNode.simdPosition) * alpha
            } else {
                cameraNode.simdPosition = SIMD3<Float>(Float(cam.pos[0]), Float(cam.pos[1]), Float(cam.pos[2]))
                lookAtNode.simdPosition = SIMD3<Float>(Float(cam.target[0]), Float(cam.target[1]), Float(cam.target[2]))
            }
            cameraNode.camera?.fieldOfView = effectiveFieldOfView(stageFov: cam.fov, followSelf: controls.followSelf)
        }

        let degToRad = Float.pi / 180.0
        for ent in frame.entities {
            guard let node = entityNodes[ent.id], let mat = entityMaterials[ent.id] else { continue }
            if ent.pos.count >= 3 {
                node.simdPosition = SIMD3<Float>(Float(ent.pos[0]), Float(ent.pos[1]), Float(ent.pos[2]))
            }
            if ent.rot.count >= 3 {
                node.simdEulerAngles = SIMD3<Float>(
                    Float(ent.rot[0]) * degToRad,
                    Float(ent.rot[1]) * degToRad,
                    Float(ent.rot[2]) * degToRad
                )
            }
            if ent.scale.count >= 3 {
                node.simdScale = SIMD3<Float>(Float(ent.scale[0]), Float(ent.scale[1]), Float(ent.scale[2]))
            }
            let glowFactor = CGFloat(min(max(ent.emissive_intensity * 0.45, 0.1), 2.5))
            mat.diffuse.contents = platformColor(fromHex: ent.color)
            mat.emission.contents = platformColor(fromHex: ent.color, scale: glowFactor)
            mat.setValue(NSNumber(value: Float(frame.beat_phase)), forKey: "beatPhase")
            mat.setValue(NSNumber(value: Float(ent.emissive_intensity)), forKey: "pulseEnergy")

            if let light = node.light {
                light.color = platformColor(fromHex: ent.color)
                light.intensity = CGFloat(ent.light_intensity * 350.0)
            }
        }
    }

    private func loadShaderSource(at path: String) -> String {
        if let cached = shaderCache[path] {
            return cached
        }
        if let loaded = try? String(contentsOfFile: path, encoding: .utf8) {
            shaderCache[path] = loaded
            return loaded
        }
        return ""
    }

    private func loadGeometry(for ent: EvaluatedEntity) -> SCNGeometry {
        let sx = CGFloat(ent.size.count > 0 ? ent.size[0] : 1.0)
        let sy = CGFloat(ent.size.count > 1 ? ent.size[1] : 1.0)
        let sz = CGFloat(ent.size.count > 2 ? ent.size[2] : 1.0)

        if let assetPath = ent.asset {
            if let cached = assetCache[assetPath], let copy = cached.copy() as? SCNGeometry {
                return copy
            }
            let url = URL(fileURLWithPath: assetPath)
            if FileManager.default.fileExists(atPath: url.path) {
                let mdlAsset = MDLAsset(url: url)
                if mdlAsset.count > 0, let obj = mdlAsset.object(at: 0) as? MDLMesh {
                    let geom = SCNGeometry(mdlMesh: obj)
                    assetCache[assetPath] = geom
                    if let copy = geom.copy() as? SCNGeometry {
                        return copy
                    }
                }
            }
        }

        switch ent.primitive {
        case "plane":
            return SCNBox(width: sx, height: max(sy, 0.08), length: sz, chamferRadius: 0.0)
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

    private func updateDivers(
        _ divers: [EvaluatedDiver],
        beatPhase: Double,
        energyRms: Double,
        controls: DiverControls
    ) {
        let incoming = Set(divers.map(\.diver_id))
        for id in Array(diverNodes.keys) where !incoming.contains(id) {
            diverNodes.removeValue(forKey: id)?.removeFromParentNode()
            diverVisuals.removeValue(forKey: id)
        }
        guard let geometry = avatarGeometry else { return }

        for diver in divers where diver.pos.count == 3 {
            let visualKey = DiverVisualKey(
                displayName: diver.display_name,
                identityKind: diver.identity_kind,
                color: diver.color,
                isSelf: diver.is_self
            )
            let root: SCNNode
            if let existing = diverNodes[diver.diver_id],
               diverVisuals[diver.diver_id] == visualKey
            {
                root = existing
            } else {
                diverNodes.removeValue(forKey: diver.diver_id)?.removeFromParentNode()
                root = SCNNode()
                root.name = "diver-\(diver.diver_id)"
                let body = SCNNode(geometry: geometry.copy() as? SCNGeometry)
                body.name = "body"
                let material = SCNMaterial()
                material.lightingModel = .physicallyBased
                material.diffuse.contents = platformColor(fromHex: diver.color)
                material.emission.contents = platformColor(fromHex: diver.color, scale: 0.08)
                material.metalness.contents = 0.58
                material.roughness.contents = 0.22
                body.geometry?.materials = [material]
                root.addChildNode(body)

                let text = SCNText(string: diver.display_name, extrusionDepth: 0.002)
                text.font = PlatformFont.systemFont(ofSize: 12, weight: diver.is_self ? .bold : .medium)
                text.flatness = 0.25
                let labelMat = SCNMaterial()
                labelMat.diffuse.contents = PlatformColor.white
                labelMat.emission.contents = PlatformColor(white: 0.45, alpha: 1.0)
                labelMat.lightingModel = .constant
                text.materials = [labelMat]
                let label = SCNNode(geometry: text)
                label.name = "label"
                let bounds = text.boundingBox
                let midX = Float(bounds.max.x + bounds.min.x) * 0.5
                let minY = Float(bounds.min.y)
                label.simdPivot = simd_float4x4(
                    SIMD4<Float>(1, 0, 0, 0),
                    SIMD4<Float>(0, 1, 0, 0),
                    SIMD4<Float>(0, 0, 1, 0),
                    SIMD4<Float>(midX, minY, 0, 1)
                )
                label.simdScale = SIMD3<Float>(0.018, 0.018, 0.018)
                label.simdPosition = SIMD3<Float>(0, 0.72, 0)
                label.constraints = [SCNBillboardConstraint()]
                root.addChildNode(label)
                scene.rootNode.addChildNode(root)
                diverNodes[diver.diver_id] = root
                diverVisuals[diver.diver_id] = visualKey
            }

            let p = diver.is_self
                ? (controls.position ?? SIMD3(diver.pos[0], diver.pos[1], diver.pos[2]))
                : SIMD3(diver.pos[0], diver.pos[1], diver.pos[2])
            let hoverAmp = 0.045 + min(max(energyRms, 0.0), 1.0) * 0.04
            let yPos = p.y + 0.46 + hoverAmp * sin(beatPhase * 2.0 * Double.pi)
            root.simdPosition = SIMD3<Float>(Float(p.x), Float(yPos), Float(p.z))
            let yaw = diver.is_self ? controls.yaw : diver.yaw_deg
            root.childNode(withName: "body", recursively: false)?.simdEulerAngles.y = Float(yaw * Double.pi / 180.0)
        }
    }
}
