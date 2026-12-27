// SceneModels.swift — Shared macOS & visionOS Scene / Presence / URL Deep-Link models
// Memory: mem_1ChjK5XawJnDTwUYUY7sL2, mem_1Chjegd5HWXea5vRG2XbaW

import CoreGraphics
import Foundation
import SceneKit
import simd

public struct AmbientSpec: Decodable, Sendable, Equatable {
    public let color: String
    public let fog_density: Double
}

public struct EvaluatedCamera: Decodable, Sendable, Equatable {
    public let id: String
    public let pos: [Double]
    public let target: [Double]
    public let fov: Double
}

public struct EvaluatedEntity: Decodable, Sendable, Equatable, Identifiable {
    public let id: String
    public let asset: String?
    public let primitive: String
    public let size: [Double]
    public let pos: [Double]
    public let rot: [Double]
    public let scale: [Double]
    public let shader_kind: String
    public let metal_path: String?
    public let color: String
    public let emissive_intensity: Double
    public let light_kind: String?
    public let light_intensity: Double
}

public struct EvaluatedDiver: Decodable, Sendable, Equatable, Identifiable {
    public var id: UInt64 { diver_id }
    public let diver_id: UInt64
    public let display_name: String
    public let identity_kind: String
    public let pos: [Double]
    public let yaw_deg: Double
    public let color: String
    public let is_self: Bool
}

public struct EnergySignal: Decodable, Sendable, Equatable {
    public let rms: Double
    public let peak: Double
}

public struct CueSignal: Decodable, Sendable, Equatable {
    public let kind: String
    public let label: String
    public let at_time_us: Int64?
}

public struct EvaluatedSceneFrame: Decodable, Sendable, Equatable {
    public let field: String?
    public let club_name: String
    public let owner: String
    public let ambient: AmbientSpec
    public let playhead_time_us: Int64
    public let elapsed_sec: Double?
    public let tempo_bpm: Double?
    public let beat: Double
    public let beat_phase: Double
    public let energy: EnergySignal?
    public let cue: CueSignal?
    public let active_camera: EvaluatedCamera
    public let entities: [EvaluatedEntity]
    public let divers: [EvaluatedDiver]?
    public let follow_self: Bool?
}

public struct AvatarMesh: Decodable, Sendable, Equatable {
    public let vertices: [[Double]]
    public let normals: [[Double]]
    public let indices: [UInt32]

    public func makeSceneKitGeometry() -> SCNGeometry? {
        guard !vertices.isEmpty,
              vertices.count == normals.count,
              indices.count.isMultiple(of: 3),
              vertices.allSatisfy({ $0.count == 3 && $0.allSatisfy(\.isFinite) }),
              normals.allSatisfy({ $0.count == 3 && $0.allSatisfy(\.isFinite) }),
              indices.allSatisfy({ Int($0) < vertices.count })
        else {
            return nil
        }
        #if os(macOS)
        let positions = vertices.map { SCNVector3(CGFloat($0[0]), CGFloat($0[1]), CGFloat($0[2])) }
        let directions = normals.map { SCNVector3(CGFloat($0[0]), CGFloat($0[1]), CGFloat($0[2])) }
        #else
        let positions = vertices.map { SCNVector3(Float($0[0]), Float($0[1]), Float($0[2])) }
        let directions = normals.map { SCNVector3(Float($0[0]), Float($0[1]), Float($0[2])) }
        #endif
        return SCNGeometry(
            sources: [
                SCNGeometrySource(vertices: positions),
                SCNGeometrySource(normals: directions)
            ],
            elements: [
                SCNGeometryElement(indices: indices, primitiveType: .triangles)
            ]
        )
    }
}

public enum DemoClubPreset: UInt32, CaseIterable, Identifiable, Sendable {
    case autoSwap = 0
    case underground = 1
    case starlightArena = 2

    public var id: UInt32 { rawValue }

    public var symbolName: String {
        switch self {
        case .autoSwap: "sparkles.tv.fill"
        case .underground: "cube.transparent.fill"
        case .starlightArena: "star.circle.fill"
        }
    }
}

public enum FieldAddressError: Error, Equatable, Sendable {
    case invalid(String)
}

public enum FieldAddress {
    /// Validates and canonicalizes `~<name>` / `@<owner>~<name>` via the Rust `FieldKey` SSOT
    /// (normalizing fullwidth `〜` / `～` to ASCII `~` and rejecting `#` with Room guidance).
    public static func normalize(_ raw: String) -> Result<String, FieldAddressError> {
        var errOut: UnsafeMutablePointer<CChar>?
        let canonicalPtr = raw.withCString { cRaw in
            fb_normalize_field_key(cRaw, &errOut)
        }
        if let canonicalPtr {
            defer { fb_string_free(canonicalPtr) }
            return .success(String(cString: canonicalPtr))
        }
        if let errOut {
            defer { fb_string_free(errOut) }
            return .failure(.invalid(String(cString: errOut)))
        }
        return .failure(.invalid("Invalid field address"))
    }
}

public enum DiveDeepLink: Equatable, Sendable {
    case demo
    case live(host: String?, field: String?, joinToken: String?, displayName: String?)

