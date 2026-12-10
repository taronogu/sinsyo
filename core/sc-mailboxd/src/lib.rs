//! The mailbox service loop, shared by the PC app and the tests.
//!
//! ```text
//!  accept ─▶ (too many connections: closed)
//!         └▶ read request, of a bounded length ─▶ Mailbox::handle ─▶ save state ─▶ write reply
//!                                   ├─ allowed keys changed ─▶ tell the onion service, which stays up
//!                                   └─ `Wait` on empty boxes ─▶ hold the reply until a blob arrives
//!                                                               or the next request comes in
//!
//!  probe ─▶ dial the own onion with a key of its own, as a new caller would ─▶ reachable or not
//! ```
//!
//! [`Daemon`] serves one owner; [`PublicDaemon`] is the same program in
//! public mode (spec 6.5). A folder holds one kind.
//! [`Daemon`] は持ち主 1 人用。[`PublicDaemon`] は、同じプログラムの公開モード（仕様 6.5）。
//! 1 つのフォルダーに入るのは、どちらか一方。

mod public;
mod store;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use sc_engine::{Net, write_packet};
use sc_mailbox::{BoxId, Mailbox, Op, PairAuth, PairQr, Refusal, Reply, Request};
use sc_tor::{AuthKey, Carried, ONION_SECRET_LEN, OnionKey};
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::runtime::{Handle, RuntimeFlavor};
use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore, mpsc};
use tokio::task::JoinHandle;
use tokio::time::Instant;

pub use public::{DIRECTORY_FILE, DiskGauge, PublicConfig, PublicDaemon, disk_gauge};
pub use store::FileBlobs;
use store::Vault;

