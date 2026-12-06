#!/usr/bin/env swift
// make-appicons.swift — Deterministically generates macOS AppIcon.appiconset & visionOS 3-layer AppIcon.solidimagestack
// Memory: mem_1ChjK5XawJnDTwUYUY7sL2, mem_1Chjegd5HWXea5vRG2XbaW

import AppKit
import CoreGraphics
import Foundation

let fm = FileManager.default
let scriptDir = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
let appDir = scriptDir.deletingLastPathComponent().appendingPathComponent("FloorBurst")

enum IconLayerKind {
    case compositeMac
    case visionBack
    case visionMiddle
    case visionFront
}

func renderPNG(size: Int, kind: IconLayerKind, to url: URL) throws {
    let colorSpace = CGColorSpaceCreateDeviceRGB()
    guard let ctx = CGContext(
        data: nil,
        width: size,
        height: size,
        bitsPerComponent: 8,
        bytesPerRow: size * 4,
        space: colorSpace,
        bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
    ) else {
        throw NSError(domain: "make-appicons", code: 1)
    }

    let s = CGFloat(size)
    ctx.setAllowsAntialiasing(true)
    ctx.setShouldAntialias(true)

    // 1. Background + cyber floor grid (compositeMac & visionBack)
    if kind == .compositeMac || kind == .visionBack {
        let bgColors = [
            CGColor(red: 0.02, green: 0.03, blue: 0.08, alpha: 1.0),
            CGColor(red: 0.06, green: 0.09, blue: 0.22, alpha: 1.0)
        ] as CFArray
        if let grad = CGGradient(colorsSpace: colorSpace, colors: bgColors, locations: [0.0, 1.0]) {
            ctx.drawLinearGradient(
                grad,
                start: CGPoint(x: s * 0.5, y: s),
                end: CGPoint(x: s * 0.5, y: 0),
                options: []
            )
        }
        ctx.setStrokeColor(CGColor(red: 0.08, green: 0.55, blue: 0.85, alpha: 0.28))
        ctx.setLineWidth(max(s * 0.004, 1.0))
        for i in 1..<8 {
            let y = s * CGFloat(i) * 0.065
            ctx.move(to: CGPoint(x: s * 0.08, y: y))
            ctx.addLine(to: CGPoint(x: s * 0.92, y: y))
        }
        ctx.strokePath()
    }

    // 2. Luminous sonic halo ring (compositeMac & visionMiddle)
    if kind == .compositeMac || kind == .visionMiddle {
        ctx.saveGState()
        ctx.setStrokeColor(CGColor(red: 0.21, green: 0.84, blue: 1.0, alpha: 0.82))
        ctx.setLineWidth(max(s * 0.032, 1.5))
        let ringRect = CGRect(x: s * 0.18, y: s * 0.22, width: s * 0.64, height: s * 0.56)
        ctx.strokeEllipse(in: ringRect)
        ctx.restoreGState()
    }

    // 3. Rounded Regular Tetrahedron Diver emblem (compositeMac & visionFront)
    if kind == .compositeMac || kind == .visionFront {
        let top = CGPoint(x: s * 0.50, y: s * 0.78)
        let left = CGPoint(x: s * 0.25, y: s * 0.27)
        let right = CGPoint(x: s * 0.75, y: s * 0.27)
        let apex = CGPoint(x: s * 0.50, y: s * 0.44)

        let path = CGMutablePath()
        path.move(to: CGPoint(x: (top.x + left.x) * 0.5, y: (top.y + left.y) * 0.5))
        let cornerR = s * 0.055
        path.addArc(tangent1End: top, tangent2End: right, radius: cornerR)
        path.addArc(tangent1End: right, tangent2End: left, radius: cornerR)
        path.addArc(tangent1End: left, tangent2End: top, radius: cornerR)
        path.closeSubpath()

        ctx.saveGState()
        ctx.addPath(path)
        ctx.clip()
        let faceColors = [
            CGColor(red: 0.35, green: 0.92, blue: 1.0, alpha: 1.0),
            CGColor(red: 0.12, green: 0.52, blue: 0.96, alpha: 1.0)
        ] as CFArray
        if let grad = CGGradient(colorsSpace: colorSpace, colors: faceColors, locations: [0.0, 1.0]) {
            ctx.drawLinearGradient(grad, start: top, end: CGPoint(x: s * 0.5, y: s * 0.25), options: [])
        }

        // Specular bevel highlight ridges meeting at central apex
        ctx.setStrokeColor(CGColor(red: 0.88, green: 0.98, blue: 1.0, alpha: 0.85))
        ctx.setLineWidth(max(s * 0.014, 1.0))
        ctx.setLineCap(.round)
        for pt in [top, left, right] {
            ctx.move(to: apex)
            ctx.addLine(to: pt)
        }
        ctx.strokePath()
        ctx.restoreGState()
    }

    guard let cgImg = ctx.makeImage() else {
        throw NSError(domain: "make-appicons", code: 2)
    }
    let rep = NSBitmapImageRep(cgImage: cgImg)
    guard let png = rep.representation(using: .png, properties: [:]) else {
        throw NSError(domain: "make-appicons", code: 3)
    }
    try fm.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
    try png.write(to: url)
}

