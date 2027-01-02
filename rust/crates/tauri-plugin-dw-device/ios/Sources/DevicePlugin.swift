import LocalAuthentication
import SafariServices
import SwiftRs
import Tauri
import UIKit
import UIKit.UIGestureRecognizerSubclass
import UserNotifications
import WebKit

struct PingArgs: Decodable {
  var value: String?
}

struct BarArgs: Decodable {
  /// "light": light icons (a dark app); "dark": dark icons.
  var style: String
}

struct ShortcutArg: Decodable {
  let id: String
  let title: String
  let url: String
}

struct ShortcutsArgs: Decodable {
  let shortcuts: [ShortcutArg]
}

struct ThemeArgs: Decodable {
  /// "light", "dark" or "system".
  var theme: String
}

struct SecureArgs: Decodable {
  var on: Bool
}

struct OpenInAppArgs: Decodable {
  var url: String
}

struct ExitReport: Encodable {
  let text: String
}

struct ShareArgs: Decodable {
  var title: String?
  var text: String?
  var url: String?
  /// A file in the app's caches `share/` directory (src/lib.rs writes it).
  var path: String?
  var mimeType: String?
  /// A plaintext key export: only ways to save or send the file.
  var holdsKeys: Bool?
}

/// DashPay's iOS shims (src/lib.rs). android/src/main/java/DevicePlugin.kt has the same methods.
class DevicePlugin: Plugin, UIGestureRecognizerDelegate, WKScriptMessageHandler {
  private var secure = false
  private var cover: UIView?
  /// Presence.swift: whether the app is in the background, the brightness asked for and the one it
  /// replaced, the system Paste button and its target, and a location fix under way.
  var away = false
  /// The last presence sent: "front", "covered" or "away".
  var presence = "front"
  var brightWanted = false
  var savedBrightness: CGFloat?
  /// Presence.swift: a long catch-up wants the screen on, and Low Power Mode is followed.
  var awakeWanted = false
  var screenKept = ScreenKept(on: false, change: 0)
  var lowPowerWatched = false
  var pasteControl: UIView?
  var pasteTarget: PasteTarget?
  /// The look the current Paste control was made with.
  var pasteLook: String?
  var locating: LocateOnce?
  weak var hostWebView: WKWebView?
  /// Cover.swift: the switcher cover, a count that ignores stale lifts, the cover the last `front`
  /// came back to, and a lift asked for while the app was still coming back from the background.
  var snapshotCover: UIView?
  var coverGeneration = 0
  var frontGeneration = 0
  var awayMarkedGeneration = -1
  var uncoverWhenActive = false
  /// Browsing.swift: the in-app browser while it is up.
  weak var browser: SFSafariViewController?
  /// Scanner.swift: the native live QR scanner while ScanScreen is open.
  var scanner: NativeScanner?
  #if DEBUG
    /// Presence.swift: a `front` held back by `DW_DEBUG_FRONT_DELAY_MS`.
    var heldFront: DispatchWorkItem?
  #endif

  override func load(webview: WKWebView) {
    // The window's own background shows until the page paints: no white flash.
    webview.isOpaque = false
    webview.backgroundColor = .clear
    webview.scrollView.backgroundColor = .clear
    // The web view reports env(safe-area-inset-*) itself (viewport-fit=cover): no CSS variables.
    webview.scrollView.contentInsetAdjustmentBehavior = .never
    let center = NotificationCenter.default
    // Covered as soon as the app starts to leave (the app switcher's snapshot comes after
    // willResignActive, when applicationState may still read `.active`), uncovered when active.
    center.addObserver(
      self, selector: #selector(resigning), name: UIApplication.willResignActiveNotification,
      object: nil)
    center.addObserver(
      self, selector: #selector(resigning), name: UIApplication.didEnterBackgroundNotification,
      object: nil)
    center.addObserver(
      self, selector: #selector(becameActive), name: UIApplication.didBecomeActiveNotification,
      object: nil)
    center.addObserver(
      self, selector: #selector(capturedChanged), name: UIScreen.capturedDidChangeNotification,
      object: nil)
    hostWebView = webview
    coverLaunch()
    followPresence()
    followSnapshots()
    DispatchQueue.main.async { self.checkKeyboardRefusal() }
    followKeyboard(webview)
    installBackSwipe(webview)
    FormAccessory.hide(in: webview)
    // A drag on the page closes the keyboard, as a native form's does (the bar's ✓ is gone).
    webview.scrollView.keyboardDismissMode = .interactive
    WebKitBackups.exclude()
    center.addObserver(
      self, selector: #selector(excludeWebKitFromBackups),
      name: UIApplication.willEnterForegroundNotification, object: nil)
  }

