import PencilKit
import UIKit
import XCTest

@testable import tauri_plugin_hylla_markup

@MainActor
final class InkReviewTests: XCTestCase {
  func testRecognizedTextIsEditableAndDoesNotFinishUntilAccepted() throws {
    var accepted: String?
    let review = InkReviewScreen(text: "Read this") { accepted = $0 }
    review.loadViewIfNeeded()
    let text = try XCTUnwrap(review.view.subviews.compactMap { $0 as? UITextView }.first)
    XCTAssertTrue(text.isEditable)
    XCTAssertEqual(text.text, "Read this")
    XCTAssertEqual(text.accessibilityLabel, "Converted text")
    XCTAssertNil(accepted)

    text.text = "Corrected text"
    let accept = try XCTUnwrap(review.navigationItem.rightBarButtonItem)
    XCTAssertEqual(accept.title, "Use text")
    _ = review.perform(try XCTUnwrap(accept.action), with: accept)
    XCTAssertEqual(accepted, "Corrected text")
  }

  func testEmptyCorrectionCannotAcceptOrDiscardTheInk() throws {
    var accepted = false
    let review = InkReviewScreen(text: "Read this") { _ in accepted = true }
    review.loadViewIfNeeded()
    let text = try XCTUnwrap(review.view.subviews.compactMap { $0 as? UITextView }.first)
    text.text = "  \n"
    let accept = try XCTUnwrap(review.navigationItem.rightBarButtonItem)
    _ = review.perform(try XCTUnwrap(accept.action), with: accept)
    XCTAssertFalse(accepted)
  }

