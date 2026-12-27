#!/usr/bin/env swift
// make-appicons.swift — Deterministically generates macOS AppIcon.appiconset & visionOS 3-layer AppIcon.solidimagestack
// Canonical Brand Design: Front Door (assets/brand/source.svg — mem_1CiQS6T5L4XQtXg12CjUXJ, mem_1CiQSXQi8tPTfHL98FTKZH)

import AppKit
import CoreGraphics
import Foundation

let fm = FileManager.default
let scriptDir = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
let appDir = scriptDir.deletingLastPathComponent().appendingPathComponent("FloorBurst")
let repoRoot = scriptDir.deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
let sourceSvgURL = repoRoot.appendingPathComponent("assets/brand/source.svg")

guard fm.fileExists(atPath: sourceSvgURL.path) else {
    fputs("Missing canonical brand SVG at \(sourceSvgURL.path)\n", stderr)
    exit(1)
}

enum IconLayerKind {
    case compositeMac
    case visionBack
    case visionMiddle
    case visionFront
}

func srgb(_ hex: UInt32, alpha: CGFloat = 1.0) -> CGColor {
    let r = CGFloat((hex >> 16) & 0xFF) / 255.0
    let g = CGFloat((hex >> 8) & 0xFF) / 255.0
    let b = CGFloat(hex & 0xFF) / 255.0
    return CGColor(srgbRed: r, green: g, blue: b, alpha: alpha)
}

/// Builds an arch doorway path `M (cx-r) baseY V archY A r r 0 0 1 (cx+r) archY V baseY [Z]`
/// in top-down SVG user coordinates (`0..256`) using CTM-invariant tangent arcs.
func makeArchPath(cx: CGFloat = 128, archY: CGFloat, radius r: CGFloat, baseY: CGFloat = 212, closed: Bool) -> CGPath {
    let p = CGMutablePath()
    p.move(to: CGPoint(x: cx - r, y: baseY))
    p.addLine(to: CGPoint(x: cx - r, y: archY))
    p.addArc(
        tangent1End: CGPoint(x: cx - r, y: archY - r),
        tangent2End: CGPoint(x: cx, y: archY - r),
        radius: r
    )
    p.addArc(
        tangent1End: CGPoint(x: cx + r, y: archY - r),
        tangent2End: CGPoint(x: cx + r, y: archY),
        radius: r
    )
    p.addLine(to: CGPoint(x: cx + r, y: baseY))
    if closed {
        p.closeSubpath()
    }
    return p
}

/// Builds the tapered floor light path `M104 212 L116 144 A12 12 0 0 1 140 144 L152 212 Z`.
func makeFloorLightPath() -> CGPath {
    let p = CGMutablePath()
    p.move(to: CGPoint(x: 104, y: 212))
    p.addLine(to: CGPoint(x: 116, y: 144))
    p.addArc(
        tangent1End: CGPoint(x: 116, y: 132),
        tangent2End: CGPoint(x: 128, y: 132),
        radius: 12
    )
    p.addArc(
        tangent1End: CGPoint(x: 140, y: 132),
        tangent2End: CGPoint(x: 140, y: 144),
        radius: 12
    )
    p.addLine(to: CGPoint(x: 152, y: 212))
    p.closeSubpath()
    return p
}

func drawBackgroundAndHalo(in ctx: CGContext, colorSpace: CGColorSpace) {
    // <linearGradient id="bg" x1="0%" y1="0%" x2="100%" y2="100%"> #262015 -> #100b05
    let bgColors = [srgb(0x262015), srgb(0x100B05)] as CFArray
    if let bgGrad = CGGradient(colorsSpace: colorSpace, colors: bgColors, locations: [0.0, 1.0]) {
        ctx.drawLinearGradient(
            bgGrad,
            start: CGPoint(x: 0, y: 0),
            end: CGPoint(x: 1024, y: 1024),
            options: [.drawsBeforeStartLocation, .drawsAfterEndLocation]
        )
    }

    // <radialGradient id="halo" cx="50%" cy="34%" r="72%"> #f98f3a (0.42 -> 0.16 @ 55% -> 0.0)
    let haloColors = [
        srgb(0xF98F3A, alpha: 0.42),
        srgb(0xF98F3A, alpha: 0.16),
        srgb(0xF98F3A, alpha: 0.0)
    ] as CFArray
    let haloLocs: [CGFloat] = [0.0, 0.55, 1.0]
    if let haloGrad = CGGradient(colorsSpace: colorSpace, colors: haloColors, locations: haloLocs) {
        let center = CGPoint(x: 512.0, y: 1024.0 * 0.34)
        ctx.drawRadialGradient(
            haloGrad,
            startCenter: center,
            startRadius: 0,
            endCenter: center,
            endRadius: 1024.0 * 0.72,
            options: []
        )
    }
}