const STATE_FILE: &str = "mailbox.state";
const ONION_FILE: &str = "onion.key";
pub(crate) const NICKNAME: &str = "mailbox";
// What Tor needs to come back at the same introduction points: it holds the
// keys in memory only, and its records of the service are removed at start.
// Tor が同じ紹介点に戻るために要るもの。Tor は鍵をメモリーにしか持たず、サービスの記録は
// 起動のときに消される。
const SERVICE_FILE: &str = "service.carried";
// A new service has made its introduction-point keys after this long.
// 新しいサービスが、紹介点の鍵を作り終えるまでの時間。
pub(crate) const SERVICE_SETTLE: Duration = Duration::from_secs(15);
// Tor replaces introduction points now and then.
// Tor は、ときどき紹介点を入れ替える。
pub(crate) const SERVICE_SAVE_EVERY: Duration = Duration::from_secs(600);
// The service learns the allowed keys once they have been quiet for this
// long: registration changes them several times in a row, and Tor publishes
// a changed descriptor at most once a minute.
// 許可する鍵がこの時間だけ変わらなくなってから、サービスに伝える。登録では続けて何度も
// 変わり、Tor が変更後の記述子を公開するのは 1 分に 1 回までのため。
const REPUBLISH_GRACE: Duration = Duration::from_secs(2);
pub(crate) const REPUBLISH_RETRY: Duration = Duration::from_secs(2);
// A `Wait` is held no longer than this, whatever the owner asks for: the reply
// also shows both sides that the connection is alive.
// `Wait` は、持ち主が何を求めても、これより長くは待たせない。応答は、接続が生きている
// ことを両側に示す役目も持つ。
pub(crate) const HOLD_MAX: Duration = Duration::from_secs(300);
const REQUEST_QUEUE: usize = 16;
// The longest request is a deposit of one picture blob (512 KiB). The owner
// names at most 4096 boxes in one request, a quarter of that.
// いちばん長い要求は、画像の塊 1 つ（512 KiB）の預け入れ。持ち主が 1 つの要求に並べる箱は
// 4096 個までで、その 4 分の 1。
const REQUEST_MAX_BYTES: usize = 512 * 1024 + 1024;
// Bytes of large requests held in memory at once, over all connections.
// 全ての接続を合わせて、同時にメモリーに持つ大きい要求のバイト数。
const REQUEST_ROOM_BYTES: usize = 16 * 1024 * 1024;
// Only the keys the owner allowed can connect: the owner, and the contacts
// that deposit at the same moment.
// 接続できるのは、持ち主が許可した鍵だけ。持ち主と、同時に預け入れる連絡先のぶん。
const CONNECTIONS_MAX: usize = 64;
// A connection that sends nothing for this long is closed. A phone closes
// an unused one after 10 minutes, and the owner's `Wait` comes round more
// often.
// この時間、何も送ってこない接続は閉じる。端末は、使わない接続を 10 分で閉じる。持ち主の
// `Wait` は、これより短い間隔で来る。
const IDLE: Duration = Duration::from_secs(660);
// Once a request has begun, room for it must be found and the rest of it
// must follow within this time.
// 要求が始まったら、この時間のうちに、枠を確保でき、残りが届かなければならない。
const REQUEST_READ_MAX: Duration = Duration::from_secs(120);
// A request up to this size needs no room set aside: an owner's poll and a
// text deposit go on while large requests wait for room, or while a caller
// holds room for requests it never sends. The connections together can hold
// at most the number of connections times this.
// この大きさまでの要求は、枠を確保しない。大きい要求が枠を待っている間も、送ってこない
// 要求のために誰かが枠を押さえている間も、持ち主の問い合わせと文字の預け入れは進む。
// 全接続を合わせて持てるのは、最大で接続数の倍。
const SMALL_REQUEST_BYTES: usize = 64 * 1024;
// A new service has published its descriptor within a minute or so.
// 新しいサービスは、1 分ほどで記述子を公開し終える。
const PROBE_RETRY: Duration = Duration::from_secs(5);
// Each probe asks the HsDirs for the descriptor and makes a circuit: often
// enough to show an outage, seldom enough to add little traffic.
// 確認のたびに、記述子を尋ね、回線を 1 本作る。不通に気付ける頻度で、通信はあまり増やさない。
const PROBE_EVERY: Duration = Duration::from_secs(900);
// One probe fails now and then on a network that works: a circuit of its
// own is made for each. Two in a row are taken for an outage.
// 動いている回線でも、確認はときどき失敗する（毎回、専用の回線を作るため）。2 回続けて
// 失敗したら、不通とみなす。
const LOST_AFTER: u32 = 2;
// Blobs last 7 days and boxes 39: an hour more on disk is little, and the
// state is written once each time.
// 塊は 7 日、箱は 39 日残す。ディスクに 1 時間長く残っても差は小さい。状態は、そのたびに
// 1 回書く。
const UPKEEP_EVERY: Duration = Duration::from_secs(3600);

/// Whether the mailbox reached itself through Tor, the way a new caller
/// would. 預かり役が、初めての相手と同じ手順で、Tor を通して自分自身に接続できたか。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Reach {
    /// Not reached yet since the service was published.
    /// サービスを公開してから、まだ接続できていない。
    Publishing,
    /// The last probe got through. 直前の確認が通った。
    Reachable,
    /// It was reached, and the probes fail now. 接続できていたが、今は確認が失敗している。
    Lost,
}

impl Reach {
    fn of(code: u8) -> Self {
        match code {
            code if code == Self::Reachable as u8 => Self::Reachable,
            code if code == Self::Lost as u8 => Self::Lost,
            _ => Self::Publishing,
        }
    }
}

/// Why the mailbox could not run. 預かり役を動かせなかった理由。
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Reading or writing the state failed. 状態の読み書きに失敗した。
    #[error("storage failed: {0}")]
    Io(#[from] std::io::Error),
    /// The stored state or key is damaged. 保存した状態または鍵が壊れている。
    #[error("stored state is damaged")]
    Corrupt,
    /// The onion service could not be published. オニオンサービスを公開できない。
    #[error("onion service failed")]
    Service,
    /// The folder holds a mailbox of the other kind (personal or public).
    /// フォルダーにあるのは、もう一方の種類（自分用または公開）の預かり役。
    #[error("the folder holds a mailbox of the other kind")]
    OtherKind,
}

