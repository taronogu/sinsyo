//! The mailbox behind the window: one worker thread that connects to Tor,
//! runs the daemon and renews the pairing QR. The screens only read
//! [`Status`] and send commands.
//!
//! ```text
//!  window / headless ── reset, reroute ──▶ worker
//!         ▲                                  │ connect ─▶ Daemon::open ─▶ begin_pairing ─▶ Daemon::run
//!         └──────────── Status ◀─────────────┘     ▲             │            │ QR lapsed
//!                                                  │   the daemon dials its   │ (new QR, service again)
//!                                                  │   own onion: reachable?
//!                                                  └── reset / reroute
//!  no route stored: the worker waits for the first reroute, and only then connects
//! ```
//! 画面の裏で動く預かり役。作業スレッド 1 つが Tor に接続し、預かり役を動かし、組み合わせの
//! QR を更新する。画面は [`Status`] を読み、指示を送るだけ。

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use sc_engine::TorNet;
use sc_mailbox::PAIR_TTL_SECS;
use sc_mailboxd::Daemon;
pub use sc_mailboxd::Reach;
use sc_tor::{Detour, Tor, TorDirs, Way};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use crate::paths::{self, Lock, TOR_CACHE_DIR, TOR_STATE_DIR, survives_reset};
use crate::route::{self, Route};

// Same patience as the phone app: where Tor is not blocked, a relay answers
// a direct connection within seconds.
// 本体アプリと同じ待ち時間。Tor が塞がれていなければ、直接の接続には数秒で中継が応答する。
const DIRECT_PATIENCE: Duration = Duration::from_secs(20);
// Arti keeps trying while nothing answers; start over with a new client.
// 応答がない間、Arti は試し続ける。打ち切って、新しいクライアントでやり直す。
const BOOTSTRAP_MAX: Duration = Duration::from_secs(300);
const RETRY_AFTER: Duration = Duration::from_secs(15);
const POLL: Duration = Duration::from_millis(500);
const PAIR_TTL: Duration = Duration::from_secs(PAIR_TTL_SECS);
const WORKER_THREADS: usize = 2;

/// Where the bridge settings come from. ブリッジの設定の出どころ。
#[derive(Clone, Debug)]
pub enum Ways {
    /// The route file in the data folder; the window changes it.
    /// データのフォルダーにある設定ファイル。画面から変えられる。
    Stored,
    /// The TOML of a `[bridges]` section given at start; empty for direct.
    /// 起動のときに渡された `[bridges]` の TOML。直接なら空。
    Fixed(String),
}

/// What the worker needs to start. 作業スレッドの起動に要るもの。
#[derive(Clone, Debug)]
pub struct Setup {
    /// The data folder. データのフォルダー。
    pub dir: PathBuf,
    /// The bridge program, if it is shipped. 同梱していれば、ブリッジ用プログラム。
    pub helper: Option<PathBuf>,
    /// Where the bridge settings come from. ブリッジの設定の出どころ。
    pub ways: Ways,
}

impl Setup {
    /// The phase a session opens with. Asked before every connection, so
    /// that none is made before the user has said how.
    /// 1 回の接続を始める段階。接続のたびに確かめ、利用者がつなぎ方を選ぶ前には接続しない。
    fn opening(&self) -> Phase {
        match self.ways {
            Ways::Stored if Route::stored(&self.dir).is_none() => Phase::Choosing,
            Ways::Stored | Ways::Fixed(_) => Phase::Connecting,
        }
    }
}

/// What the mailbox could not do. 預かり役ができなかったこと。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// Tor did not connect; tried again by itself. Tor に接続できない。自動でやり直す。
    Network,
    /// The stored route cannot be used; the user must change it.
    /// 保存したつなぎ方を使えない。利用者が変える必要がある。
    Route(route::Error),
    /// The data folder cannot be read or written. データのフォルダーを読み書きできない。
    Storage,
}

/// The pairing QR on show. 表示中の組み合わせの QR。
#[derive(Clone, PartialEq, Eq)]
pub struct Pairing {
    /// The QR content. A secret: it goes to the screen and nowhere else.
    /// QR の中身。秘密なので、画面にだけ出す。
    pub text: String,
    /// When the mailbox stops accepting it. 預かり役が受け付けなくなる時刻。
    pub expires: Instant,
}

