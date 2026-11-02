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
      keepInk: false, saveDir: FileManager.default.temporaryDirectory, languages: ["en-US"])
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
