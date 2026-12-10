//! The mailbox app in public mode (spec 6.5): an onion service anyone can
//! reach, serving many registrations.
//! 預かり専用アプリの公開モード（仕様 6.5）。誰でも接続できるオニオンサービスで、多数の登録に
//! 応える。
//!
//! ```text
//!  accept ─▶ (too many connections: closed)
//!         └▶ read request, at most one blob long ─▶ PublicMailbox::handle
//!                 ─▶ store the registrations that changed ─▶ write reply
//!                 └─ `Wait` on empty boxes ─▶ hold the reply until a blob for this
//!                                             registration arrives or the next request comes
//! ```
//!
//! Nothing is logged here: no line per connection, request or refusal
//! (spec 6.5.3).
//! ここでは、何もログに出さない。接続、要求、拒否のどれについても、行を出さない。

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use sc_engine::{Net, write_packet};
use sc_mailbox::{
    BoxId, Changes, Load, PublicMailbox, PublicSettings, Refusal, Reply, Request, Save, TenantId,
};
use sc_tor::OnionKey;
use tokio::sync::{Semaphore, broadcast, mpsc};
use tokio::time::Instant;

use crate::store::{FileBlobs, Vault};
use crate::{
    AbortOnDrop, Error, HOLD_MAX, Held, NICKNAME, REPUBLISH_RETRY, SERVICE_SAVE_EVERY,
    SERVICE_SETTLE, empty_wait, load_onion, load_service, lock, off_the_workers, read_request,
    save_service,
};

/// Marks a folder as a public mailbox; holds the blob numbers promised.
/// フォルダーが公開の預かり役であることを示す。予約済みの塊の番号を入れる。
pub(crate) const STATE_FILE: &str = "public.state";
const TENANTS_DIR: &str = "tenants";
/// The operator's signed list of mailboxes (spec 6.5.6), put into the data
/// folder by hand and read again at every sweep.
/// 運営者が署名した預かり役の一覧（仕様 6.5.6）。データのフォルダーに手で置く。掃除のたびに
/// 読み直す。
pub const DIRECTORY_FILE: &str = "directory.signed";
const JOURNAL_SUFFIX: &str = ".log";
const SEQ_LEN: usize = 8;
// The longest request is a deposit of one picture blob (512 KiB); a list of
// 4096 boxes is a quarter of that.
// いちばん長い要求は、画像の塊 1 つ（512 KiB）の預け入れ。箱 4096 個の一覧は、その 4 分の 1。
const REQUEST_MAX_BYTES: usize = 512 * 1024 + 1024;
// Requests read ahead per connection: enough for the owner's registration
// to overtake a held `Wait`, and a bound on what one connection can make
// the mailbox hold.
// 接続ごとに先読みする要求の数。待たせている `Wait` を持ち主の登録が追い越すには足り、
// 1 本の接続が預かり役に持たせられる量の上限にもなる。
const REQUEST_QUEUE: usize = 2;
const SWEEP_EVERY: Duration = Duration::from_secs(300);
const ARRIVALS_KEPT: usize = 1024;
const FULL_PERCENT: u8 = 100;

/// How full the disk is, in percent. Tests put their own in.
/// ディスクの使用率（%）を返す。試験では差し替える。
pub type DiskGauge = Arc<dyn Fn() -> u8 + Send + Sync>;

/// The gauge of the disk that holds `dir`. Reads as full when the system
/// cannot tell, so that the mailbox then takes nothing new.
/// `dir` があるディスクの使用率。OS から得られないときは一杯として扱い、新しいものを
/// 受け付けない。
pub fn disk_gauge(dir: &Path) -> DiskGauge {
    let dir = dir.to_path_buf();

    Arc::new(move || used_percent(&dir).unwrap_or(FULL_PERCENT))
}

fn used_percent(dir: &Path) -> Option<u8> {
    let total = fs4::total_space(dir).ok()?;
    let free = fs4::available_space(dir).ok()?;
    if total == 0 {
        return None;
    }
    let used = total.saturating_sub(free);

    u8::try_from(used.saturating_mul(100) / total).ok()
}