  @objc private func excludeWebKitFromBackups() { WebKitBackups.exclude() }

  // MARK: launch cover

  /// The launch screen stays up, as the system's copy of LaunchScreen.storyboard, until the renderer
  /// has drawn its first frame worth showing (`launchDone`, from dw-app's `startup_mark("ready")`):
  /// the web view's own loading frames are never seen, and the launch screen fades into the lock
  /// screen or Home. If the renderer never says so, it goes after `launchCoverLimit`.
  private var launchCover: UIView?
  private static let launchCoverLimit: TimeInterval = 8

  private func coverLaunch() {
    DispatchQueue.main.async {
      guard self.launchCover == nil, let window = self.window(),
        let cover = UIStoryboard(name: "LaunchScreen", bundle: nil).instantiateInitialViewController()?.view
      else { return }
      cover.frame = window.bounds
      cover.autoresizingMask = [.flexibleWidth, .flexibleHeight]
      window.addSubview(cover)
      self.launchCover = cover
      DispatchQueue.main.asyncAfter(deadline: .now() + Self.launchCoverLimit) { self.uncoverLaunch() }
    }
  }

  private func uncoverLaunch() {
    guard let cover = launchCover else { return }
    launchCover = nil
    UIView.animate(
      withDuration: 0.18, delay: 0, options: .curveEaseOut, animations: { cover.alpha = 0 },
      completion: { _ in cover.removeFromSuperview() })
  }

  /// The renderer's first frame worth showing is on screen.
  @objc public func launchDone(_ invoke: Invoke) {
    DispatchQueue.main.async {
      self.markCaptured()
      self.uncoverLaunch()
      self.takeKeys()
      invoke.resolve()
    }
  }

  // MARK: back swipe

  /// A swipe in from the left edge goes back, the page following the finger as in a navigation
  /// controller. The renderer keeps one history entry while it can go back (`installSystemBack` in
  /// app/navigation.ts), so `canGoBack` says whether there is anything to go back to, and
  /// `history.back()` runs the renderer's own back. WebKit's own swipe stays off: it skips entries a
  /// script pushed outside a tap, which the guard entry often is. As on iOS, a tab's root has no
  /// back swipe: the renderer marks what back would do (`data-back` on <html>), and a swipe that
  /// would only switch to the Home tab does nothing.
  ///
  /// The previous page is not in the web view while the current one is, so the plugin keeps
  /// pictures of the pages under it, as a browser keeps its history: the renderer names the page
  /// that is up as it changes (`dwPage`, `pageMark` in app/navigation.ts), and every touch takes a
  /// snapshot of the page as it is. When the page then changes, that snapshot is the page left; a
  /// page seen before is a step back, and what came after it goes. The swipe moves a snapshot of
  /// the current page off a dimmed, slightly offset picture of the page before it, as UIKit does;
  /// on release the renderer goes back underneath, and the pictures go once it has drawn. A page
  /// left without a touch (a link) has no picture: the canvas colour stands in.
  private weak var swipedWebView: WKWebView?
  private var swipePage: UIView?
  private var swipeBackdrop: UIView?
  private var swipeUnder: UIView?
  private var swipeDim: UIView?
  private var swipeRefused = false
  private static let swipeEdge: CGFloat = 24
  /// How far left the page under starts, as a share of the width (UIKit's parallax).
  private static let underParallax: CGFloat = 0.3

  private struct Visit {
    let page: String
    var picture: UIView?
  }
  /// The pages up so far, oldest first, the current one last; empty while a screen (the lock
  /// screen) covers them.
  private var visits: [Visit] = []
  /// The page at the last touch, and its picture then.
  private var lastTouch: Visit?

