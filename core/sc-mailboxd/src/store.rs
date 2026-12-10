//! The files of a mailbox. Everything it stores about its owners is sealed
//! with its own storage key (spec 6.4), and each change rewrites one small
//! file, never the blobs.
//! 預かり役のファイル。持ち主について保存するものは、全て自分の保存鍵で暗号化する（仕様 6.4）。
//! 変更のたびに書き直すのは小さいファイル 1 つで、塊は書き直さない。
//!
//! ```text
//!  <dir>/storage.key           32 random bytes, made at the first start
//!  <dir>/mailbox.state         personal: owner, keys, boxes (no blobs)
//!  <dir>/public.state          public: the blob numbers promised so far
//!  <dir>/tenants/<32 hex>      public: one registration; the name is a MAC of its number
//!  <dir>/tenants/<32 hex>.log  public: its journal, the deposits made since that record
//!                              was written: `length(4) || sealed entry`, one after another
//!  <dir>/blobs/<xx>/<16 hex>   one blob; the name is its number, xx its low byte
//! ```
//!
//! A state file is written under another name, synced and renamed, so a
//! crash leaves the old content or the new, never a torn one. A blob is
//! written once and synced; one that a crash cut short does not open. A
//! journal grows by one synced entry per deposit and is removed when its
//! record is written again; an entry cut short ends it.
//! 状態のファイルは、別名で書き、同期してから改名する。途中で落ちても、古い内容か新しい内容の
//! どちらかが残り、書きかけにはならない。塊は 1 回だけ書いて同期する。異常終了で途中までに
//! なった塊は、開けない。追記のファイルは、預け入れ 1 件ごとに 1 件を足して同期し、記録を
//! 書き直すときに消す。途中までの記録があれば、そこで終わりとして読む。

use std::collections::BTreeSet;
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use sc_crypto::{KEY_LEN, Label, Secret};
use sc_mailbox::Blobs;

use crate::Error;

const KEY_FILE: &str = "storage.key";
const BLOBS_DIR: &str = "blobs";
const TMP_SUFFIX: &str = ".tmp";
const NAME_BYTES: usize = 16;
// One folder per low byte of the blob number keeps folders small.
// 塊の番号の下位 1 バイトごとにフォルダーを分け、1 つのフォルダーを小さく保つ。
const FANOUT: u64 = 256;
#[cfg(unix)]
const PRIVATE_FILE_MODE: u32 = 0o600;
#[cfg(unix)]
const PRIVATE_DIR_MODE: u32 = 0o700;

/// What a key is derived for. 鍵の用途。
#[derive(Clone, Copy)]
enum Purpose {
    /// The state files. 状態のファイル。
    State,
    /// The blobs. 塊。
    Blob,
    /// File names of registrations. 登録のファイル名。
    Name,
}

impl Purpose {
    fn context(self) -> &'static [u8] {
        match self {
            Self::State => b"state",
            Self::Blob => b"blob",
            Self::Name => b"name",
        }
    }
}

/// The folder of one mailbox and its storage key. 預かり役 1 つのフォルダーと、その保存鍵。
pub(crate) struct Vault {
    dir: PathBuf,
    root: Secret,
    /// Bytes of the blob files: counted once at the start, then kept by
    /// every [`FileBlobs`] of this vault.
    /// 塊のファイルのバイト数。起動のときに 1 回数え、以後は `FileBlobs` が増減する。
    blob_bytes: Arc<AtomicU64>,
}

impl Vault {
    /// Opens `dir`, making the storage key at the first start.
    /// `dir` を開く。初回の起動では、保存鍵を作る。
    pub(crate) fn open(dir: &Path) -> Result<Self, Error> {
        private_dir(dir)?;
        let path = dir.join(KEY_FILE);
        let root = match read_whole(&path)? {
            Some(bytes) => <[u8; KEY_LEN]>::try_from(bytes).map_err(|_| Error::Corrupt)?,
            None => {
                let mut fresh = [0u8; KEY_LEN];
                sc_crypto::fill(&mut fresh).map_err(|_| Error::Corrupt)?;
                write_whole(&path, &fresh)?;
                fresh
            }
        };

        Ok(Self {
            dir: dir.to_path_buf(),
            root: Secret::new(root),
            blob_bytes: Arc::new(AtomicU64::new(counted_bytes(&dir.join(BLOBS_DIR)))),
        })
    }