/// A mailbox bound to a directory and a network. フォルダーとネットワークに結び付いた預かり役。
pub struct Daemon<N: Net> {
    net: N,
    dir: PathBuf,
    onion: OnionKey,
    vault: Arc<Vault>,
    state: Arc<Mutex<Mailbox<FileBlobs>>>,
    republish: Arc<Notify>,
    arrived: Arc<Notify>,
    /// The key the mailbox finds itself with. Made at every start, never
    /// stored: whoever could read it here could read the onion key too.
    /// 預かり役が自分自身を発見するための鍵。起動のたびに作り、保存しない。ここでこの鍵を
    /// 読める者は、オニオンの鍵も読める。
    probe: AuthKey,
    /// A [`Reach`], kept by the probe. 確認の処理が更新する [`Reach`]。
    reach: AtomicU8,
    /// How many times the service was published: a probe that began before
    /// the last time says nothing about the service that runs now.
    /// サービスを公開した回数。最後の公開より前に始めた確認は、今のサービスについて何も示さない。
    hosted: AtomicU64,
    /// Wakes the probe when the service has started again.
    /// サービスが起動し直したとき、確認の処理を起こす。
    restarted: Notify,
    /// One permit per connection served. 応えている接続 1 本につき 1 つ。
    slots: Arc<Semaphore>,
    /// One permit per byte of a large request in memory.
    /// メモリーにある大きい要求 1 バイトにつき 1 つ。
    room: Arc<Semaphore>,
    idle: Duration,
    grace: Duration,
    settle: Duration,
    probe_retry: Duration,
    probe_every: Duration,
    upkeep_every: Duration,
}

impl<N: Net> Daemon<N> {
    /// Loads the state in `dir`, or starts a new mailbox there.
    /// `dir` の状態を読み込む。なければ新しい預かり役を作る。
    pub fn open(net: N, dir: &Path) -> Result<Self, Error> {
        let vault = Vault::open(dir)?;
        if vault.has(public::STATE_FILE) {
            return Err(Error::OtherKind);
        }
        let onion = load_onion(dir)?;
        let blobs = vault.blobs();
        let state = match vault.read(STATE_FILE)? {
            Some(bytes) => Mailbox::restore(&bytes, blobs).map_err(|_| Error::Corrupt)?,
            None => Mailbox::with_blobs(blobs),
        };
        // A blob the state does not know was written just before a crash.
        // 状態にない塊は、異常終了の直前に書かれたもの。
        vault
            .blobs()
            .keep_only(&state.stored_seqs().into_iter().collect());

        Ok(Self {
            net,
            dir: dir.to_path_buf(),
            onion,
            vault: Arc::new(vault),
            state: Arc::new(Mutex::new(state)),
            republish: Arc::new(Notify::new()),
            arrived: Arc::new(Notify::new()),
            probe: AuthKey::generate(),
            reach: AtomicU8::new(Reach::Publishing as u8),
            hosted: AtomicU64::new(0),
            restarted: Notify::new(),
            slots: Arc::new(Semaphore::new(CONNECTIONS_MAX)),
            room: Arc::new(Semaphore::new(REQUEST_ROOM_BYTES)),
            idle: IDLE,
            grace: REPUBLISH_GRACE,
            settle: SERVICE_SETTLE,
            probe_retry: PROBE_RETRY,
            probe_every: PROBE_EVERY,
            upkeep_every: UPKEEP_EVERY,
        })
    }

    /// Shortens the wait before the service's keys are stored; for tests.
    /// サービスの鍵を保存するまでの待ち時間を縮める。試験用。
    pub fn with_settle(mut self, settle: Duration) -> Self {
        self.settle = settle;
        self
    }

    /// True once the service's keys are stored. サービスの鍵を保存していれば真。
    pub fn has_stored_service(&self) -> bool {
        self.dir.join(SERVICE_FILE).exists()
    }

    /// Shortens the pause before changed keys take effect; for tests.
    /// 鍵の変更を反映する前の待ち時間を縮める。試験用。
    pub fn with_grace(mut self, grace: Duration) -> Self {
        self.grace = grace;
        self
    }

