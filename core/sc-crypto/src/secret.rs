use zeroize::Zeroize;

/// Every symmetric key in suite v1 is 32 bytes. スイート v1 の共通鍵は全て 32 バイト。
pub const KEY_LEN: usize = 32;

/// A key that is wiped when dropped and never printed.
/// 破棄時に消去され、表示されない鍵。
#[derive(Clone)]
pub struct Secret([u8; KEY_LEN]);

impl Secret {
    /// Takes ownership of raw key bytes. 生の鍵バイト列を受け取る。
    pub fn new(bytes: [u8; KEY_LEN]) -> Self {
        Self(bytes)
    }

    /// Exposes the bytes to a primitive. 暗号部品に渡すために取り出す。
    pub fn bytes(&self) -> &[u8; KEY_LEN] {
        &self.0
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(..)")
    }
}
