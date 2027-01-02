import UIKit
import WebKit

/// The web view's form accessory bar (⌃ ⌄ ✓ above every keyboard) is a web page's, not an app's:
/// it goes. WebKit asks the content view (`WKContentView`, inside the web view's scroll view) for
/// `inputAccessoryView`; that one view becomes an instance of a subclass, made once at run time,
/// that answers nil. No private method is called and nothing is linked against: if WebKit renames
/// the class, nothing is found and the bar simply stays.
enum FormAccessory {
  private static let suffix = "_DWNoAccessory"

  static func hide(in webview: WKWebView) {
    guard
      let content = webview.scrollView.subviews.first(where: {
        String(describing: type(of: $0)).hasPrefix("WKContent")
      })
    else {
      NSLog("dw-device: form accessory bar kept (no content view found)")
      return
    }
    let base: AnyClass = type(of: content)
    if NSStringFromClass(base).hasSuffix(suffix) { return }
    guard let plain = subclass(of: base) else {
      NSLog("dw-device: form accessory bar kept (no subclass of %@)", NSStringFromClass(base))
      return
    }
    object_setClass(content, plain)
    content.reloadInputViews()
  }

  private static func subclass(of base: AnyClass) -> AnyClass? {
    let name = NSStringFromClass(base) + suffix
    if let made = NSClassFromString(name) { return made }
    guard let made = objc_allocateClassPair(base, name, 0) else { return nil }
    let none: @convention(block) (AnyObject) -> UIView? = { _ in nil }
    let selector = #selector(getter: UIResponder.inputAccessoryView)
    guard let method = class_getInstanceMethod(UIView.self, selector) else { return nil }
    class_addMethod(made, selector, imp_implementationWithBlock(none), method_getTypeEncoding(method))
    objc_registerClassPair(made)
    return made
  }
}

extension DevicePlugin {
  /// Whether a field has the page's focus.
  private static let fieldFocused =
    "document.activeElement?.matches('input, textarea, select, [contenteditable]') ?? false"

  /// A hardware keyboard's keys (a Mac's in iPhone Mirroring too) go to the page. iOS sends them
  /// to the key window's first responder only. tao's window is not key after a launch, and the web
  /// view stops being first responder in the background (`snapshotBackground`); a touch made them
  /// both, so a lock screen just opened took no PIN from a keyboard. With a field focused it stays
  /// as it was: the on-screen keyboard, put away in the background, would come back up. Under a
  /// sheet of the system's or the in-app browser the keys stay there, and under the return's cover
  /// they wait for the page to be seen.
  func takeKeys() {
    hostWebView?.evaluateJavaScript(Self.fieldFocused) { [weak self] focused, _ in
      guard let self, focused as? Bool == false, self.snapshotCover == nil,
        let webview = self.hostWebView, let window = webview.window,
        window.rootViewController?.presentedViewController == nil
      else { return }
      window.makeKey()
      webview.becomeFirstResponder()
    }
  }
}