    fn key(&self, purpose: Purpose) -> Secret {
        sc_crypto::derive(self.root.bytes(), Label::MailStore, &[purpose.context()])
    }

    /// Seals `bytes` into the file `name` (a path below the folder). The
    /// name is authenticated too, so a file cannot stand in for another.
    /// `bytes` を暗号化して、ファイル `name`（フォルダーからの相対パス）に書く。名前も認証
    /// するので、ファイルを別のファイルの代わりに置くことはできない。
    pub(crate) fn write(&self, name: &str, bytes: &[u8]) -> Result<(), Error> {
        let sealed = sc_crypto::seal(&self.key(Purpose::State), name.as_bytes(), bytes)
            .map_err(|_| Error::Corrupt)?;
        let path = self.dir.join(name);
        if let Some(parent) = path.parent() {
            private_dir(parent)?;
        }

        Ok(write_whole(&path, &sealed)?)
    }

    /// The content of the file `name`; `None` when there is no such file.
    /// ファイル `name` の中身。ファイルがなければ `None`。
    pub(crate) fn read(&self, name: &str) -> Result<Option<Vec<u8>>, Error> {
        let Some(sealed) = read_whole(&self.dir.join(name))? else {
            return Ok(None);
        };

        sc_crypto::open(&self.key(Purpose::State), name.as_bytes(), &sealed)
            .map(Some)
            .map_err(|_| Error::Corrupt)
    }

    /// Seals `bytes` and adds them to the end of the journal `name` as
    /// `length(4) || sealed`, synced. The file before them stays as it is.
    /// `bytes` を暗号化し、追記のファイル `name` の末尾に `長さ(4) || 暗号文` として足して、
    /// 同期する。それより前の部分は、書き直さない。
    pub(crate) fn append(&self, name: &str, bytes: &[u8]) -> Result<(), Error> {
        let sealed = sc_crypto::seal(&self.key(Purpose::State), name.as_bytes(), bytes)
            .map_err(|_| Error::Corrupt)?;
        let mut entry = (sealed.len() as u32).to_be_bytes().to_vec();
        entry.extend_from_slice(&sealed);
        let path = self.dir.join(name);
        if let Some(parent) = path.parent() {
            private_dir(parent)?;
        }

        let is_new = !path.exists();
        let mut file = private_log(&path)?;
        file.write_all(&entry)?;
        sync(&file)?;
        if is_new {
            sync_parent(&path);
        }

        Ok(())
    }

    /// The entries of the journal `name`, in order; none when there is no
    /// such file. The first entry that does not open ends the journal: a
    /// crash cut it short.
    /// 追記のファイル `name` の中身。順に返す。ファイルがなければ空。開けない記録があれば、
    /// そこで終わりとする。異常終了で、途中までしか書けなかったもの。
    pub(crate) fn read_log(&self, name: &str) -> Result<Vec<Vec<u8>>, Error> {
        let Some(bytes) = read_whole(&self.dir.join(name))? else {
            return Ok(Vec::new());
        };
        let key = self.key(Purpose::State);
        let mut rest = bytes.as_slice();
        let mut entries = Vec::new();
        while let Some(sealed) = crate::take_part(&mut rest) {
            let Ok(entry) = sc_crypto::open(&key, name.as_bytes(), sealed) else {
                break;
            };
            entries.push(entry);
        }

        Ok(entries)
    }

