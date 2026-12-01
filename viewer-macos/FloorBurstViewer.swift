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

struct EvaluatedSceneFrame: Decodable {
    let club_name: String
    let owner: String
    let ambient: AmbientSpec
    let playhead_time_us: Int64
    let beat: Double
    let beat_phase: Double
    let active_camera: EvaluatedCamera
    let entities: [EvaluatedEntity]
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

final class ViewerController: NSObject {
    let window: NSWindow
    let scnView: SCNView
    let scene: SCNScene
    let cameraNode: SCNNode
    let lookAtNode: SCNNode
    let hudLabel: NSTextField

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

        scnView = SCNView(frame: rect)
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
        framesReceived += 1
        let bg = colorFromHex(frame.ambient.color)
        scene.background.contents = bg
        window.title = "floor-burst — Club: \(frame.club_name) (Owner: \(frame.owner)) | Beat \(String(format: "%.2f", frame.beat))"
        hudLabel.stringValue = String(
            format: "  CLUB: %@ (@%@)   |   BEAT: %6.2f (phase %.2f)   |   CAM: %@   |   PLAYHEAD: %lld us (24-bit/48kHz CoreAudio)",
            frame.club_name,
            frame.owner,
            frame.beat,
            frame.beat_phase,
            frame.active_camera.id,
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
            cameraNode.position = SCNVector3(cam.pos[0], cam.pos[1], cam.pos[2])
            lookAtNode.position = SCNVector3(cam.target[0], cam.target[1], cam.target[2])
            cameraNode.camera?.fieldOfView = CGFloat(cam.fov)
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

        let hudText = String(
            format: "FLOOR-BURST  |  CLUB: %@ (@%@)  |  BEAT: %5.2f  |  CAM: %@  |  24-bit / 48kHz CoreAudio Sync",
            frame.club_name,
            frame.owner,
            frame.beat + 1.0,
            frame.active_camera.id
        )
        let attrs: [NSAttributedString.Key: Any] = [
            .font: NSFont.monospacedSystemFont(ofSize: 13.5, weight: .bold),
            .foregroundColor: NSColor(calibratedRed: 0.92, green: 0.97, blue: 1.0, alpha: 1.0)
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
let lifecycleDelegate: NSApplicationDelegate = ViewerAppDelegate()
precondition(lifecycleDelegate.applicationShouldTerminateAfterLastWindowClosed?(NSApplication.shared) == true,
             "Closing the last viewer window must terminate its process")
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
        if let data = trimmed.data(using: .utf8),
           let frame = try? decoder.decode(EvaluatedSceneFrame.self, from: data) {
            DispatchQueue.main.async {
                controller.applyFrame(frame)
            }
        }
    }
    DispatchQueue.main.async {
        NSApplication.shared.terminate(nil)
    }
}

app.run()

#endif
