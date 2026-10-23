import PencilKit
import UIKit

/// The ink pad (DL-692): a sheet of white paper to write on with Apple Pencil, then Convert.
/// Vision reads the writing on the device; the text goes back to the page, which puts it in the
/// host's box for the person to check before anything is sent (DL-692 item 3).
///
/// The ink stays on the pad until its text is read and handed back: a conversion that fails or
/// finds nothing leaves the person where they were, ink and all. Only "Keep handwriting" keeps
/// a picture of it, and it starts off (DL-692 item 4).
final class InkPadScreen: UIViewController, PKToolPickerObserver, PKCanvasViewDelegate {
  /// Called once, after the screen has gone.
  var onFinish: ((Result<InkWritten, InkFailure>) -> Void)?

  private let canvas = PKCanvasView()
  private let toolPicker = PKToolPicker()
  private let keepSwitch = UISwitch()
  private let status = UILabel()
  private let busy = UIActivityIndicatorView(style: .large)
  private let saveDir: URL
  private let languages: [String]
  private var reading = false
  private var convertItem: UIBarButtonItem?

  init(keepInk: Bool, saveDir: URL, languages: [String]) {
    self.saveDir = saveDir
    self.languages = languages
    super.init(nibName: nil, bundle: nil)
    keepSwitch.isOn = keepInk
  }

  @available(*, unavailable)
  required init?(coder: NSCoder) { fatalError("not built from a storyboard") }