/// What the operator sets for the service. 運営者がサービスについて決める値。
#[derive(Clone)]
pub struct PublicConfig {
    /// Limits and the puzzle's effort. 上限と、問題の重さ。
    pub settings: PublicSettings,
    /// How full the disk is. ディスクの使用率。
    pub disk: DiskGauge,
    /// Connections served at once; one more is closed at once.
    /// 同時に応える接続の数。これを超えた接続は、すぐ閉じる。
    pub connections_max: usize,
    /// A connection that sends nothing for this long is closed. An owner's
    /// `Wait` comes round more often.
    /// この時間、何も送ってこない接続は閉じる。持ち主の `Wait` は、これより短い間隔で来る。
    pub idle: Duration,
    /// Bytes of requests held in memory at once, over all connections; a
    /// request waits until there is room for it.
    /// 全ての接続を合わせて、同時にメモリーに持つ要求のバイト数。空きができるまで、要求を
    /// 待たせる。
    pub request_bytes_max: usize,
}

impl PublicConfig {
    /// The defaults for a mailbox in `dir`. `dir` の預かり役の既定値。
    pub fn new(dir: &Path) -> Self {
        Self {
            settings: PublicSettings::default(),
            disk: disk_gauge(dir),
            connections_max: 1024,
            idle: Duration::from_secs(660),
            request_bytes_max: 64 * 1024 * 1024,
        }
    }
}

type State = Arc<Mutex<PublicMailbox<FileBlobs>>>;

/// A public mailbox bound to a directory and a network.
/// フォルダーとネットワークに結び付いた、公開の預かり役。
pub struct PublicDaemon<N: Net> {
    net: N,
    dir: PathBuf,
    onion: OnionKey,
    vault: Arc<Vault>,
    state: State,
    config: PublicConfig,
    arrived: broadcast::Sender<TenantId>,
    slots: Arc<Semaphore>,
    /// One permit per byte of a request in memory. メモリーにある要求 1 バイトにつき 1 つ。
    room: Arc<Semaphore>,
    settle: Duration,
}

impl<N: Net> PublicDaemon<N> {
    /// Loads the registrations in `dir`, or starts a new public mailbox
    /// there.
    /// `dir` の登録を読み込む。なければ、新しい公開の預かり役を作る。
    pub fn open(net: N, dir: &Path, config: PublicConfig) -> Result<Self, Error> {
        let vault = Vault::open(dir)?;
        if vault.has(crate::STATE_FILE) {
            return Err(Error::OtherKind);
        }
        let onion = load_onion(dir)?;
        let mut state = load(&vault, &onion.address(), config.settings)?;
        state.set_directory(read_directory(dir));
        let (arrived, _) = broadcast::channel(ARRIVALS_KEPT);

        Ok(Self {
            net,
            dir: dir.to_path_buf(),
            onion,
            vault: Arc::new(vault),
            state: Arc::new(Mutex::new(state)),
            slots: Arc::new(Semaphore::new(config.connections_max)),
            room: Arc::new(Semaphore::new(config.request_bytes_max)),
            config,
            arrived,
            settle: SERVICE_SETTLE,
        })
    }

    /// Shortens the wait before the service's keys are stored; for tests.
    /// サービスの鍵を保存するまでの待ち時間を縮める。試験用。
    pub fn with_settle(mut self, settle: Duration) -> Self {
        self.settle = settle;
        self
    }

    /// The mailbox onion address, for the operator to publish.
    /// 預かり役の .onion。運営者が公表する。
    pub fn onion(&self) -> String {
        self.onion.address()
    }

    /// How many registrations there are. 登録の数。
    pub fn tenants(&self) -> usize {
        lock(&self.state).tenants()
    }

    /// How many boxes there are, over all registrations. 全ての登録を合わせた箱の数。
    pub fn boxes(&self) -> usize {
        lock(&self.state).boxes()
    }

