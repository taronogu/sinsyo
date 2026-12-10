use argon2::{Algorithm, Argon2, Params, Version};

use crate::Error;
use crate::secret::{KEY_LEN, Secret};

/// Salt size for passcode stretching. パスコードの引き伸ばしに使うソルト長。
pub const SALT_LEN: usize = 16;

/// Argon2id cost. The spec values are provisional until measured on the
/// slowest supported phone.
/// Argon2id の強さ。仕様の値は、下限の端末で測るまで暫定。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PwCost {
    /// Memory in KiB. メモリー量（KiB）。
    pub mem_kib: u32,
    /// Passes over the memory. 反復回数。
    pub passes: u32,
    /// Lanes. 並列数。
    pub lanes: u32,
}

impl PwCost {
    /// Spec 7.2: 64 MiB, 3 passes, 1 lane. 仕様 7.2: 64 MiB、反復 3、並列 1。
    pub const SPEC_V1: Self = Self {
        mem_kib: 64 * 1024,
        passes: 3,
        lanes: 1,
    };
}

/// Stretches a passcode with Argon2id (v1.3). パスコードを Argon2id で引き伸ばす。
pub fn stretch(passcode: &[u8], salt: &[u8; SALT_LEN], cost: PwCost) -> Result<Secret, Error> {
    let params = Params::new(cost.mem_kib, cost.passes, cost.lanes, Some(KEY_LEN))
        .map_err(|_| Error::PwHash)?;

    let mut out = [0u8; KEY_LEN];
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(passcode, salt, &mut out)
        .map_err(|_| Error::PwHash)?;

    Ok(Secret::new(out))
}