    /// Removes the file `name`; one that is not there counts as removed.
    /// ファイル `name` を消す。ないファイルは、消したものとして扱う。
    pub(crate) fn remove(&self, name: &str) -> Result<(), Error> {
        match std::fs::remove_file(self.dir.join(name)) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
            _ => Ok(()),
        }
    }

    /// True when the file `name` exists. ファイル `name` があれば真。
    pub(crate) fn has(&self, name: &str) -> bool {
        self.dir.join(name).exists()
    }

    /// The names of the files in the folder `name`, without those a crash
    /// left half-written (they are removed).
    /// フォルダー `name` にあるファイルの名前。異常終了で書きかけのまま残ったものは、消して除く。
    pub(crate) fn list(&self, name: &str) -> Vec<String> {
        let Ok(entries) = std::fs::read_dir(self.dir.join(name)) else {
            return Vec::new();
        };
        let mut names = Vec::new();
        for entry in entries.flatten() {
            let Ok(file) = entry.file_name().into_string() else {
                continue;
            };
            if file.ends_with(TMP_SUFFIX) {
                let _ = std::fs::remove_file(entry.path());
                continue;
            }
            names.push(file);
        }

        names
    }

    /// A file name for `id` that tells nothing about it without the key.
    /// `id` のためのファイル名。鍵がなければ、名前から `id` は分からない。
    pub(crate) fn name_of(&self, id: &[u8]) -> String {
        let tag = sc_crypto::mac(&self.key(Purpose::Name), &[id]);

        hex(&tag[..NAME_BYTES])
    }

    /// True when `name` has the form [`Self::name_of`] gives.
    /// `name` が、`name_of` の返す形なら真。
    pub(crate) fn is_name(name: &str) -> bool {
        let is_hex = |byte: u8| matches!(byte, b'0'..=b'9' | b'a'..=b'f');

        name.len() == 2 * NAME_BYTES && name.bytes().all(is_hex)
    }

    /// The keeper of this mailbox's blobs. この預かり役の塊の保管場所。
    pub(crate) fn blobs(&self) -> FileBlobs {
        FileBlobs {
            dir: self.dir.join(BLOBS_DIR),
            key: self.key(Purpose::Blob),
            bytes: self.blob_bytes.clone(),
        }
    }

    /// Bytes the blobs and the files named take on disk.
    /// 塊と、指定したファイルが、ディスクで占めるバイト数。
    pub(crate) fn stored_bytes(&self, names: &[&str]) -> u64 {
        let named: u64 = names.iter().map(|name| size_of(&self.dir.join(name))).sum();

        named + self.blob_bytes.load(Ordering::Relaxed)
    }
}

/// Blobs in files, each sealed under its number. 塊をファイルに置く。番号ごとに暗号化する。
pub struct FileBlobs {
    dir: PathBuf,
    key: Secret,
    bytes: Arc<AtomicU64>,
}

impl FileBlobs {
    fn path(&self, seq: u64) -> PathBuf {
        self.dir
            .join(format!("{:02x}", seq % FANOUT))
            .join(format!("{seq:016x}"))
    }

    /// Removes every blob file whose number is not in `keep`: a blob written
    /// just before a crash, whose state was not stored.
    /// 番号が `keep` にない塊のファイルを消す。異常終了の直前に書かれ、状態が保存されなかった塊。
    pub(crate) fn keep_only(&self, keep: &BTreeSet<u64>) {
        for path in blob_files(&self.dir) {
            let name = path.file_name().and_then(|name| name.to_str());
            let seq = name.and_then(|name| u64::from_str_radix(name, 16).ok());
            if seq.is_none_or(|seq| !keep.contains(&seq)) {
                let _ = std::fs::remove_file(path);
            }
        }
        // The sweep meets files the count never saw; it runs once, at the
        // start, so the files are counted afresh.
        // ここで消すファイルには、合計に入っていないものがある。起動のときに 1 回だけ
        // 走るので、数え直す。
        self.bytes
            .store(counted_bytes(&self.dir), Ordering::Relaxed);
    }

    /// Takes `size` off the count; never below zero, whatever was put in
    /// the folder behind this keeper's back.
    /// 合計から `size` を引く。フォルダーに外から何を置かれても、0 より下にはしない。
    fn uncount(&self, size: u64) {
        let less = |total: u64| Some(total.saturating_sub(size));
        let _ = self
            .bytes
            .try_update(Ordering::Relaxed, Ordering::Relaxed, less);
    }
}

