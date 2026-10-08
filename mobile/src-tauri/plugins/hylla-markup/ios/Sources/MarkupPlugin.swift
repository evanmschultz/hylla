import QuickLook
import Tauri
import UIKit

struct OpenArgs: Decodable {
  let path: String
  let saveDir: String
}

struct OpenAnswer: Encodable {
  /// How many copies the person saved while the viewer was open.
  let saved: Int
}

/// The file being shown and the folder its copies go to, together, so a save always knows where
/// its copy belongs whatever the plugin is doing by then.
final class PreviewItem: NSObject, QLPreviewItem {
  let previewItemURL: URL?
  let previewItemTitle: String?
  let saveDir: URL

  init(url: URL, saveDir: URL) {
    previewItemURL = url
    previewItemTitle = url.lastPathComponent
    self.saveDir = saveDir
  }
}

/// Apple's viewer, full screen, with its markup tools working on a copy (DL-577, DL-585). Each
/// copy the person saves is moved out of the viewer's temporary file into the caller's folder the
/// moment it is saved: the viewer may remove that file, and the app may be killed before the
/// viewer closes. A copy that cannot be kept is said to the app as an error, never dropped.
class MarkupPlugin: Plugin, QLPreviewControllerDataSource, QLPreviewControllerDelegate {
  private var item: PreviewItem?
  private var pending: Invoke?
  private var saved = 0
  private var failures: [String] = []
  /// Copies lost after the viewer closed, when no open was waiting to be told: said with the
  /// next open's answer.
  private var lateFailures: [String] = []

  @objc public func open(_ invoke: Invoke) throws {
    let args = try invoke.parseArgs(OpenArgs.self)
    let url = URL(fileURLWithPath: args.path)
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
      self.item = PreviewItem(
        url: url, saveDir: URL(fileURLWithPath: args.saveDir, isDirectory: true))
      self.pending = invoke
      self.saved = 0
      self.failures = self.lateFailures
      self.lateFailures = []
      let viewer = QLPreviewController()
      viewer.dataSource = self
      viewer.delegate = self
      viewer.modalPresentationStyle = .fullScreen
      var top = host
      while let shown = top.presentedViewController { top = shown }
      top.present(viewer, animated: true)
    }
  }

  func numberOfPreviewItems(in controller: QLPreviewController) -> Int {
    item == nil ? 0 : 1
  }

  func previewController(_ controller: QLPreviewController, previewItemAt index: Int)
    -> QLPreviewItem
  {
    item!
  }

  /// Every edit is a copy: the file from the card is never written (DL-577 item 3).
  func previewController(
    _ controller: QLPreviewController, editingModeFor previewItem: QLPreviewItem
  ) -> QLPreviewItemEditingMode {
    .createCopy
  }

  /// A copy that could not be kept, in words the person reads: with this open's answer while it
  /// is waiting, else with the next one's.
  private func lost(_ why: String) {
    if pending != nil {
      failures.append(why)
    } else {
      lateFailures.append(why)
    }
  }

  /// Named `<name>-markup.<ext>` from the type the viewer saved, which may differ from the
  /// original's (a `.jpg` comes back as `.jpeg`); a second save in one open is numbered.
  func previewController(
    _ controller: QLPreviewController, didSaveEditedCopyOf previewItem: QLPreviewItem,
    at modifiedContentsURL: URL
  ) {
    guard let shown = previewItem as? PreviewItem, let original = shown.previewItemURL else {
      lost("The viewer saved a marked copy of a file Hylla did not open, so it was not kept.")
      return
    }
    // Once the open has answered, the app may already have let this file's folder go, so a
    // copy written there now would be swept away unseen.
    guard pending != nil else {
      lost(
        "A marked copy of \(original.lastPathComponent) was saved after the viewer closed, so it was not kept. Open the file and mark it up again."
      )
      return
    }
    let dir = shown.saveDir
    let fm = FileManager.default
    let stem = original.deletingPathExtension().lastPathComponent + "-markup"
    let ext =
      modifiedContentsURL.pathExtension.isEmpty
      ? original.pathExtension : modifiedContentsURL.pathExtension
    let named = { (n: Int) -> URL in
      let base = n == 1 ? stem : "\(stem)-\(n)"
      return ext.isEmpty
        ? dir.appendingPathComponent(base) : dir.appendingPathComponent(base).appendingPathExtension(ext)
    }
    var n = 1
    while fm.fileExists(atPath: named(n).path) { n += 1 }
    let dest = named(n)
    // Written whole under a hidden name, then moved into place: a copy is never seen half written.
    let part = dir.appendingPathComponent(".\(dest.lastPathComponent).part")
    do {
      try fm.createDirectory(at: dir, withIntermediateDirectories: true)
      if fm.fileExists(atPath: part.path) { try fm.removeItem(at: part) }
      try fm.copyItem(at: modifiedContentsURL, to: part)
      try fm.moveItem(at: part, to: dest)
      saved += 1
    } catch {
      lost("Hylla could not keep a marked copy: \(error.localizedDescription)")
    }
  }

  func previewControllerDidDismiss(_ controller: QLPreviewController) {
    let invoke = pending
    let failed = failures
    let count = saved
    pending = nil
    item = nil
    failures = []
    if failed.isEmpty {
      invoke?.resolve(OpenAnswer(saved: count))
    } else {
      invoke?.reject(failed.joined(separator: " "))
    }
  }
}

@_cdecl("init_plugin_hylla_markup")
func initPlugin() -> Plugin {
  return MarkupPlugin()
}