  override func viewDidLoad() {
    super.viewDidLoad()
    view.backgroundColor = .systemBackground
    title = "Write by hand"
    navigationItem.leftBarButtonItem = UIBarButtonItem(
      barButtonSystemItem: .cancel, target: self, action: #selector(cancelTapped))
    let convert = UIBarButtonItem(
      title: "Convert", style: .done, target: self, action: #selector(convertTapped))
    convert.accessibilityHint = "Reads your handwriting into text."
    convertItem = convert
    navigationItem.rightBarButtonItems = [convert, UIBarButtonItem(customView: keepControl())]
    let bar = UINavigationBarAppearance()
    bar.configureWithDefaultBackground()
    navigationItem.standardAppearance = bar
    navigationItem.scrollEdgeAppearance = bar

    toolPicker.colorUserInterfaceStyle = .light
    toolPicker.addObserver(self)
    // White paper, light ink, whatever the iPad's appearance: what the person sees is what Vision
    // reads, and the kept picture looks the same.
    canvas.backgroundColor = .white
    canvas.isOpaque = true
    canvas.overrideUserInterfaceStyle = .light
    canvas.isScrollEnabled = false
    // `.default` follows the iPad's "Only Draw with Apple Pencil" setting while the tool picker
    // shows (PKCanvasView.h), so a finger scrolls or draws as the person chose.
    canvas.drawingPolicy = .default
    canvas.delegate = self
    canvas.accessibilityLabel = "Writing area"
    canvas.accessibilityHint = "Write with Apple Pencil, then choose Convert."
    toolPicker.addObserver(canvas)
    toolPicker.setVisible(true, forFirstResponder: canvas)
    view.addSubview(canvas)

    status.font = .preferredFont(forTextStyle: .body)
    status.adjustsFontForContentSizeCategory = true
    status.textColor = .label
    status.backgroundColor = .secondarySystemBackground
    status.textAlignment = .center
    status.numberOfLines = 0
    status.isHidden = true
    view.addSubview(status)

    busy.accessibilityLabel = "Reading your handwriting"
    busy.hidesWhenStopped = true
    view.addSubview(busy)
  }

  /// "Keep handwriting" with its switch, one control to VoiceOver, at least 44 points tall.
  private func keepControl() -> UIView {
    let label = UILabel()
    label.text = "Keep handwriting"
    label.font = .preferredFont(forTextStyle: .body)
    label.adjustsFontForContentSizeCategory = true
    label.isAccessibilityElement = false
    keepSwitch.accessibilityLabel = "Keep handwriting"
    keepSwitch.accessibilityHint = "Attaches a picture of your handwriting with the text."
    let row = UIStackView(arrangedSubviews: [label, keepSwitch])
    row.axis = .horizontal
    row.spacing = 8
    row.alignment = .center
    row.heightAnchor.constraint(greaterThanOrEqualToConstant: 44).isActive = true
    // The words toggle the switch too, so the whole row is the target.
    label.isUserInteractionEnabled = true
    label.addGestureRecognizer(
      UITapGestureRecognizer(target: self, action: #selector(keepLabelTapped)))
    return row
  }

  @objc private func keepLabelTapped() {
    guard !reading else { return }
    keepSwitch.setOn(!keepSwitch.isOn, animated: true)
  }

  override func viewDidLayoutSubviews() {
    super.viewDidLayoutSubviews()
    let area = areaBeside(toolPicker, in: view)
    let note = status.isHidden ? 0 : status.sizeThatFits(area.size).height + 24
    status.frame = CGRect(x: area.minX, y: area.minY, width: area.width, height: note)
    canvas.frame = CGRect(
      x: area.minX, y: area.minY + note, width: area.width, height: area.height - note)
    busy.center = CGPoint(x: view.bounds.midX, y: view.bounds.midY)
    view.bringSubviewToFront(busy)
  }

  override func viewDidAppear(_ animated: Bool) {
    super.viewDidAppear(animated)
    // The tool picker shows while its canvas is first responder: the pad opens ready to write.
    canvas.becomeFirstResponder()
  }

  func toolPickerFramesObscuredDidChange(_ toolPicker: PKToolPicker) { view.setNeedsLayout() }
  func toolPickerVisibilityDidChange(_ toolPicker: PKToolPicker) { view.setNeedsLayout() }

  /// A new stroke answers the last note, so it is not left saying something stale.
  func canvasViewDrawingDidChange(_ canvasView: PKCanvasView) {
    if !status.isHidden { say(nil) }
  }

  /// Shows `note` above the paper and reads it out; nil clears it.
  private func say(_ note: String?) {
    status.text = note
    status.isHidden = note == nil
    view.setNeedsLayout()
    if let note = note {
      UIAccessibility.post(notification: .announcement, argument: note)
    }
  }

  private func setReading(_ on: Bool) {
    reading = on
    navigationItem.leftBarButtonItem?.isEnabled = !on
    convertItem?.isEnabled = !on
    keepSwitch.isEnabled = !on
    canvas.isUserInteractionEnabled = !on
    if on {
      busy.startAnimating()
      UIAccessibility.post(notification: .announcement, argument: busy.accessibilityLabel)
    } else {
      busy.stopAnimating()
    }
  }

  /// What one Convert came to.
  private enum Read {
    case text(InkWritten)
    case nothing
  }

  @objc private func convertTapped() {
    guard !reading else { return }
    if let ask = presentedViewController as? UIAlertController {
      ask.dismiss(animated: false) { [weak self] in self?.convertTapped() }
      return
    }
    let drawing = canvas.drawing
    guard !drawing.strokes.isEmpty else {
      say("No text found")
      return
    }
    let keep = keepSwitch.isOn
    let scale = max(2, view.window?.screen.scale ?? 2)
    let languages = self.languages
    let saveDir = self.saveDir
    setReading(true)
    DispatchQueue.global(qos: .userInitiated).async {
      let result = Result { () throws -> Read in
        try autoreleasepool {
          guard let picture = InkReading.pictureOnWhite(drawing, scale: scale),
            let cg = picture.cgImage
          else { return .nothing }
          let text = try InkReading.read(cg, languages: languages)
            .trimmingCharacters(in: .whitespacesAndNewlines)
          guard !text.isEmpty else { return .nothing }
          let path = keep ? try Self.keepPicture(picture, in: saveDir).path : nil
          return .text(InkWritten(text: text, inkPath: path))
        }
      }
      DispatchQueue.main.async { [weak self] in
        guard let self = self else { return }
        self.setReading(false)
        switch result {
        case .success(.text(let written)): self.close(with: .success(written))
        case .success(.nothing): self.say("No text found")
        case .failure(let error): self.failedToRead(error)
        }
      }
    }
  }

  /// One PNG, written whole under a hidden name and then moved into place, so the app never
  /// attaches half a picture, even if it is killed mid-write.
  private static func keepPicture(_ picture: UIImage, in dir: URL) throws -> URL {
    guard let data = picture.pngData() else {
      throw InkFailure(code: "keepFailed", message: "The iPad could not make a picture of the ink.")
    }
    let fm = FileManager.default
    let dest = dir.appendingPathComponent("ink-\(UUID().uuidString.lowercased()).png")
    let part = dir.appendingPathComponent(".\(dest.lastPathComponent).part")
    do {
      try fm.createDirectory(at: dir, withIntermediateDirectories: true)
      try data.write(to: part)
      try fm.moveItem(at: part, to: dest)
    } catch {
      // The write's own error is the one the person needs; a hidden part file left behind
      // is never attached, as only `dest` is ever handed back.
      try? fm.removeItem(at: part)
      throw InkFailure(
        code: "keepFailed",
        message: "Hylla could not keep the handwriting: \(error.localizedDescription)")
    }
    return dest
  }

  /// The ink stays: the person can try again, or turn "Keep handwriting" off.
  private func failedToRead(_ error: Error) {
    let alert = UIAlertController(
      title: "Hylla could not read the handwriting",
      message: error.localizedDescription, preferredStyle: .alert)
    alert.addAction(
      UIAlertAction(title: "OK", style: .default) { [weak self] _ in
        self?.canvas.becomeFirstResponder()
      })
    present(alert, animated: true)
  }

  @objc private func cancelTapped() {
    guard !reading else { return }
    guard !canvas.drawing.strokes.isEmpty else {
      close(with: .failure(.cancelled))
      return
    }
    let ask = UIAlertController(
      title: "Throw away your handwriting?", message: "Nothing is put in Hylla.",
      preferredStyle: .alert)
    ask.addAction(
      UIAlertAction(title: "Keep writing", style: .cancel) { [weak self] _ in
        self?.canvas.becomeFirstResponder()
      })
    ask.addAction(
      UIAlertAction(title: "Throw away", style: .destructive) { [weak self] _ in
        self?.close(with: .failure(.cancelled))
      })
    present(ask, animated: true)
  }

  private func close(with result: Result<InkWritten, InkFailure>) {
    canvas.resignFirstResponder()
    let finish = onFinish
    onFinish = nil
    (navigationController ?? self).dismiss(animated: true) { finish?(result) }
  }
}
