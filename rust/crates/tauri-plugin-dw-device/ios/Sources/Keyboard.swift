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
