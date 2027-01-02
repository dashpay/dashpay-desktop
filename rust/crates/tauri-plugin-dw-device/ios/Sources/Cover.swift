import Tauri
import UIKit
import WebKit

/// The app's own system prompts in flight (a biometric prompt, the location permission alert):
/// iOS resigns the app for them, but the user has not left it, so no switcher cover goes up.
/// Any thread: the count is behind a lock, so a prompt never waits on the main thread.
enum OwnPrompts {
  private static let lock = NSLock()
  private static var open = 0

  static func begin() {
    lock.lock()
    open += 1
    lock.unlock()
  }

  static func end() {
    lock.lock()
    open = max(0, open - 1)
    lock.unlock()
  }

  /// Prompts open now.
  static var count: Int {
    lock.lock()
    defer { lock.unlock() }
    return open
  }
}

/// How long a cover outlasts a return the renderer has not drawn. A timer lifts it only for a page
/// that heard this return's `front` (the shell was told it, `frontGeneration`) and lost its call to
/// lift: it reads drawn (no mark, this cover's "away" known to have landed, and the renderer's
/// watcher running: `data-dw-return-watch`, so not a page reloading under the cover) after
/// `revealWait`, or still "pending" after `stuck`. Before `front` (the shell holds it back while a
/// lock it owes leaves the vault unlocked) the cover stays, whatever the page reads: the safe
/// failure, logged every `logEvery`. Android's `Privacy.kt` reads the page the same way.
enum ReturnWait {
  static let revealWait = 8.0
  static let stuck = 64.0
  static let logEvery = 32.0
}

extension DevicePlugin {
  /// The app switcher keeps a snapshot of the window as the app leaves, and shows the live window
  /// while it is open: both must show the launch screen (the Dash mark on the app's background,
  /// light and dark), never a balance, an address, a code or a PIN. The cover goes up as the app
  /// resigns, unless one of its own prompts is the cause, and always as it enters the background.
  /// It stays until the renderer says it drew the return (`uncover`, app/returnCover.ts): the
  /// shell decides Auto-Lock before it says `front`, so that frame is the lock screen when the
  /// vault locked, else the app, and no frame of the wallet from before leaving shows. The user's
  /// own screenshots in the app are untouched: the cover is up only while the app is not active.
  func followSnapshots() {
    let center = NotificationCenter.default
    center.addObserver(
      self, selector: #selector(snapshotResigning),
      name: UIApplication.willResignActiveNotification, object: nil)
    center.addObserver(
      self, selector: #selector(snapshotBackground),
      name: UIApplication.didEnterBackgroundNotification, object: nil)
    center.addObserver(
      self, selector: #selector(snapshotActive),
      name: UIApplication.didBecomeActiveNotification, object: nil)
  }

  /// On an iPad beside another app, resigning only means the other app has focus: the app stays
  /// on screen and is not covered (the switcher's snapshot still comes at the background).
  @objc func snapshotResigning() {
    guard OwnPrompts.count == 0 else { return }
    if let window = hostWebView?.window, window.bounds.size != window.screen.bounds.size {
      return
    }
    showSnapshotCover()
  }

  @objc func snapshotBackground() {
    // Nothing typed stays on show in the keyboard's own window, which the cover does not reach.
    hostWebView?.window?.endEditing(true)
    showSnapshotCover()
  }

  /// Active again: the renderer uncovers once it drew the return; a page that never does is waited for.
  @objc func snapshotActive() {
    guard snapshotCover != nil else { return }
    let generation = coverGeneration
    if uncoverWhenActive {
      uncoverWhenActive = false
      uncoverAfterFrame()
    }
    DispatchQueue.main.asyncAfter(deadline: .now() + ReturnWait.revealWait) {
      self.revealLate(generation: generation, waited: ReturnWait.revealWait)
    }
  }

  /// The renderer drew the app's return: the cover goes once a frame after it is on screen. Only
  /// the cover the last `front` came back to: a call that crossed a resign laying a new cover
  /// leaves that one up, and the next `front` asks again; a resign that laid none (the app's own
  /// prompt, an iPad pane losing focus) does not hold it. A call that comes while the app is still
  /// on its way back from the background waits for it to be active.
  @objc public func uncover(_ invoke: Invoke) {
    invoke.resolve()
    DispatchQueue.main.async {
      guard self.frontGeneration == self.coverGeneration, self.snapshotCover != nil else { return }
      if UIApplication.shared.applicationState == .background {
        self.uncoverWhenActive = true
        return
      }
      self.uncoverAfterFrame()
    }
  }

  private func uncoverAfterFrame() {
    guard let webview = hostWebView, frontGeneration == coverGeneration else { return }
    let generation = coverGeneration
    webview.callAsyncJavaScript(
      "await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))",
      arguments: [:], in: nil, in: .defaultClient
    ) { _ in
      guard UIApplication.shared.applicationState != .background else { return }
      self.hideSnapshotCover(generation: generation)
    }
  }

  /// The page's root says where its return is (app/returnCover.ts): "away" as this cover laid it
  /// (no `front` yet), "pending" once the renderer heard `front` and is drawing it, nothing once
  /// drawn ("idle"), or nothing on a page whose watcher does not run yet ("unwatched": reloading).
  private static let readReturn =
    "(function(d){return d.dwReturn || (d.dwReturnWatch ? 'idle' : 'unwatched')})(document.documentElement.dataset)"

