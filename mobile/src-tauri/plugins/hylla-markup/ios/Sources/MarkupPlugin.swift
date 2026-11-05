import AVFoundation
import ImageIO
import PDFKit
import PencilKit
import Tauri
import UIKit
import UniformTypeIdentifiers
import WebKit

struct OpenArgs: Decodable {
  let path: String
  let saveDir: String
  /// What each copy's name starts with. The app picks it, as only it knows the person's name for
  /// the file: the staged file may carry an extension added for its type.
  let stem: String
}

struct OpenAnswer: Encodable {
  /// How many copies the person saved while the markup screen was open.
  let saved: Int
}

struct InkWriteArgs: Decodable {
  /// Where the pad's "Keep handwriting" switch starts.
  let keepInk: Bool
  /// Whether the box can take a picture at all. Not optional: a call that does not say fails to
  /// decode, rather than a default offering a keep nothing can take.
  let takesFiles: Bool
  /// The app's folder for a kept ink picture.
  let saveDir: String

  /// The pad these arguments declare. Here, not inline in `inkWrite`, so a test sees every
  /// argument reach the pad.
  func pad(languages: [String]) -> InkPadScreen {
    InkPadScreen(
      keepInk: keepInk, takesFiles: takesFiles,
      saveDir: URL(fileURLWithPath: saveDir, isDirectory: true), languages: languages)
  }
}

struct InkAvailability: Encodable {
  let available: Bool
}

/// What the ink pad read. `inkPath` is there only when the person kept the handwriting.
struct InkWritten: Encodable {
  let text: String
  let inkPath: String?
}

/// Markup is a button on Hylla's viewer, so pressing it must open straight into drawing
/// (DL-664). Quick Look has no public way to start in its markup mode, so the screen is our own:
/// a PencilKit canvas over the picture, or over each page of a PDF, with the tool picker already
/// up. Done keeps one marked copy beside the others; the file from the card is never written
/// (DL-577 item 3).
class MarkupPlugin: Plugin {
  private var pending: Invoke?
  private var saved = 0
  private var failures: [String] = []
  private var inkPending: Invoke?

  /// The one native plugin the phone app registers, so it is the one told when the webview is
  /// made: the launch colour is held there, before the first page paints (`LaunchColour.swift`).
  override func load(webview: WKWebView) {
    holdLaunchColour(on: webview)
  }

  @objc public func open(_ invoke: Invoke) throws {
    let args = try invoke.parseArgs(OpenArgs.self)
    let url = URL(fileURLWithPath: args.path)
    let saveDir = URL(fileURLWithPath: args.saveDir, isDirectory: true)
    guard FileManager.default.fileExists(atPath: url.path) else {
      invoke.reject("There is no file at \(args.path).")
      return
    }
    DispatchQueue.main.async {
      guard self.pending == nil else {
        invoke.reject("A file is already open for markup.")
        return
      }
      guard let host = self.manager.viewController else {
        invoke.reject("The app has no screen to show the file on.")
        return
      }
      let screen: MarkupScreen
      do {
        screen = try MarkupScreen.make(for: url)
      } catch {
        invoke.reject(error.localizedDescription)
        return
      }
      self.pending = invoke
      self.saved = 0
      self.failures = []
      // The plugin lives as long as the app, and onFinish is cleared after one call, so a
      // strong capture holds nothing past the screen.
      let stem = args.stem
      screen.onFinish = { marked in
        self.finish(marked: marked, stem: stem, saveDir: saveDir)
      }
      // In bars so Cancel, Done and the file's name always show: shown bare, the screen had no
      // bars and read as a black, stuck page.
      presentInBars(screen, over: host)
    }
  }

  /// Whether this device offers handwriting: an iPad whose Vision reads text.
  @objc public func inkAvailable(_ invoke: Invoke) {
    DispatchQueue.main.async {
      invoke.resolve(InkAvailability(available: InkReading.available))
    }
  }

