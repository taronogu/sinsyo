package app.sc.term

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import java.io.File
import java.nio.ByteBuffer
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec
import uniffi.sc_ffi.Keystore

/**
 * The hardware key (HWK) of spec 7.1: an AES key that never leaves the
 * Android Keystore.
 * 仕様 7.1 のハードウェアの鍵。Android の鍵保管庫から出ない AES の鍵。
 */
class AndroidKeystore(context: Context) : Keystore {
    private val failFile = File(context.filesDir, FAIL_FILE)

    override fun seal(plain: ByteArray): ByteArray? = runCatching {
        val cipher = Cipher.getInstance(TRANSFORMATION)
        cipher.init(Cipher.ENCRYPT_MODE, key())
        cipher.iv + cipher.doFinal(plain)
    }.getOrNull()

    override fun unseal(`sealed`: ByteArray): ByteArray? = runCatching {
        val cipher = Cipher.getInstance(TRANSFORMATION)
        cipher.init(Cipher.DECRYPT_MODE, key(), GCMParameterSpec(TAG_BITS, `sealed`, 0, IV_BYTES))
        cipher.doFinal(`sealed`, IV_BYTES, `sealed`.size - IV_BYTES)
    }.getOrNull()

    // The count is sealed with the hardware key, so it cannot be forged or
    // read off the device. A missing file is an error, not zero: deleting it
    // must not reset the count.
    // 回数はハードウェアの鍵で封じるので、偽造も、端末の外での読み取りもできない。
    // ファイルがないときは 0 ではなくエラーにする。消しても回数は戻らない。
    override fun failCount(): UInt? {
        val bytes = runCatching { failFile.readBytes() }.getOrNull() ?: return null
        val plain = unseal(bytes) ?: return null
        if (plain.size != Int.SIZE_BYTES) {
            return null
        }

        return ByteBuffer.wrap(plain).int.toUInt()
    }

    override fun setFailCount(count: UInt): Boolean {
        val plain = ByteBuffer.allocate(Int.SIZE_BYTES).putInt(count.toInt()).array()
        val bytes = seal(plain) ?: return false

        // Synced before the rename: a power cut right after a wrong entry
        // must not lose the count.
        // 改名の前に同期する。誤入力の直後に電源が切れても、回数を失わない。
        return runCatching {
            val tmp = File(failFile.path + TMP_SUFFIX)
            java.io.FileOutputStream(tmp).use { out ->
                out.write(bytes)
                out.fd.sync()
            }
            tmp.renameTo(failFile)
        }.getOrDefault(false)
    }

    // The key is what makes the data unreadable: a failed delete is tried
    // once more rather than passed over.
    // データを読めなくするのは鍵の破棄。削除に失敗したら、見過ごさずにもう一度試す。
    override fun destroy() {
        repeat(DELETE_TRIES) {
            val gone = runCatching {
                store().deleteEntry(ALIAS)
                !store().containsAlias(ALIAS)
            }.getOrDefault(false)
            if (gone) {
                failFile.delete()
                return
            }
        }
        failFile.delete()
    }

    private fun store(): KeyStore = KeyStore.getInstance(PROVIDER).apply { load(null) }

    private fun key(): SecretKey {
        (store().getKey(ALIAS, null) as? SecretKey)?.let { return it }

        // Prefer StrongBox, then a key usable only while the device is
        // unlocked, then a plain hardware-backed key.
        // StrongBox、ロック解除中だけ使える鍵、通常のハードウェアの鍵の順に試す。
        for (strength in Strength.entries) {
            val key = runCatching { generate(strength) }.getOrNull() ?: continue
            if (works(key)) {
                return key
            }

            // Some devices create an unlocked-only key but cannot use it
            // without a secure lock screen; drop it and try the next kind.
            // 作れても、画面ロックがないと使えない機種がある。消して次の種類を試す。
            store().deleteEntry(ALIAS)
        }

        error("no hardware-backed key available")
    }

    private fun works(key: SecretKey): Boolean = runCatching {
        Cipher.getInstance(TRANSFORMATION).apply { init(Cipher.ENCRYPT_MODE, key) }.doFinal(ByteArray(1))
    }.isSuccess

    private fun generate(strength: Strength): SecretKey {
        val purposes = KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT
        val spec = KeyGenParameterSpec.Builder(ALIAS, purposes)
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
            .setKeySize(KEY_BITS)
            .setIsStrongBoxBacked(strength == Strength.STRONG_BOX)
            .setUnlockedDeviceRequired(strength != Strength.PLAIN)
            .build()

        return KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, PROVIDER).run {
            init(spec)
            generateKey()
        }
    }

    private enum class Strength { STRONG_BOX, UNLOCKED_ONLY, PLAIN }

    private companion object {
        const val PROVIDER = "AndroidKeyStore"
        const val ALIAS = "sc.hwk"
        const val TRANSFORMATION = "AES/GCM/NoPadding"
        const val KEY_BITS = 256
        const val IV_BYTES = 12
        const val TAG_BITS = 128
        const val FAIL_FILE = "fails"
        const val TMP_SUFFIX = ".tmp"
        const val DELETE_TRIES = 2
    }
}