    /// Shortens the pauses between probes; for tests.
    /// 確認の間隔を縮める。試験用。
    pub fn with_probe_pace(mut self, retry: Duration, every: Duration) -> Self {
        self.probe_retry = retry;
        self.probe_every = every;
        self
    }

    /// Shortens the pause between two rounds of upkeep; for tests.
    /// 定期の消去の間隔を縮める。試験用。
    pub fn with_upkeep_pace(mut self, every: Duration) -> Self {
        self.upkeep_every = every;
        self
    }

    /// Sets how many connections are served at once and how long a silent
    /// one is kept; for tests.
    /// 同時に応える接続の数と、黙っている接続を閉じるまでの時間を決める。試験用。
    pub fn with_limits(mut self, connections_max: usize, idle: Duration) -> Self {
        self.slots = Arc::new(Semaphore::new(connections_max));
        self.idle = idle;
        self
    }

    /// True once an owner has paired. 持ち主が組になっていれば真。
    pub fn is_paired(&self) -> bool {
        lock(&self.state).is_paired()
    }

    /// Whether the mailbox reached itself; [`Reach::Publishing`] while it
    /// does not run.
    /// 預かり役が自分自身に接続できたか。動いていない間は [`Reach::Publishing`]。
    pub fn reach(&self) -> Reach {
        Reach::of(self.reach.load(Ordering::Relaxed))
    }

    /// The mailbox onion address. 預かり役の .onion。
    pub fn onion(&self) -> String {
        self.onion.address()
    }

    /// Bytes the stored state takes on disk: the owner, the keys, the box
    /// registrations and the blobs.
    /// 保存した状態がディスクで占めるバイト数。持ち主、鍵、箱の登録、塊を含む。
    pub fn stored_bytes(&self) -> u64 {
        self.vault.stored_bytes(&[STATE_FILE])
    }

    /// How many blobs are kept for the owner. 持ち主のために保管している塊の数。
    pub fn kept(&self) -> usize {
        lock(&self.state).kept()
    }

    /// Opens pairing and returns what to show as a QR code (spec 6.2).
    /// 組み合わせを始め、QR にする内容を返す（仕様 6.2）。
    pub fn begin_pairing(&self) -> Result<PairQr, Error> {
        let key = AuthKey::generate();
        let pair_auth = PairAuth {
            secret: key.to_bytes(),
            public: key.public(),
        };
        let qr = lock(&self.state)
            .begin_pairing(&self.onion.address(), &pair_auth, self.net.now())
            .map_err(|_| Error::Corrupt)?;
        self.save()?;

        Ok(qr)
    }

    /// Applies one request as a connection would, and stores the result.
    /// For a caller that carries the bytes itself.
    /// 接続から届いたのと同じように、要求を 1 つ適用して保存する。バイト列を自分で運ぶ
    /// 呼び出し側のためのもの。
    pub fn apply(&self, request: &[u8]) -> Vec<u8> {
        self.handler().apply(request)
    }

    /// Serves until the task is dropped. タスクが破棄されるまで動き続ける。
    pub async fn run(&self) -> Result<(), Error> {
        let _down = Down(&self.reach);

        tokio::select! {
            ended = self.serve() => ended,
            () = self.probe() => Ok(()),
        }
    }

    async fn serve(&self) -> Result<(), Error> {
        loop {
            // Descriptors that users keep point at these introduction points.
            // 利用者が保存している記述子は、この紹介点を指している。
            self.net.restore(NICKNAME, &load_service(&self.dir));
            // The service that was just taken down may still be closing.
            // 直前に止めたサービスが、まだ閉じている途中のことがある。
            let Ok(host) = self.net.host(NICKNAME, &self.onion, &self.allowed()) else {
                tokio::time::sleep(REPUBLISH_RETRY).await;
                continue;
            };
            self.hosted.fetch_add(1, Ordering::Relaxed);
            self.set_reach(Reach::Publishing);
            self.restarted.notify_one();

            self.serve_host(host).await;
        }
    }

