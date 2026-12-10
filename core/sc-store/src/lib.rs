//! Key hierarchy, passcode, wipe, trusted time (spec 7).
//!
//! ```text
//!  passcode ─Argon2id─▶ stretched ─┬─ HKDF with S2 ─▶ BSK ─▶ boot data (bridge, time record)
//!                                  └─ HKDF with S  ─▶ DSK ─▶ database rows
//!  S and S2 are sealed by the OS keystore (HWK) and never leave it in the clear.
//! ```
//!
//! Start-up order (spec 7.3): [`enter`] checks the passcode and opens only the
//! boot data; the app then gets the time from Tor; [`Entered::open`] checks
//! the time and opens the database.
//! 起動の順序: `enter` はパスコードを確かめ、起動用のデータだけを開く。アプリが Tor で
//! 時刻を得た後、`Entered::open` が時刻を検査してデータベースを開く。

mod boot;
mod db;
#[cfg(test)]
mod passcode_tests;
mod platform;

pub use boot::{Entered, Setup, TorTime, create, enter, exists, wait_secs, wipe};
pub use db::{Batch, Named, Room, Row, RowId, Store, UnitEnd};
pub use platform::{Platform, PlatformError};

/// Wrong attempts before everything is erased (spec 7.2). 全削除までの誤り回数。
pub const MAX_FAILS: u32 = 10;
/// Clock rollback tolerated in Internet mode (spec 7.6). 時刻の戻りの許容幅。
pub const ROLLBACK_TOLERANCE_SECS: u64 = 3 * 60 * 60;
/// How far the device's clock may point back in local mode (spec 7.6).
/// ローカルモードで、端末の時計が戻っていてよい幅。
pub const LOCAL_ROLLBACK_TOLERANCE_SECS: u64 = 10 * 60;
/// Shortest and longest passcode (spec 7.2). パスコードの桁数の範囲。
pub const PASSCODE_MIN: usize = 6;
/// Longest passcode. パスコードの最長の桁数。
pub const PASSCODE_MAX: usize = 32;
/// Range of the auto-wipe period in days (spec 7.6). 自動全削除の期限の範囲（日）。
pub const WIPE_DAYS_MIN: u8 = 1;
/// Longest auto-wipe period. 自動全削除の期限の最長。
pub const WIPE_DAYS_MAX: u8 = 30;

/// Why the store could not be opened or changed. 開けなかった、または変更できなかった理由。
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum Error {
    /// Wrong passcode; `left` attempts remain before the wipe.
    /// パスコードが違う。全削除まで残り `left` 回。
    #[error("wrong passcode, {left} attempts left")]
    WrongPasscode {
        /// Attempts left. 残りの回数。
        left: u32,
    },
    /// Too soon after wrong passcodes: nothing was checked or counted.
    /// 誤りの直後で、まだ試せない。照合も、回数の加算もしていない。
    #[error("wait {secs} seconds")]
    Wait {
        /// Seconds until the next attempt. 次に試せるまでの秒数。
        secs: u64,
    },
    /// Everything was erased. The app shows the first-run screen and says
    /// nothing else (spec 7.4).
    /// 全て消去した。アプリは初回の画面を出し、何も表示しない。
    #[error("data erased")]
    Wiped,
    /// Not 6 to 32 digits, or a setting out of range. 桁数や設定値が範囲外。
    #[error("invalid input")]
    Invalid,
    /// The panic PIN equals the passcode. パニック削除 PIN がパスコードと同じ。
    #[error("panic PIN equals passcode")]
    SamePin,
    /// The OS keystore refused or failed. OS の鍵保管庫が失敗した。
    #[error("keystore failed")]
    Platform,
    /// Reading or writing files failed. ファイルの読み書きに失敗した。
    #[error("storage failed")]
    Io,
    /// Stored data does not decrypt or parse. 保存データを復号または解釈できない。
    #[error("stored data is damaged")]
    Corrupt,
    /// Nothing is set up in this directory yet. まだ何も設定されていない。
    #[error("not set up")]
    Missing,
    /// Local mode: the device's clock points too far back. Nothing was
    /// opened and nothing erased (spec 18.2).
    /// ローカルモードで、端末の時計が戻りすぎている。何も開かず、何も消していない。
    #[error("clock error")]
    Clock,
}