/// What the worker is doing. 作業スレッドがしていること。
#[derive(Clone, PartialEq, Eq)]
pub enum Phase {
    /// No way to Tor is stored: nothing connects until the user chooses one.
    /// Tor へのつなぎ方が未保存。利用者が選ぶまで、何も接続しない。
    Choosing,
    /// Connecting to Tor. Tor に接続中。
    Connecting,
    /// No owner yet: the QR is on show. 持ち主がいない。QR を表示中。
    Pairing(Pairing),
    /// An owner has paired; blobs are kept for them. 持ち主と組になり、預かっている。
    Keeping,
    /// Stopped by a fault. 失敗で止まっている。
    Stopped(Fault),
}

/// One look at the mailbox, for the screens. 画面に渡す、預かり役の今の状態。
#[derive(Clone)]
pub struct Status {
    /// What the worker is doing. 作業スレッドがしていること。
    pub phase: Phase,
    /// When this phase began. この段階が始まった時刻。
    pub since: Instant,
    /// When a stopped worker tries again by itself. 止まった作業スレッドが、自動でやり直す時刻。
    pub retry_at: Option<Instant>,
    /// The stored route this connection was made with; `None` with
    /// [`Ways::Fixed`].
    /// この接続に使った、保存済みのつなぎ方。[`Ways::Fixed`] なら `None`。
    pub route: Option<Route>,
    /// Which way led to Tor, once connected. 接続後、どのつなぎ方で Tor に届いたか。
    pub way: Option<Way>,
    /// Whether phones get through: with the QR on show, or to an owned
    /// mailbox.
    /// 端末が接続できるか。表示中の QR で、または持ち主のいる預かり役に。
    pub reach: Reach,
    /// Bytes the mailbox keeps on disk. 預かり役がディスクに保存しているバイト数。
    pub stored_bytes: u64,
    /// Blobs kept for the owner; a long message or an image is several.
    /// 持ち主のために保管している塊の数。長いメッセージや画像は、複数になる。
    pub kept: usize,
}

enum Command {
    Reset,
    Reconnect,
}

/// What the worker does after a session ends. 1 回の接続が終わった後に、作業スレッドがすること。
enum Next {
    Reconnect,
    Reset,
    Quit,
}

/// The handle the screens hold. Dropping it lets the worker end.
/// 画面が持つ窓口。破棄すると、作業スレッドが終わる。
pub struct Service {
    setup: Setup,
    status: Arc<Mutex<Status>>,
    commands: mpsc::UnboundedSender<Command>,
    /// Keeps other copies of the app off the data folder.
    /// ほかのアプリに、データのフォルダーを使わせない。
    _lock: Lock,
}

/// How far the start of Tor has come; it does not wait. Tor の起動の進み具合。待たない。
pub fn tor_progress() -> sc_tor::Progress {
    sc_tor::progress()
}

impl Service {
    /// Takes the data folder for this process and starts the worker thread.
    /// データのフォルダーをこのプロセスで確保し、作業スレッドを起動する。
    pub fn start(setup: Setup) -> Result<Self, paths::Error> {
        let lock = Lock::take(&setup.dir)?;
        let status = Arc::new(Mutex::new(Status {
            phase: setup.opening(),
            since: Instant::now(),
            retry_at: None,
            route: None,
            way: None,
            reach: Reach::Publishing,
            stored_bytes: 0,
            kept: 0,
        }));
        let (commands, received) = mpsc::unbounded_channel();
        let threads = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(WORKER_THREADS)
            .thread_name("sc-mailbox")
            .enable_all()
            .build()?;

        let worker = Worker {
            setup: setup.clone(),
            status: status.clone(),
        };
        std::thread::Builder::new()
            .name("sc-mailbox-main".into())
            .spawn(move || threads.block_on(worker.work(received)))?;

        Ok(Self {
            setup,
            status,
            commands,
            _lock: lock,
        })
    }

    /// The state right now. 今の状態。
    pub fn status(&self) -> Status {
        lock(&self.status).clone()
    }

    /// The stored way to Tor. 保存してある Tor へのつなぎ方。
    pub fn route(&self) -> Route {
        Route::load(&self.setup.dir)
    }

    /// True when the bridge program is shipped, so bridges can be chosen.
    /// ブリッジ用プログラムを同梱していて、ブリッジを選べるなら真。
    pub fn has_helper(&self) -> bool {
        self.setup.helper.is_some()
    }

    /// Checks and stores a way to Tor, then connects with it: the first
    /// choice, or another one.
    /// つなぎ方を確かめて保存し、それで接続する。最初の選択でも、変更でも同じ。
    pub fn reroute(&self, route: &Route) -> Result<(), route::Error> {
        route.plan(&tor_dirs(&self.setup.dir), self.setup.helper.as_deref())?;
        route.save(&self.setup.dir)?;
        let _ = self.commands.send(Command::Reconnect);

        Ok(())
    }

