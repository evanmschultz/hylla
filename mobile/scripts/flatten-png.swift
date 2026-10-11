// Rewrite PNG files in place as RGB with no alpha channel, drawn over one
// opaque colour.
//
//   xcrun swift flatten-png.swift '#rrggbb' <png>...
//
// App Store Connect refuses an app icon that carries an alpha channel, even a
// fully opaque one, and `sips` cannot drop the channel. Drawing into a bitmap
// whose alpha is `noneSkipLast` and writing that through ImageIO gives an RGB
// PNG. Any pixel that was not opaque takes the background colour, never black.
import CoreGraphics
import Foundation
import ImageIO
import UniformTypeIdentifiers

func fail(_ message: String) -> Never {
    FileHandle.standardError.write(Data("flatten-png: \(message)\n".utf8))
    exit(1)
}

let args = Array(CommandLine.arguments.dropFirst())
guard args.count >= 2 else { fail("usage: flatten-png.swift '#rrggbb' <png>...") }

let hex = args[0]
guard hex.count == 7, hex.first == "#", let rgb = UInt32(hex.dropFirst(), radix: 16) else {
    fail("the background must be '#rrggbb', not '\(hex)'")
}
guard let srgb = CGColorSpace(name: CGColorSpace.sRGB) else { fail("no sRGB colour space") }
let background = CGColor(
    srgbRed: CGFloat((rgb >> 16) & 0xff) / 255,
    green: CGFloat((rgb >> 8) & 0xff) / 255,
    blue: CGFloat(rgb & 0xff) / 255,
    alpha: 1
)

for path in args.dropFirst() {
    let url = URL(fileURLWithPath: path)
    guard let source = CGImageSourceCreateWithURL(url as CFURL, nil),
        let image = CGImageSourceCreateImageAtIndex(source, 0, nil)
    else { fail("cannot read \(path) as an image") }

    let rect = CGRect(x: 0, y: 0, width: image.width, height: image.height)
    guard
        let context = CGContext(
            data: nil, width: image.width, height: image.height, bitsPerComponent: 8,
            bytesPerRow: 0, space: srgb, bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue)
    else { fail("cannot make an RGB bitmap for \(path)") }
    context.setFillColor(background)
    context.fill(rect)
    context.draw(image, in: rect)
    guard let flat = context.makeImage() else { fail("cannot draw \(path)") }

    // Written beside the original and renamed over it, so a failure never
    // leaves a half-written icon.
    let partial = url.deletingLastPathComponent().appendingPathComponent(".\(url.lastPathComponent).partial")
    guard
        let destination = CGImageDestinationCreateWithURL(
            partial as CFURL, UTType.png.identifier as CFString, 1, nil)
    else { fail("cannot open \(partial.path) for writing") }
    CGImageDestinationAddImage(destination, flat, nil)
    guard CGImageDestinationFinalize(destination) else { fail("cannot write \(partial.path)") }
    if rename(partial.path, url.path) != 0 {
        fail("cannot replace \(path): \(String(cString: strerror(errno)))")
    }
}
