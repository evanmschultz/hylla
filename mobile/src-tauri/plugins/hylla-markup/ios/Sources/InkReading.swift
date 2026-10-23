import Foundation
import PencilKit
import UIKit
import Vision

/// Why the ink pad wrote no text, under a code the app branches on.
struct InkFailure: LocalizedError {
  let code: String
  let message: String
  var errorDescription: String? { message }

  static let cancelled = InkFailure(code: "cancelled", message: "The ink pad was closed.")
}

/// One line Vision read, where it found it: the box is Vision's, normalised to
/// the picture with its origin at the bottom left.
struct ReadLine: Equatable {
  let text: String
  let box: CGRect
}

/// Reading handwriting with Apple's Vision, on the device (DL-692 item 5). Pure where it can be,
/// so the choices it makes are tested apart from Vision itself.
enum InkReading {
  /// The languages to ask Vision for: the person's own, in their order, each as the identifier
  /// Vision knows it by. Never a list of our own: the device's languages are the declaration.
  ///
  /// A preferred language matches a supported one exactly, or through its shorter forms
  /// (`zh-Hant-TW` reads as `zh-Hant`, `en-GB` as `en`, then any `en-…` Vision has), so a region
  /// Vision does not name still reads in its language.
  static func languages(preferred: [String], supported: [String]) throws -> [String] {
    let norm = { (s: String) in s.replacingOccurrences(of: "_", with: "-").lowercased() }
    let known = supported.map { (norm($0), $0) }
    var chosen: [String] = []
    for wanted in preferred {
      var parts = norm(wanted).split(separator: "-").map(String.init)
      var found: String?
      while !parts.isEmpty, found == nil {
        let prefix = parts.joined(separator: "-")
        found =
          known.first { $0.0 == prefix }?.1
          ?? known.first { $0.0.hasPrefix(prefix + "-") }?.1
        parts.removeLast()
      }
      if let found = found, !chosen.contains(found) { chosen.append(found) }
    }
    guard !chosen.isEmpty else {
      throw InkFailure(
        code: "unsupportedLanguages",
        message: "Handwriting cannot be read in \(names(preferred)). "
          + "Vision on this iPad reads \(names(supported)).")
    }
    return chosen
  }

  /// Language names as the person reads them, for a refusal they can act on.
  private static func names(_ ids: [String]) -> String {
    guard !ids.isEmpty else { return "no language" }
    return ids.map { Locale.current.localizedString(forIdentifier: $0) ?? $0 }
      .joined(separator: ", ")
  }

  /// Whether `language` is written right to left, as Arabic and Hebrew are.
  static func rightToLeft(_ language: String) -> Bool {
    if #available(iOS 16, *) {
      return Locale.Language(identifier: language).characterDirection == .rightToLeft
    }
    return Locale.characterDirection(forLanguage: language) == .rightToLeft
  }

  /// The lines as one text in reading order: rows top to bottom, and the pieces of one row in
  /// the script's own direction. Vision reads each piece in its logical order already; only
  /// pieces that share a row need placing, and a left-to-right guess would reverse a Hebrew row.
  static func join(_ lines: [ReadLine], rightToLeft: Bool) -> String {
    let byTop = lines.sorted { $0.box.maxY > $1.box.maxY }
    var rows: [[ReadLine]] = []
    for line in byTop {
      // Same row when the two overlap by more than half the shorter's height: a word written a
      // little high still joins its row, and the next row down does not.
      if let last = rows.last, let anchor = last.first {
        let overlap = min(anchor.box.maxY, line.box.maxY) - max(anchor.box.minY, line.box.minY)
        if overlap > 0.5 * min(anchor.box.height, line.box.height) {
          rows[rows.count - 1].append(line)
          continue
        }
      }
      rows.append([line])
    }
    return rows.map { row in
      row.sorted { rightToLeft ? $0.box.maxX > $1.box.maxX : $0.box.minX < $1.box.minX }
        .map(\.text)
        .joined(separator: " ")
    }
    .filter { !$0.isEmpty }
    .joined(separator: "\n")
  }

  /// The languages Vision reads here, at the level handwriting is read at.
  static func supportedLanguages() throws -> [String] {
    try request().supportedRecognitionLanguages()
  }

  /// `.accurate` because the fast model is built for print; Apple's notes on revision 3 name
  /// handwriting as improved in the accurate level. Language correction is on, as a person's
  /// handwriting is words, not codes.
  private static func request() -> VNRecognizeTextRequest {
    let request = VNRecognizeTextRequest()
    request.recognitionLevel = .accurate
    request.usesLanguageCorrection = true
    return request
  }

  /// Whether this device can take handwriting at all: an iPad whose Vision reads text.
  static var available: Bool {
    guard UIDevice.current.userInterfaceIdiom == .pad else { return false }
    return ((try? supportedLanguages()) ?? []).isEmpty == false
  }

  /// The text in `image`, in reading order; empty when Vision finds none.
  static func read(_ image: CGImage, languages: [String]) throws -> String {
    guard let first = languages.first else {
      throw InkFailure(code: "unsupportedLanguages", message: "No language to read handwriting in.")
    }
    let request = request()
    request.recognitionLanguages = languages
    try VNImageRequestHandler(cgImage: image, options: [:]).perform([request])
    let lines = (request.results ?? []).compactMap { seen -> ReadLine? in
      guard let best = seen.topCandidates(1).first else { return nil }
      return ReadLine(text: best.string, box: seen.boundingBox)
    }
    return join(lines, rightToLeft: rightToLeft(first))
  }

  /// The ink drawn over opaque white with a margin: Vision reads dark on light, and the ink's own
  /// picture is transparent. Nil when there is no ink.
  static func pictureOnWhite(_ drawing: PKDrawing, scale: CGFloat) -> UIImage? {
    let ink = drawing.bounds
    guard !ink.isNull, !ink.isEmpty else { return nil }
    let rect = ink.insetBy(dx: -24, dy: -24).integral
    let format = UIGraphicsImageRendererFormat()
    format.scale = scale
    format.opaque = true
    return UIGraphicsImageRenderer(bounds: rect, format: format).image { ctx in
      UIColor.white.setFill()
      ctx.fill(rect)
      lightInk(drawing, from: rect, scale: scale).draw(in: rect)
    }
  }
}