  private func installBackSwipe(_ webview: WKWebView) {
    swipedWebView = webview
    let pan = UIPanGestureRecognizer(target: self, action: #selector(backSwipe(_:)))
    // It only watches until it starts: the page gets every other touch.
    pan.cancelsTouchesInView = false
    pan.delaysTouchesEnded = false
    pan.delegate = self
    let watcher = TouchWatcher { [weak self] in self?.touched() }
    watcher.delegate = self
    webview.configuration.userContentController.add(self, name: "dwPage")
    DispatchQueue.main.async {
      let host = webview.superview ?? webview
      host.addGestureRecognizer(pan)
      host.addGestureRecognizer(watcher)
    }
  }

  /// A finger came down: a picture of the page as it is, before the touch changes anything.
  private func touched() {
    guard let webview = swipedWebView, swipePage == nil, let page = visits.last?.page,
      let picture = webview.snapshotView(afterScreenUpdates: false)
    else { return }
    lastTouch = Visit(page: page, picture: picture)
  }

  /// Another page is up: the last touch's picture is the page left, if it was taken there. A page
  /// already visited is a step back to it; any other is a step forward. A covering screen hides the
  /// pages and may change them: they go, and its own picture never passes for a page under.
  func userContentController(_ controller: WKUserContentController, didReceive message: WKScriptMessage) {
    guard message.name == "dwPage", let page = message.body as? String else { return }
    if page == "covered" {
      visits.removeAll()
      lastTouch = nil
      return
    }
    if let touch = lastTouch, touch.page == visits.last?.page {
      visits[visits.count - 1].picture = touch.picture
    }
    lastTouch = nil
    if let at = visits.lastIndex(where: { $0.page == page }) {
      visits.removeSubrange((at + 1)...)
    } else {
      visits.append(Visit(page: page, picture: nil))
      if visits.count > 10 { visits.removeFirst() }
    }
  }

  func gestureRecognizerShouldBegin(_ recognizer: UIGestureRecognizer) -> Bool {
    if recognizer is TouchWatcher { return true }
    // One swipe at a time: the last one's pictures are still settling.
    guard swipePage == nil, swipeBackdrop == nil,
      let pan = recognizer as? UIPanGestureRecognizer, let view = pan.view,
      let webview = swipedWebView, webview.canGoBack
    else { return false }
    let start = pan.location(in: view).x - pan.translation(in: view).x
    let velocity = pan.velocity(in: view)
    return start <= Self.swipeEdge && velocity.x > abs(velocity.y)
  }

  func gestureRecognizer(
    _ recognizer: UIGestureRecognizer,
    shouldRecognizeSimultaneouslyWith other: UIGestureRecognizer
  ) -> Bool { true }

  private func clearSwipe(animated: Bool) {
    let views = [swipePage, swipeBackdrop]
    swipePage = nil
    swipeBackdrop = nil
    swipeUnder = nil
    swipeDim = nil
    guard animated else { return views.forEach { $0?.removeFromSuperview() } }
    UIView.animate(
      withDuration: 0.12, animations: { views.forEach { $0?.alpha = 0 } },
      completion: { _ in views.forEach { $0?.removeFromSuperview() } })
  }

  /// Runs `done` once the renderer has drawn two frames (its back is on screen), or after a limit.
  private func afterRendererDraws(_ webview: WKWebView, _ done: @escaping () -> Void) {
    var called = false
    let once = {
      if called { return }
      called = true
      done()
    }
    DispatchQueue.main.asyncAfter(deadline: .now() + 0.6, execute: once)
    webview.callAsyncJavaScript(
      "await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));",
      arguments: [:], in: nil, in: .page
    ) { _ in DispatchQueue.main.async(execute: once) }
  }

  @objc private func backSwipe(_ pan: UIPanGestureRecognizer) {
    guard let webview = swipedWebView, let host = webview.superview else { return }
    let width = max(webview.bounds.width, 1)
    let moved = max(0, pan.translation(in: host).x)
    let progress = min(1, moved / width)
    if pan.state == .began { swipeRefused = false }
    if swipeRefused { return }
    switch pan.state {
    case .began:
      webview.evaluateJavaScript("document.documentElement.dataset.back ?? ''") { [weak self] value, _ in
        guard let self, (value as? String) == "tab" else { return }
        // Only a tab switch: drop the slide without going back.
        self.swipeRefused = true
        let page = self.swipePage
        UIView.animate(
          withDuration: 0.15, animations: { page?.transform = .identity },
          completion: { _ in self.clearSwipe(animated: false) })
      }
      guard let page = webview.snapshotView(afterScreenUpdates: false) else { return }
      let backdrop = UIView(frame: webview.frame)
      backdrop.backgroundColor = UIColor(named: "LaunchBackground") ?? .systemBackground
      backdrop.clipsToBounds = true
      if visits.count > 1, let under = visits[visits.count - 2].picture {
        under.frame = backdrop.bounds
        under.transform = CGAffineTransform(translationX: -width * Self.underParallax, y: 0)
        backdrop.addSubview(under)
        swipeUnder = under
      }
      let dim = UIView(frame: backdrop.bounds)
      dim.backgroundColor = UIColor.black.withAlphaComponent(0.12)
      backdrop.addSubview(dim)
      swipeDim = dim
      page.frame = webview.frame
      page.layer.shadowColor = UIColor.black.cgColor
      page.layer.shadowOpacity = 0.25
      page.layer.shadowRadius = 8
      page.layer.shadowOffset = CGSize(width: -2, height: 0)
      host.addSubview(backdrop)
      host.addSubview(page)
      swipeBackdrop = backdrop
      swipePage = page
    case .changed:
      swipePage?.transform = CGAffineTransform(translationX: moved, y: 0)
      swipeUnder?.transform = CGAffineTransform(
        translationX: -width * Self.underParallax * (1 - progress), y: 0)
      swipeDim?.alpha = 1 - progress
    case .ended where moved > width * 0.3 || pan.velocity(in: host).x > 600:
      // The renderer goes back under the pictures; they go once it has drawn.
      webview.evaluateJavaScript("history.back()", completionHandler: nil)
      let page = swipePage
      let under = swipeUnder
      let dim = swipeDim
      UIView.animate(
        withDuration: 0.25, delay: 0, options: .curveEaseOut,
        animations: {
          page?.transform = CGAffineTransform(translationX: width, y: 0)
          under?.transform = .identity
          dim?.alpha = 0
        },
        completion: { _ in
          page?.isHidden = true
          self.afterRendererDraws(webview) { self.clearSwipe(animated: true) }
        })
    case .ended, .cancelled, .failed:
      let page = swipePage
      let under = swipeUnder
      let dim = swipeDim
      UIView.animate(
        withDuration: 0.2, delay: 0, options: .curveEaseOut,
        animations: {
          page?.transform = .identity
          under?.transform = CGAffineTransform(translationX: -width * Self.underParallax, y: 0)
          dim?.alpha = 1
        },
        completion: { _ in self.clearSwipe(animated: false) })
    default:
      break
    }
  }

  /// iOS 17+: the web view ends at the keyboard's top edge through the keyboard layout guide, which
  /// also follows a hardware keyboard's bar, ignores an undocked iPad keyboard and animates with the
  /// keyboard. Left under the keyboard, WebKit scrolls the whole document to show the field.
  /// Earlier systems: shell/ios.rs resizes the web view on UIKeyboardWillChangeFrame.
  private func followKeyboard(_ webview: WKWebView) {
    guard #available(iOS 17.0, *) else { return }
    DispatchQueue.main.async {
      guard let host = webview.superview else { return }
      // Without a keyboard the guide's top is the view's bottom, not the home indicator's top.
      host.keyboardLayoutGuide.usesBottomSafeArea = false
      webview.translatesAutoresizingMaskIntoConstraints = false
      NSLayoutConstraint.activate([
        webview.leadingAnchor.constraint(equalTo: host.leadingAnchor),
        webview.trailingAnchor.constraint(equalTo: host.trailingAnchor),
        webview.topAnchor.constraint(equalTo: host.topAnchor),
        webview.bottomAnchor.constraint(equalTo: host.keyboardLayoutGuide.topAnchor),
      ])
    }
    keyboardWebView = webview
    NotificationCenter.default.addObserver(
      self, selector: #selector(keyboardWillChange(_:)),
      name: UIResponder.keyboardWillChangeFrameNotification, object: nil)
  }

  private weak var keyboardWebView: WKWebView?
  private var keyboardOpen = false

  /// The page learns that a keyboard covers the bottom of the screen (`data-keyboard` on <html>):
  /// the web view already ends above it, so the visual viewport says nothing, and the phone layout
  /// hides the tab bar and the home indicator's margin while it is up.
  @objc private func keyboardWillChange(_ note: Notification) {
    guard let webview = keyboardWebView,
      let end = (note.userInfo?[UIResponder.keyboardFrameEndUserInfoKey] as? NSValue)?.cgRectValue,
      let screen = webview.window?.screen
    else { return }
    let open = end.height > 0 && end.minY < screen.bounds.height - 1
    if open { FormAccessory.hide(in: webview) }
    guard open != keyboardOpen else { return }
    keyboardOpen = open
    let js =
      open
      ? "document.documentElement.setAttribute('data-keyboard', '')"
      : "document.documentElement.removeAttribute('data-keyboard')"
    webview.evaluateJavaScript(js, completionHandler: nil)
  }

  /// Home-screen quick actions (`setShortcuts`): each item's type is a `dashwallet://shortcut/…`
  /// link, handed to the app delegate as an opened link so it reaches the deep-link intake
  /// (RunEvent::Opened) like any other; `UIApplication.open` with the app's own scheme does not
  /// come back to a running app. Tao has no quick-action handlers, so they are added here, as the
  /// plugin is made, before UIApplicationMain makes the delegates (UIKit reads which methods a
  /// delegate has when it is set). On the scene lifecycle (tao always offers its scene delegate) a
  /// quick action goes to the scene delegate, and the one that launches the app comes in the scene's
  /// connection options, after which tao's own connection runs as before; without scenes it goes to
  /// the app delegate.
  override init() {
    super.init()
    installQuickActions()
    refuseKeyboardExtensions()
  }

  static func openShortcut(_ item: UIApplicationShortcutItem) -> Bool {
    let app = UIApplication.shared
    guard let url = URL(string: item.type), let delegate = app.delegate,
      delegate.application?(app, open: url, options: [:]) == true
    else {
      NSLog("%@", "dw-device: quick action \(item.type) not opened")
      return false
    }
    return true
  }

  private func installQuickActions() {
    let types = "v@:@@@?"
    if let appDelegate: AnyClass = NSClassFromString("AppDelegate") {
      let handler: @convention(block)
        (AnyObject, UIApplication, UIApplicationShortcutItem, @escaping (Bool) -> Void) -> Void = {
          _, _, item, done in done(DevicePlugin.openShortcut(item))
        }
      class_addMethod(
        appDelegate,
        #selector(UIApplicationDelegate.application(_:performActionFor:completionHandler:)),
        imp_implementationWithBlock(handler), types)
    }
    guard let sceneDelegate: AnyClass = NSClassFromString("TaoSceneDelegate") else { return }
    let action: @convention(block)
      (AnyObject, UIWindowScene, UIApplicationShortcutItem, @escaping (Bool) -> Void) -> Void = {
        _, _, item, done in done(DevicePlugin.openShortcut(item))
      }
    class_addMethod(
      sceneDelegate,
      #selector(UIWindowSceneDelegate.windowScene(_:performActionFor:completionHandler:)),
      imp_implementationWithBlock(action), types)
    let connect = #selector(UISceneDelegate.scene(_:willConnectTo:options:))
    guard let method = class_getInstanceMethod(sceneDelegate, connect) else { return }
    typealias Connect = @convention(c) (
      AnyObject, Selector, UIScene, UISceneSession, UIScene.ConnectionOptions
    ) -> Void
    let original = unsafeBitCast(method_getImplementation(method), to: Connect.self)
    let connected: @convention(block)
      (AnyObject, UIScene, UISceneSession, UIScene.ConnectionOptions) -> Void = {
        delegate, scene, session, options in
        original(delegate, connect, scene, session, options)
        if let item = options.shortcutItem { _ = DevicePlugin.openShortcut(item) }
      }
    method_setImplementation(method, imp_implementationWithBlock(connected))
  }

  @objc public func ping(_ invoke: Invoke) throws {
    let args = try invoke.parseArgs(PingArgs.self)
    invoke.resolve(["value": args.value ?? ""])
  }

  /// Whether the app is active now (shell::mobile's Auto-Lock in the background).
  @objc public func foreground(_ invoke: Invoke) {
    DispatchQueue.main.async {
      invoke.resolve(["active": UIApplication.shared.applicationState == .active])
    }
  }

  /// What this device has.
  @objc public func info(_ invoke: Invoke) {
    let camera = UIImagePickerController.isSourceTypeAvailable(.camera)
    // Dynamic Type against the default body size (17 pt).
    let textScale = UIFontMetrics(forTextStyle: .body).scaledValue(for: 17) / 17
    var info: [String: Any] = [
      "haptics": UIDevice.current.userInterfaceIdiom == .phone, "camera": camera,
      "textScale": textScale,
    ]
    if let kind = Self.biometricKind() { info["biometricKind"] = kind }
    invoke.resolve(info)
  }

  /// What the biometric reads, enrolled or not (`biometryType` is set by `canEvaluatePolicy`
  /// whatever it answers; no prompt shows). A Touch ID phone says Touch ID, never Face ID.
  static func biometricKind() -> String? {
    let context = LAContext()
    _ = context.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: nil)
    switch context.biometryType {
    case .faceID: return "face"
    case .touchID: return "fingerprint"
    default: return nil
    }
  }

