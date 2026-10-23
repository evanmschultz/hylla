import PencilKit
import UIKit
import XCTest

@testable import tauri_plugin_hylla_markup

final class InkReadingTests: XCTestCase {
  // MARK: languages

  func testPreferredLanguagesMatchVisionsOwnIdentifiersInOrder() throws {
    XCTAssertEqual(
      try InkReading.languages(
        preferred: ["sv-SE", "en-GB", "fr-CA"], supported: ["en-US", "fr-FR", "de-DE"]),
      ["en-US", "fr-FR"])
    XCTAssertEqual(
      try InkReading.languages(preferred: ["zh-Hant-TW"], supported: ["zh-Hans", "zh-Hant"]),
      ["zh-Hant"])
    XCTAssertEqual(
      try InkReading.languages(preferred: ["en_US", "en-AU"], supported: ["en-US"]), ["en-US"])
  }

  func testNoSupportedLanguageFailsLoudNamingBothLists() {
    XCTAssertThrowsError(
      try InkReading.languages(preferred: ["sv-SE"], supported: ["en-US"])
    ) { error in
      let failure = error as? InkFailure
      XCTAssertEqual(failure?.code, "unsupportedLanguages")
      XCTAssertTrue(failure?.message.contains("Swedish") ?? false, failure?.message ?? "")
      XCTAssertTrue(failure?.message.contains("English") ?? false, failure?.message ?? "")
    }
  }

  // MARK: reading order (Vision boxes: normalised, origin bottom left)

  private func line(_ text: String, x: CGFloat, y: CGFloat, w: CGFloat = 0.2) -> ReadLine {
    ReadLine(text: text, box: CGRect(x: x, y: y, width: w, height: 0.1))
  }

  func testRowsReadTopToBottomWhateverOrderVisionGaveThem() {
    let lines = [line("third", x: 0.1, y: 0.1), line("first", x: 0.1, y: 0.8),
                 line("second", x: 0.1, y: 0.45)]
    XCTAssertEqual(InkReading.join(lines, rightToLeft: false), "first\nsecond\nthird")
  }

  func testPiecesOfOneRowFollowTheScriptsDirection() {
    let row = [line("B", x: 0.6, y: 0.5), line("A", x: 0.1, y: 0.52)]
    XCTAssertEqual(InkReading.join(row, rightToLeft: false), "A B")
    XCTAssertEqual(InkReading.join(row, rightToLeft: true), "B A")
  }

  func testHebrewAndArabicReadRightToLeft() {
    XCTAssertTrue(InkReading.rightToLeft("he"))
    XCTAssertTrue(InkReading.rightToLeft("ar-SA"))
    XCTAssertFalse(InkReading.rightToLeft("en-US"))
  }

  // MARK: the picture Vision reads

  private func pixel(_ image: UIImage, x: Int, y: Int) -> (UInt8, UInt8, UInt8, UInt8) {
    let cg = image.cgImage!
    var px = [UInt8](repeating: 0, count: 4)
    let ctx = CGContext(
      data: &px, width: 1, height: 1, bitsPerComponent: 8, bytesPerRow: 4,
      space: CGColorSpace(name: CGColorSpace.sRGB)!,
      bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
    ctx.draw(cg, in: CGRect(x: -x, y: -(cg.height - 1 - y), width: cg.width, height: cg.height))
    return (px[0], px[1], px[2], px[3])
  }

  func testInkIsDrawnOnOpaqueWhite() throws {
    let points = (0...20).map { i in
      PKStrokePoint(
        location: CGPoint(x: 10 + CGFloat(i) * 5, y: 40), timeOffset: Double(i) * 0.01,
        size: CGSize(width: 6, height: 6), opacity: 1, force: 1, azimuth: 0, altitude: .pi / 2)
    }
    let stroke = PKStroke(
      ink: PKInk(.pen, color: .black),
      path: PKStrokePath(controlPoints: points, creationDate: Date()))
    let picture = try XCTUnwrap(InkReading.pictureOnWhite(PKDrawing(strokes: [stroke]), scale: 2))
    let corner = pixel(picture, x: 0, y: 0)
    XCTAssertEqual(corner.3, 255, "the background is opaque")
    XCTAssertGreaterThan(Int(corner.0) + Int(corner.1) + Int(corner.2), 3 * 250, "and white")
    let cg = try XCTUnwrap(picture.cgImage)
    let middle = pixel(picture, x: cg.width / 2, y: cg.height / 2)
    XCTAssertLessThan(Int(middle.0) + Int(middle.1) + Int(middle.2), 3 * 100, "the ink is dark")
  }

  func testNoInkGivesNoPicture() {
    XCTAssertNil(InkReading.pictureOnWhite(PKDrawing(), scale: 2))
  }

  // MARK: Vision itself, on a rendered known word

  func testVisionReadsAKnownWordRenderedOnWhite() throws {
    let size = CGSize(width: 900, height: 200)
    let format = UIGraphicsImageRendererFormat()
    format.scale = 1
    format.opaque = true
    let image = UIGraphicsImageRenderer(size: size, format: format).image { ctx in
      UIColor.white.setFill()
      ctx.fill(CGRect(origin: .zero, size: size))
      ("Hylla reads this" as NSString).draw(
        at: CGPoint(x: 40, y: 50),
        withAttributes: [.font: UIFont.systemFont(ofSize: 80), .foregroundColor: UIColor.black])
    }
    let languages = try InkReading.languages(
      preferred: ["en-US"], supported: InkReading.supportedLanguages())
    let text = try InkReading.read(XCTUnwrap(image.cgImage), languages: languages)
    // "Hylla" is no dictionary word, and language correction may respell it; the rest must read.
    XCTAssertTrue(text.lowercased().hasSuffix("reads this"), text)
  }
}
