// Apple push for the Hylla phone: asks the person once, registers this install with Apple, and
// hands the device token, the push host it belongs to, and the link a tapped push carried, to
// the Rust side. Nothing here decides what any of it means.

import Tauri
import UIKit
import UserNotifications
import WebKit

struct TapHandlerArgs: Decodable {
  let handler: Channel
}

struct Tap: Encodable {
  let link: String
}

enum PushEnvironmentError: Error, CustomStringConvertible {
  case unreadableProfile
  case noPushEntitlement(String?)

  var description: String {
    switch self {
    case .unreadableProfile:
      return "this build's provisioning profile could not be read, so its push host is unknown"
    case .noPushEntitlement(let found):
      return
        "this build is not signed for Apple push (aps-environment is \(found ?? "missing")); rebuild it signed with the Push Notifications capability"
    }
  }
}

/// The Apple push host this build's tokens belong to. A development-signed build carries its
/// profile and gets sandbox tokens; an App Store or TestFlight install carries none and gets
/// production ones. A token sent to the other host is refused, so this is read, never assumed.
func pushEnvironment() throws -> String {
  #if targetEnvironment(simulator)
    return "sandbox"
  #else
    guard let url = Bundle.main.url(forResource: "embedded", withExtension: "mobileprovision")
    else {
      return "production"
    }
    // The profile is a signed envelope around an XML property list, read out of it as text.
    guard let data = try? Data(contentsOf: url),
      let text = String(data: data, encoding: .isoLatin1),
      let start = text.range(of: "<?xml"),
      let end = text.range(of: "</plist>", range: start.upperBound..<text.endIndex),
      let plist = try? PropertyListSerialization.propertyList(
        from: Data(text[start.lowerBound..<end.upperBound].utf8), options: [], format: nil)
        as? [String: Any]
    else {
      throw PushEnvironmentError.unreadableProfile
    }
    let entitlements = plist["Entitlements"] as? [String: Any]
    let declared = entitlements?["aps-environment"] as? String
    switch declared {
    case "development": return "sandbox"
    case "production": return "production"
    default: throw PushEnvironmentError.noPushEntitlement(declared)
    }
  #endif
}

class HyllaPushPlugin: Plugin, UNUserNotificationCenterDelegate {
  /// The app delegate methods reach the plugin through this; an app has one.
  static weak var current: HyllaPushPlugin?

  /// Whether Apple's two token answers will reach this plugin; settled once, before launch.
  private let hooked: Bool

  /// Every field below is read and written on this queue only.
  private let state = DispatchQueue(label: "hylla-push")
  private var tapHandler: Channel?
  /// Taps that came before Rust was listening: a cold start from a push.
  private var unsentTaps: [String] = []
  /// Registrations waiting for Apple's answer, each with the host its token will belong to.
  private var waiting: [(Invoke, String)] = []

  override init() {
    // Tauri builds this plugin before UIKit starts the app: the app delegate's class exists but
    // no delegate is set yet, which is the one moment its class can gain methods UIKit will see.
    hooked = AppDelegateHook.install()
    super.init()
    HyllaPushPlugin.current = self
    Logger.info("hylla-push: app delegate hooked: \(hooked)")
    // Set before launch finishes, so the tap that launched the app still reaches it.
    let early = { UNUserNotificationCenter.current().delegate = self }
    if Thread.isMainThread {
      early()
    } else {
      DispatchQueue.main.async(execute: early)
    }
  }

  @objc func setTapHandler(_ invoke: Invoke) {
    let args: TapHandlerArgs
    do {
      args = try invoke.parseArgs(TapHandlerArgs.self)
    } catch {
      invoke.reject("the tap handler could not be read: \(error)")
      return
    }
    let held: [String] = state.sync {
      tapHandler = args.handler
      let held = unsentTaps
      unsentTaps = []
      return held
    }
    for link in held {
      send(link, to: args.handler)
    }
    invoke.resolve()
  }

  @objc func registerDevice(_ invoke: Invoke) {
    guard hooked else {
      invoke.reject(
        "the app delegate class \(AppDelegateHook.className) was not found before launch, so Apple's answer would never arrive",
        code: "unhooked")
      return
    }
    // Invokes arrive on Tauri's IPC queue; UIApplication is only touched on the main one.
    DispatchQueue.main.async { self.register(invoke) }
  }