  /// The status bar's style itself (Info.ios.plist sets UIViewControllerBasedStatusBarAppearance
  /// to false): the window's interface style would also flip the page's prefers-color-scheme.
  @objc public func setStatusBar(_ invoke: Invoke) throws {
    let args = try invoke.parseArgs(BarArgs.self)
    DispatchQueue.main.async {
      let style: UIStatusBarStyle = args.style == "light" ? .lightContent : .darkContent
      UIApplication.shared.setStatusBarStyle(style, animated: true)
      invoke.resolve()
    }
  }

  /// Android hands the taps from before shell::mobile listened over here. On iOS, shell::mobile
  /// calls this once its `notificationTap` listener is in place, before the app's run loop starts:
  /// from here on a tap reaches that listener ([`NotificationTaps`]), also the tap that launches the
  /// app, which iOS hands over only once the app has launched. It answers at once: Rust waits for it
  /// before the app's run loop starts.
  @objc public func launchNotification(_ invoke: Invoke) {
    if notificationTaps == nil {
      let center = UNUserNotificationCenter.current()
      let taps = NotificationTaps(inner: center.delegate) { [weak self] id in
        try? self?.trigger("notificationTap", data: NotificationTap(id: id))
      }
      center.delegate = taps
      notificationTaps = taps
    }
    invoke.resolve(["ids": []])
  }
  /// Starts listening for the crashes iOS kept; each goes to `exitReport`, some time after the start.
  @objc public func exitReports(_ invoke: Invoke) {
    if crashReports == nil {
      crashReports = CrashReports { [weak self] text in
        try? self?.trigger("exitReport", data: ExitReport(text: text))
      }
    }
    invoke.resolve(["reports": [String]()])
  }
  private var crashReports: CrashReports?