    /// Serves `host` until it must be published from scratch. No branch
    /// keeps the others waiting: a caller is accepted while changed keys
    /// settle.
    /// 公開し直すことになるまで、`host` で応える。どの分岐も、ほかを待たせない。鍵の変更が
    /// 落ち着くのを待つ間も、接続を受け付ける。
    async fn serve_host(&self, mut host: N::Host) {
        let mut save_at = Instant::now() + self.settle;
        let mut allow_at = None;
        let mut upkeeps = tokio::time::interval(self.upkeep_every);

        loop {
            tokio::select! {
                stream = N::accept(&mut host) => match stream {
                    Ok(stream) => self.admit(stream),
                    Err(sc_tor::Error::Closed) => return,
                    // One caller's connection failed; the service is up.
                    // 相手 1 人の接続が失敗しただけ。サービスは動いている。
                    Err(_) => {}
                },
                () = tokio::time::sleep_until(save_at) => {
                    let _ = save_service(&self.dir, &self.net.carried(NICKNAME));
                    save_at = Instant::now() + SERVICE_SAVE_EVERY;
                }
                () = self.republish.notified() => allow_at = Some(Instant::now() + self.grace),
                () = due(allow_at) => {
                    allow_at = None;
                    // Publish from scratch only if the running service refuses.
                    // 動いているサービスが受け付けないときだけ、公開し直す。
                    if N::allow(&mut host, &self.allowed()).is_err() {
                        return;
                    }
                }
                _ = upkeeps.tick() => off_the_workers(|| self.upkeep()),
            }
        }
    }

    /// Erases what has lapsed: [`Mailbox::handle`] does so only when a
    /// request comes, and an owner may stay away for weeks.
    /// 期限の切れたものを消す。[`Mailbox::handle`] が消すのは要求が来たときだけで、持ち主は
    /// 何週間も来ないことがある。
    fn upkeep(&self) {
        let mut state = lock(&self.state);
        state.expire(self.net.now());
        let _ = save_state(&self.vault, &state);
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

    /// Keeps `reach` current: dials the own onion until it answers, then
    /// now and then, and at once when the service has started again.
    /// `reach` を更新し続ける。応答があるまで自分のオニオンに接続を試し、その後はときどき、
    /// サービスが起動し直したときはすぐに確かめる。
    async fn probe(&self) {
        let onion = self.onion.address();
        let mut failures = 0;

        loop {
            let settled = self.reach() == Reach::Reachable && failures == 0;
            let pause = if settled {
                self.probe_every
            } else {
                self.probe_retry
            };
            let _ = tokio::time::timeout(pause, self.restarted.notified()).await;

            let hosted = self.hosted.load(Ordering::Relaxed);
            let probing = self.net.probe(&onion, self.probe.to_bytes());
            let reached = probing.await.is_ok();
            log::info!("probe: reached = {reached}");
            if self.hosted.load(Ordering::Relaxed) != hosted {
                failures = 0;
                continue;
            }

            failures = if reached { 0 } else { failures + 1 };
            self.note_probe(reached, failures);
        }
    }

    /// Records what a probe of the running service found.
    /// 動いているサービスへの確認の結果を記録する。
    fn note_probe(&self, reached: bool, failures: u32) {
        if reached {
            self.set_reach(Reach::Reachable);
            return;
        }
        // A service never reached is still being published.
        // 一度も接続できていないサービスは、まだ公開の途中。
        if failures >= LOST_AFTER && self.reach() == Reach::Reachable {
            self.set_reach(Reach::Lost);
        }
    }

    fn set_reach(&self, reach: Reach) {
        self.reach.store(reach as u8, Ordering::Relaxed);
    }

    /// The keys that can find the service: the owner's, and the mailbox's own.
    /// サービスを発見できる鍵。持ち主のものと、預かり役自身のもの。
    fn allowed(&self) -> Vec<[u8; 32]> {
        let mut allowed = lock(&self.state).allowed_keys(self.net.now());
        allowed.push(self.probe.public());

        allowed
    }

    fn handler(&self) -> Handler<N> {
        Handler {
            net: self.net.clone(),
            vault: self.vault.clone(),
            state: self.state.clone(),
            republish: self.republish.clone(),
            arrived: self.arrived.clone(),
            room: self.room.clone(),
            idle: self.idle,
        }
    }

    fn save(&self) -> Result<(), Error> {
        save_state(&self.vault, &lock(&self.state))
    }
}

/// What one connection needs. 接続 1 つが使うもの。
struct Handler<N: Net> {
    net: N,
    vault: Arc<Vault>,
    state: Arc<Mutex<Mailbox<FileBlobs>>>,
    republish: Arc<Notify>,
    /// Wakes held `Wait`s when the state changed. 状態が変わったとき、待たせている `Wait` を起こす。
    arrived: Arc<Notify>,
    room: Arc<Semaphore>,
    idle: Duration,
}

impl<N: Net> Handler<N> {
    /// Applies one request and stores the state before the reply leaves.
    /// 要求を 1 つ適用し、応答を返す前に状態を保存する。
    fn apply(&self, request: &[u8]) -> Vec<u8> {
        let now = self.net.now();
        let mut state = lock(&self.state);
        let before = state.allowed_keys(now);
        let reply = state.handle(now, request);
        log::info!("request: {} -> {}", op_name(request), reply_name(&reply));

        let saved = save_state(&self.vault, &state);
        if state.allowed_keys(now) != before {
            self.republish.notify_one();
        }
        self.arrived.notify_waiters();
        // What is not on disk must not be reported as done: the sender
        // would drop its copy.
        // ディスクに書けなかったものを、完了と答えてはならない。送り手が控えを消してしまう。
        if saved.is_err() {
            return Reply::Refused(Refusal::NoRoom).to_bytes();
        }

        reply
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
        let reply = off_the_workers(|| self.apply(request));
        let Some((ids, hold)) = empty_wait(request, &reply) else {
            return (reply, None);
        };

        // The owner does not wait for the answer before it registers a new
        // contact: its next request ends the wait.
        // 持ち主は、新しい連絡先を登録するとき、応答を待たない。次の要求が来たら、待ちを終える。
        tokio::select! {
            listed = self.hold(&ids, hold) => (Reply::Listed(listed).to_bytes(), None),
            next = requests.recv() => (reply, next),
        }
    }

