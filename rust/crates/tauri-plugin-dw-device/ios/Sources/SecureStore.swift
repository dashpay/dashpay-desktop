import Foundation
import LocalAuthentication
import Security
import SwiftRs
import Tauri

// Built with Xcode 27.0 and run on iOS 27.0 Simulators (December 2026): app PIN seal and attempt
// record items, the device-unlock item and the PIN wallet's biometric item, through create, unlock,
// change PIN, wrong PINs and waits, reinstall and Face ID / Touch ID match and non-match. A simulator
// cannot prove the rest; docs/design/MOBILE-UNLOCK.md ("What a simulator cannot prove") lists what a
// real iPhone must still show: Secure Enclave-backed access control, `.biometryCurrentSet`
// invalidation on a new enrollment (the simulator kept the item), `ThisDeviceOnly` items in real
// encrypted backups and restores, and reads while the phone is locked.

// The Rust side of the secret hand-off (src/secure_store.rs `ffi`). Secrets cross as bytes, never
// as JSON, and each buffer is zeroed here once handed over.
@_silgen_name("dw_secure_store_take")
private func dwSecureStoreTake(_ request: UInt64, _ buf: UnsafeMutablePointer<UInt8>?, _ cap: Int) -> Int

@_silgen_name("dw_secure_store_deliver")
private func dwSecureStoreDeliver(_ request: UInt64, _ ptr: UnsafePointer<UInt8>?, _ len: Int) -> Bool

struct PromptText: Decodable {
  var title: String
  var subtitle: String?
  var cancel: String
}

struct LabelArgs: Decodable {
  var label: String
}

struct ConfirmArgs: Decodable {
  var prompt: PromptText
}

struct ProbeArgs: Decodable {
  var label: String
  var write: Bool
}

struct SecretArgs: Decodable {
  var label: String
  var request: UInt64
  var prompt: PromptText
}

private struct Refused: Error {
  let code: String
  let message: String
}

/// The secure store (docs/design/MOBILE-UNLOCK.md, src/secure_store.rs).
///
/// Each entry is a generic-password Keychain item:
/// - `kSecAttrAccessibleWhenPasscodeSetThisDeviceOnly`: readable only while a passcode is set (iOS
///   deletes it when the passcode is removed), never in a backup or on another device, never in
///   iCloud Keychain (`kSecAttrSynchronizable` false);
/// - access control by the label's prefix:
///   - `dw-unlock-` (a device-protected wallet): `.userPresence`, Face ID / Touch ID or the passcode,
///     for every read. Not `.biometryCurrentSet`: the passcode opens it anyway, so binding to the
///     enrolled set would only lock users out after a new face or finger;
///   - `dw-biounlock-` (a passphrase wallet's biometric unlock, and a PIN wallet's biometric item
///     `dw-biounlock-pin-`): `.biometryCurrentSet`, so the passcode never stands in for the
///     passphrase or the app PIN, and a new face or finger invalidates it;
///   - `dw-pin` (a PIN wallet's sealed secret `dw-pin-` and its attempt record `dw-pinstate-`):
///     no access control and `kSecAttrAccessibleWhenUnlockedThisDeviceOnly`: bound to this device,
///     readable while it is unlocked, no prompt (the secret is already sealed by the PIN in Rust,
///     and the record must be readable before any attempt). Rewritten in place
///     (`SecItemUpdate`), so a crash leaves the old item or the new one;
/// - in the data-protection keychain.
///
/// Every refusal leaves the store as it was. Nothing falls back to a weaker item.
class SecureStorePlugin: Plugin {
  private static let service = "org.dash.wallet.secure-store"
  private static let maxSecret = 128
  private let queue = DispatchQueue(label: "dw-secure-store")
  /// The PIN probe's own queue: a slow or stuck probe never holds up a call on `queue`.
  private let probeQueue = DispatchQueue(label: "dw-secure-store-probe")
  /// The PIN probe's label (dw-app's `PIN_PROBE`): an attempt record's label no PIN slot has.
  private static let probeLabel = "dw-pinstate-ffffffffffffffffffffffffffffffff"
  private var active: LAContext?