    /// Serves until the task is dropped. タスクが破棄されるまで動き続ける。
    pub async fn run(&self) -> Result<(), Error> {
        loop {
            // Descriptors that users keep point at these introduction points.
            // 利用者が保存している記述子は、この紹介点を指している。
            self.net.restore(NICKNAME, &load_service(&self.dir));
            // No allowed keys: anyone who knows the address can connect.
            // 許可する鍵を指定しない。アドレスを知っていれば、誰でも接続できる。
            let Ok(mut host) = self.net.host(NICKNAME, &self.onion, &[]) else {
                tokio::time::sleep(REPUBLISH_RETRY).await;
                continue;
            };
            let mut save_at = Instant::now() + self.settle;
            let mut sweeps = tokio::time::interval(SWEEP_EVERY);

            loop {
                tokio::select! {
                    stream = N::accept(&mut host) => match stream {
                        Ok(stream) => self.admit(stream),
                        Err(sc_tor::Error::Closed) => break,
                        // One caller's connection failed; the service is up.
                        // 相手 1 人の接続が失敗しただけ。サービスは動いている。
                        Err(_) => {}
                    },
                    () = tokio::time::sleep_until(save_at) => {
                        let _ = save_service(&self.dir, &self.net.carried(NICKNAME));
                        save_at = Instant::now() + SERVICE_SAVE_EVERY;
                    }
                    _ = sweeps.tick() => off_the_workers(|| self.handler().sweep()),
                }
            }
        }
    }

    /// Serves `stream` when a connection slot is free, and closes it
    /// otherwise.
    /// 接続の枠が空いていれば `stream` に応える。空いていなければ閉じる。
    fn admit(&self, stream: N::Stream) {
        let Ok(slot) = self.slots.clone().try_acquire_owned() else {
            return;
        };
        let handler = self.handler();
        tokio::spawn(async move {
            serve(stream, handler).await;
            drop(slot);
        });
    }

    fn handler(&self) -> Handler<N> {
        Handler {
            net: self.net.clone(),
            dir: self.dir.clone(),
            vault: self.vault.clone(),
            state: self.state.clone(),
            disk: self.config.disk.clone(),
            idle: self.config.idle,
            arrived: self.arrived.clone(),
            room: self.room.clone(),
        }
    }
}

fn load(
    vault: &Vault,
    onion: &str,
    settings: PublicSettings,
) -> Result<PublicMailbox<FileBlobs>, Error> {
    let mut state =
        PublicMailbox::with_blobs(onion, settings, vault.blobs()).map_err(|_| Error::Corrupt)?;
    // Only a file this mailbox named is a registration: a file manager
    // leaves its own (`.DS_Store`) in a folder it has shown.
    // 登録は、この預かり役が名前を付けたファイルだけ。ファイル管理のアプリは、表示した
    // フォルダーに自分のファイル（`.DS_Store`）を残す。
    let names = vault.list(TENANTS_DIR);
    for name in names.into_iter().filter(|name| Vault::is_name(name)) {
        let record = vault.read(&tenant_file(&name))?.ok_or(Error::Corrupt)?;
        let journal = vault.read_log(&journal_file(&name))?;
        let loaded = state.load_tenant(&record, &journal);
        loaded.map_err(|_| Error::Corrupt)?;
    }
    // The journals that were read go into their records. A journal still
    // there has no record or no whole entry: a new entry must not land
    // behind what it holds.
    // 読んだ追記を、記録に入れる。それでも残る追記のファイルは、記録がないか、読める記録が
    // 1 件もない。その後ろに、新しい追記を足してはならない。
    persist(vault, &mut state)?;
    for name in vault.list(TENANTS_DIR) {
        if is_journal_name(&name) {
            vault.remove(&tenant_file(&name))?;
        }
    }

    let reserved = match vault.read(STATE_FILE)? {
        Some(bytes) => u64::from_be_bytes(bytes.try_into().map_err(|_| Error::Corrupt)?),
        None => 0,
    };
    state.skip_seqs(reserved);
    // The file also tells a later start what kind of mailbox this folder holds.
    // このファイルは、後の起動に、フォルダーの預かり役の種類を伝える役目も持つ。
    vault.write(STATE_FILE, &reserved.to_be_bytes())?;
    // A blob the state does not know was written just before a crash.
    // 状態にない塊は、異常終了の直前に書かれたもの。
    vault
        .blobs()
        .keep_only(&state.stored_seqs().into_iter().collect());

    Ok(state)
}