impl Blobs for FileBlobs {
    fn put(&mut self, seq: u64, blob: &[u8]) -> Result<(), sc_mailbox::Error> {
        let failed = |_| sc_mailbox::Error::Storage;
        let sealed = sc_crypto::seal(&self.key, &seq.to_be_bytes(), blob)
            .map_err(|_| sc_mailbox::Error::Storage)?;
        let path = self.path(seq);
        if let Some(parent) = path.parent() {
            private_dir(parent).map_err(failed)?;
        }

        // Written once under its own name, which is never used again, so no
        // rename is needed: a blob cut short by a crash does not open, and
        // the mailbox then forgets it.
        // 自分だけの名前で 1 回だけ書く。名前は使い回さないので、改名は要らない。異常終了で
        // 途中までしか書けなかった塊は開けず、預かり役はその塊を忘れる。
        let before = size_of(&path);
        let written = write_synced(&path, &sealed);
        // Counted as it is on disk: a file cut short stays until the next start.
        // ディスクにある大きさで数える。途中までのファイルは、次の起動まで残る。
        self.bytes.fetch_add(size_of(&path), Ordering::Relaxed);
        self.uncount(before);

        written.map_err(failed)
    }

    fn get(&self, seq: u64) -> Option<Vec<u8>> {
        let sealed = std::fs::read(self.path(seq)).ok()?;

        sc_crypto::open(&self.key, &seq.to_be_bytes(), &sealed).ok()
    }

    fn delete(&mut self, seq: u64) {
        let path = self.path(seq);
        let size = size_of(&path);
        if std::fs::remove_file(path).is_ok() {
            self.uncount(size);
        }
    }
}

/// Every file two levels below `dir`. `dir` の 2 段下にあるファイルの全部。
fn blob_files(dir: &Path) -> Vec<PathBuf> {
    let entries_of = |dir: &Path| -> Vec<PathBuf> {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return Vec::new();
        };

        entries.flatten().map(|entry| entry.path()).collect()
    };

    entries_of(dir)
        .iter()
        .flat_map(|folder| entries_of(folder))
        .collect()
}

/// Bytes the file at `path` takes; none when it is not there.
/// `path` のファイルのバイト数。なければ 0。
fn size_of(path: &Path) -> u64 {
    std::fs::metadata(path).map_or(0, |file| file.len())
}

/// Bytes of every blob file below `dir`, by looking at each one.
/// `dir` の下の塊のファイルを 1 つずつ見て数えたバイト数。
fn counted_bytes(dir: &Path) -> u64 {
    blob_files(dir).iter().map(|path| size_of(path)).sum()
}

fn write_synced(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut file = private_file(path)?;
    file.write_all(bytes)?;

    sync(&file)
}

/// Writes `bytes` to `path` so that a crash leaves the old file or the new.
/// `bytes` を `path` に書く。途中で落ちても、古いファイルか新しいファイルが残る。
/// The content of the file at `path`; `None` only when there is no such
/// file. A file that is there and cannot be read is an error: taking it for
/// a first start would make a new key over the old one.
/// `path` のファイルの中身。`None` は、ファイルがないときだけ。あるのに読めないファイルは
/// エラーにする。初回の起動として扱うと、古い鍵の上に新しい鍵を作ってしまう。
pub(crate) fn read_whole(path: &Path) -> std::io::Result<Option<Vec<u8>>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

pub(crate) fn write_whole(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(TMP_SUFFIX);
    let tmp = PathBuf::from(tmp);

    let mut file = private_file(&tmp)?;
    file.write_all(bytes)?;
    sync(&file)?;
    drop(file);
    std::fs::rename(&tmp, path)?;
    sync_parent(path);

    Ok(())
}