func drawMiddleArches(in ctx: CGContext) {
    // Outer teal arch (#509a8f): M56 212 V112 A72 72 0 0 1 200 112 V212 Z
    ctx.saveGState()
    ctx.addPath(makeArchPath(archY: 112, radius: 72, closed: true))
    ctx.setFillColor(srgb(0x509A8F))
    ctx.fillPath()

    // Inner sage arch (#66ac69): M84 212 V124 A44 44 0 0 1 172 124 V212 Z
    ctx.addPath(makeArchPath(archY: 124, radius: 44, closed: true))
    ctx.setFillColor(srgb(0x66AC69))
    ctx.fillPath()
    ctx.restoreGState()
}

func drawFrontPathOutlineAndBeacon(in ctx: CGContext) {
    let offWhite = srgb(0xFFFBF5)

    // 1. Floor light path (#f98f3a)
    ctx.saveGState()
    ctx.addPath(makeFloorLightPath())
    ctx.setFillColor(srgb(0xF98F3A))
    ctx.fillPath()

    // 2. Bold off-white baseline + outer arch stroke (stroke-width="14")
    let outline = CGMutablePath()
    outline.move(to: CGPoint(x: 40, y: 212))
    outline.addLine(to: CGPoint(x: 216, y: 212))
    outline.addPath(makeArchPath(archY: 112, radius: 72, closed: false))
    ctx.addPath(outline)
    ctx.setStrokeColor(offWhite)
    ctx.setLineWidth(14)
    ctx.setLineCap(.round)
    ctx.setLineJoin(.round)
    ctx.strokePath()

    // 3. Stage beacon lamp: <circle cx="128" cy="84" r="20" fill="#e2c675" stroke="currentColor" stroke-width="10" />
    let lampRect = CGRect(x: 128 - 20, y: 84 - 20, width: 40, height: 40)
    ctx.setFillColor(srgb(0xE2C675))
    ctx.fillEllipse(in: lampRect)
    ctx.setStrokeColor(offWhite)
    ctx.setLineWidth(10)
    ctx.strokeEllipse(in: lampRect)
    ctx.restoreGState()
}