  private func register(_ invoke: Invoke) {
    let environment: String
    do {
      environment = try pushEnvironment()
    } catch {
      invoke.reject("\(error)", code: "environment")
      return
    }
    UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound, .badge]) {
      granted, error in
      if let error = error {
        invoke.reject(
          "asking to show notifications failed: \(error.localizedDescription)", code: "ask")
        return
      }
      guard granted else {
        invoke.reject(
          "Notifications for Hylla are off. Turn them on in Settings > Notifications > Hylla.",
          code: "denied")
        return
      }
      self.state.sync { self.waiting.append((invoke, environment)) }
      DispatchQueue.main.async {
        Logger.info("hylla-push: asking Apple for a device token")
        UIApplication.shared.registerForRemoteNotifications()
      }
    }
  }

  func registered(_ token: Data) {
    // The token itself is never logged: it is what a push to this phone is addressed to.
    Logger.info("hylla-push: Apple gave a device token")
    let hex = token.map { String(format: "%02x", $0) }.joined()
    for (invoke, environment) in takeWaiting() {
      invoke.resolve(["token": hex, "environment": environment])
    }
  }

  func failed(_ error: Error) {
    Logger.error("hylla-push: Apple refused a device token: \(error.localizedDescription)")
    for (invoke, _) in takeWaiting() {
      invoke.reject(
        "Apple did not register this phone for push: \(error.localizedDescription)",
        code: "apple")
    }
  }

  private func takeWaiting() -> [(Invoke, String)] {
    state.sync {
      let all = waiting
      waiting = []
      return all
    }
  }

  private func send(_ link: String, to handler: Channel) {
    do {
      try handler.send(Tap(link: link))
    } catch {
      Logger.error("hylla-push: a tapped push could not be handed on: \(error)")
    }
  }

  func userNotificationCenter(
    _ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse,
    withCompletionHandler completionHandler: @escaping () -> Void
  ) {
    defer { completionHandler() }
    guard response.actionIdentifier == UNNotificationDefaultActionIdentifier,
      let link = response.notification.request.content.userInfo["link"] as? String
    else {
      return
    }
    let handler: Channel? = state.sync {
      if tapHandler == nil { unsentTaps.append(link) }
      return tapHandler
    }
    if let handler = handler {
      send(link, to: handler)
    }
  }

  /// A push that lands while Hylla is in front is still shown: it may be about a card not on
  /// screen.
  func userNotificationCenter(
    _ center: UNUserNotificationCenter, willPresent notification: UNNotification,
    withCompletionHandler completionHandler: @escaping (UNNotificationPresentationOptions) -> Void
  ) {
    completionHandler([.banner, .list, .sound])
  }
}

/// Apple hands the device token only to the app delegate, which belongs to the windowing layer,
/// so the two registration answers are added to that delegate's class here.
///
/// The delegate is never set again afterwards: `UIApplication.delegate` is `unowned(unsafe)`, and
/// setting it to nil releases the delegate UIKit made, leaving the app pointing at freed memory.
enum AppDelegateHook {
  typealias Registered = @convention(c) (AnyObject, Selector, UIApplication, Data) -> Void
  typealias Failed = @convention(c) (AnyObject, Selector, UIApplication, NSError) -> Void

  /// The class the windowing layer (tao) names to `UIApplicationMain`.
  static let className = "AppDelegate"

  /// Must run before `UIApplicationMain` sets the delegate: UIKit reads which optional methods a
  /// delegate answers when it is set, so a method added later may never be called.
  static func install() -> Bool {
    guard let cls = NSClassFromString(className),
      class_getInstanceMethod(
        cls, #selector(UIApplicationDelegate.application(_:didFinishLaunchingWithOptions:))) != nil
    else {
      return false
    }
    let registeredSel = #selector(
      UIApplicationDelegate.application(_:didRegisterForRemoteNotificationsWithDeviceToken:))
    let failedSel = #selector(
      UIApplicationDelegate.application(_:didFailToRegisterForRemoteNotificationsWithError:))

    // What the delegate already did with each answer, if anything, still runs first.
    let earlierRegistered = class_getInstanceMethod(cls, registeredSel).map {
      unsafeBitCast(method_getImplementation($0), to: Registered.self)
    }
    let earlierFailed = class_getInstanceMethod(cls, failedSel).map {
      unsafeBitCast(method_getImplementation($0), to: Failed.self)
    }

    let onRegistered: @convention(block) (AnyObject, UIApplication, Data) -> Void = {
      this, app, token in
      earlierRegistered?(this, registeredSel, app, token)
      HyllaPushPlugin.current?.registered(token)
    }
    let onFailed: @convention(block) (AnyObject, UIApplication, NSError) -> Void = {
      this, app, error in
      earlierFailed?(this, failedSel, app, error)
      HyllaPushPlugin.current?.failed(error)
    }
    put(cls, registeredSel, imp_implementationWithBlock(onRegistered))
    put(cls, failedSel, imp_implementationWithBlock(onFailed))
    return true
  }

  /// Added to the class itself, so a superclass's own method is never rewritten.
  private static func put(_ cls: AnyClass, _ sel: Selector, _ imp: IMP) {
    if !class_addMethod(cls, sel, imp, "v@:@@"), let method = class_getInstanceMethod(cls, sel) {
      method_setImplementation(method, imp)
    }
  }
}

@_cdecl("init_plugin_hylla_push")
func initPlugin() -> Plugin {
  return HyllaPushPlugin()
}