  @objc public func availability(_ invoke: Invoke) throws {
    var reason: String? = nil
    var error: NSError?
    if !LAContext().canEvaluatePolicy(.deviceOwnerAuthentication, error: &error) {
      reason = (error?.code == LAError.passcodeNotSet.rawValue) ? "noSecureLockScreen" : "noHardware"
    }
    let biometrics = LAContext().canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: nil)
    invoke.resolve(["reason": reason as Any, "biometrics": biometrics])
  }

  @objc public func keyState(_ invoke: Invoke) throws {
    let args = try invoke.parseArgs(LabelArgs.self)
    try Self.check(args.label)
    let context = LAContext()
    context.interactionNotAllowed = true
    var query = Self.query(args.label)
    query[kSecUseAuthenticationContext as String] = context
    query[kSecReturnAttributes as String] = true
    switch SecItemCopyMatching(query as CFDictionary, nil) {
    case errSecSuccess, errSecInteractionNotAllowed: invoke.resolve(["state": "present"])
    case errSecItemNotFound: invoke.resolve(["state": "missing"])
    case let status: invoke.reject("keychain \(status)", code: "failed")
    }
  }

  @objc public func put(_ invoke: Invoke) throws {
    let args = try invoke.parseArgs(SecretArgs.self)
    try Self.check(args.label)
    if Self.bound(args.label) { return putBound(invoke, args) }
    let biometricOnly = Self.biometricOnly(args.label)
    authenticate(invoke, args.prompt, biometricOnly) { context in
      var buf = [UInt8](repeating: 0, count: Self.maxSecret)
      defer { buf.withUnsafeMutableBytes { memset_s($0.baseAddress, $0.count, 0, $0.count) } }
      let len = buf.withUnsafeMutableBufferPointer { dwSecureStoreTake(args.request, $0.baseAddress, $0.count) }
      if len <= 0 { throw Refused(code: "failed", message: "no secret was offered") }
      var access: Unmanaged<CFError>?
      guard
        let control = SecAccessControlCreateWithFlags(
          nil, kSecAttrAccessibleWhenPasscodeSetThisDeviceOnly,
          biometricOnly ? .biometryCurrentSet : .userPresence, &access)
      else { throw Refused(code: "unavailable", message: "noSecureLockScreen") }
      SecItemDelete(Self.query(args.label) as CFDictionary)
      var item = Self.query(args.label)
      var value = Data(buf[0..<len])
      defer { value.withUnsafeMutableBytes { memset_s($0.baseAddress, $0.count, 0, $0.count) } }
      item[kSecValueData as String] = value
      item[kSecAttrAccessControl as String] = control
      item[kSecUseAuthenticationContext as String] = context
      let status = SecItemAdd(item as CFDictionary, nil)
      if status != errSecSuccess { throw Self.refusal(status) }
      invoke.resolve()
    }
  }

  @objc public func get(_ invoke: Invoke) throws {
    let args = try invoke.parseArgs(SecretArgs.self)
    try Self.check(args.label)
    if Self.bound(args.label) { return getBound(invoke, args) }
    let biometricOnly = Self.biometricOnly(args.label)
    authenticate(invoke, args.prompt, biometricOnly) { context in
      var query = Self.query(args.label)
      query[kSecReturnData as String] = true
      query[kSecUseAuthenticationContext as String] = context
      var out: CFTypeRef?
      let status = SecItemCopyMatching(query as CFDictionary, &out)
      if status != errSecSuccess { throw Self.refusal(status) }
      guard var secret = out as? Data else { throw Refused(code: "keyLost", message: "no data") }
      defer { secret.withUnsafeMutableBytes { memset_s($0.baseAddress, $0.count, 0, $0.count) } }
      let delivered = secret.withUnsafeBytes {
        dwSecureStoreDeliver(args.request, $0.bindMemory(to: UInt8.self).baseAddress, $0.count)
      }
      if !delivered { throw Refused(code: "failed", message: "nothing waits for the secret any more") }
      invoke.resolve()
    }
  }

  /// Face ID, Touch ID or the passcode, asked for a yes alone: no item is read or written.
  @objc public func confirm(_ invoke: Invoke) throws {
    let args = try invoke.parseArgs(ConfirmArgs.self)
    authenticate(invoke, args.prompt, false) { _ in invoke.resolve() }
  }

  @objc public func delete(_ invoke: Invoke) throws {
    let args = try invoke.parseArgs(LabelArgs.self)
    try Self.check(args.label)
    let status = SecItemDelete(Self.query(args.label) as CFDictionary)
    switch status {
    case errSecSuccess: invoke.resolve(["deleted": true])
    case errSecItemNotFound: invoke.resolve(["deleted": false])
    default: invoke.reject("keychain \(status)", code: "failed")
    }
  }

  /// The PIN probe, on its own queue, never in line with the store's other calls. With `write`, a
  /// throwaway device-bound item is kept under the probe's label exactly as a PIN's are
  /// (`keepBound`), then deleted; `left` when it was kept but not deleted. Without, only the item
  /// is deleted.
  @objc public func probe(_ invoke: Invoke) throws {
    let args = try invoke.parseArgs(ProbeArgs.self)
    guard args.label == Self.probeLabel else { throw Refused(code: "failed", message: "not the probe's label") }
    probeQueue.async {
      if args.write {
        let status = Self.keepBound(args.label, Data(count: 32))
        if status != errSecSuccess {
          let e = Self.refusal(status)
          invoke.reject(e.message, code: e.code)
          return
        }
      }
      let deleted = SecItemDelete(Self.query(args.label) as CFDictionary)
      let gone = deleted == errSecSuccess || deleted == errSecItemNotFound
      if !gone && !args.write {
        invoke.reject("keychain \(deleted)", code: "failed")
        return
      }
      invoke.resolve(["left": !gone])
    }
  }

  /// A device-bound item: no prompt, updated in place when it exists.
  private func putBound(_ invoke: Invoke, _ args: SecretArgs) {
    queue.async {
      var buf = [UInt8](repeating: 0, count: Self.maxSecret)
      defer { buf.withUnsafeMutableBytes { memset_s($0.baseAddress, $0.count, 0, $0.count) } }
      let len = buf.withUnsafeMutableBufferPointer { dwSecureStoreTake(args.request, $0.baseAddress, $0.count) }
      if len <= 0 {
        invoke.reject("no secret was offered", code: "failed")
        return
      }
      var value = Data(buf[0..<len])
      defer { value.withUnsafeMutableBytes { memset_s($0.baseAddress, $0.count, 0, $0.count) } }
      let status = Self.keepBound(args.label, value)
      if status != errSecSuccess {
        let e = Self.refusal(status)
        invoke.reject(e.message, code: e.code)
        return
      }
      invoke.resolve()
    }
  }

  private func getBound(_ invoke: Invoke, _ args: SecretArgs) {
    queue.async {
      var query = Self.query(args.label)
      query[kSecReturnData as String] = true
      var out: CFTypeRef?
      let status = SecItemCopyMatching(query as CFDictionary, &out)
      guard status == errSecSuccess, var secret = out as? Data else {
        let e = status == errSecSuccess ? Refused(code: "keyLost", message: "no data") : Self.refusal(status)
        invoke.reject(e.message, code: e.code)
        return
      }
      defer { secret.withUnsafeMutableBytes { memset_s($0.baseAddress, $0.count, 0, $0.count) } }
      let delivered = secret.withUnsafeBytes {
        dwSecureStoreDeliver(args.request, $0.bindMemory(to: UInt8.self).baseAddress, $0.count)
      }
      if !delivered {
        invoke.reject("nothing waits for the secret any more", code: "failed")
        return
      }
      invoke.resolve()
    }
  }

  /// Closes the prompt on screen (Rust's timeout).
  @objc public func cancel(_ invoke: Invoke) throws {
    queue.async {
      self.active?.invalidate()
      invoke.resolve()
    }
  }

  /// Evaluates the device-owner policy (biometrics, then the passcode), or biometrics only, then
  /// runs `then` with the evaluated context on the store's queue, so the Keychain call asks nothing
  /// more.
  private func authenticate(
    _ invoke: Invoke, _ text: PromptText, _ biometricOnly: Bool,
    then: @escaping (LAContext) throws -> Void
  ) {
    queue.async {
      if self.active != nil {
        invoke.reject("a prompt is already open", code: "failed")
        return
      }
      let context = LAContext()
      context.localizedCancelTitle = text.cancel
      self.active = context
      let reason = [text.title, text.subtitle].compactMap { $0 }.joined(separator: "\n")
      let policy: LAPolicy =
        biometricOnly ? .deviceOwnerAuthenticationWithBiometrics : .deviceOwnerAuthentication
      if biometricOnly { context.localizedFallbackTitle = "" }
      // The prompt is the app's own: no app-switcher cover while it is up (Cover.swift).
      OwnPrompts.begin()
      context.evaluatePolicy(policy, localizedReason: reason) { ok, error in
        OwnPrompts.end()
        self.queue.async {
          self.active = nil
          do {
            if !ok { throw Self.refusal(error as? LAError) }
            try then(context)
          } catch let e as Refused {
            invoke.reject(e.message, code: e.code)
          } catch {
            invoke.reject("\(error)", code: "failed")
          }
          context.invalidate()
        }
      }
    }
  }

  private static func refusal(_ error: LAError?) -> Refused {
    switch error?.code {
    // Only `cancel` (Rust's timeout) invalidates a context while it evaluates: the user's own cancel
    // is `.userCancel`, the system's `.systemCancel`.
    case .appCancel?:
      return Refused(code: "timeout", message: "the prompt timed out")
    case .userCancel?, .systemCancel?, .userFallback?:
      return Refused(code: "cancelled", message: "cancelled")
    case .biometryLockout?:
      return Refused(code: "lockedOut", message: "biometry locked out")
    case .passcodeNotSet?:
      return Refused(code: "unavailable", message: "noSecureLockScreen")
    case .biometryNotEnrolled?:
      return Refused(code: "unavailable", message: "noBiometrics")
    case .biometryNotAvailable?:
      return Refused(code: "unavailable", message: "noHardware")
    default:
      return Refused(code: "failed", message: error.map { "\($0)" } ?? "authentication failed")
    }
  }

  private static func biometricOnly(_ label: String) -> Bool { label.hasPrefix("dw-biounlock-") }

  private static func bound(_ label: String) -> Bool { label.hasPrefix("dw-pin") }

  /// Keeps `value` as the label's device-bound item, updated in place when it exists.
  private static func keepBound(_ label: String, _ value: Data) -> OSStatus {
    let attributes: [String: Any] = [
      kSecValueData as String: value,
      kSecAttrAccessible as String: kSecAttrAccessibleWhenUnlockedThisDeviceOnly,
    ]
    var status = SecItemUpdate(query(label) as CFDictionary, attributes as CFDictionary)
    if status == errSecItemNotFound {
      var item = query(label)
      item.merge(attributes) { _, new in new }
      status = SecItemAdd(item as CFDictionary, nil)
    }
    return status
  }

  private static func refusal(_ status: OSStatus) -> Refused {
    switch status {
    case errSecUserCanceled: return Refused(code: "cancelled", message: "cancelled")
    case errSecItemNotFound: return Refused(code: "keyLost", message: "no entry")
    case errSecAuthFailed: return Refused(code: "lockedOut", message: "authentication failed")
    case errSecInteractionNotAllowed: return Refused(code: "unavailable", message: "noSecureLockScreen")
    default: return Refused(code: "failed", message: "keychain \(status)")
    }
  }

  private static func query(_ label: String) -> [String: Any] {
    [
      kSecClass as String: kSecClassGenericPassword,
      kSecAttrService as String: service,
      kSecAttrAccount as String: label,
      kSecAttrSynchronizable as String: false,
      kSecUseDataProtectionKeychain as String: true,
    ]
  }

  private static func check(_ label: String) throws {
    let allowed = CharacterSet(charactersIn: "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789._-")
    if label.isEmpty || label.count > 64 || label.unicodeScalars.contains(where: { !allowed.contains($0) }) {
      throw Refused(code: "failed", message: "bad label")
    }
  }
}

@_cdecl("init_plugin_dw_secure_store")
func initSecureStorePlugin() -> Plugin {
  return SecureStorePlugin()
}