    /// Connects again now, without waiting for the next try.
    /// 次のやり直しを待たずに、今すぐ接続し直す。
    pub fn reconnect(&self) {
        let _ = self.commands.send(Command::Reconnect);
    }

    /// Deletes all mailbox data and starts over with a new address and QR.
    /// 預かり役のデータを全て消し、新しいアドレスと QR でやり直す。
    pub fn reset(&self) {
        let _ = self.commands.send(Command::Reset);
    }
}

struct Worker {
    setup: Setup,
    status: Arc<Mutex<Status>>,
}

impl Worker {
    async fn work(self, mut commands: mpsc::UnboundedReceiver<Command>) {
        loop {
            match self.session(&mut commands).await {
                Next::Reconnect => {}
                Next::Reset => self.reset(&mut commands).await,
                Next::Quit => return,
            }
        }
    }

    /// Connects, serves until a command or a fault, and lets go of Tor.
    /// With no way to Tor stored, it only waits for a command.
    /// 接続し、指示か失敗が来るまで動かし、Tor を手放す。Tor へのつなぎ方が未保存なら、
    /// 指示を待つだけ。
    async fn session(&self, commands: &mut mpsc::UnboundedReceiver<Command>) -> Next {
        if self.setup.opening() == Phase::Choosing {
            // The choice comes stored, with the command to connect.
            // 選択は、保存された上で、接続の指示と一緒に届く。
            self.enter(Phase::Choosing, None);
            return next_of(commands.recv().await);
        }

        self.enter(Phase::Connecting, None);
        let connected = tokio::select! {
            connected = self.connect() => connected,
            command = commands.recv() => return next_of(command),
        };
        let net = match connected {
            Ok(net) => net,
            Err(fault) => return self.stopped(fault, commands).await,
        };

        let next = self.serve(&net, commands).await;
        // A later client cannot use the state files until this one is gone.
        // このクライアントが消えるまで、次のクライアントは状態のファイルを使えない。
        self.enter(Phase::Connecting, None);
        net.stop().await;

        next
    }

    async fn connect(&self) -> Result<TorNet, Fault> {
        let dirs = tor_dirs(&self.setup.dir);
        let plan = match &self.setup.ways {
            Ways::Stored => {
                let route = Route::load(&self.setup.dir);
                lock(&self.status).route = Some(route.clone());
                route
                    .plan(&dirs, self.setup.helper.as_deref())
                    .map_err(Fault::Route)?
            }
            Ways::Fixed(bridges) => route::Plan {
                bridges: bridges.clone(),
                detour: None,
            },
        };
        let detour = plan.detour.as_deref().map(|bridges| Detour {
            after: DIRECT_PATIENCE,
            bridges,
        });

        let starting = Tor::start(&dirs, &plan.bridges, detour);
        let tor = match tokio::time::timeout(BOOTSTRAP_MAX, starting).await {
            Ok(Ok(tor)) => tor,
            Ok(Err(sc_tor::Error::Config)) => return Err(Fault::Route(route::Error::Lines)),
            Ok(Err(_)) | Err(_) => return Err(Fault::Network),
        };
        lock(&self.status).way = Some(tor.way());

        TorNet::new(tor, 0).map_err(|_| Fault::Network)
    }

    /// Runs the daemon on `net`. While no owner has paired, a QR is on show
    /// and is replaced when it lapses.
    /// `net` の上で預かり役を動かす。持ち主がいない間は QR を表示し、期限が来たら取り替える。
    async fn serve(&self, net: &TorNet, commands: &mut mpsc::UnboundedReceiver<Command>) -> Next {
        let Ok(daemon) = Daemon::open(net.clone(), &self.setup.dir) else {
            return self.stopped(Fault::Storage, commands).await;
        };
        let daemon = Arc::new(daemon);
        let mut running: Option<JoinHandle<()>> = None;
        let mut shown: Option<Pairing> = None;

        loop {
            if needs_new_qr(&daemon, shown.as_ref()) {
                // The service learns the QR's key when it starts.
                // サービスは、起動のときに QR の鍵を知る。
                stop(running.take()).await;
                let Ok(qr) = daemon.begin_pairing() else {
                    return self.stopped(Fault::Storage, commands).await;
                };
                shown = Some(Pairing {
                    text: qr.to_text(),
                    expires: Instant::now() + PAIR_TTL,
                });
            }
            let serving = running.get_or_insert_with(|| {
                let daemon = daemon.clone();
                tokio::spawn(async move {
                    let _ = daemon.run().await;
                })
            });
            self.show(&daemon, shown.as_ref());

            let ended = tokio::select! {
                command = commands.recv() => Some(next_of(command)),
                _ = serving => None,
                () = tokio::time::sleep(POLL) => continue,
            };
            // It holds the Tor client, which the caller is about to end.
            // Tor のクライアントを握っている。呼び出し側は、この後それを終える。
            stop(running.take()).await;

            return match ended {
                Some(next) => next,
                None => self.stopped(Fault::Storage, commands).await,
            };
        }
    }

