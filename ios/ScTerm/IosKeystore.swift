import Foundation
import Security

/// The hardware key (HWK) of spec 7.1: a P-256 key that never leaves the
/// Secure Enclave. The wrong-passcode count is a keychain item.
/// 仕様 7.1 のハードウェアの鍵。Secure Enclave から出ない P-256 の鍵。誤り回数は
/// キーチェーンの項目。
final class IosKeystore: Keystore {
    func seal(plain: Data) -> Data? {
        guard let key = privateKey(), let open = SecKeyCopyPublicKey(key) else {
            return nil
        }

        return SecKeyCreateEncryptedData(open, Self.algorithm, plain as CFData, nil) as Data?
    }

    func unseal(sealed: Data) -> Data? {
        guard let key = privateKey() else {
            return nil
        }

        return SecKeyCreateDecryptedData(key, Self.algorithm, sealed as CFData, nil) as Data?
    }

    // A missing item is an error, not zero. 項目がないときは 0 ではなくエラー。
    func failCount() -> UInt32? {
        var query = Self.countQuery
        query[kSecReturnData as String] = true
        var found: CFTypeRef?
        guard SecItemCopyMatching(query as CFDictionary, &found) == errSecSuccess,
              let bytes = found as? Data, bytes.count == MemoryLayout<UInt32>.size
        else {
            return nil
        }

        return bytes.reduce(0) { $0 << 8 | UInt32($1) }
    }

    func setFailCount(count: UInt32) -> Bool {
        let bytes = withUnsafeBytes(of: count.bigEndian) { Data($0) }
        let update = [kSecValueData as String: bytes] as CFDictionary
        if SecItemUpdate(Self.countQuery as CFDictionary, update) == errSecSuccess {
            return true
        }

        var item = Self.countQuery
        item[kSecValueData as String] = bytes
        item[kSecAttrAccessible as String] = kSecAttrAccessibleWhenUnlockedThisDeviceOnly
        return SecItemAdd(item as CFDictionary, nil) == errSecSuccess
    }

    // Keychain items outlive the app, so the wipe removes them (spec 7.5).
    // キーチェーンの項目はアプリを消しても残るので、全削除で消す（仕様 7.5）。
    func destroy() {
        SecItemDelete(Self.keyQuery as CFDictionary)
        SecItemDelete(Self.countQuery as CFDictionary)
    }

    private func privateKey() -> SecKey? {
        var query = Self.keyQuery
        query[kSecReturnRef as String] = true
        var found: CFTypeRef?
        if SecItemCopyMatching(query as CFDictionary, &found) == errSecSuccess, let found {
            return (found as! SecKey)
        }

        return generate()
    }

    private func generate() -> SecKey? {
        guard let access = SecAccessControlCreateWithFlags(
            nil, kSecAttrAccessibleWhenUnlockedThisDeviceOnly, .privateKeyUsage, nil
        ) else {
            return nil
        }

        var attributes: [String: Any] = [
            kSecAttrKeyType as String: kSecAttrKeyTypeECSECPrimeRandom,
            kSecAttrKeySizeInBits as String: Self.keyBits,
            kSecPrivateKeyAttrs as String: [
                kSecAttrIsPermanent as String: true,
                kSecAttrApplicationTag as String: Self.tag,
                kSecAttrAccessControl as String: access,
            ],
        ]
        // The simulator has no Secure Enclave. シミュレーターには Secure Enclave がない。
        #if !targetEnvironment(simulator)
        attributes[kSecAttrTokenID as String] = kSecAttrTokenIDSecureEnclave
        #endif

        return SecKeyCreateRandomKey(attributes as CFDictionary, nil)
    }

    private static let algorithm = SecKeyAlgorithm.eciesEncryptionCofactorVariableIVX963SHA256AESGCM
    private static let keyBits = 256
    private static let tag = Data("sc.hwk".utf8)
    private static let keyQuery: [String: Any] = [
        kSecClass as String: kSecClassKey,
        kSecAttrApplicationTag as String: tag,
        kSecAttrKeyType as String: kSecAttrKeyTypeECSECPrimeRandom,
    ]
    private static let countQuery: [String: Any] = [
        kSecClass as String: kSecClassGenericPassword,
        kSecAttrService as String: "sc.fails",
    ]
}
