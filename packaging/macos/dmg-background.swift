import AppKit

// The Finder window is 560 × 264 points (dmg-layout.py). Finder anchors the background at the
// window's top-left corner and paints white beyond it, so the image extends well past the window:
// a window someone enlarges keeps the same backdrop instead of showing white bands.
let window = NSSize(width: 560, height: 264)
let width = 1600
let height = 1000
let scale: CGFloat = 2
guard let bitmap = NSBitmapImageRep(
    bitmapDataPlanes: nil, pixelsWide: width * 2, pixelsHigh: height * 2,
    bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
    colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0
), let context = NSGraphicsContext(bitmapImageRep: bitmap) else { exit(1) }
bitmap.size = NSSize(width: width, height: height)

NSGraphicsContext.saveGraphicsState()
NSGraphicsContext.current = context
let transform = NSAffineTransform()
transform.scale(by: scale)
transform.concat()

// AppKit's origin is bottom-left; the window shows the top `window.height` points.
let top = NSColor(srgbRed: 0.965, green: 0.957, blue: 1.0, alpha: 1)
let bottom = NSColor(srgbRed: 0.885, green: 0.878, blue: 0.972, alpha: 1)
bottom.setFill()
NSRect(x: 0, y: 0, width: width, height: height).fill()
let band = NSRect(x: 0, y: CGFloat(height) - window.height, width: CGFloat(width), height: window.height)
NSGradient(starting: bottom, ending: top)?.draw(in: band, angle: 90)

// Arrow from the app icon (x 145) to Applications (x 415), at the icons' centre line (y 124).
let centerY = CGFloat(height) - 124
let arrow = NSBezierPath()
arrow.move(to: NSPoint(x: 245, y: centerY))
arrow.line(to: NSPoint(x: 315, y: centerY))
arrow.move(to: NSPoint(x: 302, y: centerY + 13))
arrow.line(to: NSPoint(x: 315, y: centerY))
arrow.line(to: NSPoint(x: 302, y: centerY - 13))
arrow.lineWidth = 4
arrow.lineCapStyle = .round
arrow.lineJoinStyle = .round
NSColor(srgbRed: 0.34, green: 0.23, blue: 0.66, alpha: 1).setStroke()
arrow.stroke()
NSGraphicsContext.restoreGraphicsState()

guard CommandLine.arguments.count == 2,
      let png = bitmap.representation(using: .png, properties: [:]) else { exit(1) }
try png.write(to: URL(fileURLWithPath: CommandLine.arguments[1]))