  /// Opens the ink pad, and answers once the person's writing is read into text, or rejects
  /// under a code: `cancelled` when the person closed it. Its own guard, apart from the markup
  /// screen's, so one never locks the other out.
  @objc public func inkWrite(_ invoke: Invoke) throws {
    let args = try invoke.parseArgs(InkWriteArgs.self)
    DispatchQueue.main.async {
      // Checked here too, not only in the page: the iPhone build must never show the pad.
      guard UIDevice.current.userInterfaceIdiom == .pad else {
        invoke.reject("Handwriting opens on an iPad only.", code: "ipadOnly")
        return
      }
      guard self.inkPending == nil else {
        invoke.reject("The ink pad is already open.", code: "busy")
        return
      }
      guard let host = self.manager.viewController else {
        invoke.reject("The app has no screen to show the ink pad on.", code: "noScreen")
        return
      }
      // Before the pad opens, so a person is never left writing what can never be read.
      let languages: [String]
      do {
        languages = try InkReading.languages(
          preferred: Locale.preferredLanguages, supported: InkReading.supportedLanguages())
      } catch let failure as InkFailure {
        invoke.reject(failure.message, code: failure.code)
        return
      } catch {
        invoke.reject(
          "Vision cannot read handwriting here: \(error.localizedDescription)",
          code: "noRecognition")
        return
      }
      let screen = args.pad(languages: languages)
      self.inkPending = invoke
      // The plugin lives as long as the app, and onFinish is cleared after one call.
      screen.onFinish = { result in
        let pending = self.inkPending
        self.inkPending = nil
        switch result {
        case .success(let written): pending?.resolve(written)
        case .failure(let failure): pending?.reject(failure.message, code: failure.code)
        }
      }
      presentInBars(screen, over: host)
    }
  }

  /// Keeps the marked copy, if any, then answers the open once the screen has gone.
  private func finish(marked: Marked?, stem: String, saveDir: URL) {
    if let marked = marked {
      keep(marked, stem: stem, in: saveDir)
    }
    let invoke = pending
    let failed = failures
    let count = saved
    pending = nil
    failures = []
    if failed.isEmpty {
      invoke?.resolve(OpenAnswer(saved: count))
    } else {
      invoke?.reject(failed.joined(separator: " "))
    }
  }

  /// Named `<stem>-markup.<ext>` from the type the copy was written as; a name already taken is
  /// numbered, so an earlier copy is never written over. Written whole under a hidden name, then
  /// moved into place: the app is never shown a half-written copy, even if it is killed mid-save.
  private func keep(_ marked: Marked, stem: String, in dir: URL) {
    let fm = FileManager.default
    let first = stem + "-markup"
    let named = { (n: Int) -> URL in
      let base = n == 1 ? first : "\(first)-\(n)"
      return dir.appendingPathComponent(base).appendingPathExtension(marked.ext)
    }
    var n = 1
    while fm.fileExists(atPath: named(n).path) { n += 1 }
    let dest = named(n)
    let part = dir.appendingPathComponent(".\(dest.lastPathComponent).part")
    do {
      try fm.createDirectory(at: dir, withIntermediateDirectories: true)
      if fm.fileExists(atPath: part.path) { try fm.removeItem(at: part) }
      try marked.data.write(to: part, options: .atomic)
      try fm.moveItem(at: part, to: dest)
      saved += 1
    } catch {
      failures.append("Hylla could not keep a marked copy: \(error.localizedDescription)")
    }
  }
}

/// A marked copy's bytes and the extension that says their type.
struct Marked {
  let data: Data
  let ext: String
}

struct MarkupError: LocalizedError {
  let errorDescription: String?
  init(_ why: String) { errorDescription = why }
}

/// The work of rendering a marked copy, set up on the main thread from what is on screen.
struct RenderJob {
  /// Whether `run` touches nothing that belongs to the main thread, so the screen can stay live
  /// while it works.
  let offMain: Bool
  let run: () throws -> Marked
}