    fn show(&self, daemon: &Daemon<TorNet>, shown: Option<&Pairing>) {
        let phase = match shown {
            Some(pairing) if !daemon.is_paired() => Phase::Pairing(pairing.clone()),
            _ => Phase::Keeping,
        };
        self.enter(phase, None);

        let mut status = lock(&self.status);
        status.stored_bytes = daemon.stored_bytes();
        status.kept = daemon.kept();
        status.reach = daemon.reach();
    }

    /// Shows the fault and waits: for a command, or to try again.
    /// 失敗を表示して待つ。指示が来るか、やり直す時刻になるまで。
    async fn stopped(&self, fault: Fault, commands: &mut mpsc::UnboundedReceiver<Command>) -> Next {
        let retry = (fault == Fault::Network).then_some(RETRY_AFTER);
        self.enter(
            Phase::Stopped(fault),
            retry.map(|after| Instant::now() + after),
        );

        let retried = async {
            match retry {
                Some(after) => tokio::time::sleep(after).await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            command = commands.recv() => next_of(command),
            () = retried => Next::Reconnect,
        }
    }

    async fn reset(&self, commands: &mut mpsc::UnboundedReceiver<Command>) {
        if wipe(&self.setup.dir).is_err() {
            let _ = self.stopped(Fault::Storage, commands).await;
        }
    }

    /// Records the phase; `since` moves only when the kind of phase changes.
    /// 段階を記録する。`since` は、段階の種類が変わったときだけ進む。
    fn enter(&self, phase: Phase, retry_at: Option<Instant>) {
        let mut status = lock(&self.status);
        if std::mem::discriminant(&status.phase) != std::mem::discriminant(&phase) {
            status.since = Instant::now();
        }
        if phase == Phase::Connecting {
            status.way = None;
            status.reach = Reach::Publishing;
        }
        status.phase = phase;
        status.retry_at = retry_at;
    }
}

fn needs_new_qr(daemon: &Daemon<TorNet>, shown: Option<&Pairing>) -> bool {
    if daemon.is_paired() {
        return false;
    }

    shown.is_none_or(|pairing| pairing.expires <= Instant::now())
}

/// Ends the daemon's loop and waits until its onion service is let go.
/// 預かり役の処理を終え、オニオンサービスを手放すまで待つ。
async fn stop(running: Option<JoinHandle<()>>) {
    let Some(running) = running else {
        return;
    };
    running.abort();
    let _ = running.await;
}

fn next_of(command: Option<Command>) -> Next {
    match command {
        Some(Command::Reset) => Next::Reset,
        Some(Command::Reconnect) => Next::Reconnect,
        // Every handle is gone. 窓口が全てなくなった。
        None => Next::Quit,
    }
}

fn tor_dirs(dir: &Path) -> TorDirs {
    TorDirs {
        state: dir.join(TOR_STATE_DIR),
        cache: dir.join(TOR_CACHE_DIR),
    }
}

/// Deletes the mailbox's files: the owner, the blobs, the onion key. What
/// the app itself keeps there stays.
/// 預かり役のファイル（持ち主、塊、オニオンの鍵）を消す。アプリ自身が置いたものは残す。
fn wipe(dir: &Path) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        if survives_reset(&entry.file_name()) {
            continue;
        }
        if entry.file_type()?.is_dir() {
            std::fs::remove_dir_all(entry.path())?;
        } else {
            std::fs::remove_file(entry.path())?;
        }
    }

    Ok(())
}