    /// Returns what waits in `ids` once something does, or after `hold`.
    /// `ids` に何かが届いたら、または `hold` が過ぎたら、箱の中身を返す。
    async fn hold(&self, ids: &[BoxId], hold: Duration) -> Vec<Vec<u64>> {
        let timeout = tokio::time::sleep(hold.min(HOLD_MAX));
        tokio::pin!(timeout);

        loop {
            // Listen before looking, so a blob that lands in between is not missed.
            // 見る前に待ち受けを始める。その間に届いた塊を見逃さないため。
            let arrived = self.arrived.notified();
            tokio::pin!(arrived);
            arrived.as_mut().enable();

            let listed = lock(&self.state).waiting(ids);
            if listed.iter().any(|seqs| !seqs.is_empty()) {
                return listed;
            }
            tokio::select! {
                () = &mut arrived => {}
                () = &mut timeout => return listed,
            }
        }
    }
}

/// The kind of a request, for the log: no numbers, no keys.
/// ログに出す、要求の種類。番号も鍵も出さない。
fn op_name(request: &[u8]) -> &'static str {
    match Request::from_bytes(request).map(|request| request.op) {
        Ok(Op::Pair { .. }) => "pair",
        Ok(Op::BoxAdd { .. }) => "box-add",
        Ok(Op::Put { .. }) => "put",
        Ok(Op::List { .. }) => "list",
        Ok(Op::Get { .. }) => "get",
        Ok(Op::Ack { .. }) => "ack",
        Ok(Op::AuthAdd { .. }) => "auth-add",
        Ok(Op::AuthDel { .. }) => "auth-del",
        Ok(Op::Wait { .. }) => "wait",
        Ok(
            Op::BoxDel { .. } | Op::RegHello | Op::Register { .. } | Op::Unregister | Op::Directory,
        ) => "public",
        Err(_) => "unreadable",
    }
}