    public static func parse(url: URL) -> DiveDeepLink? {
        guard url.scheme?.lowercased() == "floorburst" else { return nil }
        let action = (url.host ?? url.path.trimmingCharacters(in: CharacterSet(charactersIn: "/"))).lowercased()
        if action == "demo" {
            return .demo
        }
        guard action == "dive" || action == "join" || action.isEmpty else {
            return nil
        }
        let items = URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems ?? []
        let rawHost = items.first(where: { $0.name == "host" || $0.name == "addr" || $0.name == "server" })?.value?
            .trimmingCharacters(in: .whitespacesAndNewlines)
        let host = (rawHost?.isEmpty == false) ? rawHost : nil

        let rawField = items.first(where: { $0.name == "field" })?.value?
            .trimmingCharacters(in: .whitespacesAndNewlines)
        let normalizedField: String?
        if let rawField, !rawField.isEmpty {
            guard case .success(let canonical) = FieldAddress.normalize(rawField) else {
                return nil
            }
            normalizedField = canonical
        } else {
            normalizedField = nil
        }

        guard host != nil || normalizedField != nil else {
            return nil
        }

        let rawToken = items.first(where: { $0.name == "token" || $0.name == "join_token" })?.value?
            .trimmingCharacters(in: .whitespacesAndNewlines)
        let token = (rawToken?.isEmpty == false) ? rawToken : nil

        let name = items.first(where: { $0.name == "name" || $0.name == "user" })?.value?
            .trimmingCharacters(in: .whitespacesAndNewlines)
        return .live(
            host: host,
            field: normalizedField,
            joinToken: token,
            displayName: (name?.isEmpty == false) ? name : nil
        )
    }
}

public struct DiverControls: Sendable {
    public var followSelf = false
    public var hasLocalInput = false
    public var hasLocalCameraToggle = false
    public var position: SIMD3<Double>?
    public var yaw = 0.0
    public var heldKeys = Set<UInt16>()
    public var virtualJoystick = SIMD2<Double>(0, 0)

    public static let movementKeys: Set<UInt16> = [0, 1, 2, 13, 123, 124, 125, 126]

    public init() {}

    public mutating func syncFrame(own: EvaluatedDiver?, frameFollowSelf: Bool?) {
        if !hasLocalCameraToggle, let follow = frameFollowSelf {
            followSelf = follow
        }
        if let own = own, own.pos.count == 3, position == nil || !hasLocalInput {
            position = SIMD3(own.pos[0], own.pos[1], own.pos[2])
            yaw = own.yaw_deg
        }
    }

    public mutating func toggleCamera() {
        hasLocalCameraToggle = true
        followSelf.toggle()
    }

    public mutating func keyDown(_ code: UInt16, repeatKey: Bool) -> Bool {
        if code == 8 {
            if !repeatKey {
                toggleCamera()
            }
            return true
        }
        guard Self.movementKeys.contains(code) else { return false }
        hasLocalInput = true
        heldKeys.insert(code)
        return true
    }

    public mutating func keyUp(_ code: UInt16) -> Bool {
        heldKeys.remove(code)
        return Self.movementKeys.contains(code) || code == 8
    }

    public mutating func nudge(dx: Double, dz: Double, seconds: Double = 0.14) -> (SIMD3<Double>, Double)? {
        hasLocalInput = true
        if position == nil {
            position = SIMD3(0, 0, 3)
        }
        virtualJoystick = SIMD2(dx, dz)
        let result = step(seconds)
        virtualJoystick = .zero
        return result
    }

    public mutating func step(_ seconds: Double) -> (SIMD3<Double>, Double)? {
        guard var p = position else { return nil }
        let keyDx = (heldKeys.contains(2) || heldKeys.contains(124) ? 1.0 : 0.0)
            - (heldKeys.contains(0) || heldKeys.contains(123) ? 1.0 : 0.0)
        let keyDz = (heldKeys.contains(1) || heldKeys.contains(125) ? 1.0 : 0.0)
            - (heldKeys.contains(13) || heldKeys.contains(126) ? 1.0 : 0.0)
        let dx = keyDx + virtualJoystick.x
        let dz = keyDz + virtualJoystick.y
        let distance = sqrt(dx * dx + dz * dz)
        guard distance > 1e-5 else { return nil }
        let dt = min(max(seconds, 0), 0.2)
        p += SIMD3(dx / distance, 0, dz / distance) * (2.4 * dt)
        p.x = min(max(p.x, -20), 20)
        p.z = min(max(p.z, -20), 20)
        let targetYaw = atan2(-dx, -dz) * 180 / Double.pi
        let delta = atan2(
            sin((targetYaw - yaw) * Double.pi / 180),
            cos((targetYaw - yaw) * Double.pi / 180)
        ) * 180 / Double.pi
        yaw += delta * (1 - exp(-dt * 14))
        yaw = atan2(sin(yaw * Double.pi / 180), cos(yaw * Double.pi / 180)) * 180 / Double.pi
        position = p
        return (p, yaw)
    }
}

public func effectiveFieldOfView(stageFov: Double, followSelf: Bool) -> CGFloat {
    followSelf ? 55.0 : CGFloat(stageFov)
}

public func formatTimelineBannerSegment(tempoBpm: Double?, beat: Double, elapsedSec: Double?) -> String {
    if tempoBpm != nil {
        return String(format: "BEAT %5.2f", beat + 1.0)
    }
    return String(format: "TIME %4.1fs · FREE", max(elapsedSec ?? 0.0, 0.0))
}

public func activeCueBadge(cue: CueSignal?, playheadTimeUs: Int64) -> String? {
    guard let cue = cue else { return nil }
    if let at = cue.at_time_us {
        let (delta, overflow) = playheadTimeUs.subtractingReportingOverflow(at)
        if overflow || delta < 0 || delta > 2_000_000 {
            return nil
        }
    }
    return cue.label.isEmpty ? cue.kind : cue.label
}
