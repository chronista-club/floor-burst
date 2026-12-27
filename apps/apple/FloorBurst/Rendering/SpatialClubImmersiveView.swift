// SpatialClubImmersiveView.swift — Apple Vision Pro RealityKit ImmersiveSpace Club Renderer
// Memory: mem_1ChjK5XawJnDTwUYUY7sL2, mem_1Chjegd5HWXea5vRG2XbaW

#if os(visionOS)
import RealityKit
import SwiftUI
import UIKit

@MainActor
final class SpatialClubState {
    let root = Entity()
    var entityNodes: [String: ModelEntity] = [:]
    var diverNodes: [UInt64: ModelEntity] = [:]
    var diverVisuals: [UInt64: DiverVisualKey] = [:]
    var currentClubName = ""
    var tetraMesh: MeshResource?

    init() {
        // Place the miniature / room-scale club stage comfortably 2.6m ahead in user space
        root.position = SIMD3<Float>(0.0, 0.15, -2.6)
        root.scale = SIMD3<Float>(repeating: 0.28)
    }
}

struct SpatialClubImmersiveView: View {
    @ObservedObject var engine: FloorBurstEngine
    @State private var spatial = SpatialClubState()

    var body: some View {
        RealityView { content in
            ensureTetraMesh()
            content.add(spatial.root)
        } update: { _ in
            guard let frame = engine.renderedFrame else { return }
            ensureTetraMesh()
            updateSpatialScene(frame: frame)
        }
    }

    private func ensureTetraMesh() {
        guard spatial.tetraMesh == nil, let avatar = engine.avatarMesh else { return }
        var desc = MeshDescriptor(name: "rounded-tetrahedron")
        desc.positions = MeshBuffers.Positions(
            avatar.vertices.map { SIMD3<Float>(Float($0[0]), Float($0[1]), Float($0[2])) }
        )
        desc.normals = MeshBuffers.Normals(
            avatar.normals.map { SIMD3<Float>(Float($0[0]), Float($0[1]), Float($0[2])) }
        )
        desc.primitives = .triangles(avatar.indices)
        if let generated = try? MeshResource.generate(from: [desc]) {
            spatial.tetraMesh = generated
            for node in spatial.diverNodes.values {
                node.model?.mesh = generated
            }
        }
    }