fn reply_name(reply: &[u8]) -> String {
    match Reply::from_bytes(reply) {
        Ok(Reply::Done) => "done".into(),
        Ok(Reply::Listed(_)) => "listed".into(),
        Ok(Reply::Blob(_)) => "blob".into(),
        Ok(Reply::Refused(why)) => format!("refused ({why:?})"),
        Ok(Reply::Challenge { .. } | Reply::Registered(_) | Reply::Directory(_)) | Err(_) => {
            "unreadable".into()
        }
    }
}

/// The boxes and the time of a `Wait` that was let through and found nothing.
/// 受け付けたが何も見つからなかった `Wait` の、箱と待ち時間。
pub(crate) fn empty_wait(request: &[u8], reply: &[u8]) -> Option<(Vec<BoxId>, Duration)> {
    let Ok(Op::Wait { ids, hold_ms }) = Request::from_bytes(request).map(|request| request.op)
    else {
        return None;
    };
    let Ok(Reply::Listed(listed)) = Reply::from_bytes(reply) else {
        return None;
    };
    if listed.iter().any(|seqs| !seqs.is_empty()) {
        return None;
    }

    Some((ids, Duration::from_millis(hold_ms.into())))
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
        // The silence that counts is the caller's: no time runs while the
        // answer to a `Wait` is held.
        // 数えるのは、相手が黙っている時間。`Wait` の応答を待たせている間は、数えない。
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
        // A peer that does not read its reply must not keep the slot.
        // 応答を読まない相手に、接続の枠を占めさせない。
        let written = tokio::time::timeout(handler.idle, write_packet(&mut writer, &reply)).await;
        if !matches!(written, Ok(Ok(()))) {
            return;
        }
    }
}

/// A request and, for a large one, the room it takes in memory, given back
/// when it is dropped.
/// 要求と、大きい要求ならメモリーで占める枠。破棄すると、枠が戻る。
struct Held {
    bytes: Vec<u8>,
    _room: Option<OwnedSemaphorePermit>,
}

/// Reads `len(4) || bytes`; `None` at the end of the stream, when the
/// length is more than `max`, or when room and the bytes do not come in
/// time. Memory is set aside only after the length was checked and, for a
/// large request, the mailbox has room for it.
/// `長さ(4) || バイト列` を読む。接続の終わり、`max` より長いとき、枠と続きが時間内に
/// 得られないときは `None`。領域を確保するのは、長さを確かめ、大きい要求なら預かり役に
/// その分の空きができてから。
async fn read_request<S: AsyncRead + Unpin>(
    stream: &mut S,
    room: &Arc<Semaphore>,
    max: usize,
) -> Option<Held> {
    let mut len = [0u8; 4];
    stream.read_exact(&mut len).await.ok()?;
    let len = u32::from_be_bytes(len);
    if len as usize > max {
        return None;
    }

    let body = async {
        let permit = match len as usize > SMALL_REQUEST_BYTES {
            true => Some(room.clone().acquire_many_owned(len).await.ok()?),
            false => None,
        };
        let mut bytes = vec![0u8; len as usize];
        stream.read_exact(&mut bytes).await.ok()?;

        Some(Held {
            bytes,
            _room: permit,
        })
    };

    tokio::time::timeout(REQUEST_READ_MAX, body).await.ok()?
}

/// Sleeps until `at`; for ever when there is none. `at` まで待つ。なければ、いつまでも待つ。
async fn due(at: Option<Instant>) {
    match at {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending().await,
    }
}

/// Marks the mailbox as not reached once it stops running.
/// 預かり役が止まったら、接続できていない状態として記録する。
struct Down<'a>(&'a AtomicU8);

impl Drop for Down<'_> {
    fn drop(&mut self) {
        self.0.store(Reach::Publishing as u8, Ordering::Relaxed);
    }
}

