// Regenerate with: swift scripts/generate-packaging-assets.swift (requires librsvg for rsvg-convert)
import AppKit

let root = URL(fileURLWithPath: FileManager.default.currentDirectoryPath)
func bitmap(width: Int, height: Int, scale: Int = 1, draw: () -> Void) -> NSBitmapImageRep {
    let rep = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: width * scale, pixelsHigh: height * scale,
        bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
        colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
    rep.size = NSSize(width: width, height: height)
    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
    NSAppearance(named: .aqua)?.performAsCurrentDrawingAppearance {
        draw()
    }
    NSGraphicsContext.restoreGraphicsState()
    return rep
}
func text(_ value: String, x: CGFloat, y: CGFloat, size: CGFloat, bold: Bool, color: NSColor) {
    let font = bold ? NSFont.boldSystemFont(ofSize: size) : NSFont.systemFont(ofSize: size)
    (value as NSString).draw(at: NSPoint(x: x, y: y), withAttributes: [.font: font, .foregroundColor: color])
}
let destination = root.appendingPathComponent("assets/dmg")
try FileManager.default.createDirectory(at: destination, withIntermediateDirectories: true)
// Render at 2x (1280x760 @ 144 DPI) so Finder displays crisp Retina text in the 640x380 pt canvas.
let background = bitmap(width: 640, height: 380, scale: 2) {
    NSColor(calibratedWhite: 0.97, alpha: 1).setFill()
    NSRect(x: 0, y: 0, width: 640, height: 380).fill()
    text("Install Verge", x: 44, y: 306, size: 28, bold: true, color: .labelColor)
    text("Drag Verge into Applications to install.", x: 44, y: 278, size: 15, bold: false, color: .secondaryLabelColor)
    NSColor(calibratedRed: 0.45, green: 0.48, blue: 0.52, alpha: 1).setStroke()
    let arrow = NSBezierPath()
    arrow.lineWidth = 3
    arrow.lineCapStyle = .round
    arrow.lineJoinStyle = .round
    arrow.move(to: NSPoint(x: 293, y: 195))
    arrow.line(to: NSPoint(x: 344, y: 195))
    arrow.move(to: NSPoint(x: 331, y: 208))
    arrow.line(to: NSPoint(x: 344, y: 195))
    arrow.line(to: NSPoint(x: 331, y: 182))
    arrow.stroke()
    text("Then open Verge from Applications.", x: 44, y: 42, size: 13, bold: false, color: .secondaryLabelColor)
}
try background.representation(using: .png, properties: [:])!.write(to: destination.appendingPathComponent("background.png"))

func run(_ tool: String, _ arguments: [String]) throws {
    let process = Process()
    process.executableURL = URL(fileURLWithPath: "/usr/bin/env")
    process.arguments = [tool] + arguments
    try process.run()
    process.waitUntilExit()
    if process.terminationStatus != 0 { exit(process.terminationStatus) }
}

let iconset = root.appendingPathComponent(".cache/verge.iconset")
let devIconset = root.appendingPathComponent(".cache/dev-icon.iconset")
for directory in [iconset, devIconset] {
    try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
}
// Preserve the thin diagonals at Finder list sizes, including Retina representations.
let smallStyle = root.appendingPathComponent(".cache/verge-small.css")
try "#wolf { stroke-width: 10.1; }".write(to: smallStyle, atomically: true, encoding: .utf8)
for base in [16, 32, 128, 256, 512] {
    for scale in [1, 2] {
        let pixels = base * scale
        let suffix = scale == 2 ? "@2x" : ""
        let file = "icon_\(base)x\(base)\(suffix).png"
        let png = iconset.appendingPathComponent(file)
        let style = base <= 32 ? ["--stylesheet", smallStyle.path] : []
        try run("rsvg-convert", style + ["-w", String(pixels), "-h", String(pixels),
            "-o", png.path, "assets/branding/app-icon.svg"])
        let original = NSImage(contentsOf: png)!
        let rep = bitmap(width: pixels, height: pixels) {
            let factor = CGFloat(pixels) / 1024
            let transform = AffineTransform(scale: factor)
            (transform as NSAffineTransform).concat()
            original.draw(in: NSRect(x: 0, y: 0, width: 1024, height: 1024))
            NSColor(calibratedRed: 0.95, green: 0.47, blue: 0.12, alpha: 1).setFill()
            NSBezierPath(roundedRect: NSRect(x: 432, y: 56, width: 544, height: 250), xRadius: 70, yRadius: 70).fill()
            text("DEV", x: 498, y: 95, size: 174, bold: true, color: .white)
        }
        try rep.representation(using: .png, properties: [:])!.write(to: devIconset.appendingPathComponent(file))
    }
}
try run("iconutil", ["-c", "icns", iconset.path, "-o", "assets/icons/icon.icns"])
try run("iconutil", ["-c", "icns", devIconset.path, "-o", "assets/icons/dev.icns"])

let windowsIconDir = root.appendingPathComponent(".cache/verge-win-icons")
try FileManager.default.createDirectory(at: windowsIconDir, withIntermediateDirectories: true)
var windowsFrames: [(Int, Data)] = []
for size in [16, 24, 32, 48, 64, 128, 256] {
    let png = windowsIconDir.appendingPathComponent("icon_\(size)x\(size).png")
    let style = size <= 64 ? ["--stylesheet", smallStyle.path] : []
    try run("rsvg-convert", style + ["-w", String(size), "-h", String(size),
        "-o", png.path, "assets/branding/app-icon.svg"])
    windowsFrames.append((size, try Data(contentsOf: png)))
}
var ico = Data()
func appendLE16(_ value: UInt16) { var v = value.littleEndian; ico.append(Data(bytes: &v, count: 2)) }
func appendLE32(_ value: UInt32) { var v = value.littleEndian; ico.append(Data(bytes: &v, count: 4)) }
appendLE16(0)
appendLE16(1)
appendLE16(UInt16(windowsFrames.count))
var icoOffset = UInt32(6 + 16 * windowsFrames.count)
for (size, data) in windowsFrames {
    let dim: UInt8 = size == 256 ? 0 : UInt8(size)
    ico.append(contentsOf: [dim, dim, 0, 0])
    appendLE16(1)
    appendLE16(32)
    appendLE32(UInt32(data.count))
    appendLE32(icoOffset)
    icoOffset += UInt32(data.count)
}
for (_, data) in windowsFrames {
    ico.append(data)
}
try ico.write(to: root.appendingPathComponent("assets/icons/icon.ico"))
