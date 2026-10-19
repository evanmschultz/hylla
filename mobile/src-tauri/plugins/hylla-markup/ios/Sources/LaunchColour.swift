import UIKit
import WebKit

/// The launch screen's colour (`LaunchBackground` in the app's asset catalog), light or dark as
/// the phone is.
let launchColourName = "LaunchBackground"

/// Holds the launch screen's colour behind the webview until the first page paints over it.
///
/// Until then the screen shows the webview and the view under it, which the webview's host
/// colours with the system background: plain white in light, plain black in dark, between the
/// launch screen and the first page. The asset's colour is dynamic, so it follows the phone's
/// appearance as the launch screen does. A missing colour is said in the log: the screen then
/// keeps the system's.
func holdLaunchColour(on webview: WKWebView) {
  guard let colour = UIColor(named: launchColourName) else {
    NSLog("[hylla] the app has no \(launchColourName) colour; launch shows the system background")
    return
  }
  webview.isOpaque = false
  webview.backgroundColor = colour
  webview.scrollView.backgroundColor = colour
  webview.superview?.backgroundColor = colour
  webview.window?.backgroundColor = colour
}