/// The signed list in `dir`; empty when there is none.
/// `dir` にある署名つきの一覧。なければ空。
fn read_directory(dir: &Path) -> Vec<u8> {
    std::fs::read(dir.join(DIRECTORY_FILE)).unwrap_or_default()
}

fn tenant_file(name: &str) -> String {
    format!("{TENANTS_DIR}/{name}")
}

/// The journal of the registration whose record is `name`.
/// 記録が `name` の登録の、追記のファイル。
fn journal_file(name: &str) -> String {
    format!("{TENANTS_DIR}/{name}{JOURNAL_SUFFIX}")
}

fn is_journal_name(file: &str) -> bool {
    let record = file.strip_suffix(JOURNAL_SUFFIX);

    record.is_some_and(Vault::is_name)
}

/// Writes what changed: per registration one small file, or for a deposit
/// one entry at the end of its journal.
/// 変わったものを書く。登録 1 つにつき、小さいファイル 1 つ。預け入れだけなら、追記の
/// ファイルの末尾に 1 件。
///
/// ```text
///  record written ─▶ journal removed ─▶ deposit: entry ─▶ deposit: entry ─▶ record written ─▶ ..
///  (new number)      (its entries are                (each carries the number
///                     in the record)                  of the record it follows)
/// ```
///
/// A crash between a record and the removal of its journal leaves entries
/// with an older number: [`PublicMailbox::load_tenant`] passes them over.
/// 記録を書いてから追記を消すまでの間に落ちると、古い番号の追記が残る。読み込みのとき、
/// それらは飛ばされる。
fn store(vault: &Vault, changes: &Changes) -> Result<(), Error> {
    if let Some(reserved) = changes.seq_reserved {
        let bytes: [u8; SEQ_LEN] = reserved.to_be_bytes();
        vault.write(STATE_FILE, &bytes)?;
    }
    for (id, record) in &changes.saved {
        let name = vault.name_of(&id.0);
        vault.write(&tenant_file(&name), record)?;
        vault.remove(&journal_file(&name))?;
    }
    for (id, deposit) in &changes.appended {
        vault.append(&journal_file(&vault.name_of(&id.0)), deposit)?;
    }
    // The record goes first: a journal alone is cleared at the next start.
    // 記録を先に消す。追記だけが残っても、次の起動で片付く。
    for id in &changes.removed {
        let name = vault.name_of(&id.0);
        vault.remove(&tenant_file(&name))?;
        vault.remove(&journal_file(&name))?;
    }

    Ok(())
}

/// Stores what `state` changed. When that fails, `state` goes back to what
/// the files hold: a restart would not know the change either.
/// `state` の変更を保存する。失敗したら、`state` をファイルの内容に戻す。再起動しても、
/// その変更は残っていないため。
fn persist(vault: &Vault, state: &mut PublicMailbox<FileBlobs>) -> Result<(), Error> {
    let stored = store(vault, &state.take_changes());
    state.settle(match stored {
        Ok(()) => Save::Done,
        Err(_) => Save::Failed,
    });

    stored
}

/// What one connection needs. 接続 1 つが使うもの。
struct Handler<N: Net> {
    net: N,
    dir: PathBuf,
    vault: Arc<Vault>,
    state: State,
    disk: DiskGauge,
    idle: Duration,
    /// Tells held `Wait`s which registration got a blob.
    /// 待たせている `Wait` に、どの登録に塊が届いたかを知らせる。
    arrived: broadcast::Sender<TenantId>,
    room: Arc<Semaphore>,
}