/// Ink is drawn with the light look whatever the phone's appearance: PencilKit inverts dark ink
/// in dark mode, and a copy must hold the colours the person picked, on screen and saved alike.
func lightInk(_ drawing: PKDrawing, from rect: CGRect, scale: CGFloat) -> UIImage {
  var ink = UIImage()
  UITraitCollection(userInterfaceStyle: .light).performAsCurrent {
    ink = drawing.image(from: rect, scale: scale)
  }
  return ink
}

/// The safe area less what the tool picker covers: the largest strip beside it, so nothing the
/// person can draw on sits under the picker.
func areaBeside(_ toolPicker: PKToolPicker, in view: UIView) -> CGRect {
  let safe = view.bounds.inset(by: view.safeAreaInsets)
  let covered = toolPicker.frameObscured(in: view).intersection(safe)
  guard !covered.isNull, !covered.isEmpty else { return safe }
  let strips = [
    CGRect(x: safe.minX, y: safe.minY, width: safe.width, height: covered.minY - safe.minY),
    CGRect(x: safe.minX, y: covered.maxY, width: safe.width, height: safe.maxY - covered.maxY),
    CGRect(x: safe.minX, y: safe.minY, width: covered.minX - safe.minX, height: safe.height),
    CGRect(x: covered.maxX, y: safe.minY, width: safe.maxX - covered.maxX, height: safe.height),
  ]
  return strips.max { $0.width * $0.height < $1.width * $1.height } ?? safe
}

/// Presents `screen` full screen in bars over whatever the app shows on top: the bars keep Cancel
/// and the title in reach, and a swipe down cannot drop work the person has not chosen to throw
/// away.
func presentInBars(_ screen: UIViewController, over host: UIViewController) {
  let nav = UINavigationController(rootViewController: screen)
  nav.modalPresentationStyle = .fullScreen
  nav.isModalInPresentation = true
  var top = host
  while let shown = top.presentedViewController { top = shown }
  top.present(nav, animated: true)
}

/// The screen both kinds share: the bars, what Done and Cancel do, and the room left beside the
/// tool picker. A subclass draws the file and renders the marked copy.
class MarkupScreen: UIViewController, PKToolPickerObserver {
  /// Called once, after the screen has gone: the marked copy, or nil when nothing is kept.
  var onFinish: ((Marked?) -> Void)?
  let toolPicker = PKToolPicker()
  let fileName: String
  private let busy = UIActivityIndicatorView(style: .large)
  private var saving = false

  init(fileName: String) {
    self.fileName = fileName
    super.init(nibName: nil, bundle: nil)
  }

  @available(*, unavailable)
  required init?(coder: NSCoder) { fatalError("not built from a storyboard") }

