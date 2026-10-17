import AVFoundation
import PDFKit
import PencilKit
import Tauri
import UIKit

struct OpenArgs: Decodable {
  let path: String
  let saveDir: String
}

struct OpenAnswer: Encodable {
  /// How many copies the person saved while the markup screen was open.
  let saved: Int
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
      screen.onFinish = { marked in
        self.finish(marked: marked, original: url, saveDir: saveDir)
      }
      // In a navigation controller so Cancel, Done and the file's name always show: shown
      // bare, the screen had no bars and read as a black, stuck page.
      let nav = UINavigationController(rootViewController: screen)
      nav.modalPresentationStyle = .fullScreen
      // A swipe down must not drop marks the person has not chosen to throw away.
      nav.isModalInPresentation = true
      var top = host
      while let shown = top.presentedViewController { top = shown }
      top.present(nav, animated: true)
    }
  }

  /// Keeps the marked copy, if any, then answers the open once the screen has gone.
  private func finish(marked: Marked?, original: URL, saveDir: URL) {
    if let marked = marked {
      keep(marked, of: original, in: saveDir)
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

  /// Named `<name>-markup.<ext>` from the type the copy was written as; a name already taken is
  /// numbered, so an earlier copy is never written over. Written whole under a hidden name, then
  /// moved into place: the app is never shown a half-written copy, even if it is killed mid-save.
  private func keep(_ marked: Marked, of original: URL, in dir: URL) {
    let fm = FileManager.default
    let stem = original.deletingPathExtension().lastPathComponent + "-markup"
    let named = { (n: Int) -> URL in
      let base = n == 1 ? stem : "\(stem)-\(n)"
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

/// The screen both kinds share: the bars, and what Done and Cancel do. A subclass draws the file
/// and renders the marked copy.
class MarkupScreen: UIViewController, PKToolPickerObserver {
  /// Called once, after the screen has gone: the marked copy, or nil when nothing is kept.
  var onFinish: ((Marked?) -> Void)?
  let toolPicker = PKToolPicker()
  let fileName: String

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
    guard let image = UIImage(contentsOfFile: url.path) else {
      throw MarkupError("Hylla could not read \(url.lastPathComponent) as a picture.")
    }
    return ImageMarkupScreen(image: image, url: url)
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
  }

  /// Every canvas this screen draws on.
  var canvases: [PKCanvasView] { [] }

  /// Configures a canvas so a finger draws on it, with the shared tool picker driving its tool.
  func adopt(_ canvas: PKCanvasView) {
    canvas.drawingPolicy = .anyInput
    canvas.backgroundColor = .clear
    canvas.isOpaque = false
    canvas.isScrollEnabled = false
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

  /// The marked copy, rendered from the file and every canvas.
  func render() throws -> Marked { throw MarkupError("Nothing to render.") }

  @objc private func doneTapped() {
    guard hasMarks else {
      close(with: nil)
      return
    }
    do {
      close(with: try render())
    } catch {
      let alert = UIAlertController(
        title: "Hylla could not save the marked copy",
        message: error.localizedDescription, preferredStyle: .alert)
      alert.addAction(UIAlertAction(title: "OK", style: .default))
      present(alert, animated: true)
    }
  }

  @objc private func cancelTapped() {
    guard hasMarks else {
      close(with: nil)
      return
    }
    let ask = UIAlertController(
      title: "Throw away your marks?", message: "The file on the card stays as it is.",
      preferredStyle: .alert)
    ask.addAction(UIAlertAction(title: "Keep drawing", style: .cancel))
    ask.addAction(
      UIAlertAction(title: "Throw away", style: .destructive) { [weak self] _ in
        self?.close(with: nil)
      })
    present(ask, animated: true)
  }

  private func close(with marked: Marked?) {
    canvases.forEach { $0.resignFirstResponder() }
    let finish = onFinish
    onFinish = nil
    (navigationController ?? self).dismiss(animated: true) { finish?(marked) }
  }
}

/// A picture, fitted to the screen, with a canvas exactly over it.
final class ImageMarkupScreen: MarkupScreen {
  private let image: UIImage
  private let originalExt: String
  private let imageView = UIImageView()
  private let canvas = PKCanvasView()
  private var lastSize: CGSize = .zero

  init(image: UIImage, url: URL) {
    self.image = image
    originalExt = url.pathExtension.lowercased()
    super.init(fileName: url.lastPathComponent)
  }

  override var canvases: [PKCanvasView] { [canvas] }

  override func viewDidLoad() {
    super.viewDidLoad()
    imageView.image = image
    imageView.contentMode = .scaleToFill
    imageView.isAccessibilityElement = true
    imageView.accessibilityLabel = fileName
    view.addSubview(imageView)
    view.addSubview(canvas)
    adopt(canvas)
  }

  override func viewDidLayoutSubviews() {
    super.viewDidLayoutSubviews()
    let fit = AVMakeRect(
      aspectRatio: image.size, insideRect: view.bounds.inset(by: view.safeAreaInsets))
    imageView.frame = fit
    // A turn of the phone resizes the picture; the marks scale with it so they stay where
    // they were drawn.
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
  override func render() throws -> Marked {
    let pixels = CGSize(width: image.size.width * image.scale, height: image.size.height * image.scale)
    guard canvas.bounds.width > 0, pixels.width > 0 else {
      throw MarkupError("The picture has no size to draw on.")
    }
    let ink = canvas.drawing.image(
      from: canvas.bounds, scale: pixels.width / canvas.bounds.width)
    let format = UIGraphicsImageRendererFormat()
    format.scale = 1
    format.opaque = false
    let out = UIGraphicsImageRenderer(size: pixels, format: format).image { _ in
      image.draw(in: CGRect(origin: .zero, size: pixels))
      ink.draw(in: CGRect(origin: .zero, size: pixels))
    }
    switch originalExt {
    case "jpg", "jpeg":
      if let data = out.jpegData(compressionQuality: 0.92) { return Marked(data: data, ext: "jpg") }
    case "heic", "heif":
      if #available(iOS 17.0, *), let data = out.heicData() {
        return Marked(data: data, ext: "heic")
      }
      if let data = out.jpegData(compressionQuality: 0.92) { return Marked(data: data, ext: "jpg") }
    default:
      break
    }
    guard let data = out.pngData() else {
      throw MarkupError("The phone could not write the marked picture.")
    }
    return Marked(data: data, ext: "png")
  }
}

/// A PDF in Apple's PDF view, with a canvas over each page as the page is shown. Markup mode is
/// what lets a finger draw on those canvases instead of scrolling the document.
@available(iOS 16.0, *)
final class PDFMarkupScreen: MarkupScreen, PDFPageOverlayViewProvider {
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
    pdfView.translatesAutoresizingMaskIntoConstraints = false
    view.addSubview(pdfView)
    NSLayoutConstraint.activate([
      pdfView.topAnchor.constraint(equalTo: view.safeAreaLayoutGuide.topAnchor),
      pdfView.bottomAnchor.constraint(equalTo: view.bottomAnchor),
      pdfView.leadingAnchor.constraint(equalTo: view.leadingAnchor),
      pdfView.trailingAnchor.constraint(equalTo: view.trailingAnchor),
    ])
    pdfView.pageOverlayViewProvider = self
    pdfView.isInMarkupMode = true
    pdfView.autoScales = true
    pdfView.displayMode = .singlePageContinuous
    pdfView.document = document
  }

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

  /// Each page drawn as the document has it, then its marks over the whole page: the text stays
  /// text, and the marks land where they were drawn.
  override func render() throws -> Marked {
    guard let first = document.page(at: 0)?.bounds(for: .mediaBox) else {
      throw MarkupError("The PDF has no pages to keep.")
    }
    let renderer = UIGraphicsPDFRenderer(bounds: CGRect(origin: .zero, size: first.size))
    let data = renderer.pdfData { ctx in
      for i in 0..<document.pageCount {
        guard let page = document.page(at: i) else { continue }
        let box = page.bounds(for: .mediaBox)
        let pageRect = CGRect(origin: .zero, size: box.size)
        ctx.beginPage(withBounds: pageRect, pageInfo: [:])
        let cg = ctx.cgContext
        cg.saveGState()
        // PDF space has its origin bottom-left; UIKit's renderer has it top-left.
        cg.translateBy(x: 0, y: box.height)
        cg.scaleBy(x: 1, y: -1)
        page.draw(with: .mediaBox, to: cg)
        cg.restoreGState()
        if let canvas = pageCanvases[page], !canvas.drawing.strokes.isEmpty,
          canvas.bounds.width > 0
        {
          let ink = canvas.drawing.image(
            from: canvas.bounds, scale: max(1, 2 * box.width / canvas.bounds.width))
          ink.draw(in: pageRect)
        }
      }
    }
    guard !data.isEmpty else { throw MarkupError("The phone could not write the marked PDF.") }
    return Marked(data: data, ext: "pdf")
  }
}

@_cdecl("init_plugin_hylla_markup")
func initPlugin() -> Plugin {
  return MarkupPlugin()
}