fn lock(status: &Mutex<Status>) -> MutexGuard<'_, Status> {
    status.lock().unwrap_or_else(|poison| poison.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    // Long enough for a worker to have started Tor, had it meant to.
    // 作業スレッドが Tor を起動するつもりなら、起動し終えているだけの時間。
    const SETTLE: Duration = Duration::from_millis(300);
    const WAIT_MAX: Duration = Duration::from_secs(10);

    fn setup(dir: &Path, ways: Ways) -> Setup {
        Setup {
            dir: dir.to_path_buf(),
            helper: None,
            ways,
        }
    }

    /// The fault a service on `setup` stops by. Only for a setup that is
    /// refused before Tor is started.
    /// `setup` で動かしたサービスが止まる失敗。Tor の起動より前に断られる設定にだけ使う。
    fn fault_of(setup: Setup) -> Fault {
        let service = Service::start(setup).unwrap();
        let started = Instant::now();

        loop {
            match service.status().phase {
                Phase::Stopped(fault) => return fault,
                Phase::Choosing => panic!("waits for a choice"),
                _ if started.elapsed() > WAIT_MAX => panic!("did not stop"),
                _ => std::thread::sleep(POLL),
            }
        }
    }

    #[test]
    fn first_start_waits_for_a_choice() {
        let dir = tempfile::tempdir().unwrap();

        let service = Service::start(setup(dir.path(), Ways::Stored)).unwrap();
        assert!(service.status().phase == Phase::Choosing);
        // Trying again is no choice. やり直しは、選択ではない。
        service.reconnect();
        std::thread::sleep(SETTLE);

        assert!(service.status().phase == Phase::Choosing);
        // A Tor client makes these folders when it starts.
        // Tor のクライアントは、起動のときにこれらのフォルダーを作る。
        for made_by_tor in [TOR_STATE_DIR, TOR_CACHE_DIR] {
            assert!(!dir.path().join(made_by_tor).exists(), "{made_by_tor}");
        }
    }

    #[test]
    fn a_stored_choice_ends_the_wait() {
        let dir = tempfile::tempdir().unwrap();
        let setup = setup(dir.path(), Ways::Stored);
        assert!(setup.opening() == Phase::Choosing);

        Route::Snowflake.save(dir.path()).unwrap();

        assert_eq!(Route::stored(dir.path()), Some(Route::Snowflake));
        assert!(setup.opening() == Phase::Connecting);
    }

    #[test]
    fn a_stored_route_skips_the_choice() {
        let dir = tempfile::tempdir().unwrap();
        let setup = setup(dir.path(), Ways::Stored);

        for route in [Route::Direct, Route::Obfs4("x".into()), Route::Snowflake] {
            route.save(dir.path()).unwrap();
            assert!(setup.opening() == Phase::Connecting, "{route:?}");
        }
        // Snowflake without the bridge program is refused on the way to Tor.
        // ブリッジ用プログラムのない Snowflake は、Tor への接続の手前で断られる。
        assert_eq!(fault_of(setup), Fault::Route(route::Error::NoHelper));
    }

    #[test]
    fn fixed_bridges_skip_the_choice() {
        let dir = tempfile::tempdir().unwrap();
        let direct = setup(dir.path(), Ways::Fixed(String::new()));
        assert!(direct.opening() == Phase::Connecting);

        // Settings that do not parse are refused on the way to Tor.
        // 解釈できない設定は、Tor への接続の手前で断られる。
        let unparsable = setup(dir.path(), Ways::Fixed("[bridges".into()));
        assert_eq!(fault_of(unparsable), Fault::Route(route::Error::Lines));
    }

    #[test]
    fn quit_ends_the_wait() {
        let dir = tempfile::tempdir().unwrap();
        let service = Service::start(setup(dir.path(), Ways::Stored)).unwrap();
        let status = service.status.clone();
        let started = Instant::now();

        drop(service);

        // The worker holds the other copy until it ends.
        // もう 1 つの複製は、作業スレッドが終わるまで握っている。
        while Arc::strong_count(&status) > 1 {
            assert!(started.elapsed() < WAIT_MAX, "the worker did not end");
            std::thread::sleep(POLL);
        }
    }

    #[test]
    fn wipe_removes_the_mailbox_and_keeps_the_rest() {
        let dir = tempfile::tempdir().unwrap();
        let path = |name: &str| dir.path().join(name);
        for file in ["mailbox.state", "onion.key", route::ROUTE_FILE, "lock"] {
            std::fs::write(path(file), b"x").unwrap();
        }
        std::fs::create_dir_all(path(TOR_STATE_DIR).join("guards")).unwrap();
        std::fs::create_dir_all(path("left-over").join("inner")).unwrap();

        wipe(dir.path()).unwrap();

        let mut left: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        assert_eq!(left, ["lock", route::ROUTE_FILE, TOR_STATE_DIR]);
    }
}