  static func make(for url: URL) throws -> MarkupScreen {
    if url.pathExtension.lowercased() == "pdf" {
      guard #available(iOS 16.0, *) else {
        throw MarkupError("Marking up a PDF needs iOS 16 or later.")
      }
      guard let doc = PDFDocument(url: url), doc.pageCount > 0 else {
        throw MarkupError("Hylla could not read \(url.lastPathComponent) as a PDF.")
      }
      return PDFMarkupScreen(document: doc, fileName: url.lastPathComponent)
    }
    return try ImageMarkupScreen(url: url)
  }

  override func viewDidLoad() {
    super.viewDidLoad()
    view.backgroundColor = .systemBackground
    title = fileName
    navigationItem.leftBarButtonItem = UIBarButtonItem(
      barButtonSystemItem: .cancel, target: self, action: #selector(cancelTapped))
    navigationItem.rightBarButtonItem = UIBarButtonItem(
      barButtonSystemItem: .done, target: self, action: #selector(doneTapped))
    let bar = UINavigationBarAppearance()
    bar.configureWithDefaultBackground()
    navigationItem.standardAppearance = bar
    navigationItem.scrollEdgeAppearance = bar
    // The picker offers the colours a light canvas draws, so the swatch the person taps is the
    // ink they get (PKToolPicker.h: set it to the canvases' style).
    toolPicker.colorUserInterfaceStyle = .light
    toolPicker.addObserver(self)
    busy.accessibilityLabel = "Saving the marked copy"
    busy.hidesWhenStopped = true
    view.addSubview(busy)
  }

  override func viewDidLayoutSubviews() {
    super.viewDidLayoutSubviews()
    busy.center = CGPoint(x: view.bounds.midX, y: view.bounds.midY)
    view.bringSubviewToFront(busy)
  }

  var drawableArea: CGRect { areaBeside(toolPicker, in: view) }

  func toolPickerFramesObscuredDidChange(_ toolPicker: PKToolPicker) {
    view.setNeedsLayout()
  }

  func toolPickerVisibilityDidChange(_ toolPicker: PKToolPicker) {
    view.setNeedsLayout()
  }

  /// Every canvas this screen draws on.
  var canvases: [PKCanvasView] { [] }

  /// Configures a canvas so a finger draws on it, with the shared tool picker driving its tool.
  func adopt(_ canvas: PKCanvasView) {
    canvas.drawingPolicy = .anyInput
    canvas.backgroundColor = .clear
    canvas.isOpaque = false
    canvas.isScrollEnabled = false
    // A light canvas shows black ink as black on a dark-mode phone, as the saved copy has it.
    canvas.overrideUserInterfaceStyle = .light
    canvas.accessibilityLabel = "Drawing area for \(fileName)"
    toolPicker.addObserver(canvas)
    toolPicker.setVisible(true, forFirstResponder: canvas)
  }

  override func viewDidAppear(_ animated: Bool) {
    super.viewDidAppear(animated)
    // The tool picker shows while a canvas it is bound to is first responder: making the first
    // one so is what opens the screen straight into drawing.
    canvases.first?.becomeFirstResponder()
  }

  var hasMarks: Bool { canvases.contains { !$0.drawing.strokes.isEmpty } }

  /// The work that renders the marked copy from the file and every canvas.
  func renderJob() throws -> RenderJob { throw MarkupError("Nothing to render.") }

  /// While a copy renders, a large photo can take seconds: the screen says so and takes no
  /// input, so a second tap cannot start a second save.
  private func setSaving(_ on: Bool) {
    saving = on
    navigationItem.leftBarButtonItem?.isEnabled = !on
    navigationItem.rightBarButtonItem?.isEnabled = !on
    canvases.forEach { $0.isUserInteractionEnabled = !on }
    if on {
      busy.startAnimating()
      UIAccessibility.post(notification: .announcement, argument: busy.accessibilityLabel)
    } else {
      busy.stopAnimating()
    }
  }

  @objc private func doneTapped() {
    guard !saving else { return }
    // A tap made while "Keep drawing" still slides away reached the screen and did nothing,
    // so a second tap was needed: the ask goes at once, and the tap then counts.
    if let ask = presentedViewController as? UIAlertController {
      ask.dismiss(animated: false) { [weak self] in self?.doneTapped() }
      return
    }
    guard hasMarks else {
      close(with: nil)
      return
    }
    let job: RenderJob
    do {
      job = try renderJob()
    } catch {
      failedToSave(error)
      return
    }
    setSaving(true)
    let run = {
      Result { try autoreleasepool { try job.run() } }
    }
    let done = { [weak self] (result: Result<Marked, Error>) in
      guard let self = self else { return }
      self.setSaving(false)
      switch result {
      case .success(let marked): self.close(with: marked)
      case .failure(let error): self.failedToSave(error)
      }
    }
    if job.offMain {
      DispatchQueue.global(qos: .userInitiated).async {
        let result = run()
        DispatchQueue.main.async { done(result) }
      }
    } else {
      // A turn of the run loop first, so the busy sign is on screen before the work holds it.
      DispatchQueue.main.async { done(run()) }
    }
  }

  private func failedToSave(_ error: Error) {
    let alert = UIAlertController(
      title: "Hylla could not save the marked copy",
      message: error.localizedDescription, preferredStyle: .alert)
    alert.addAction(UIAlertAction(title: "OK", style: .default))
    present(alert, animated: true)
  }

  @objc private func cancelTapped() {
    guard !saving else { return }
    guard hasMarks else {
      close(with: nil)
      return
    }
    let ask = UIAlertController(
      title: "Throw away your marks?", message: "The file on the card stays as it is.",
      preferredStyle: .alert)
    // Back to drawing as it was: the canvas takes the keyboard focus again, so the tool picker
    // and the bars are settled before the next tap, not after it.
    ask.addAction(
      UIAlertAction(title: "Keep drawing", style: .cancel) { [weak self] _ in
        self?.drawAgain()
      })
    ask.addAction(
      UIAlertAction(title: "Throw away", style: .destructive) { [weak self] _ in
        self?.close(with: nil)
      })
    present(ask, animated: true)
  }

  /// The canvas drawn on last, or the first, takes first responder again, which brings the tool
  /// picker back (PKToolPicker.h: it shows while a canvas it is set visible for is first
  /// responder).
  private func drawAgain() {
    guard !canvases.contains(where: { $0.isFirstResponder }) else { return }
    (canvases.first { !$0.drawing.strokes.isEmpty } ?? canvases.first)?.becomeFirstResponder()
  }

  private func close(with marked: Marked?) {
    canvases.forEach { $0.resignFirstResponder() }
    let finish = onFinish
    onFinish = nil
    (navigationController ?? self).dismiss(animated: true) { finish?(marked) }
  }
}

/// A picture, fitted to the room beside the tool picker, with a canvas exactly over it.
///
/// A 48 MP photo is 192 MB decoded, so the screen shows a copy no larger than the largest iPad
/// screen, and the saved copy is drawn from the file, decoded without a cache, into one 8-bit
/// bitmap, with the ink drawn in bands. Peak memory while saving is about 8 bytes per pixel (that
/// bitmap plus the file's decode), about 0.4 GB at 48 MP, plus one band and the encoded copy.
/// This bound is worked out from the code, not measured on a device.
final class ImageMarkupScreen: MarkupScreen {
  /// Large enough for the largest iPad screen, 2752 pixels on its long side.
  private static let shownMaxPixels = 2752
  /// Rows of ink rendered at once when saving: 1024 rows of an 8064-pixel-wide photo is 32 MB.
  private static let bandRows = 1024

  private let source: CGImageSource
  private let orientation: CGImagePropertyOrientation
  /// What the screen shows: the picture, turned upright and scaled down to a screen's size.
  private let shown: CGImage
  /// The picture's size in pixels, the way it is shown (its orientation applied).
  private let pixels: CGSize
  private let originalExt: String
  private let imageView = UIImageView()
  private let canvas = PKCanvasView()
  private var lastSize: CGSize = .zero

  init(url: URL) throws {
    let unreadable = MarkupError("Hylla could not read \(url.lastPathComponent) as a picture.")
    let noCache = [kCGImageSourceShouldCache: false] as CFDictionary
    guard let source = CGImageSourceCreateWithURL(url as CFURL, noCache),
      CGImageSourceGetCount(source) > 0,
      let props = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any],
      let width = props[kCGImagePropertyPixelWidth] as? Int,
      let height = props[kCGImagePropertyPixelHeight] as? Int, width > 0, height > 0
    else { throw unreadable }
    let raw = props[kCGImagePropertyOrientation] as? UInt32 ?? 1
    let orientation = CGImagePropertyOrientation(rawValue: raw) ?? .up
    let turned = [.left, .leftMirrored, .right, .rightMirrored].contains(orientation)
    let shownOptions: [CFString: Any] = [
      kCGImageSourceCreateThumbnailFromImageAlways: true,
      kCGImageSourceCreateThumbnailWithTransform: true,
      kCGImageSourceThumbnailMaxPixelSize: Self.shownMaxPixels,
      kCGImageSourceShouldCacheImmediately: true,
    ]
    guard let shown = CGImageSourceCreateThumbnailAtIndex(source, 0, shownOptions as CFDictionary)
    else { throw unreadable }
    self.source = source
    self.orientation = orientation
    self.shown = shown
    pixels = turned ? CGSize(width: height, height: width) : CGSize(width: width, height: height)
    originalExt = url.pathExtension.lowercased()
    super.init(fileName: url.lastPathComponent)
  }

  override var canvases: [PKCanvasView] { [canvas] }

  override func viewDidLoad() {
    super.viewDidLoad()
    imageView.image = UIImage(cgImage: shown)
    imageView.contentMode = .scaleToFill
    imageView.isAccessibilityElement = true
    imageView.accessibilityLabel = fileName
    view.addSubview(imageView)
    view.addSubview(canvas)
    adopt(canvas)
  }

  override func viewDidLayoutSubviews() {
    super.viewDidLayoutSubviews()
    let fit = AVMakeRect(aspectRatio: pixels, insideRect: drawableArea)
    imageView.frame = fit
    // A turn of the phone or a move of the tool picker resizes the picture; the marks scale with
    // it so they stay where they were drawn.
    if lastSize != .zero, lastSize != fit.size, !canvas.drawing.strokes.isEmpty {
      let t = CGAffineTransform(
        scaleX: fit.width / lastSize.width, y: fit.height / lastSize.height)
      canvas.drawing = canvas.drawing.transformed(using: t)
    }
    canvas.frame = fit
    canvas.contentSize = fit.size
    lastSize = fit.size
  }

  /// At the picture's own pixel size, in the picture's own type where the phone can write it:
  /// a marked photo is no smaller or blurrier than the one sent.
  override func renderJob() throws -> RenderJob {
    let drawing = canvas.drawing
    let bounds = canvas.bounds
    guard bounds.width > 0 else { throw MarkupError("The picture has no size to draw on.") }
    let source = self.source
    let orientation = self.orientation
    let pixels = self.pixels
    let (type, ext) = Self.outputType(for: originalExt)
    return RenderJob(offMain: true) {
      try Self.render(
        source: source, orientation: orientation, pixels: pixels, drawing: drawing,
        bounds: bounds, type: type, ext: ext)
    }
  }

  /// The type the copy is written as: the picture's own where ImageIO can write it, else PNG.
  private static func outputType(for ext: String) -> (UTType, String) {
    let writable = CGImageDestinationCopyTypeIdentifiers() as? [String] ?? []
    switch ext {
    case "jpg", "jpeg":
      return (.jpeg, "jpg")
    case "heic", "heif":
      if writable.contains(UTType.heic.identifier) { return (.heic, "heic") }
      return (.jpeg, "jpg")
    default:
      return (.png, "png")
    }
  }

  private static func render(
    source: CGImageSource, orientation: CGImagePropertyOrientation, pixels: CGSize,
    drawing: PKDrawing, bounds: CGRect, type: UTType, ext: String
  ) throws -> Marked {
    let noCache = [kCGImageSourceShouldCache: false] as CFDictionary
    guard let full = CGImageSourceCreateImageAtIndex(source, 0, noCache) else {
      throw MarkupError("The phone could not read the picture to save it.")
    }
    let width = Int(pixels.width)
    let height = Int(pixels.height)
    // The photo's own colour space keeps a wide-colour photo's colours; 8 bits a channel keeps
    // the bitmap at 4 bytes a pixel, where UIKit's renderer may pick 8 on a wide-colour screen.
    let space =
      (full.colorSpace?.model == .rgb ? full.colorSpace : nil)
      ?? CGColorSpace(name: CGColorSpace.sRGB)!
    let alpha: CGImageAlphaInfo = type == .png ? .premultipliedLast : .noneSkipLast
    guard
      let ctx = CGContext(
        data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: 0,
        space: space, bitmapInfo: alpha.rawValue)
    else { throw MarkupError("The phone has no memory for a \(width) × \(height) picture.") }
    // UIKit draws top-down; a bitmap context runs bottom-up.
    ctx.translateBy(x: 0, y: CGFloat(height))
    ctx.scaleBy(x: 1, y: -1)
    UIGraphicsPushContext(ctx)
    defer { UIGraphicsPopContext() }
    UIImage(cgImage: full, scale: 1, orientation: UIImage.Orientation(orientation))
      .draw(in: CGRect(origin: .zero, size: pixels))
    let scale = pixels.width / bounds.width
    let marked = drawing.bounds.intersection(bounds)
    if !marked.isNull, !marked.isEmpty {
      // In bands of whole pixel rows, so the ink never needs a second full-size bitmap and
      // band edges meet on pixel lines with no seam.
      let top = Int(((marked.minY - bounds.minY) * scale).rounded(.down))
      let bottom = min(height, Int(((marked.maxY - bounds.minY) * scale).rounded(.up)))
      var row = max(0, top)
      while row < bottom {
        let rows = min(bandRows, bottom - row)
        autoreleasepool {
          let band = CGRect(
            x: bounds.minX, y: bounds.minY + CGFloat(row) / scale, width: bounds.width,
            height: CGFloat(rows) / scale)
          lightInk(drawing, from: band, scale: scale)
            .draw(in: CGRect(x: 0, y: CGFloat(row), width: pixels.width, height: CGFloat(rows)))
        }
        row += rows
      }
    }
    guard let out = ctx.makeImage() else {
      throw MarkupError("The phone could not write the marked picture.")
    }
    let data = NSMutableData()
    guard let dest = CGImageDestinationCreateWithData(data, type.identifier as CFString, 1, nil)
    else { throw MarkupError("The phone cannot write \(ext.uppercased()) pictures.") }
    let options = [kCGImageDestinationLossyCompressionQuality: 0.92] as CFDictionary
    CGImageDestinationAddImage(dest, out, type == .png ? nil : options)
    guard CGImageDestinationFinalize(dest), data.length > 0 else {
      throw MarkupError("The phone could not write the marked picture.")
    }
    return Marked(data: data as Data, ext: ext)
  }
}