  private func revealLate(generation: Int, waited: Double) {
    guard generation == coverGeneration, snapshotCover != nil, let webview = hostWebView,
      UIApplication.shared.applicationState == .active
    else { return }
    webview.evaluateJavaScript(Self.readReturn) {
      [weak self] value, _ in
      guard let self, generation == self.coverGeneration else { return }
      let answer = value as? String
      let heardFront =
        self.frontGeneration == generation
        && (answer == "pending" || (answer == "idle" && self.awayMarkedGeneration == generation))
      let lift = heardFront && (answer == "idle" || waited >= ReturnWait.stuck)
      if lift {
        NSLog("dw-device: the page heard front but did not uncover (it reads %@); uncovered", answer ?? "nothing")
        self.hideSnapshotCover(generation: generation)
        return
      }
      if !heardFront, waited == ReturnWait.revealWait || Int(waited) % Int(ReturnWait.logEvery) == 0 {
        NSLog(
          "dw-device: still covered %.0f s after the return (the page reads %@, %@); the cover stays", waited,
          answer ?? "nothing", self.frontGeneration == generation ? "front sent" : "no front yet")
      }
      DispatchQueue.main.asyncAfter(deadline: .now() + ReturnWait.revealWait) {
        self.revealLate(generation: generation, waited: waited + ReturnWait.revealWait)
      }
    }
  }

  /// The page is marked as not yet back (its root's `data-dw-return`, app/returnCover.ts); the
  /// shell's events reach it after this, in order.
  private func showSnapshotCover() {
    coverGeneration += 1
    uncoverWhenActive = false
    let generation = coverGeneration
    hostWebView?.evaluateJavaScript("document.documentElement.dataset.dwReturn = 'away'") {
      [weak self] _, error in
      if error == nil { self?.awayMarkedGeneration = generation }
    }
    guard snapshotCover == nil, let window = hostWebView?.window else { return }
    // VoiceOver reads only the cover, never the page under it.
    hostWebView?.accessibilityElementsHidden = true
    let cover =
      UIStoryboard(name: "LaunchScreen", bundle: nil).instantiateInitialViewController()?.view
      ?? UIView()
    if cover.backgroundColor == nil {
      cover.backgroundColor = UIColor(named: "LaunchBackground") ?? .systemBackground
    }
    cover.frame = window.bounds
    cover.autoresizingMask = [.flexibleWidth, .flexibleHeight]
    cover.accessibilityViewIsModal = true
    window.addSubview(cover)
    snapshotCover = cover
    UIAccessibility.post(notification: .screenChanged, argument: nil)
  }

  /// Back to the in-app browser, which hides the page itself: the switcher cover goes at once
  /// (Done lays a fresh one before the page shows again, `coverForReturn`).
  func liftCoverUnderBrowser() {
    guard browser != nil, snapshotCover != nil else { return }
    hideSnapshotCover(generation: coverGeneration)
  }

  /// The in-app browser closed (Browsing.swift): the page under it waits under the cover for the
  /// shell's `front`, as a return from the background does.
  func coverForReturn() {
    showSnapshotCover()
    snapshotActive()
  }

  private func hideSnapshotCover(generation: Int) {
    guard generation == coverGeneration, let cover = snapshotCover else { return }
    snapshotCover = nil
    hostWebView?.accessibilityElementsHidden = false
    takeKeys()
    UIAccessibility.post(notification: .screenChanged, argument: nil)
    UIView.animate(
      withDuration: 0.12, delay: 0, options: .curveEaseOut, animations: { cover.alpha = 0 },
      completion: { _ in cover.removeFromSuperview() })
  }

  /// Third-party keyboards never see what is typed in the app (a recovery phrase, a passphrase,
  /// an address): `application(_:shouldAllowExtensionPointIdentifier:)` refuses the keyboard
  /// extension point on tao's app delegate. Added here, as the plugin is made, before
  /// UIApplicationMain makes the delegate; nothing in the generated Xcode project changes, so
  /// `tauri ios init` cannot drop it.
  func refuseKeyboardExtensions() {
    guard let appDelegate: AnyClass = NSClassFromString("AppDelegate") else {
      Self.keyboardRefusalBroken("tao's AppDelegate class is gone")
      return
    }
    let refuse: @convention(block) (AnyObject, UIApplication, UIApplication.ExtensionPointIdentifier)
      -> Bool = { _, _, point in point != .keyboard }
    let added = class_addMethod(
      appDelegate,
      #selector(UIApplicationDelegate.application(_:shouldAllowExtensionPointIdentifier:)),
      imp_implementationWithBlock(refuse), "B@:@@")
    if added {
      NSLog("dw-device: keyboard extensions refused: yes")
    } else {
      Self.keyboardRefusalBroken("tao's AppDelegate already answers shouldAllowExtensionPointIdentifier")
    }
  }

  /// Once the app is running: the delegate UIKit asks is the class the refusal was added to.
  func checkKeyboardRefusal() {
    let ask = #selector(UIApplicationDelegate.application(_:shouldAllowExtensionPointIdentifier:))
    guard let delegate = UIApplication.shared.delegate else {
      return Self.keyboardRefusalBroken("no app delegate")
    }
    guard delegate.responds(to: ask),
      delegate.application?(UIApplication.shared, shouldAllowExtensionPointIdentifier: .keyboard)
        == false
    else {
      return Self.keyboardRefusalBroken("the app delegate \(type(of: delegate)) allows keyboards")
    }
    NSLog("dw-device: keyboard extensions refused by %@", "\(type(of: delegate))")
  }

  /// Third-party keyboards would be allowed: a debug build stops here; a release build says so
  /// in the log on every start (docs/design/MOBILE-UNLOCK.md, "After a tao or Tauri upgrade").
  static func keyboardRefusalBroken(_ why: String) {
    NSLog("dw-device: KEYBOARD EXTENSIONS NOT REFUSED: %@", why)
    assertionFailure("keyboard extensions not refused: \(why)")
  }
}
