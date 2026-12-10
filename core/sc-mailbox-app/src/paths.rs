//! Where the app keeps its files, and the lock that keeps two copies off the
//! same data.
//! アプリがファイルを置く場所と、同じデータで 2 つ動かさないための鍵。

use std::fs::{File, TryLockError};
use std::path::{Path, PathBuf};

/// Folder name under the per-user data location. 利用者ごとの保存場所に作るフォルダーの名前。
const APP_DIR: &str = "sc-term-mailbox";
const LOCK_FILE: &str = "lock";
/// Arti's guard state; kept across a reset. Arti のガードの状態。初期化でも残す。
pub const TOR_STATE_DIR: &str = "tor-state";
/// Downloaded directory documents. 取得したディレクトリ文書。
pub const TOR_CACHE_DIR: &str = "tor-cache";
#[cfg(windows)]
const HELPER_FILE: &str = "lyrebird.exe";
#[cfg(not(windows))]
const HELPER_FILE: &str = "lyrebird";
#[cfg(unix)]
const OWNER_ONLY: u32 = 0o700;

/// Why the data folder cannot be used. データのフォルダーを使えない理由。
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Another copy of the app holds the folder. 別のアプリが同じフォルダーを使っている。
    #[error("another copy is running on this data")]
    InUse,
    /// The OS names no per-user location. OS から利用者ごとの保存場所を得られない。
    #[error("no per-user data location")]
    NoHome,
    /// The folder could not be made or locked. フォルダーを作れない、または鍵を掛けられない。
    #[error("storage failed: {0}")]
    Io(#[from] std::io::Error),
}

/// The per-user data folder of the windowed app.
/// 画面つきアプリの、利用者ごとのデータのフォルダー。
pub fn data_dir() -> Result<PathBuf, Error> {
    base_dir()
        .map(|base| base.join(APP_DIR))
        .ok_or(Error::NoHome)
}

#[cfg(target_os = "macos")]
fn base_dir() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;

    Some(PathBuf::from(home).join("Library/Application Support"))
}

#[cfg(windows)]
fn base_dir() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(PathBuf::from)
}

#[cfg(all(unix, not(target_os = "macos")))]
fn base_dir() -> Option<PathBuf> {
    if let Some(data) = std::env::var_os("XDG_DATA_HOME").filter(|data| !data.is_empty()) {
        return Some(PathBuf::from(data));
    }
    let home = std::env::var_os("HOME")?;

    Some(PathBuf::from(home).join(".local/share"))
}

/// The bridge program shipped beside this executable, if it is there.
/// 実行ファイルの隣に同梱したブリッジ用プログラム。あれば返す。
pub fn helper() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let helper = exe.parent()?.join(HELPER_FILE);

    helper.is_file().then_some(helper)
}

/// Holds the data folder for this process; released when dropped or when the
/// process ends.
/// このプロセスがデータのフォルダーを使っている印。破棄するか、プロセスが終わると外れる。
#[derive(Debug)]
pub struct Lock {
    _file: File,
}

impl Lock {
    /// Makes `dir` for this user only and takes its lock.
    /// `dir` をこの利用者専用で作り、鍵を掛ける。
    pub fn take(dir: &Path) -> Result<Self, Error> {
        make_private(dir)?;
        let file = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.join(LOCK_FILE))?;

        match file.try_lock() {
            Ok(()) => Ok(Self { _file: file }),
            Err(TryLockError::WouldBlock) => Err(Error::InUse),
            Err(TryLockError::Error(error)) => Err(Error::Io(error)),
        }
    }
}

/// True for the files a reset must keep: the lock in use and what the app
/// itself stores beside the mailbox.
/// 初期化で残すファイルなら真。使用中の鍵と、預かり役のデータ以外にアプリが置くもの。
pub fn survives_reset(name: &std::ffi::OsStr) -> bool {
    [
        LOCK_FILE,
        TOR_STATE_DIR,
        TOR_CACHE_DIR,
        crate::route::ROUTE_FILE,
    ]
    .iter()
    .any(|kept| name == *kept)
}

// Windows keeps %APPDATA% to its user already.
// Windows の %APPDATA% は、もともと本人専用。
fn make_private(dir: &Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, OWNER_ONLY);
    builder.create(dir)?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(OWNER_ONLY))?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn second_lock_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");

        let first = Lock::take(&data).unwrap();
        assert!(matches!(Lock::take(&data), Err(Error::InUse)));

        drop(first);
        assert!(Lock::take(&data).is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn data_folder_is_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");

        let _lock = Lock::take(&data).unwrap();

        let mode = std::fs::metadata(&data).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, OWNER_ONLY);
    }

    #[test]
    fn reset_keeps_only_the_apps_own_files() {
        assert!(survives_reset(std::ffi::OsStr::new(LOCK_FILE)));
        assert!(survives_reset(std::ffi::OsStr::new(TOR_STATE_DIR)));
        assert!(!survives_reset(std::ffi::OsStr::new("mailbox.state")));
        assert!(!survives_reset(std::ffi::OsStr::new("onion.key")));
    }
}