// The new name must reach the disk too. Not every system can sync a
// folder; the rename is whole either way.
// 新しい名前も、ディスクに届かせる。フォルダーを同期できない OS もある。その場合も、
// 改名そのものは途中の状態にならない。
fn sync_parent(path: &Path) {
    if let Some(parent) = path.parent()
        && let Ok(folder) = File::open(parent)
    {
        let _ = sync(&folder);
    }
}

/// Has the system write `file` out, as the phones' store does. On Apple
/// systems this stops short of making the drive empty its cache: after a
/// power cut the last writes may be missing there.
/// OS に `file` を書き出させる。端末の保存と同じ扱い。Apple の OS では、ドライブのキャッシュ
/// までは書き出させない。停電の直後は、最後の書き込みが欠けることがある。
#[cfg(unix)]
fn sync(file: &File) -> std::io::Result<()> {
    Ok(rustix::fs::fsync(file)?)
}

#[cfg(not(unix))]
fn sync(file: &File) -> std::io::Result<()> {
    file.sync_all()
}

/// A new file that only this user can read. この利用者だけが読める、新しいファイル。
fn private_file(path: &Path) -> std::io::Result<File> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, PRIVATE_FILE_MODE);

    options.open(path)
}

/// A file that only this user can read, written at its end.
/// この利用者だけが読めるファイル。末尾に書き足す。
fn private_log(path: &Path) -> std::io::Result<File> {
    let mut options = std::fs::OpenOptions::new();
    options.append(true).create(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, PRIVATE_FILE_MODE);

    options.open(path)
}