  /// The notification center's delegate (it holds it weakly).
  private var notificationTaps: NotificationTaps?

  /// The home-screen quick actions, titled in the user's language. Each item's type is its link,
  /// which the quick-action handler opens.
  @objc public func setShortcuts(_ invoke: Invoke) throws {
    let args = try invoke.parseArgs(ShortcutsArgs.self)
    let symbols = ["receive": "arrow.down", "send": "arrow.up", "scan": "qrcode.viewfinder"]
    DispatchQueue.main.async {
      UIApplication.shared.shortcutItems = args.shortcuts.map { s in
        UIApplicationShortcutItem(
          type: s.url, localizedTitle: s.title, localizedSubtitle: nil,
          icon: symbols[s.id].map { UIApplicationShortcutIcon(systemImageName: $0) },
          userInfo: nil)
      }
      invoke.resolve()
    }
  }

  /// The app's appearance: the window's interface style (the web view's prefers-color-scheme
  /// follows it, as the renderer's own theme does).
  @objc public func setTheme(_ invoke: Invoke) throws {
    let args = try invoke.parseArgs(ThemeArgs.self)
    DispatchQueue.main.async {
      self.window()?.overrideUserInterfaceStyle =
        args.theme == "dark" ? .dark : args.theme == "light" ? .light : .unspecified
      invoke.resolve()
    }
  }