extension UIImage.Orientation {
  /// The UIKit orientation for an EXIF one, so drawing the full picture turns it as shown.
  init(_ exif: CGImagePropertyOrientation) {
    switch exif {
    case .up: self = .up
    case .upMirrored: self = .upMirrored
    case .down: self = .down
    case .downMirrored: self = .downMirrored
    case .left: self = .left
    case .leftMirrored: self = .leftMirrored
    case .right: self = .right
    case .rightMirrored: self = .rightMirrored
    @unknown default: self = .up
    }
  }
}

/// A PDF in Apple's PDF view, with a canvas over each page as the page is shown. Markup mode is
/// what lets a finger draw on those canvases instead of scrolling the document.
@available(iOS 16.0, *)
final class PDFMarkupScreen: MarkupScreen, PDFPageOverlayViewProvider {
  /// The box the view shows and the saved copy draws: one box for both, so the marks land where
  /// they were drawn and each saved page holds what was on screen.
  private static let box: PDFDisplayBox = .cropBox

  private let document: PDFDocument
  private let pdfView = PDFView()
  /// One canvas per page, kept when the page scrolls away so its marks are not lost.
  private var pageCanvases: [PDFPage: PKCanvasView] = [:]

  init(document: PDFDocument, fileName: String) {
    self.document = document
    super.init(fileName: fileName)
  }