  func testReturningToInkDoesNotAcceptText() throws {
    var accepted = false
    let pad = InkPadScreen(
      keepInk: false, takesFiles: true, saveDir: FileManager.default.temporaryDirectory,
      languages: ["en-US"])
    let navigation = UINavigationController(rootViewController: pad)
    // In a window, because only a visible pad gets the appearance calls that could disturb its ink.
    let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 1024, height: 768))
    window.rootViewController = navigation
    window.isHidden = false
    settle()

    try canvas(of: pad).drawing = PKDrawing(strokes: [stroke()])
    let drawn = try canvas(of: pad).drawing
    XCTAssertEqual(drawn.strokes.count, 1, "setup: the canvas took the stroke")

    let review = InkReviewScreen(text: "Read this") { _ in accepted = true }
    navigation.pushViewController(review, animated: false)
    settle()
    XCTAssertTrue(navigation.topViewController === review, "setup: the review screen is showing")
    navigation.popViewController(animated: false)
    settle()
    XCTAssertTrue(navigation.topViewController === pad, "setup: the pad is back")

    XCTAssertEqual(try canvas(of: pad).drawing, drawn, "the ink is still on the pad's canvas")
    XCTAssertFalse(accepted)
  }

  func testKeepSwitchIsNotOfferedWhenTheBoxTakesNoFiles() {
    let saveDir = FileManager.default.temporaryDirectory
    // The control: the same search finds the switch on a box that takes files.
    let takesFiles = InkPadScreen(
      keepInk: true, takesFiles: true, saveDir: saveDir, languages: ["en-US"])
    takesFiles.loadViewIfNeeded()
    XCTAssertEqual(keepSwitches(on: takesFiles).count, 1, "setup: the search can see the switch")

    // Keep is declared on, so a pad that only copied the declaration would still offer it.
    let noFiles = InkPadScreen(
      keepInk: true, takesFiles: false, saveDir: saveDir, languages: ["en-US"])
    noFiles.loadViewIfNeeded()
    XCTAssertEqual(keepSwitches(on: noFiles).count, 0, "a box that takes no files offers no keep")
    XCTAssertEqual(noFiles.navigationItem.rightBarButtonItems?.map { $0.title }, ["Convert"])
  }

  // MARK: Convert, the check step, and Use text, on a pad shown as the app shows it

  func testConvertShowsTheCheckStepAndFinishesOnlyOnUseText() throws {
    let saveDir = freshDir()
    let (pad, host, window, finished) = try showPad(
      keepInk: true, takesFiles: true, saveDir: saveDir)
    defer { window.isHidden = true }

    try convert(pad)
    let review = try checkStep(of: pad)
    XCTAssertTrue(finished.results.isEmpty, "Convert alone finishes nothing")
    XCTAssertEqual(pictures(in: saveDir), [], "no picture is kept before the text is used")

    try use(review, text: "Corrected text")
    wait("the pad finishes") { !finished.results.isEmpty }
    // Kills: close() calling `finish?(result)` without the dismiss, which still finishes but
    // leaves the pad over the app.
    wait("the pad leaves the screen") { host.presentedViewController == nil }
    XCTAssertEqual(finished.results.count, 1)
    let written = try XCTUnwrap(try finished.results.first?.get())
    XCTAssertEqual(written.text, "Corrected text")
    let kept = pictures(in: saveDir)
    XCTAssertEqual(kept.count, 1, "one picture, kept on Use text")
    XCTAssertEqual(written.inkPath, kept.first.map { saveDir.appendingPathComponent($0).path })
  }

  func testWithoutAKeepUseTextKeepsNoPicture() throws {
    // Keep off on a box that takes files, and keep asked for on a box that takes none.
    for (keepInk, takesFiles) in [(false, true), (true, false)] {
      let saveDir = freshDir()
      let (pad, _, window, finished) = try showPad(
        keepInk: keepInk, takesFiles: takesFiles, saveDir: saveDir)
      defer { window.isHidden = true }

      try convert(pad)
      try use(checkStep(of: pad), text: "Read this")
      wait("the pad finishes") { !finished.results.isEmpty }
      let written = try XCTUnwrap(try finished.results.first?.get())
      XCTAssertEqual(written.text, "Read this")
      XCTAssertNil(written.inkPath, "keepInk \(keepInk), takesFiles \(takesFiles)")
      XCTAssertEqual(pictures(in: saveDir), [], "keepInk \(keepInk), takesFiles \(takesFiles)")
    }
  }

  func testGoingBackAfterConvertFinishesNothingAndKeepsTheInk() throws {
    let saveDir = freshDir()
    let (pad, _, window, finished) = try showPad(keepInk: true, takesFiles: true, saveDir: saveDir)
    defer { window.isHidden = true }
    let drawn = try canvas(of: pad).drawing

    try convert(pad)
    _ = try checkStep(of: pad)
    let navigation = try XCTUnwrap(pad.navigationController)
    navigation.popViewController(animated: false)
    wait("the pad is back") { navigation.topViewController === pad }
    settle()

    XCTAssertTrue(finished.results.isEmpty, "going back hands on nothing")
    XCTAssertEqual(try canvas(of: pad).drawing, drawn, "the ink is as it was left")
    XCTAssertEqual(pictures(in: saveDir), [], "and no picture was kept")
  }

  func testAnEmptyCorrectionLeavesTheCheckStepAndTheInk() throws {
    let saveDir = freshDir()
    let (pad, _, window, finished) = try showPad(keepInk: true, takesFiles: true, saveDir: saveDir)
    defer { window.isHidden = true }
    let drawn = try canvas(of: pad).drawing

    try convert(pad)
    let review = try checkStep(of: pad)
    try use(review, text: "  \n")
    settle()

    XCTAssertTrue(pad.navigationController?.topViewController === review, "the check step stays")
    XCTAssertTrue(finished.results.isEmpty, "an empty correction hands on nothing")
    XCTAssertEqual(try canvas(of: pad).drawing, drawn, "the ink stays")
    XCTAssertEqual(pictures(in: saveDir), [])
  }

  func testAFailedKeepLeavesTheCheckStepOpenAndUseTextCanBeTriedAgain() throws {
    let saveDir = freshDir()
    // A file where the folder should be, so the keep cannot make its folder.
    XCTAssertTrue(
      FileManager.default.createFile(atPath: saveDir.path, contents: Data()),
      "setup: a file blocks the folder")
    defer { try? FileManager.default.removeItem(at: saveDir) }
    let (pad, host, window, finished) = try showPad(
      keepInk: true, takesFiles: true, saveDir: saveDir)
    defer { window.isHidden = true }
    let drawn = try canvas(of: pad).drawing

    try convert(pad)
    let review = try checkStep(of: pad)
    try use(review, text: "Read this")
    wait("the failure is shown") {
      (review.presentedViewController as? UIAlertController)?.isBeingPresented == false
    }
    let alert = try XCTUnwrap(review.presentedViewController as? UIAlertController)
    // Kills: keepFailed titling the alert with anything but the keep's own message (a fixed
    // title, or `String(describing: error)`), so the person would not learn why it failed.
    XCTAssertTrue(
      alert.title?.hasPrefix("Hylla could not keep the handwriting: ") == true,
      "the alert says why the keep failed: \(alert.title ?? "nil")")
    // Kills: keepFailed adding no action, or a differently named one; an alert with no action
    // cannot be closed by the person.
    XCTAssertEqual(alert.actions.map { $0.title }, ["OK"])
    XCTAssertTrue(pad.navigationController?.topViewController === review, "the check step stays")
    XCTAssertTrue(finished.results.isEmpty, "a failed keep hands on nothing")
    XCTAssertEqual(try canvas(of: pad).drawing, drawn, "the ink stays")

    try FileManager.default.removeItem(at: saveDir)
    try use(review, text: "Read this")
    wait("the pad finishes") { !finished.results.isEmpty }
    // Kills: deleting the alert dismissal at the top of useTapped. The alert is still up, so the
    // pad's close dismisses only the alert; it still finishes, but the pad stays on screen.
    wait("the pad leaves the screen") { host.presentedViewController == nil }
    XCTAssertEqual(finished.results.count, 1)
    let written = try XCTUnwrap(try finished.results.first?.get())
    XCTAssertEqual(written.text, "Read this")
    XCTAssertNotNil(written.inkPath, "the second try keeps the picture")
    XCTAssertEqual(pictures(in: saveDir).count, 1)
  }

  func testUseTextTappedTwiceFinishesOnceAndKeepsOnePicture() throws {
    let saveDir = freshDir()
    let (pad, host, window, finished) = try showPad(
      keepInk: true, takesFiles: true, saveDir: saveDir)
    defer { window.isHidden = true }

    try convert(pad)
    let review = try checkStep(of: pad)
    // Two taps before the keep has come back, as a quick double tap would give.
    try use(review, text: "Read this")
    try use(review, text: "Read this")
    wait("the pad finishes") { !finished.results.isEmpty }
    wait("the pad leaves the screen") { host.presentedViewController == nil }
    settle()

    // Kills: dropping both `!accepted` and `!saving` from useTapped's guard. The second tap then
    // keeps a second picture and closes a second time.
    XCTAssertEqual(finished.results.count, 1, "one finish")
    XCTAssertLessThanOrEqual(pictures(in: saveDir).count, 1, "at most one picture is kept")
    XCTAssertEqual(pictures(in: saveDir).count, 1, "and keep was on, so exactly one")
  }

  func testTheCheckStepHandsTheTextOnOnceAndNotWhileSaving() throws {
    var handed: [String] = []
    let review = InkReviewScreen(text: "Read this") { handed.append($0) }
    review.loadViewIfNeeded()
    let use = try XCTUnwrap(review.navigationItem.rightBarButtonItem)
    let action = try XCTUnwrap(use.action)

    review.setSaving(true)
    _ = review.perform(action, with: use)
    // Kills: dropping `!saving` from useTapped's guard (an assistive action reaches a disabled
    // button, so the disabled state alone does not stop it).
    XCTAssertEqual(handed, [], "nothing is handed on while the picture is being kept")

    review.setSaving(false)
    _ = review.perform(action, with: use)
    _ = review.perform(action, with: use)
    // Kills: dropping `!accepted` from useTapped's guard. With no picture to keep, the pad never
    // calls setSaving, so only `accepted` stops a second hand-on.
    XCTAssertEqual(handed, ["Read this"], "Use text hands the text on once")
  }

  // MARK: the plugin's arguments

  func testInkWriteArgsRequireTakesFiles() throws {
    // Tauri's `Invoke.parseArgs` is a plain JSONDecoder over the call's JSON.
    let decoder = JSONDecoder()
    XCTAssertThrowsError(
      try decoder.decode(InkWriteArgs.self, from: Data(#"{"keepInk":true,"saveDir":"/x"}"#.utf8)),
      "a call that does not say whether the box takes files is refused")
    for takes in [false, true] {
      // The shape Rust's `pad_args` sends.
      let json = #"{"keepInk":true,"takesFiles":\#(takes),"saveDir":"/x"}"#
      let args = try decoder.decode(InkWriteArgs.self, from: Data(json.utf8))
      XCTAssertEqual(args.takesFiles, takes)
      let pad = args.pad(languages: ["en-US"])
      pad.loadViewIfNeeded()
      XCTAssertEqual(keepSwitches(on: pad).count, takes ? 1 : 0, "takesFiles \(takes) reaches the pad")
    }
  }

  // MARK: the check step itself

  func testReviewSuppressesScribble() throws {
    let review = InkReviewScreen(text: "Read this") { _ in }
    review.loadViewIfNeeded()
    let text = try XCTUnwrap(review.view.subviews.compactMap { $0 as? UITextView }.first)
    let scribbles = text.interactions.compactMap { $0 as? UIScribbleInteraction }
    XCTAssertTrue(
      scribbles.contains { $0.delegate?.scribbleInteraction?($0, shouldBeginAt: .zero) == false },
      "a Scribble interaction refuses to begin on the text")
  }

  func testReviewTextFollowsDynamicType() throws {
    let review = InkReviewScreen(text: "Read this") { _ in }
    review.loadViewIfNeeded()
    let text = try XCTUnwrap(review.view.subviews.compactMap { $0 as? UITextView }.first)
    XCTAssertTrue(text.adjustsFontForContentSizeCategory)
    XCTAssertEqual(
      text.font?.fontDescriptor.object(forKey: .textStyle) as? String,
      UIFont.TextStyle.body.rawValue)
  }

  func testUseTextIsDisabledWhileTheCorrectionIsEmpty() throws {
    let review = InkReviewScreen(text: "Read this") { _ in }
    review.loadViewIfNeeded()
    let text = try XCTUnwrap(review.view.subviews.compactMap { $0 as? UITextView }.first)
    let use = try XCTUnwrap(review.navigationItem.rightBarButtonItem)
    XCTAssertTrue(use.isEnabled, "setup: read text can be used")

    text.text = " \n"
    review.textViewDidChange(text)
    XCTAssertFalse(use.isEnabled)

    text.text = "Back again"
    review.textViewDidChange(text)
    XCTAssertTrue(use.isEnabled)
  }

  // MARK: helpers

  /// Every result the pad finished with, in order.
  private final class Finished {
    var results: [Result<InkWritten, InkFailure>] = []
  }

  /// The pad as the app shows it, in bars presented over a host in a window, so its close really
  /// dismisses; with one stroke on it, and a reader standing in for Vision at Apple's boundary.
  /// The host is returned so a test can see the pad really leave the screen.
  private func showPad(keepInk: Bool, takesFiles: Bool, saveDir: URL) throws
    -> (InkPadScreen, UIViewController, UIWindow, Finished)
  {
    let finished = Finished()
    let pad = InkPadScreen(
      keepInk: keepInk, takesFiles: takesFiles, saveDir: saveDir, languages: ["en-US"],
      read: { _, _ in "Read this" })
    pad.onFinish = { finished.results.append($0) }
    let host = UIViewController()
    let window = try sceneWindow()
    window.rootViewController = host
    window.makeKeyAndVisible()
    settle()
    presentInBars(pad, over: host)
    wait("the pad is shown") {
      pad.view.window != nil && host.presentedViewController?.isBeingPresented == false
    }
    try canvas(of: pad).drawing = PKDrawing(strokes: [stroke()])
    XCTAssertEqual(try canvas(of: pad).drawing.strokes.count, 1, "setup: the canvas took the stroke")
    return (pad, host, window, finished)
  }

  /// A window in the test process's own window scene. A window made with `init(frame:)` belongs
  /// to no scene, and the pad's animated present does not finish in it. The test bundle has no
  /// host app, but the iPad simulator still connects a foreground scene to xctest. Without one,
  /// these tests cannot see a real present or dismiss, so they fail rather than pass on a
  /// weaker path.
  private func sceneWindow() throws -> UIWindow {
    let scenes = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
    let scene = try XCTUnwrap(
      scenes.first { $0.activationState == .foregroundActive } ?? scenes.first,
      "no window scene in the test process, so the pad cannot be presented and dismissed here")
    return UIWindow(windowScene: scene)
  }

  private func convert(_ pad: InkPadScreen) throws {
    let item = try XCTUnwrap(
      pad.navigationItem.rightBarButtonItems?.first { $0.title == "Convert" })
    _ = pad.perform(try XCTUnwrap(item.action), with: item)
  }

  /// The check step on top of the pad, once its push has finished.
  private func checkStep(of pad: InkPadScreen) throws -> InkReviewScreen {
    wait("the check step shows") {
      pad.navigationController?.topViewController is InkReviewScreen
        && pad.navigationController?.transitionCoordinator == nil
    }
    return try XCTUnwrap(pad.navigationController?.topViewController as? InkReviewScreen)
  }

  /// Puts `text` in the check step's box, as a correction would, and chooses Use text.
  private func use(_ review: InkReviewScreen, text: String) throws {
    let box = try XCTUnwrap(review.view.subviews.compactMap { $0 as? UITextView }.first)
    box.text = text
    let item = try XCTUnwrap(review.navigationItem.rightBarButtonItem)
    _ = review.perform(try XCTUnwrap(item.action), with: item)
  }

  private func freshDir() -> URL {
    FileManager.default.temporaryDirectory
      .appendingPathComponent("ink-review-\(UUID().uuidString)", isDirectory: true)
  }

  /// The kept pictures in `dir`: a hidden part file is never one.
  private func pictures(in dir: URL) -> [String] {
    let names = (try? FileManager.default.contentsOfDirectory(atPath: dir.path)) ?? []
    return names.filter { $0.hasPrefix("ink-") && $0.hasSuffix(".png") }.sorted()
  }

  /// Runs the main loop, so work the pad sends back to the main queue lands, until `done` or a
  /// bounded timeout.
  private func wait(_ what: String, timeout: TimeInterval = 5, until done: () -> Bool) {
    let deadline = Date().addingTimeInterval(timeout)
    while !done() && Date() < deadline {
      RunLoop.main.run(until: Date().addingTimeInterval(0.02))
    }
    XCTAssertTrue(done(), "timed out waiting: \(what)")
  }

  /// Lets a non-animated navigation change finish, with its appearance calls.
  private func settle() {
    RunLoop.main.run(until: Date().addingTimeInterval(0.1))
  }

  /// Looked up each time, so a pad that replaced its canvas is not read through the old one.
  private func canvas(of pad: InkPadScreen) throws -> PKCanvasView {
    try XCTUnwrap(pad.view.subviews.compactMap { $0 as? PKCanvasView }.first)
  }

  private func keepSwitches(on pad: InkPadScreen) -> [UISwitch] {
    func switches(in view: UIView) -> [UISwitch] {
      [view as? UISwitch].compactMap { $0 } + view.subviews.flatMap(switches(in:))
    }
    return (pad.navigationItem.rightBarButtonItems ?? []).compactMap { $0.customView }
      .flatMap(switches(in:))
  }

  private func stroke() -> PKStroke {
    let points = (0...20).map { i in
      PKStrokePoint(
        location: CGPoint(x: 10 + CGFloat(i) * 5, y: 40), timeOffset: Double(i) * 0.01,
        size: CGSize(width: 6, height: 6), opacity: 1, force: 1, azimuth: 0, altitude: .pi / 2)
    }
    return PKStroke(
      ink: PKInk(.pen, color: .black),
      path: PKStrokePath(controlPoints: points, creationDate: Date()))
  }
}