  /// iOS cannot block a screenshot. While on: the app switcher's snapshot and any screen recording,
  /// mirroring or AirPlay show a cover instead of the window.
  @objc public func setSecure(_ invoke: Invoke) throws {
    let args = try invoke.parseArgs(SecureArgs.self)
    DispatchQueue.main.async {
      self.secure = args.on
      // The page's first call as it mounts, also after a reload and before any wallet.
      self.markCaptured()
      self.updateCover()
      invoke.resolve()
    }
  }

  private var resigned = false

  /// Whether the screen is recorded, mirrored or shared, on the page's root: while it is, the PIN
  /// pad draws no pressed key and a secret in the clear is masked (styles/pin.css). Both stay on
  /// screen: a user sharing it can still unlock.
  private func markCaptured() {
    hostWebView?.evaluateJavaScript(
      "document.documentElement.toggleAttribute('data-captured', \(UIScreen.main.isCaptured))")
  }

  @objc private func capturedChanged() {
    markCaptured()
    updateCover()
  }

  @objc private func becameActive() {
    resigned = false
    markCaptured()
    updateCover()
  }

  @objc private func resigning() {
    resigned = true
    updateCover()
  }

  @objc private func updateCover() {
    let hide = secure && (resigned || UIScreen.main.isCaptured)
    guard let window = window() else { return }
    if hide && cover == nil {
      // Opaque, in the launch screen's colour: a blur can leave large words readable.
      let plain = UIView(frame: window.bounds)
      plain.backgroundColor = UIColor(named: "LaunchBackground") ?? .systemBackground
      plain.autoresizingMask = [.flexibleWidth, .flexibleHeight]
      window.addSubview(plain)
      cover = plain
    } else if !hide {
      cover?.removeFromSuperview()
      cover = nil
    }
  }

