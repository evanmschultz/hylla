import PencilKit
import UIKit

/// The ink pad (DL-692): a sheet of white paper to write on with Apple Pencil, then Convert.
/// Vision reads the writing on the device, and the text opens on a check step
/// (`InkReviewScreen`) for the person to correct; only its "Use text" hands the text back to the
/// page (DL-692 item 3).
///
/// The ink stays on the pad until its text is used: a conversion that fails or finds nothing,
/// and going back from the check step, leave the person where they were, ink and all. Only
/// "Keep handwriting" keeps a picture of it, it starts off (DL-692 item 4), and it is offered
/// only where the box can take a file.
final class InkPadScreen: UIViewController, PKToolPickerObserver, PKCanvasViewDelegate {
  /// Reads the text in a picture of the ink. A parameter so a test can stand in at Apple's
  /// boundary; the real reader is Vision's, proven by its own test and a seen iPad run.
  typealias Reader = (CGImage, [String]) throws -> String

  /// Called once, after the screen has gone.
  var onFinish: ((Result<InkWritten, InkFailure>) -> Void)?

  private let canvas = PKCanvasView()
  private let toolPicker = PKToolPicker()
  private let keepSwitch = UISwitch()
  private let status = UILabel()
  private let busy = UIActivityIndicatorView(style: .large)
  private let saveDir: URL
  private let languages: [String]
  private let keepWanted: Bool
  private let takesFiles: Bool
  private let read: Reader
  private var reading = false
  private var convertItem: UIBarButtonItem?
  /// The check step on top, while it shows; the pad tells it when a keep is saving or failed.
  private weak var review: InkReviewScreen?

  /// `takesFiles` is whether the box can take a picture at all: without it no keep is offered,
  /// whatever `keepInk` asks, so no picture is ever made that nothing can take.
  init(
    keepInk: Bool, takesFiles: Bool, saveDir: URL, languages: [String],
    read: @escaping Reader = InkReading.read
  ) {
    self.saveDir = saveDir
    self.languages = languages
    self.keepWanted = keepInk
    self.takesFiles = takesFiles
    self.read = read
    super.init(nibName: nil, bundle: nil)
    keepSwitch.isOn = takesFiles && keepInk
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
    navigationItem.rightBarButtonItems =
      takesFiles ? [convert, UIBarButtonItem(customView: keepControl())] : [convert]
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

    // Keep was asked for and cannot happen here: said plainly, not left as a missing switch.
    if keepWanted && !takesFiles { say("This box cannot take a picture.") }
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
    // The tool picker shows while its canvas is first responder: the pad opens, and comes back
    // from the check step, ready to write. The drawing is never touched here: coming back must
    // find the ink as it was left.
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

  /// What one Convert came to: the text, and the picture to keep if the person uses it.
  private enum Read {
    case text(String, UIImage?)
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
    // Nothing is written here: a picture is kept only once its text is used.
    let keep = keepSwitch.isOn && takesFiles
    let scale = max(2, view.window?.screen.scale ?? 2)
    let languages = self.languages
    let read = self.read
    setReading(true)
    DispatchQueue.global(qos: .userInitiated).async {
      let result = Result { () throws -> Read in
        try autoreleasepool {
          guard let picture = InkReading.pictureOnWhite(drawing, scale: scale),
            let cg = picture.cgImage
          else { return .nothing }
          let text = try read(cg, languages).trimmingCharacters(in: .whitespacesAndNewlines)
          guard !text.isEmpty else { return .nothing }
          return .text(text, keep ? picture : nil)
        }
      }
      DispatchQueue.main.async { [weak self] in
        guard let self = self else { return }
        self.setReading(false)
        switch result {
        case .success(.text(let text, let picture)): self.showReview(text: text, picture: picture)
        case .success(.nothing): self.say("No text found")
        case .failure(let error): self.failedToRead(error)
        }
      }
    }
  }

  /// The check step, pushed over the pad so Back returns to the ink as it was.
  private func showReview(text: String, picture: UIImage?) {
    guard let navigation = navigationController else {
      // The pad is only ever shown through `presentInBars`; without bars there is no check
      // step and no way back to the ink, so nothing is handed on.
      // placeholder words, awaiting the developer
      failedToRead(
        InkFailure(code: "noScreen", message: "The ink pad has no screen to check the text on."))
      return
    }
    // The pad and its tool picker stay underneath; the picker would float over the text.
    canvas.resignFirstResponder()
    let review = InkReviewScreen(text: text) { [weak self] edited in
      self?.accept(edited, picture: picture)
    }
    self.review = review
    navigation.pushViewController(review, animated: true)
  }

  /// Use text: keeps the picture first, if there is one, and finishes only once it is kept. A keep
  /// that fails leaves the check step open, so the person can try again.
  private func accept(_ text: String, picture: UIImage?) {
    guard let picture = picture else {
      close(with: .success(InkWritten(text: text, inkPath: nil)))
      return
    }
    review?.setSaving(true)
    let saveDir = self.saveDir
    DispatchQueue.global(qos: .userInitiated).async {
      let kept = Result { try Self.keepPicture(picture, in: saveDir) }
      DispatchQueue.main.async { [weak self] in
        guard let self = self else { return }
        switch kept {
        case .success(let url):
          self.close(with: .success(InkWritten(text: text, inkPath: url.path)))
        case .failure(let error):
          self.review?.keepFailed(error)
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
