import UIKit

/*
 Placeholder words, awaiting the developer: every new user-facing string of the check step, in
 one place, so they can be ruled together. Each also carries a marker comment where it is set.

 InkReviewScreen.swift:
   - "Check the text"                 screen title
   - "Use text"                       accept button
   - "Puts this text in the box."     Use text accessibility hint
   - "Converted text"                 text view accessibility label
   - "Correct anything Hylla read wrong, then choose Use text."
                                      text view accessibility hint
   - "Keeping your handwriting"       busy label, announced while the picture is kept
 InkPadScreen.swift:
   - "The ink pad has no screen to check the text on."
                                      failure when the pad has no bars to push the check step on

 Existing words reused here, not placeholders: "No text found", "OK", and the pad's
 "Hylla could not keep the handwriting: …" message, used as the keep-failure alert title.
 */

/// The check step after Convert (DL-692 item 3): the text Vision read, in a box the person can
/// correct before it is used. Only "Use text" hands the text on; going back to the ink, or a
/// correction left empty, hands on nothing, and the ink stays on the pad underneath.
final class InkReviewScreen: UIViewController, UITextViewDelegate, UIScribbleInteractionDelegate {
  private let initialText: String
  private let onAccept: (String) -> Void
  private let textView = UITextView()
  private let busy = UIActivityIndicatorView(style: .large)
  /// Set once Use text has handed the text on, so a second tap cannot hand it on twice.
  private var accepted = false
  private var saving = false

  init(text: String, onAccept: @escaping (String) -> Void) {
    initialText = text
    self.onAccept = onAccept
    super.init(nibName: nil, bundle: nil)
  }

  @available(*, unavailable)
  required init?(coder: NSCoder) { fatalError("not built from a storyboard") }

  override func viewDidLoad() {
    super.viewDidLoad()
    view.backgroundColor = .systemBackground
    // placeholder words, awaiting the developer
    title = "Check the text"
    // placeholder words, awaiting the developer
    let use = UIBarButtonItem(
      title: "Use text", style: .done, target: self, action: #selector(useTapped))
    // placeholder words, awaiting the developer
    use.accessibilityHint = "Puts this text in the box."
    navigationItem.rightBarButtonItem = use
    let bar = UINavigationBarAppearance()
    bar.configureWithDefaultBackground()
    navigationItem.standardAppearance = bar
    navigationItem.scrollEdgeAppearance = bar

    textView.text = initialText
    textView.isEditable = true
    textView.font = .preferredFont(forTextStyle: .body)
    textView.adjustsFontForContentSizeCategory = true
    textView.textColor = .label
    textView.backgroundColor = .systemBackground
    // placeholder words, awaiting the developer
    textView.accessibilityLabel = "Converted text"
    // placeholder words, awaiting the developer
    textView.accessibilityHint = "Correct anything Hylla read wrong, then choose Use text."
    textView.delegate = self
    // The words came from the person's own handwriting; Scribble here would read Pencil strokes
    // into text a second time, past the check this screen exists for (DL-692 item 3).
    textView.addInteraction(UIScribbleInteraction(delegate: self))
    textView.translatesAutoresizingMaskIntoConstraints = false
    // A direct subview, so the text is what VoiceOver and a test find at the top of the screen.
    view.addSubview(textView)

    // placeholder words, awaiting the developer
    busy.accessibilityLabel = "Keeping your handwriting"
    busy.hidesWhenStopped = true
    busy.translatesAutoresizingMaskIntoConstraints = false
    view.addSubview(busy)

    NSLayoutConstraint.activate([
      textView.leadingAnchor.constraint(equalTo: view.readableContentGuide.leadingAnchor),
      textView.trailingAnchor.constraint(equalTo: view.readableContentGuide.trailingAnchor),
      textView.topAnchor.constraint(equalTo: view.safeAreaLayoutGuide.topAnchor),
      // The software keyboard never covers the text being corrected.
      view.keyboardLayoutGuide.topAnchor.constraint(
        equalToSystemSpacingBelow: textView.bottomAnchor, multiplier: 1),
      busy.centerXAnchor.constraint(equalTo: view.centerXAnchor),
      busy.centerYAnchor.constraint(equalTo: view.centerYAnchor),
    ])
  }

  override func viewDidAppear(_ animated: Bool) {
    super.viewDidAppear(animated)
    // VoiceOver lands on the text to check. The keyboard is not raised: it would cover the text
    // before the person has read it.
    UIAccessibility.post(notification: .screenChanged, argument: textView)
  }

  func textViewDidChange(_ textView: UITextView) {
    navigationItem.rightBarButtonItem?.isEnabled = !Self.blank(textView.text) && !saving
  }

  func scribbleInteraction(_ interaction: UIScribbleInteraction, shouldBeginAt location: CGPoint)
    -> Bool
  { false }

  private static func blank(_ text: String?) -> Bool {
    (text ?? "").trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
  }

  /// Refuses an empty correction here, not only by disabling the button: an assistive action can
  /// reach the action while the button is disabled.
  @objc private func useTapped() {
    guard !accepted, !saving else { return }
    if let alert = presentedViewController as? UIAlertController {
      // A failed keep's alert still up would take the pad's close as its own dismissal.
      alert.dismiss(animated: false) { [weak self] in self?.useTapped() }
      return
    }
    // As typed (DL-692: the text goes in exactly as if typed), so a deliberate space or line
    // break the person left stays.
    let edited = textView.text ?? ""
    guard !Self.blank(edited) else {
      UIAccessibility.post(notification: .announcement, argument: "No text found")
      return
    }
    accepted = true
    onAccept(edited)
  }

  /// While the pad keeps the picture: nothing can be edited, used again or left by Back, so the
  /// text handed on is the text the picture goes with.
  func setSaving(_ on: Bool) {
    saving = on
    textView.isEditable = !on
    navigationItem.rightBarButtonItem?.isEnabled = !on && !Self.blank(textView.text)
    navigationItem.setHidesBackButton(on, animated: false)
    navigationController?.interactivePopGestureRecognizer?.isEnabled = !on
    if on {
      busy.startAnimating()
      UIAccessibility.post(notification: .announcement, argument: busy.accessibilityLabel)
    } else {
      busy.stopAnimating()
    }
  }

  /// The picture could not be kept: the screen stays, with the text and the ink, so Use text can
  /// be tried again.
  func keepFailed(_ error: Error) {
    accepted = false
    setSaving(false)
    let alert = UIAlertController(
      title: error.localizedDescription, message: nil, preferredStyle: .alert)
    alert.addAction(UIAlertAction(title: "OK", style: .default))
    present(alert, animated: true)
  }
}