  /// The share sheet; answers "shared" and which activity it was when the user completed one,
  /// "failed" when a chosen one ended with an error, "cancelled" otherwise. Copy and Print complete too:
  /// only the activity says where it went.
  @objc public func share(_ invoke: Invoke) throws {
    let args = try invoke.parseArgs(ShareArgs.self)
    var items: [Any] = []
    if let text = args.text { items.append(text) }
    if let url = args.url.flatMap(URL.init(string:)) { items.append(url) }
    if let path = args.path { items.append(URL(fileURLWithPath: path)) }
    DispatchQueue.main.async {
      guard var root = self.window()?.rootViewController else {
        invoke.reject("no window")
        return
      }
      // Present over whatever is already up (a sheet, an alert), or `present` does nothing.
      while let top = root.presentedViewController { root = top }
      let sheet = UIActivityViewController(activityItems: items, applicationActivities: nil)
      if let title = args.title { sheet.setValue(title, forKey: "subject") }
      if args.holdsKeys == true {
        // Private keys in plain text: no pasteboard (and Universal Clipboard), print, contact,
        // reading list, photo library, markup or Books; AirDrop, Mail, Messages and Save to
        // Files stay.
        sheet.excludedActivityTypes = [
          .copyToPasteboard, .print, .assignToContact, .addToReadingList, .saveToCameraRoll,
          .markupAsPDF, .openInIBooks,
        ]
      }
      sheet.popoverPresentationController?.sourceView = root.view
      sheet.popoverPresentationController?.sourceRect = CGRect(
        x: root.view.bounds.midX, y: root.view.bounds.midY, width: 0, height: 0)
      sheet.completionWithItemsHandler = { activity, completed, _, error in
        // Closed without a choice: nothing left the phone, whatever the error says.
        guard let activity = activity else {
          invoke.resolve(["outcome": completed ? "shared" : "cancelled"])
          return
        }
        let outcome = error != nil ? "failed" : completed ? "shared" : "cancelled"
        invoke.resolve(["outcome": outcome, "activity": activity.rawValue])
      }
      root.present(sheet, animated: true)
    }
  }

