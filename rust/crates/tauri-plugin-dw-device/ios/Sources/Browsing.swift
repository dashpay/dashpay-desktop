import SafariServices
import UIKit

/// The in-app browser (`openInApp`, an SFSafariViewController over the app). The app stays active
/// under it, so iOS says nothing: the plugin says `browsing` while it is up, a cover with its own
/// allowance that the shell times on the boot clock and decides at the return (dw-app
/// shell/away.rs `Cover::Browsing`: 180 s under "Immediately", else max(limit, 10 min)), as
/// Android's Custom Tab does. Done brings `front`, under the switcher cover, so the page from
/// before never shows ahead of the shell's decision; the renderer lifts it once drawn.
extension DevicePlugin: SFSafariViewControllerDelegate {
  func browsingStarted(_ safari: SFSafariViewController) {
    browser = safari
    safari.delegate = self
    browse()
  }

  /// Back in the browser: as it opens, and right after a return's `front` while it is still up.
  func browse() {
    guard browser != nil, presence == "front" else { return }
    sendPresence("browsing")
  }

  public func safariViewControllerDidFinish(_ controller: SFSafariViewController) {
    guard controller === browser else { return }
    browser = nil
    guard presence == "browsing" else { return }
    coverForReturn()
    sendPresence("front")
  }
}