pub(crate) struct AbortOnDrop(pub(crate) JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

pub(crate) fn lock<T>(state: &Mutex<T>) -> MutexGuard<'_, T> {
    state.lock().unwrap_or_else(|poison| poison.into_inner())
}

/// Runs `work`, which waits for the disk, without holding up the other
/// tasks of the runtime: they also accept and serve connections.
/// ディスクを待つ `work` を、ランタイムのほかのタスクを止めずに動かす。ほかのタスクは、
/// 接続の受け付けと応答も担っている。
pub(crate) fn off_the_workers<T>(work: impl FnOnce() -> T) -> T {
    let many_workers = Handle::try_current()
        .is_ok_and(|runtime| runtime.runtime_flavor() == RuntimeFlavor::MultiThread);
    if !many_workers {
        return work();
    }

    tokio::task::block_in_place(work)
}

// The state holds no blobs, so this stays small however much is deposited.
// 状態は塊を含まない。預かった量が増えても、書く量は小さいまま。
fn save_state(vault: &Vault, state: &Mailbox<FileBlobs>) -> Result<(), Error> {
    vault.write(STATE_FILE, &state.to_bytes())
}

// `count(4)`, then per item `name length(4) || name || length(4) || bytes`.
// `件数(4)`、続けて 1 件ごとに `名前の長さ(4) || 名前 || 長さ(4) || 中身`。
pub(crate) fn save_service(dir: &Path, carried: &[Carried]) -> Result<(), Error> {
    if carried.is_empty() {
        return Ok(());
    }
    let mut bytes = (carried.len() as u32).to_be_bytes().to_vec();
    for item in carried {
        for part in [item.name.as_bytes(), &item.bytes] {
            bytes.extend_from_slice(&(part.len() as u32).to_be_bytes());
            bytes.extend_from_slice(part);
        }
    }

    Ok(store::write_whole(&dir.join(SERVICE_FILE), &bytes)?)
}

/// What was stored for the service; nothing when the file is missing or
/// damaged, and the service then starts with new introduction points.
/// サービスのために保存したもの。ファイルがない・壊れているときは空で、サービスは新しい
/// 紹介点で始まる。
pub(crate) fn load_service(dir: &Path) -> Vec<Carried> {
    let Ok(bytes) = std::fs::read(dir.join(SERVICE_FILE)) else {
        return Vec::new();
    };

    parse_service(&bytes).unwrap_or_default()
}

fn parse_service(mut bytes: &[u8]) -> Option<Vec<Carried>> {
    let count = take_len(&mut bytes)?;
    let mut carried = Vec::new();
    for _ in 0..count {
        let name = take_part(&mut bytes)?;
        let content = take_part(&mut bytes)?;
        carried.push(Carried {
            name: String::from_utf8(name.to_vec()).ok()?,
            bytes: content.to_vec(),
        });
    }

    bytes.is_empty().then_some(carried)
}

fn take_len(bytes: &mut &[u8]) -> Option<usize> {
    let (len, rest) = bytes.split_first_chunk::<4>()?;
    *bytes = rest;

    Some(u32::from_be_bytes(*len) as usize)
}

fn take_part<'a>(bytes: &mut &'a [u8]) -> Option<&'a [u8]> {
    let len = take_len(bytes)?;
    let (part, rest) = bytes.split_at_checked(len)?;
    *bytes = rest;

    Some(part)
}

pub(crate) fn load_onion(dir: &Path) -> Result<OnionKey, Error> {
    let path = dir.join(ONION_FILE);
    if let Some(bytes) = store::read_whole(&path)? {
        let secret: [u8; ONION_SECRET_LEN] = bytes.try_into().map_err(|_| Error::Corrupt)?;
        return OnionKey::from_bytes(secret).map_err(|_| Error::Corrupt);
    }

    // Whole or not at all, and for this user only: it is the address.
    // 全部書くか、何も書かないか。この利用者だけが読める形にする。これがアドレスになる。
    let key = OnionKey::generate();
    store::write_whole(&path, &key.to_bytes())?;
    Ok(key)
}
