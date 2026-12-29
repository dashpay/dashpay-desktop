import Tauri
import UIKit
import UniformTypeIdentifiers

struct CopySecretArgs: Decodable {
  let text: String
  /// When iOS takes it off the clipboard by itself (dw-app sends 60 000).
  let clearAfterMs: Double
}

extension DevicePlugin {
  /// `device_copy_secret` (a masternode operator or Platform node key, a gift card's number, PIN or
  /// code): on this device only (never to Universal Clipboard on the user's other Apple devices) and
  /// gone when due, whatever the app is doing then. The web clipboard API can do neither.
  @objc public func copySecret(_ invoke: Invoke) throws {
    let args = try invoke.parseArgs(CopySecretArgs.self)
    let secs = max(1, args.clearAfterMs / 1000)
    DispatchQueue.main.async {
      UIPasteboard.general.setItems(
        [[UTType.plainText.identifier: args.text]],
        options: [.localOnly: true, .expirationDate: Date().addingTimeInterval(secs)])
      invoke.resolve()
    }
  }
}