/// What to do with the connection after a reply. 応答の後、接続をどうするか。
#[derive(Clone, Copy, PartialEq, Eq)]
enum After {
    /// Read the next request. 次の要求を読む。
    GoOn,
    /// Close: this side of the protocol never sends what it sent.
    /// 閉じる。このプロトコルの相手が送るはずのないものを送ってきた。
    Close,
}

impl<N: Net> Handler<N> {
    /// Applies one request and stores what changed before the reply leaves.
    /// 要求を 1 つ適用し、応答を返す前に、変わったものを保存する。
    fn apply(&self, request: &[u8]) -> Vec<u8> {
        let load = Load {
            disk_percent: (self.disk)(),
        };
        let mut state = lock(&self.state);
        let handled = state.handle(self.net.now(), load, request);
        // Stored under the lock, so files are written in the order of the changes.
        // ロックを持ったまま保存する。ファイルを、変更の順に書くため。
        let stored = persist(&self.vault, &mut state);
        drop(state);

        // What is not on disk must not be reported as done.
        // ディスクに書けなかったものを、完了と答えてはならない。
        if stored.is_err() {
            return Reply::Refused(Refusal::NoRoom).to_bytes();
        }
        if let Some(tenant) = handled.deposit_for {
            let _ = self.arrived.send(tenant);
        }

        handled.reply
    }

    fn sweep(&self) {
        let directory = read_directory(&self.dir);
        let mut state = lock(&self.state);
        state.set_directory(directory);
        state.sweep(self.net.now());
        let _ = persist(&self.vault, &mut state);
    }

    /// Applies one request; a `Wait` that found nothing is answered later.
    /// Also returns the request that ended such a wait, if one did.
    /// 要求を 1 つ適用する。何も見つからなかった `Wait` には、後で答える。待ちを終わらせた
    /// 次の要求があれば、それも返す。
    async fn answer(
        &self,
        request: &[u8],
        requests: &mut mpsc::Receiver<Held>,
    ) -> (Vec<u8>, Option<Held>) {
        // Listen before the request is applied, so a blob that lands right
        // after it is not missed.
        // 要求を適用する前に待ち受けを始める。直後に届いた塊を見逃さないため。
        let mut arrivals = self.arrived.subscribe();
        let reply = off_the_workers(|| self.apply(request));
        let Some((ids, hold)) = empty_wait(request, &reply) else {
            return (reply, None);
        };
        let Some(tenant) = Request::from_bytes(request)
            .ok()
            .and_then(|request| request.tenant())
        else {
            return (reply, None);
        };

        tokio::select! {
            listed = self.hold(tenant, &ids, hold, &mut arrivals) => {
                (Reply::Listed(listed).to_bytes(), None)
            }
            next = requests.recv() => (reply, next),
        }
    }

    /// Returns what waits in `ids` once a blob for `tenant` came, or after
    /// `hold`.
    /// `tenant` 宛ての塊が届いたら、または `hold` が過ぎたら、`ids` の箱の中身を返す。
    async fn hold(
        &self,
        tenant: TenantId,
        ids: &[BoxId],
        hold: Duration,
        arrivals: &mut broadcast::Receiver<TenantId>,
    ) -> Vec<Vec<u64>> {
        let timeout = tokio::time::sleep(hold.min(HOLD_MAX));
        tokio::pin!(timeout);

        loop {
            let listed = lock(&self.state).waiting(&tenant, ids);
            if listed.iter().any(|seqs| !seqs.is_empty()) {
                return listed;
            }

            // Wait for a blob of this registration. When arrivals were
            // missed, look again.
            // この登録の塊を待つ。知らせを取りこぼしたら、見直す。
            loop {
                tokio::select! {
                    arrival = arrivals.recv() => match arrival {
                        Ok(other) if other != tenant => continue,
                        _ => break,
                    },
                    () = &mut timeout => return listed,
                }
            }
        }
    }
}