func writeJSON(_ text: String, to url: URL) throws {
    try fm.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
    try text.write(to: url, atomically: true, encoding: .utf8)
}

// 1. macOS Assets.xcassets
let macAssets = appDir.appendingPathComponent("Assets.xcassets")
try writeJSON("""
{ "info": { "author": "xcode", "version": 1 } }
""", to: macAssets.appendingPathComponent("Contents.json"))

try writeJSON("""
{
  "colors": [{ "idiom": "universal", "color": { "color-space": "srgb", "components": { "red": "0.212", "green": "0.839", "blue": "1.000", "alpha": "1.000" } } }],
  "info": { "author": "xcode", "version": 1 }
}
""", to: macAssets.appendingPathComponent("AccentColor.colorset/Contents.json"))

let macIconSet = macAssets.appendingPathComponent("AppIcon.appiconset")
let macSizes: [(pt: Int, scale: Int)] = [
    (16, 1), (16, 2), (32, 1), (32, 2),
    (128, 1), (128, 2), (256, 1), (256, 2),
    (512, 1), (512, 2)
]
var imagesEntries: [String] = []
for item in macSizes {
    let px = item.pt * item.scale
    let name = "icon_\(item.pt)x\(item.pt)@\(item.scale)x.png"
    try renderPNG(size: px, kind: .compositeMac, to: macIconSet.appendingPathComponent(name))
    imagesEntries.append("""
    { "filename": "\(name)", "idiom": "mac", "scale": "\(item.scale)x", "size": "\(item.pt)x\(item.pt)" }
    """)
}
try writeJSON("""
{
  "images": [
\(imagesEntries.joined(separator: ",\n"))
  ],
  "info": { "author": "xcode", "version": 1 }
}
""", to: macIconSet.appendingPathComponent("Contents.json"))

// 2. visionOS AssetsVision.xcassets (3-layer 1024x1024 solidimagestack)
let visionAssets = appDir.appendingPathComponent("AssetsVision.xcassets")
try writeJSON("""
{ "info": { "author": "xcode", "version": 1 } }
""", to: visionAssets.appendingPathComponent("Contents.json"))
try writeJSON("""
{
  "colors": [{ "idiom": "universal", "color": { "color-space": "srgb", "components": { "red": "0.212", "green": "0.839", "blue": "1.000", "alpha": "1.000" } } }],
  "info": { "author": "xcode", "version": 1 }
}
""", to: visionAssets.appendingPathComponent("AccentColor.colorset/Contents.json"))

let stackDir = visionAssets.appendingPathComponent("AppIcon.solidimagestack")
try writeJSON("""
{
  "info": { "author": "xcode", "version": 1 },
  "layers": [
    { "filename": "Front.solidimagestacklayer" },
    { "filename": "Middle.solidimagestacklayer" },
    { "filename": "Back.solidimagestacklayer" }
  ]
}
""", to: stackDir.appendingPathComponent("Contents.json"))

for (layerName, kind) in [("Back", IconLayerKind.visionBack), ("Middle", IconLayerKind.visionMiddle), ("Front", IconLayerKind.visionFront)] {
    let layerDir = stackDir.appendingPathComponent("\(layerName).solidimagestacklayer")
    try writeJSON("""
    { "info": { "author": "xcode", "version": 1 } }
    """, to: layerDir.appendingPathComponent("Contents.json"))
    let imgSet = layerDir.appendingPathComponent("Content.imageset")
    let fileName = "\(layerName.lowercased()).png"
    try renderPNG(size: 1024, kind: kind, to: imgSet.appendingPathComponent(fileName))
    try writeJSON("""
    {
      "images": [
        { "filename": "\(fileName)", "idiom": "vision", "scale": "2x" }
      ],
      "info": { "author": "xcode", "version": 1 }
    }
    """, to: imgSet.appendingPathComponent("Contents.json"))
}

print("Generated macOS AppIcon.appiconset & visionOS AppIcon.solidimagestack")