    private func updateSpatialScene(frame: EvaluatedSceneFrame) {
        let incomingIds = Set(frame.entities.map(\.id))
        if frame.club_name != spatial.currentClubName || incomingIds != Set(spatial.entityNodes.keys) {
            for (_, node) in spatial.entityNodes {
                node.removeFromParent()
            }
            spatial.entityNodes.removeAll()
            spatial.currentClubName = frame.club_name

            for ent in frame.entities {
                let sx = Float(ent.size.count > 0 ? ent.size[0] : 1.0)
                let sy = Float(ent.size.count > 1 ? ent.size[1] : 1.0)
                let sz = Float(ent.size.count > 2 ? ent.size[2] : 1.0)
                let mesh: MeshResource = switch ent.primitive {
                case "sphere", "torus":
                    .generateSphere(radius: max(sx * 0.5, 0.08))
                case "plane":
                    .generateBox(width: sx, height: max(sy, 0.05), depth: sz)
                default:
                    .generateBox(width: sx, height: sy, depth: sz, cornerRadius: 0.04)
                }
                let node = ModelEntity(mesh: mesh, materials: [makeMaterial(hex: ent.color, emissive: ent.emissive_intensity)])
                spatial.root.addChild(node)
                spatial.entityNodes[ent.id] = node
            }
        }

        let degToRad = Float.pi / 180.0
        for ent in frame.entities {
            guard let node = spatial.entityNodes[ent.id] else { continue }
            if ent.pos.count >= 3 {
                node.position = SIMD3<Float>(Float(ent.pos[0]), Float(ent.pos[1]), Float(ent.pos[2]))
            }
            if ent.rot.count >= 3 {
                let qx = simd_quatf(angle: Float(ent.rot[0]) * degToRad, axis: SIMD3<Float>(1, 0, 0))
                let qy = simd_quatf(angle: Float(ent.rot[1]) * degToRad, axis: SIMD3<Float>(0, 1, 0))
                let qz = simd_quatf(angle: Float(ent.rot[2]) * degToRad, axis: SIMD3<Float>(0, 0, 1))
                node.orientation = qy * qx * qz
            }
            if ent.scale.count >= 3 {
                node.scale = SIMD3<Float>(Float(ent.scale[0]), Float(ent.scale[1]), Float(ent.scale[2]))
            }
            node.model?.materials = [makeMaterial(hex: ent.color, emissive: ent.emissive_intensity)]
            if ent.light_kind != nil {
                var light = PointLightComponent(
                    color: platformColor(fromHex: ent.color),
                    intensity: Float(max(ent.light_intensity, 0.1) * 1200.0),
                    attenuationRadius: 12.0
                )
                node.components.set(light)
            }
        }

        let divers = frame.divers ?? []
        let incomingDivers = Set(divers.map(\.diver_id))
        for id in Array(spatial.diverNodes.keys) where !incomingDivers.contains(id) {
            spatial.diverNodes.removeValue(forKey: id)?.removeFromParent()
            spatial.diverVisuals.removeValue(forKey: id)
        }

        let avatarMesh = spatial.tetraMesh ?? .generateSphere(radius: 0.35)
        for diver in divers where diver.pos.count == 3 {
            let visualKey = DiverVisualKey(
                displayName: diver.display_name,
                identityKind: diver.identity_kind,
                color: diver.color,
                isSelf: diver.is_self
            )
            let node: ModelEntity
            if let existing = spatial.diverNodes[diver.diver_id],
               spatial.diverVisuals[diver.diver_id] == visualKey
            {
                node = existing
            } else if let existing = spatial.diverNodes[diver.diver_id] {
                existing.model?.materials = [makeMaterial(hex: diver.color, emissive: 0.35)]
                spatial.diverVisuals[diver.diver_id] = visualKey
                node = existing
            } else {
                node = ModelEntity(mesh: avatarMesh, materials: [makeMaterial(hex: diver.color, emissive: 0.35)])
                spatial.root.addChild(node)
                spatial.diverNodes[diver.diver_id] = node
                spatial.diverVisuals[diver.diver_id] = visualKey
            }
            let p = diver.is_self
                ? (engine.controls.position ?? SIMD3(diver.pos[0], diver.pos[1], diver.pos[2]))
                : SIMD3(diver.pos[0], diver.pos[1], diver.pos[2])
            let hoverAmp = 0.045 + min(max(frame.energy?.rms ?? 0.0, 0.0), 1.0) * 0.04
            let yPos = p.y + 0.46 + hoverAmp * sin(frame.beat_phase * 2.0 * Double.pi)
            node.position = SIMD3<Float>(Float(p.x), Float(yPos), Float(p.z))
            let yaw = Float((diver.is_self ? engine.controls.yaw : diver.yaw_deg) * Double.pi / 180.0)
            node.orientation = simd_quatf(angle: yaw, axis: SIMD3<Float>(0, 1, 0))
        }
    }

    private func makeMaterial(hex: String, emissive: Double) -> PhysicallyBasedMaterial {
        var mat = PhysicallyBasedMaterial()
        let color = platformColor(fromHex: hex)
        mat.baseColor = .init(tint: color)
        mat.metallic = .init(floatLiteral: 0.6)
        mat.roughness = .init(floatLiteral: 0.24)
        mat.emissiveColor = .init(color: color)
        mat.emissiveIntensity = Float(min(max(emissive * 0.65, 0.08), 3.0))
        return mat
    }
}
#endif