func renderPNG(size: Int, kind: IconLayerKind, to url: URL) throws {
    guard let colorSpace = CGColorSpace(name: CGColorSpace.sRGB) else {
        throw NSError(domain: "make-appicons", code: 1)
    }
    // visionOS Back layer must be opaque RGB (no alpha channel)
    let bitmapInfo: UInt32 = (kind == .visionBack)
        ? CGImageAlphaInfo.noneSkipLast.rawValue
        : CGImageAlphaInfo.premultipliedLast.rawValue

    guard let ctx = CGContext(
        data: nil,
        width: size,
        height: size,
        bitsPerComponent: 8,
        bytesPerRow: size * 4,
        space: colorSpace,
        bitmapInfo: bitmapInfo
    ) else {
        throw NSError(domain: "make-appicons", code: 2)
    }

    let s = CGFloat(size)
    ctx.setAllowsAntialiasing(true)
    ctx.setShouldAntialias(true)

    // Flip to top-down 1024x1024 SVG coordinate space
    ctx.translateBy(x: 0, y: s)
    ctx.scaleBy(x: s / 1024.0, y: -s / 1024.0)

    switch kind {
    case .compositeMac:
        // Apple HIG macOS icon grid (824x824 squircle centered at x=100, y=100, matching VantagePoint icon-macos.svg)
        let macScale: CGFloat = 824.0 / 1024.0
        let pxPerUnit = (s / 1024.0) * macScale
        ctx.translateBy(x: 100.0, y: 100.0)
        ctx.scaleBy(x: macScale, y: macScale)

        let squircle = CGPath(
            roundedRect: CGRect(x: 0, y: 0, width: 1024, height: 1024),
            cornerWidth: 229,
            cornerHeight: 229,
            transform: nil
        )

        // Subtle macOS Dock exterior drop shadow
        ctx.saveGState()
        ctx.setShadow(
            offset: CGSize(width: 0, height: -10.0 * pxPerUnit),
            blur: 22.0 * pxPerUnit,
            color: CGColor(srgbRed: 0, green: 0, blue: 0, alpha: 0.28)
        )
        ctx.addPath(squircle)
        ctx.setFillColor(srgb(0x100B05))
        ctx.fillPath()
        ctx.restoreGState()

        // Clip interior to rx=229 squircle
        ctx.saveGState()
        ctx.addPath(squircle)
        ctx.clip()
        drawBackgroundAndHalo(in: ctx, colorSpace: colorSpace)

        // Inner <svg width="832" height="832" viewBox="0 0 256 256" x="96" y="96" filter="url(#depth)">
        ctx.saveGState()
        ctx.setShadow(
            offset: CGSize(width: 0, height: -12.0 * pxPerUnit),
            blur: 28.0 * pxPerUnit,
            color: CGColor(srgbRed: 0, green: 0, blue: 0, alpha: 0.34)
        )
        ctx.beginTransparencyLayer(auxiliaryInfo: nil)
        ctx.translateBy(x: 96.0, y: 96.0)
        ctx.scaleBy(x: 832.0 / 256.0, y: 832.0 / 256.0)
        drawMiddleArches(in: ctx)
        drawFrontPathOutlineAndBeacon(in: ctx)
        ctx.endTransparencyLayer()
        ctx.restoreGState()

        ctx.restoreGState()

    case .visionBack:
        drawBackgroundAndHalo(in: ctx, colorSpace: colorSpace)

    case .visionMiddle:
        ctx.translateBy(x: 96.0, y: 96.0)
        ctx.scaleBy(x: 832.0 / 256.0, y: 832.0 / 256.0)
        drawMiddleArches(in: ctx)

    case .visionFront:
        ctx.translateBy(x: 96.0, y: 96.0)
        ctx.scaleBy(x: 832.0 / 256.0, y: 832.0 / 256.0)
        drawFrontPathOutlineAndBeacon(in: ctx)
    }

    guard let cgImg = ctx.makeImage() else {
        throw NSError(domain: "make-appicons", code: 3)
    }
    let rep = NSBitmapImageRep(cgImage: cgImg)
    guard let png = rep.representation(using: .png, properties: [:]) else {
        throw NSError(domain: "make-appicons", code: 4)
    }
    try fm.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
    try png.write(to: url)
}

func writeJSON(_ text: String, to url: URL) throws {
    try fm.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
    try text.write(to: url, atomically: true, encoding: .utf8)
}

let accentColorJSON = """
{
  "colors": [{ "idiom": "universal", "color": { "color-space": "srgb", "components": { "red": "0.976", "green": "0.561", "blue": "0.227", "alpha": "1.000" } } }],
  "info": { "author": "xcode", "version": 1 }
}
"""

// 1. macOS Assets.xcassets
let macAssets = appDir.appendingPathComponent("Assets.xcassets")
try writeJSON("""
{ "info": { "author": "xcode", "version": 1 } }
""", to: macAssets.appendingPathComponent("Contents.json"))
try writeJSON(accentColorJSON, to: macAssets.appendingPathComponent("AccentColor.colorset/Contents.json"))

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
try writeJSON(accentColorJSON, to: visionAssets.appendingPathComponent("AccentColor.colorset/Contents.json"))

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

print("Generated Front Door macOS AppIcon.appiconset & visionOS AppIcon.solidimagestack")
