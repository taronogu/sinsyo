/// The keystore reported a failure. 鍵保管庫が失敗を返した。
#[derive(Debug, PartialEq, Eq)]
pub struct PlatformError;

/// What the OS keystore provides. Implemented in Kotlin and Swift; tests use
/// an in-memory stand-in.
/// OS の鍵保管庫が提供するもの。Kotlin と Swift で実装し、試験ではメモリー上の代用品を使う。
pub trait Platform {
    /// Wraps `plain` with the hardware key (HWK), which cannot be exported and
    /// works only while the device is unlocked.
    /// 取り出せないハードウェアの鍵で包む。端末のロック解除中だけ使える。
    fn seal(&self, plain: &[u8]) -> Result<Vec<u8>, PlatformError>;

    /// Reverses [`Platform::seal`]. `seal` の逆。
    fn unseal(&self, sealed: &[u8]) -> Result<Vec<u8>, PlatformError>;

    /// Wrong-passcode count, kept in keystore-protected storage so that
    /// restoring app files does not reset it.
    /// 誤り回数。アプリのファイルを戻しても元に戻らないよう、保管庫で守られた領域に置く。
    fn fail_count(&self) -> Result<u32, PlatformError>;

    /// Stores the count durably before returning. 戻る前に確実に書き込む。
    fn set_fail_count(&self, count: u32) -> Result<(), PlatformError>;

    /// Deletes the hardware key and the count (spec 7.4, step 3).
    /// ハードウェアの鍵と誤り回数を消す。
    fn destroy(&self) -> Result<(), PlatformError>;
}