  override var canvases: [PKCanvasView] {
    (0..<document.pageCount).compactMap { document.page(at: $0) }.compactMap { pageCanvases[$0] }
  }

  override func viewDidLoad() {
    super.viewDidLoad()
    view.addSubview(pdfView)
    pdfView.pageOverlayViewProvider = self
    pdfView.isInMarkupMode = true
    pdfView.displayBox = Self.box
    pdfView.autoScales = true
    pdfView.displayMode = .singlePageContinuous
    pdfView.document = document
  }

  override func viewDidLayoutSubviews() {
    super.viewDidLayoutSubviews()
    let area = drawableArea
    guard pdfView.frame != area else { return }
    // The view keeps its scroll offset when it is resized, as the bars and the tool picker come
    // in, which left page 1's top hidden under the bar. Until it has a real size it opens at the
    // top of page 1; after, the place the person is at stays at the top.
    let place = shownOnce ? pdfView.currentDestination : nil
    pdfView.frame = area
    guard !area.isEmpty else { return }
    if let place = place {
      pdfView.go(to: place)
    } else if let first = document.page(at: 0) {
      let top = first.bounds(for: Self.box)
      pdfView.go(to: PDFDestination(page: first, at: CGPoint(x: top.minX, y: top.maxY)))
    }
    shownOnce = true
  }

