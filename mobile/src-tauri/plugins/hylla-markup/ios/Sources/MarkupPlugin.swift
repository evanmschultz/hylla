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

final class PreviewItem: NSObject, QLPreviewItem {
  let previewItemURL: URL?
  let previewItemTitle: String?

  init(url: URL) {
    previewItemURL = url
    previewItemTitle = url.lastPathComponent
  }
}

/// Apple's viewer, full screen, with its markup tools working on a copy (DL-577, DL-585). Each
/// copy the person saves is moved out of the viewer's temporary file into the caller's folder the
/// moment it is saved: the viewer may remove that file, and the app may be killed before the
/// viewer closes.
class MarkupPlugin: Plugin, QLPreviewControllerDataSource, QLPreviewControllerDelegate {
  private var item: PreviewItem?
  private var pending: Invoke?
  private var saveDir: URL?
  private var saved = 0
  private var failures: [String] = []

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
      self.item = PreviewItem(url: url)
      self.pending = invoke
      self.saveDir = URL(fileURLWithPath: args.saveDir, isDirectory: true)
      self.saved = 0
      self.failures = []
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

  /// Named `<name>-markup.<ext>` from the type the viewer saved, which may differ from the
  /// original's (a `.jpg` comes back as `.jpeg`); a second save in one open is numbered.
  func previewController(
    _ controller: QLPreviewController, didSaveEditedCopyOf previewItem: QLPreviewItem,
    at modifiedContentsURL: URL
  ) {
    guard let original = item?.previewItemURL, let dir = saveDir else { return }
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
      failures.append(error.localizedDescription)
    }
  }

  func previewControllerDidDismiss(_ controller: QLPreviewController) {
    let invoke = pending
    let failed = failures
    let count = saved
    pending = nil
    item = nil
    saveDir = nil
    if failed.isEmpty {
      invoke?.resolve(OpenAnswer(saved: count))
    } else {
      invoke?.reject("Hylla could not keep a marked copy: \(failed.joined(separator: "; "))")
    }
  }
}

@_cdecl("init_plugin_hylla_markup")
func initPlugin() -> Plugin {
  return MarkupPlugin()
}