/// True when `reply` says the request could not be read.
/// `reply` が、要求を解釈できなかったことを示していれば真。
fn is_malformed(reply: &[u8]) -> bool {
    reply == Reply::Refused(Refusal::Malformed).to_bytes()
}

/// Serves one connection. A task of its own reads the requests, so that one
/// can arrive while the answer to the last is still held back.
/// 接続 1 つに応える。要求は別のタスクが読む。前の応答を待たせている間にも、次の要求を
/// 受け取れるようにするため。
async fn serve<N: Net>(stream: N::Stream, handler: Handler<N>) {
    let (mut reader, mut writer) = tokio::io::split(stream);
    let (queue, mut requests) = mpsc::channel(REQUEST_QUEUE);
    let room = handler.room.clone();
    let _reading = AbortOnDrop(tokio::spawn(async move {
        while let Some(request) = read_request(&mut reader, &room, REQUEST_MAX_BYTES).await {
            if queue.send(request).await.is_err() {
                return;
            }
        }
    }));

    let mut early = None;
    loop {
        let request = match early.take() {
            Some(request) => request,
            None => match tokio::time::timeout(handler.idle, requests.recv()).await {
                Ok(Some(request)) => request,
                Ok(None) | Err(_) => return,
            },
        };

        let (reply, next) = handler.answer(&request.bytes, &mut requests).await;
        drop(request);
        early = next;
        let after = match is_malformed(&reply) {
            true => After::Close,
            false => After::GoOn,
        };
        // A peer that does not read its reply must not keep the slot.
        // 応答を読まない相手に、接続の枠を占めさせない。
        let written = tokio::time::timeout(handler.idle, write_packet(&mut writer, &reply)).await;
        if !matches!(written, Ok(Ok(()))) || after == After::Close {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use sc_crypto::Secret;
    use sc_mailbox::{Blobs, Op, OwnerKey, Puzzle};

    const ONION: &str = "mmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmm.onion";
    const NOW: u64 = 1_800_000_000;
    const MRK: [u8; 32] = [5; 32];
    const IDLE: Load = Load { disk_percent: 10 };
    // Every proof passes at effort 1, so a test registers in one try.
    const EASY: PublicSettings = PublicSettings {
        effort: 1,
        tenants_max: 10,
        boxes_max: 100,
    };

    #[test]
    fn the_gauge_reads_the_disk_and_reads_full_when_it_cannot() {
        let dir = tempfile::tempdir().unwrap();
        let used = used_percent(dir.path()).expect("the disk of the temporary folder");

        assert!(used <= FULL_PERCENT);
        assert_eq!(disk_gauge(dir.path())(), used);
        // No such folder: nothing new is taken.
        assert_eq!(disk_gauge(&dir.path().join("missing"))(), FULL_PERCENT);
    }

    /// A file manager leaves files of its own in any folder it shows.
    /// ファイル管理のアプリは、表示したフォルダーに自分のファイルを残す。
    #[test]
    fn a_foreign_file_among_the_registrations_is_passed_over() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        let foreign = dir.path().join(TENANTS_DIR).join(".DS_Store");
        std::fs::create_dir_all(foreign.parent().unwrap()).unwrap();
        std::fs::write(&foreign, b"Bud1").unwrap();

        let loaded = load(&vault, ONION, PublicSettings::default());

        assert!(loaded.is_ok_and(|state| state.tenants() == 0));
        assert!(foreign.exists());
    }

    fn ask(state: &mut PublicMailbox<FileBlobs>, request: &Request) -> Reply {
        let handled = state.handle(NOW, IDLE, &request.to_bytes());

        Reply::from_bytes(&handled.reply).unwrap()
    }

    /// A request to register, with its puzzle solved, and the owner's key.
    fn registration(state: &mut PublicMailbox<FileBlobs>) -> Request {
        let Reply::Challenge { challenge, effort } = ask(state, &Request::open(Op::RegHello))
        else {
            panic!("no challenge");
        };
        let puzzle = Puzzle::new(ONION, &challenge, effort);
        let solution = puzzle.solve([0; 16], || true).unwrap().to_vec();

        Request::open(Op::Register {
            challenge,
            solution,
            mrk: MRK,
        })
    }

    /// A deposit must not write the registration's record again: near the
    /// quota that is 0.7 MB for a blob of 1 KB.
    /// 預け入れで、登録の記録を書き直してはならない。上限の近くでは、1 KB の塊のために
    /// 0.7 MB を書くことになる。
    #[test]
    fn a_deposit_adds_a_short_entry_and_leaves_the_record() {
        const BOX: BoxId = BoxId([1; 32]);
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        let mut state = load(&vault, ONION, EASY).unwrap();
        let request = registration(&mut state);
        let Reply::Registered(tenant) = ask(&mut state, &request) else {
            panic!("not registered");
        };
        let mut owner = OwnerKey::for_tenant(Secret::new(MRK), 0, tenant);
        ask(&mut state, &owner.sign(Op::BoxAdd { ids: vec![BOX] }));
        persist(&vault, &mut state).unwrap();
        let name = vault.name_of(&tenant.0);
        let record = dir.path().join(tenant_file(&name));
        let journal = dir.path().join(journal_file(&name));
        let written = std::fs::read(&record).unwrap();

        let deposit = Request::open(Op::Put {
            id: BOX,
            blob: vec![7; 1024],
        });
        for _ in 0..2 {
            assert_eq!(ask(&mut state, &deposit), Reply::Done);
            persist(&vault, &mut state).unwrap();
        }
        assert_eq!(std::fs::read(&record).unwrap(), written);
        assert!(std::fs::metadata(&journal).unwrap().len() < 300);

        // A restart reads both, then folds the journal into the record. A
        // journal without a record is left over from a removal.
        let orphan = dir.path().join(journal_file(&"0".repeat(32)));
        std::fs::write(&orphan, b"left over").unwrap();
        let mut state = load(&vault, ONION, EASY).unwrap();
        let listed = ask(&mut state, &owner.sign(Op::List { ids: vec![BOX] }));
        assert_eq!(listed, Reply::Listed(vec![vec![0, 1]]));
        assert!(!journal.exists() && !orphan.exists());
        assert_ne!(std::fs::read(&record).unwrap(), written);
        assert_eq!(vault.blobs().get(1).unwrap(), vec![7; 1024]);
    }

    /// With a disk that takes nothing, the state must not run ahead of the
    /// files: the caller is refused, and a restart would not know the change.
    /// ディスクに書けないとき、状態をファイルより先に進めない。相手には断っていて、再起動
    /// すれば、その変更はなかったことになるため。
    #[cfg(unix)]
    #[test]
    fn what_could_not_be_stored_is_taken_back() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        let mut state = load(&vault, ONION, EASY).unwrap();
        let request = registration(&mut state);
        let tenants = dir.path().join(TENANTS_DIR);
        std::fs::create_dir_all(&tenants).unwrap();
        let set_mode = |mode: u32| {
            std::fs::set_permissions(&tenants, std::fs::Permissions::from_mode(mode)).unwrap();
        };

        // The folder takes no new file: the registration did not happen.
        set_mode(0o500);
        assert!(matches!(ask(&mut state, &request), Reply::Registered(_)));
        assert!(persist(&vault, &mut state).is_err());
        assert_eq!(state.tenants(), 0);

        set_mode(0o700);
        let Reply::Registered(tenant) = ask(&mut state, &request) else {
            panic!("not registered");
        };
        persist(&vault, &mut state).unwrap();

        // Nor does it give a file up: the registration stays.
        set_mode(0o500);
        let leave = OwnerKey::for_tenant(Secret::new(MRK), 0, tenant).sign(Op::Unregister);
        assert_eq!(ask(&mut state, &leave), Reply::Done);
        assert!(persist(&vault, &mut state).is_err());
        assert_eq!(state.tenants(), 1);

        set_mode(0o700);
        assert_eq!(load(&vault, ONION, EASY).unwrap().tenants(), 1);
    }
}