  /// The view has been laid out at a real size once, so the person's place is theirs to keep.
  private var shownOnce = false

  func pdfView(_ view: PDFView, overlayViewFor page: PDFPage) -> UIView? {
    if let kept = pageCanvases[page] { return kept }
    let canvas = PKCanvasView()
    adopt(canvas)
    pageCanvases[page] = canvas
    // The PDF view asks for overlays as it lays pages out, which may be after the screen
    // appeared; once this one is on screen, it brings the picker up if no canvas has yet.
    DispatchQueue.main.async { [weak self, weak canvas] in
      guard let self = self, let canvas = canvas, canvas.window != nil else { return }
      if !self.canvases.contains(where: { $0.isFirstResponder }) {
        canvas.becomeFirstResponder()
      }
    }
    return canvas
  }

  /// The size a page is shown at: its box, turned by the page's rotation.
  private static func shownSize(of page: PDFPage) -> CGSize {
    let size = page.bounds(for: box).size
    return page.rotation % 180 == 0 ? size : CGSize(width: size.height, height: size.width)
  }

  /// Each page drawn as the document has it, then its marks over the whole page: the text stays
  /// text, and the marks land where they were drawn. PDFKit is used on the main thread only.
  override func renderJob() throws -> RenderJob {
    guard let first = document.page(at: 0) else {
      throw MarkupError("The PDF has no pages to keep.")
    }
    let document = self.document
    let marks = pageCanvases.compactMapValues { canvas -> (PKDrawing, CGRect)? in
      canvas.drawing.strokes.isEmpty || canvas.bounds.width <= 0
        ? nil : (canvas.drawing, canvas.bounds)
    }
    return RenderJob(offMain: false) {
      let renderer = UIGraphicsPDFRenderer(
        bounds: CGRect(origin: .zero, size: Self.shownSize(of: first)))
      let data = renderer.pdfData { ctx in
        for i in 0..<document.pageCount {
          guard let page = document.page(at: i) else { continue }
          let pageRect = CGRect(origin: .zero, size: Self.shownSize(of: page))
          ctx.beginPage(withBounds: pageRect, pageInfo: [:])
          let cg = ctx.cgContext
          cg.saveGState()
          // PDF space has its origin bottom-left; UIKit's renderer has it top-left.
          // draw(with:to:) applies the page's rotation and the box's origin itself (PDFPage.h;
          // probed on macOS PDFKit with a 90° page whose crop box is offset).
          cg.translateBy(x: 0, y: pageRect.height)
          cg.scaleBy(x: 1, y: -1)
          page.draw(with: Self.box, to: cg)
          cg.restoreGState()
          if let mark = marks[page] {
            let (drawing, bounds) = mark
            lightInk(drawing, from: bounds, scale: max(1, 2 * pageRect.width / bounds.width))
              .draw(in: pageRect)
          }
        }
      }
      guard !data.isEmpty else { throw MarkupError("The phone could not write the marked PDF.") }
      return Marked(data: data, ext: "pdf")
    }
  }
}

@_cdecl("init_plugin_hylla_markup")
func initPlugin() -> Plugin {
  return MarkupPlugin()
}
