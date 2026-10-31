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

  func testReturningToInkDoesNotAcceptText() {
    var accepted = false
    let pad = UIViewController()
    let navigation = UINavigationController(rootViewController: pad)
    let review = InkReviewScreen(text: "Read this") { _ in accepted = true }
    navigation.pushViewController(review, animated: false)
    review.loadViewIfNeeded()
    navigation.popViewController(animated: false)
    XCTAssertTrue(navigation.topViewController === pad)
    XCTAssertFalse(accepted)
  }
}