/// Makes `dir` and its parents, for this user only. `dir` とその親を、この利用者だけが使える形で作る。
fn private_dir(dir: &Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, PRIVATE_DIR_MODE);

    builder.create(dir)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A key that is there but cannot be read is not a first start: making a
    /// new one would lose everything the old one sealed, and the address.
    /// あるのに読めない鍵は、初回の起動ではない。新しい鍵を作ると、古い鍵で封じたものと
    /// アドレスを全て失う。
    #[cfg(unix)]
    #[test]
    fn a_key_that_cannot_be_read_is_not_replaced() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        drop(Vault::open(dir.path()).unwrap());
        let onion = crate::load_onion(dir.path()).unwrap().address();
        let unreadable = std::fs::Permissions::from_mode(0o000);
        let readable = std::fs::Permissions::from_mode(PRIVATE_FILE_MODE);
        let files = [
            dir.path().join(KEY_FILE),
            dir.path().join(crate::ONION_FILE),
        ];
        let before: Vec<Vec<u8>> = files
            .iter()
            .map(|file| std::fs::read(file).unwrap())
            .collect();

        for file in &files {
            std::fs::set_permissions(file, unreadable.clone()).unwrap();
        }
        assert!(Vault::open(dir.path()).is_err());
        assert!(crate::load_onion(dir.path()).is_err());

        for file in &files {
            std::fs::set_permissions(file, readable.clone()).unwrap();
        }
        let after: Vec<Vec<u8>> = files
            .iter()
            .map(|file| std::fs::read(file).unwrap())
            .collect();
        assert_eq!(after, before);
        assert_eq!(crate::load_onion(dir.path()).unwrap().address(), onion);
    }

    /// The same for a state file: unreadable is not "no such file".
    /// 状態のファイルも同じ。読めないことは、「ファイルがない」ではない。
    #[cfg(unix)]
    #[test]
    fn a_file_that_cannot_be_read_is_not_taken_as_missing() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        vault.write("a.state", b"paired").unwrap();
        let file = dir.path().join("a.state");
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o000)).unwrap();

        assert!(vault.read("a.state").is_err());
        assert_eq!(vault.read("none.state").unwrap(), None);
    }

    #[test]
    fn files_are_sealed_and_bound_to_their_name() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        vault.write("a.state", b"registration of somebody").unwrap();

        let on_disk = std::fs::read(dir.path().join("a.state")).unwrap();
        assert!(!on_disk.windows(4).any(|window| window == b"some"));
        assert_eq!(
            vault.read("a.state").unwrap().unwrap(),
            b"registration of somebody"
        );
        assert!(vault.read("none").unwrap().is_none());

        // Moved under another name, or opened with another mailbox's key.
        std::fs::copy(dir.path().join("a.state"), dir.path().join("b.state")).unwrap();
        assert!(vault.read("b.state").is_err());
        let other = tempfile::tempdir().unwrap();
        std::fs::copy(dir.path().join("a.state"), other.path().join("a.state")).unwrap();
        assert!(Vault::open(other.path()).unwrap().read("a.state").is_err());
    }

    #[test]
    fn a_journal_grows_sealed_and_reads_up_to_a_torn_end() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        let file = dir.path().join("tenants/aa.log");
        assert!(vault.read_log("tenants/aa.log").unwrap().is_empty());

        vault.append("tenants/aa.log", b"deposit one").unwrap();
        let first = std::fs::read(&file).unwrap();
        vault.append("tenants/aa.log", b"deposit two").unwrap();
        let both = std::fs::read(&file).unwrap();

        assert!(both.starts_with(&first));
        assert!(!both.windows(7).any(|window| window == b"deposit"));
        assert_eq!(
            vault.read_log("tenants/aa.log").unwrap(),
            [b"deposit one".to_vec(), b"deposit two".to_vec()]
        );

        // A crash cut the last entry short; under another name none opens.
        std::fs::write(&file, &both[..both.len() - 1]).unwrap();
        assert_eq!(
            vault.read_log("tenants/aa.log").unwrap(),
            [b"deposit one".to_vec()]
        );
        std::fs::copy(&file, dir.path().join("tenants/bb.log")).unwrap();
        assert!(vault.read_log("tenants/bb.log").unwrap().is_empty());
    }

    #[test]
    fn the_key_stays_the_same_over_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        Vault::open(dir.path())
            .unwrap()
            .write("a.state", b"x")
            .unwrap();

        let again = Vault::open(dir.path()).unwrap();
        assert_eq!(again.read("a.state").unwrap().unwrap(), b"x");
        std::fs::write(dir.path().join(KEY_FILE), [0; 5]).unwrap();
        assert!(Vault::open(dir.path()).is_err());
    }

    #[test]
    fn blobs_are_sealed_files_that_can_be_cleaned_up() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        let mut blobs = vault.blobs();
        let blob = vec![0x41; 1024];
        for seq in [1, 2, 257] {
            blobs.put(seq, &blob).unwrap();
        }

        let file = dir.path().join("blobs/01/0000000000000001");
        let on_disk = std::fs::read(&file).unwrap();
        assert!(!on_disk.windows(8).any(|window| window == [0x41; 8]));
        assert_eq!(blobs.get(1).unwrap(), blob);
        // A blob file under another number does not open.
        std::fs::copy(&file, dir.path().join("blobs/01/0000000000000101")).unwrap();
        assert!(blobs.get(257).is_none());

        blobs.delete(2);
        assert!(blobs.get(2).is_none());
        std::fs::write(dir.path().join("blobs/01/junk.tmp"), b"torn").unwrap();
        blobs.keep_only(&BTreeSet::from([1]));
        assert!(blobs.get(1).is_some());
        assert_eq!(blob_files(&dir.path().join(BLOBS_DIR)).len(), 1);
        assert_eq!(vault.stored_bytes(&[]), on_disk.len() as u64);
    }

    /// `cargo test -p sc-mailboxd --release stored_size_timings -- --ignored --nocapture`
    #[test]
    #[ignore = "timing only"]
    fn stored_size_timings() {
        const ROUNDS: u32 = 5;
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        let mut blobs = vault.blobs();
        let mut count = 0;

        for until in [100, 1000, 10_000] {
            for seq in count..until {
                // Unsynced: only the number of files matters here.
                std::fs::create_dir_all(blobs.path(seq).parent().unwrap()).unwrap();
                std::fs::write(blobs.path(seq), [0u8; 64]).unwrap();
            }
            count = until;

            let start = std::time::Instant::now();
            for _ in 0..ROUNDS {
                counted_bytes(&dir.path().join(BLOBS_DIR));
            }
            let counted = start.elapsed() / ROUNDS;
            let start = std::time::Instant::now();
            for _ in 0..ROUNDS {
                vault.stored_bytes(&[crate::STATE_FILE]);
            }
            let kept = start.elapsed() / ROUNDS;
            println!("{count} blobs: count={counted:?} running total={kept:?}");
        }

        let start = std::time::Instant::now();
        blobs.put(count, &[0u8; 4096]).unwrap();
        println!("one synced put: {:?}", start.elapsed());
    }

    /// The size shown is a running total; it must equal what a count over
    /// all files gives, after every kind of change and after a restart.
    /// 表示する大きさは、増減で保つ合計。どの変更の後も、起動し直した後も、全ファイルを
    /// 数えた値と同じでなければならない。
    #[test]
    fn the_running_size_equals_a_count_of_the_files() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join(BLOBS_DIR);
        let vault = Vault::open(dir.path()).unwrap();
        let mut blobs = vault.blobs();
        let same = |vault: &Vault| assert_eq!(vault.stored_bytes(&[]), counted_bytes(&folder));
        assert_eq!(vault.stored_bytes(&[]), 0);

        for seq in 0..300 {
            blobs.put(seq, &vec![0x41; 1 + seq as usize]).unwrap();
        }
        same(&vault);
        assert!(vault.stored_bytes(&[]) > 0);

        // Written again, deleted, deleted twice, never there.
        blobs.put(7, &[0x42; 9000]).unwrap();
        for seq in [1, 2, 2, 299, 5000] {
            blobs.delete(seq);
        }
        same(&vault);

        // A second keeper of the same vault shares the count.
        vault.blobs().put(400, &[0; 64]).unwrap();
        vault.blobs().keep_only(&(0..100).collect());
        same(&vault);

        vault.write("a.state", b"registrations").unwrap();
        let state = size_of(&dir.path().join("a.state"));
        assert_eq!(
            vault.stored_bytes(&["a.state", "none"]),
            counted_bytes(&folder) + state
        );

        let again = Vault::open(dir.path()).unwrap();
        same(&again);
        assert_eq!(again.stored_bytes(&[]), vault.stored_bytes(&[]));
    }

    #[test]
    fn names_tell_nothing_without_the_key() {
        let (one, two) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let vault = Vault::open(one.path()).unwrap();
        let name = vault.name_of(&[7; 16]);

        assert_eq!(name.len(), 2 * NAME_BYTES);
        assert_eq!(name, vault.name_of(&[7; 16]));
        assert_ne!(name, vault.name_of(&[8; 16]));
        assert_ne!(name, Vault::open(two.path()).unwrap().name_of(&[7; 16]));
        assert!(Vault::is_name(&name));
        assert!(!Vault::is_name(".DS_Store"));
        assert!(!Vault::is_name(&name.to_uppercase()));
    }

    #[test]
    fn half_written_files_are_not_listed() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        vault.write("tenants/aa", b"x").unwrap();
        std::fs::write(dir.path().join("tenants/bb.tmp"), b"torn").unwrap();

        assert_eq!(vault.list("tenants"), ["aa"]);
        assert!(!dir.path().join("tenants/bb.tmp").exists());
        assert!(vault.has("tenants/aa"));
        vault.remove("tenants/aa").unwrap();
        vault.remove("tenants/aa").unwrap();
        assert!(vault.list("tenants").is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn files_are_for_this_user_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        vault.blobs().put(1, &[0; 16]).unwrap();
        let mode_of = |name: &str| {
            let meta = std::fs::metadata(dir.path().join(name)).unwrap();
            meta.permissions().mode() & 0o777
        };

        assert_eq!(mode_of(KEY_FILE), PRIVATE_FILE_MODE);
        assert_eq!(mode_of("blobs/01/0000000000000001"), PRIVATE_FILE_MODE);
        assert_eq!(mode_of("blobs"), PRIVATE_DIR_MODE);
    }
}