  /// A provider's page (Buy Dash) in Safari's in-app browser over the app: Done comes back to the
  /// same screen. The app stays active under it, so it is neither "covered" nor "away".
  @objc public func openInApp(_ invoke: Invoke) throws {
    let args = try invoke.parseArgs(OpenInAppArgs.self)
    guard let url = URL(string: args.url), url.scheme?.lowercased() == "https" else {
      invoke.reject("not an https link")
      return
    }
    DispatchQueue.main.async {
      // One in-app browser at a time (a double tap): the open one stays timed.
      if self.browser != nil {
        invoke.resolve()
        return
      }
      guard var root = self.window()?.rootViewController else {
        invoke.reject("no window")
        return
      }
      while let top = root.presentedViewController { root = top }
      let conf = SFSafariViewController.Configuration()
      conf.entersReaderIfAvailable = false
      let safari = SFSafariViewController(url: url, configuration: conf)
      // The app's accent (--dw-role-accent), in light and dark.
      safari.preferredControlTintColor = UIColor(red: 0, green: 0x6f / 255, blue: 0xc3 / 255, alpha: 1)
      safari.dismissButtonStyle = .done
      root.present(safari, animated: true) {
        self.browsingStarted(safari)
        invoke.resolve()
      }
    }
  }

  private func window() -> UIWindow? {
    UIApplication.shared.connectedScenes
      .compactMap { $0 as? UIWindowScene }
      .flatMap { $0.windows }
      .first { $0.isKeyWindow } ?? UIApplication.shared.windows.first
  }
}

@_cdecl("init_plugin_dw_device")
func initPlugin() -> Plugin {
  return DevicePlugin()
}

/// Calls `began` when a finger comes down, then steps aside: it never takes a touch from the page.
final class TouchWatcher: UIGestureRecognizer {
  private let began: () -> Void

  init(began: @escaping () -> Void) {
    self.began = began
    super.init(target: nil, action: nil)
    cancelsTouchesInView = false
    delaysTouchesBegan = false
    delaysTouchesEnded = false
  }

  override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent) {
    began()
    state = .failed
  }
}

struct NotificationTap: Encodable {
  let id: Int
}

/// The notification center's delegate in front of tauri-plugin-notification's. That plugin looks a
/// tapped or arriving notification up in a map it keeps in memory, force-unwrapped
/// (`NotificationHandler.toActiveNotification`): a notification an earlier process posted (the tap
/// that launches the app) is not in it, and the app would crash. The app's notifications are its
/// own (shell::notices) and say where they lead by id: a tap goes to `tapped` with that id. The app
/// posts only once it is leaving the front; iOS may still count it as active then, and the
/// notification shows as it would in the background.
final class NotificationTaps: NSObject, UNUserNotificationCenterDelegate {
  private weak var inner: UNUserNotificationCenterDelegate?
  private let tapped: (Int) -> Void

  init(inner: UNUserNotificationCenterDelegate?, tapped: @escaping (Int) -> Void) {
    self.inner = inner
    self.tapped = tapped
  }

  func userNotificationCenter(
    _ center: UNUserNotificationCenter, willPresent notification: UNNotification,
    withCompletionHandler done: @escaping (UNNotificationPresentationOptions) -> Void
  ) {
    done([.banner, .list, .sound, .badge])
  }

  func userNotificationCenter(
    _ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse,
    withCompletionHandler done: @escaping () -> Void
  ) {
    let request = response.notification.request
    if response.actionIdentifier == UNNotificationDefaultActionIdentifier,
      !(request.trigger is UNPushNotificationTrigger), let id = Int(request.identifier)
    {
      tapped(id)
    }
    done()
  }

  func userNotificationCenter(
    _ center: UNUserNotificationCenter, openSettingsFor notification: UNNotification?
  ) {
    inner?.userNotificationCenter?(center, openSettingsFor: notification)
  }
}
