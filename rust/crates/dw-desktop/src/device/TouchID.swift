import CryptoKit
import Foundation
import LocalAuthentication
import Security

@_cdecl("dash_touch_available")
public func touchAvailable() -> Bool {
    let context = LAContext()
    return SecureEnclave.isAvailable && context.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: nil) && context.biometryType == .touchID
}

@_cdecl("dash_touch_derive")
public func touchDerive(_ label: UnsafePointer<UInt8>, _ blob: UnsafeMutablePointer<UInt8>, _ length: Int, _ capacity: Int, _ output: UnsafeMutablePointer<UInt8>) -> Int {
    autoreleasepool {
        let context = LAContext()
        defer { context.invalidate() }
        context.localizedFallbackTitle = ""
        context.localizedReason = length == 0 ? "Set up Touch ID for DashPay" : "Authorize access to your DashPay wallet"
        context.touchIDAuthenticationAllowableReuseDuration = 0
        guard touchAvailable() else { return 0 }
        do {
            let key: SecureEnclave.P256.KeyAgreement.PrivateKey
            let peer: P256.KeyAgreement.PublicKey
            if length == 0 {
                guard let acl = SecAccessControlCreateWithFlags(nil, kSecAttrAccessibleWhenUnlockedThisDeviceOnly, [.privateKeyUsage, .biometryCurrentSet], nil) else { return 0 }
                key = try SecureEnclave.P256.KeyAgreement.PrivateKey(compactRepresentable: false, accessControl: acl, authenticationContext: context)
                peer = P256.KeyAgreement.PrivateKey(compactRepresentable: true).publicKey
            } else {
                guard length > 65, length <= capacity else { return 0 }
                peer = try P256.KeyAgreement.PublicKey(x963Representation: Data(bytes: blob, count: 65))
                key = try SecureEnclave.P256.KeyAgreement.PrivateKey(dataRepresentation: Data(bytes: blob.advanced(by: 65), count: length - 65), authenticationContext: context)
            }
            let shared = try key.sharedSecretFromKeyAgreement(with: peer)
            let derived = shared.hkdfDerivedSymmetricKey(using: SHA256.self, salt: Data(bytes: label, count: 64), sharedInfo: Data("DashPay Desktop/Touch ID/v1".utf8), outputByteCount: 32)
            let record = peer.x963Representation + key.dataRepresentation
            guard record.count <= capacity else { return 0 }
            record.copyBytes(to: blob, count: record.count)
            derived.withUnsafeBytes { bytes in
                UnsafeMutableRawBufferPointer(start: output, count: 32).copyMemory(from: bytes)
            }
            return record.count
        } catch {
            return 0
        }
    }
}
