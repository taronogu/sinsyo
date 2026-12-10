//! Test doubles: a network in memory, a keystore in memory, and a device made
//! of both.
//! 試験用の代用品。メモリー上のネットワークと鍵保管庫、その 2 つでできた端末。

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use sc_crypto::{PwCost, Secret};
use sc_engine::{Carrier, ContactId, Core, Engine, Event, Lines, Listener, MeetStep, Net, Tuning};
use sc_store::{Platform, PlatformError, Setup};
use sc_tor::{AuthKey, Carried, OnionKey};
use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream, ReadHalf, WriteHalf};
use tokio::sync::mpsc;

/// The time every test starts at. 試験の開始時刻。
pub const START: u64 = 1_800_000_000;
/// Passcode of every test device. 試験の端末のパスコード。
pub const PASSCODE: &[u8] = b"12345678";
const PIPE_BYTES: usize = 256 * 1024;
const RELAY_BYTES: usize = 16 * 1024;
const COST: PwCost = PwCost {
    mem_kib: 64,
    passes: 1,
    lanes: 1,
};

/// Short intervals so tests finish quickly. 試験が早く終わるよう、間隔を短くする。
pub const FAST: Tuning = Tuning {
    block_interval: Duration::from_millis(10),
    silent_blocks: 200,
    dial_retry: Duration::from_millis(20),
    delay_second: Duration::from_millis(1),
    upkeep: Duration::from_millis(40),
    // Longer than a busy machine takes to answer: a reply that comes late
    // makes the phone connect again, and tests count the connections.
    // 混んだ機械が応答にかける時間より長くする。応答が遅れると端末が接続し直し、試験は接続の
    // 数を数えている。
    mailbox_reply: Duration::from_secs(3),
    mailbox_hold: Duration::from_millis(300),
    keys_settle: Duration::from_millis(30),
    host_stagger: Duration::from_millis(5),
};

struct Service {
    /// Tells this publication apart from a later one of the same address.
    /// 同じアドレスの後の公開と区別するための番号。
    token: u64,
    allowed: Vec<[u8; 32]>,
    incoming: mpsc::UnboundedSender<DuplexStream>,
}

#[derive(Default)]
struct Registry {
    services: Mutex<BTreeMap<String, Service>>,
    /// Introduction-point keys by path, as Tor holds them while the process
    /// runs.
    /// 紹介点の鍵（パスごと）。プロセスが動いている間、Tor が持っているもの。
    keys: Mutex<BTreeMap<String, Vec<u8>>>,
    /// Descriptors by address, as Tor keeps them while the process runs.
    /// 記述子（アドレスごと）。プロセスが動いている間、Tor が覚えているもの。
    descriptors: Mutex<BTreeMap<String, Vec<u8>>>,
    fetches: AtomicU64,
    /// With relays, a connection can go silent without closing.
    /// 中継を挟むと、接続を、閉じずに黙らせることができる。
    relayed: AtomicBool,
    /// How many times the connections were cut silently.
    /// 接続を黙らせた回数。
    cuts: AtomicU64,
    clock: AtomicU64,
    next_token: AtomicU64,
    dials: AtomicU64,
    /// How many of the next probes fail. この先、失敗させる確認の回数。
    failing_probes: AtomicU64,
    probes: AtomicU64,
    /// The address and lane of every connection made, in order.
    /// これまでに作られた接続の、宛先とレーン。作られた順。
    lanes: Mutex<Vec<(String, Option<u64>)>>,
    /// Addresses that cannot be reached, and how long a try takes to fail.
    /// 届かないアドレスと、試行が失敗するまでの時間。
    stalls: Mutex<BTreeMap<String, Duration>>,
    /// How often each address was tried, reached or not.
    /// アドレスごとの、接続を試した回数。届かなかった分も含む。
    tries: Mutex<BTreeMap<String, u64>>,
    lines: Arc<Lines<DuplexStream>>,
}

/// Onion services as entries in a map; the clock moves only when told.
/// オニオンサービスを表の項目で表す。時計は、指示したときだけ進む。
#[derive(Clone)]
pub struct MemNet(Arc<Registry>);

/// A hosted service; dropping it removes the entry. 公開中のサービス。破棄すると項目が消える。
pub struct MemHost {
    onion: String,
    token: u64,
    registry: Arc<Registry>,
    incoming: mpsc::UnboundedReceiver<DuplexStream>,
}

impl MemNet {
    /// An empty network at [`START`]. 開始時刻の、空のネットワーク。
    pub fn new() -> Self {
        let registry = Registry::default();
        registry.clock.store(START, Ordering::SeqCst);

        Self(Arc::new(registry))
    }

    /// Moves the trusted clock forward. 信頼できる時計を進める。
    pub fn advance(&self, secs: u64) {
        self.0.clock.fetch_add(secs, Ordering::SeqCst);
    }

    /// How many connections were made so far. これまでに作られた接続の数。
    pub fn dials(&self) -> u64 {
        self.0.dials.load(Ordering::SeqCst)
    }

    /// Makes the next `count` probes fail, as circuits of a working network
    /// do now and then.
    /// 次の `count` 回の確認を失敗させる。動いている回線でも、ときどき起きること。
    pub fn fail_probes(&self, count: u64) {
        self.0.failing_probes.store(count, Ordering::SeqCst);
    }

    /// How many probes were made so far. これまでに行われた確認の数。
    pub fn probes(&self) -> u64 {
        self.0.probes.load(Ordering::SeqCst)
    }

    /// Which publication of this address is up; a new number means the
    /// service was taken down and published again.
    /// このアドレスの、今の公開の番号。番号が変われば、止めて公開し直したということ。
    pub fn publication(&self, onion: &str) -> Option<u64> {
        services(&self.0).get(onion).map(|service| service.token)
    }

    /// Drops the introduction-point keys, as the end of the process does.
    /// 紹介点の鍵を捨てる。プロセスが終わったときと同じ。
    pub fn forget_keys(&self) {
        keys_of(&self.0).clear();
    }

    /// All introduction-point keys held now. 今持っている紹介点の鍵の全部。
    pub fn held_keys(&self) -> Vec<Vec<u8>> {
        keys_of(&self.0).values().cloned().collect()
    }

    /// Drops the descriptors, as the end of the process does.
    /// 記述子を捨てる。プロセスが終わったときと同じ。
    pub fn forget_descriptors(&self) {
        descriptors_of(&self.0).clear();
    }

    /// How many connections had to fetch a descriptor first.
    /// 記述子の取得から始めた接続の数。
    pub fn fetches(&self) -> u64 {
        self.0.fetches.load(Ordering::SeqCst)
    }

    /// From now on, connections pass a relay that `cut_silently` can stop.
    /// これ以降の接続は、`cut_silently` で止められる中継を通る。
    pub fn relay_connections(&self) {
        self.0.relayed.store(true, Ordering::SeqCst);
    }

    /// Stops every relayed connection made so far: nothing passes any more,
    /// and neither end is told. As when a phone loses its network, or a
    /// process is killed and Tor does not pass the news on.
    /// これまでの中継つきの接続をすべて止める。何も通らなくなり、どちらの端にも知らせない。
    /// 端末が回線を失ったときや、プロセスが落ちて Tor がそれを伝えないときと同じ。
    pub fn cut_silently(&self) {
        self.0.cuts.fetch_add(1, Ordering::SeqCst);
    }

    /// True while a service with this address is published. このアドレスのサービスが公開中なら真。
    pub fn is_hosted(&self, onion: &str) -> bool {
        services(&self.0).contains_key(onion)
    }

    /// The lane of every connection made to `onion`, in order: what the
    /// service could tell apart by circuit. `None` is the device's shared
    /// circuit.
    /// `onion` への接続それぞれのレーン。作られた順。サービスが、回線の違いで見分けられるもの。
    /// `None` は、端末が共有して使う回線。
    pub fn lanes(&self, onion: &str) -> Vec<Option<u64>> {
        let lanes = self
            .0
            .lanes
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let to_onion = lanes.iter().filter(|(to, _)| to == onion);

        to_onion.map(|(_, lane)| *lane).collect()
    }

    /// From now on `onion` cannot be reached, and a try takes `wait` to
    /// fail, as on Tor.
    /// これ以降、`onion` には届かない。試行は、Tor と同じく、`wait` たってから失敗する。
    pub fn stall(&self, onion: &str, wait: Duration) {
        stalls_of(&self.0).insert(onion.to_owned(), wait);
    }

    /// How often `onion` was tried, reached or not.
    /// `onion` への接続を試した回数。届かなかった分も含む。
    pub fn tries(&self, onion: &str) -> u64 {
        let tries = tries_of(&self.0);

        tries.get(onion).copied().unwrap_or(0)
    }

    /// Counts a try; waits and fails when the address is stalled.
    /// 試行を数える。届かないアドレスなら、待ってから失敗する。
    async fn approach(&self, onion: &str) -> Result<(), sc_tor::Error> {
        *tries_of(&self.0).entry(onion.to_owned()).or_insert(0) += 1;
        let stall = stalls_of(&self.0).get(onion).copied();
        let Some(wait) = stall else {
            return Ok(());
        };
        tokio::time::sleep(wait).await;

        Err(sc_tor::Error::Connect)
    }

    /// Like Tor's client auth: without an allowed key the service cannot be found.
    fn connect(
        &self,
        onion: &str,
        auth_sk: Option<[u8; 32]>,
        lane: Option<u64>,
    ) -> Result<DuplexStream, sc_tor::Error> {
        let services = services(&self.0);
        let service = services.get(onion).ok_or(sc_tor::Error::Connect)?;
        let public = auth_sk.map(|secret| AuthKey::from_bytes(secret).public());
        let found =
            service.allowed.is_empty() || public.is_some_and(|key| service.allowed.contains(&key));
        if !found {
            return Err(sc_tor::Error::Connect);
        }

        let (near, far) = pipe(&self.0);
        service
            .incoming
            .send(far)
            .map_err(|_| sc_tor::Error::Connect)?;
        self.0.dials.fetch_add(1, Ordering::SeqCst);
        self.0
            .lanes
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .push((onion.to_owned(), lane));
        // Like Tor, a connection without a kept descriptor fetches one.
        // Tor と同じく、覚えている記述子がなければ、取得してから接続する。
        if !descriptors_of(&self.0).contains_key(onion) {
            self.0.fetches.fetch_add(1, Ordering::SeqCst);
            descriptors_of(&self.0).insert(onion.to_owned(), format!("for {onion}").into_bytes());
        }
        Ok(near)
    }
}

impl Default for MemNet {
    fn default() -> Self {
        Self::new()
    }
}

fn keys_of(registry: &Registry) -> MutexGuard<'_, BTreeMap<String, Vec<u8>>> {
    registry
        .keys
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
}

fn descriptors_of(registry: &Registry) -> MutexGuard<'_, BTreeMap<String, Vec<u8>>> {
    registry
        .descriptors
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
}

fn stalls_of(registry: &Registry) -> MutexGuard<'_, BTreeMap<String, Duration>> {
    registry
        .stalls
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
}

fn tries_of(registry: &Registry) -> MutexGuard<'_, BTreeMap<String, u64>> {
    registry
        .tries
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
}

fn services(registry: &Registry) -> MutexGuard<'_, BTreeMap<String, Service>> {
    registry
        .services
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
}

impl Drop for MemHost {
    // A stopped service may be dropped after the same address was published
    // again; it must not remove the newer entry.
    // 止めたサービスの破棄が、同じアドレスの再公開より後になることがある。新しい項目は消さない。
    fn drop(&mut self) {
        let mut services = services(&self.registry);
        if services
            .get(&self.onion)
            .is_some_and(|service| service.token == self.token)
        {
            services.remove(&self.onion);
        }
    }
}

impl Net for MemNet {
    type Stream = DuplexStream;
    type Host = MemHost;

    fn now(&self) -> u64 {
        self.0.clock.load(Ordering::SeqCst)
    }

    fn host(
        &self,
        nickname: &str,
        key: &OnionKey,
        allowed: &[[u8; 32]],
    ) -> Result<MemHost, sc_tor::Error> {
        // Like Tor, a service makes a new key unless one was put back.
        // Tor と同じく、戻された鍵がなければ、サービスは新しい鍵を作る。
        if self.carried(nickname).is_empty() {
            let fresh = AuthKey::generate().to_bytes();
            keys_of(&self.0).insert(format!("{nickname}/k"), fresh.to_vec());
        }
        let (sender, incoming) = mpsc::unbounded_channel();
        let token = self.0.next_token.fetch_add(1, Ordering::SeqCst);
        let service = Service {
            token,
            allowed: allowed.to_vec(),
            incoming: sender,
        };
        services(&self.0).insert(key.address(), service);

        Ok(MemHost {
            onion: key.address(),
            token,
            registry: self.0.clone(),
            incoming,
        })
    }

    fn restore(&self, _: &str, carried: &[Carried]) {
        let mut held = keys_of(&self.0);
        for item in carried {
            held.entry(item.name.clone())
                .or_insert_with(|| item.bytes.clone());
        }
    }

    fn carried(&self, nickname: &str) -> Vec<Carried> {
        let prefix = format!("{nickname}/");

        keys_of(&self.0)
            .iter()
            .filter(|(name, _)| name.starts_with(&prefix))
            .map(|(name, bytes)| Carried {
                name: name.clone(),
                bytes: bytes.clone(),
            })
            .collect()
    }

    fn forget_service(&self, nickname: &str) {
        let prefix = format!("{nickname}/");
        keys_of(&self.0).retain(|name, _| !name.starts_with(&prefix));
    }

    fn forget_services(&self) {
        self.forget_keys();
    }

    fn descriptor(&self, onion: &str) -> Option<Vec<u8>> {
        descriptors_of(&self.0).get(onion).cloned()
    }

    fn offer_descriptor(&self, onion: &str, stored: &[u8]) {
        descriptors_of(&self.0)
            .entry(onion.to_owned())
            .or_insert_with(|| stored.to_vec());
    }

    fn lines(&self) -> &Arc<Lines<DuplexStream>> {
        &self.0.lines
    }

    fn allow(host: &mut MemHost, allowed: &[[u8; 32]]) -> Result<(), sc_tor::Error> {
        let mut services = services(&host.registry);
        let service = services
            .get_mut(&host.onion)
            .filter(|service| service.token == host.token)
            .ok_or(sc_tor::Error::Service)?;
        service.allowed = allowed.to_vec();

        Ok(())
    }

    async fn accept(host: &mut MemHost) -> Result<DuplexStream, sc_tor::Error> {
        host.incoming.recv().await.ok_or(sc_tor::Error::Closed)
    }

    async fn dial(
        &self,
        onion: &str,
        auth_sk: Option<[u8; 32]>,
    ) -> Result<DuplexStream, sc_tor::Error> {
        self.approach(onion).await?;
        self.connect(onion, auth_sk, None)
    }

    // Not counted as a dial, and no descriptor is kept: the probe is the
    // mailbox's own, the counters are for what the phones do.
    // 接続の数には入れず、記述子も覚えない。確認は預かり役自身のもので、数えているのは
    // 端末の動き。
    async fn probe(&self, onion: &str, auth_sk: [u8; 32]) -> Result<(), sc_tor::Error> {
        self.0.probes.fetch_add(1, Ordering::SeqCst);
        let fail_one = |left: u64| left.checked_sub(1);
        let failing = &self.0.failing_probes;
        if failing
            .try_update(Ordering::SeqCst, Ordering::SeqCst, fail_one)
            .is_ok()
        {
            return Err(sc_tor::Error::Connect);
        }
        let services = services(&self.0);
        let service = services.get(onion).ok_or(sc_tor::Error::Connect)?;
        let public = AuthKey::from_bytes(auth_sk).public();
        if !service.allowed.contains(&public) {
            return Err(sc_tor::Error::Connect);
        }
        let (_near, far) = pipe(&self.0);

        service
            .incoming
            .send(far)
            .map_err(|_| sc_tor::Error::Connect)
    }

    async fn dial_apart(&self, onion: &str, lane: u64) -> Result<DuplexStream, sc_tor::Error> {
        self.approach(onion).await?;
        self.connect(onion, None, Some(lane))
    }
}

/// Two connected ends; with relays, a relay sits between them.
/// つながった両端を作る。中継を使う設定なら、間に中継を置く。
fn pipe(registry: &Arc<Registry>) -> (DuplexStream, DuplexStream) {
    let (near, far) = tokio::io::duplex(PIPE_BYTES);
    if !registry.relayed.load(Ordering::SeqCst) {
        return (near, far);
    }

    let (toward_near, toward_far) = (far, tokio::io::duplex(PIPE_BYTES));
    let born = registry.cuts.load(Ordering::SeqCst);
    let (near_rx, near_tx) = tokio::io::split(toward_near);
    let (far_rx, far_tx) = tokio::io::split(toward_far.0);
    tokio::spawn(forward(near_rx, far_tx, registry.clone(), born));
    tokio::spawn(forward(far_rx, near_tx, registry.clone(), born));

    (near, toward_far.1)
}

/// Passes bytes one way until the sender closes. After a silent cut it
/// stops and keeps both ends open, so that neither side sees the end.
/// 送り手が閉じるまで、片方向にバイト列を渡す。黙らせた後は、渡すのをやめ、両端を開いた
/// ままにする（どちらの側にも、終わりが見えない）。
async fn forward(
    mut from: ReadHalf<DuplexStream>,
    mut to: WriteHalf<DuplexStream>,
    registry: Arc<Registry>,
    born: u64,
) {
    let mut bytes = vec![0; RELAY_BYTES];
    loop {
        let read = from.read(&mut bytes).await;
        if registry.cuts.load(Ordering::SeqCst) > born {
            std::future::pending::<()>().await;
        }
        let Ok(count) = read else { break };
        if count == 0 || to.write_all(&bytes[..count]).await.is_err() {
            break;
        }
    }
    let _ = to.shutdown().await;
}

/// Stand-in for the OS keystore. OS の鍵保管庫の代用品。
pub struct Keystore {
    key: RefCell<Option<Secret>>,
    fails: Cell<u32>,
}

impl Keystore {
    /// A keystore with a fresh hardware key. 新しいハードウェアの鍵を持つ保管庫。
    pub fn new() -> Self {
        Self {
            key: RefCell::new(Some(Secret::new([9; 32]))),
            fails: Cell::new(0),
        }
    }
}

impl Default for Keystore {
    fn default() -> Self {
        Self::new()
    }
}

impl Platform for Keystore {
    fn seal(&self, plain: &[u8]) -> Result<Vec<u8>, PlatformError> {
        let key = self.key.borrow();
        sc_crypto::seal(key.as_ref().ok_or(PlatformError)?, b"hwk", plain)
            .map_err(|_| PlatformError)
    }

    fn unseal(&self, sealed: &[u8]) -> Result<Vec<u8>, PlatformError> {
        let key = self.key.borrow();
        sc_crypto::open(key.as_ref().ok_or(PlatformError)?, b"hwk", sealed)
            .map_err(|_| PlatformError)
    }

    fn fail_count(&self) -> Result<u32, PlatformError> {
        Ok(self.fails.get())
    }

    fn set_fail_count(&self, count: u32) -> Result<(), PlatformError> {
        self.fails.set(count);
        Ok(())
    }

    fn destroy(&self) -> Result<(), PlatformError> {
        *self.key.borrow_mut() = None;
        Ok(())
    }
}

/// Collects events so a test can wait for one, and calls back into the
/// engine on each event, as the apps do when they refresh a screen.
/// 試験がイベントを待てるよう、集めておく。アプリが画面を更新するときと同じように、
/// イベントのたびに窓口を呼び返す。
pub struct Events<N: Net = MemNet> {
    seen: Mutex<Vec<Event>>,
    engine: Mutex<Option<std::sync::Weak<Engine<N>>>>,
}

impl<N: Net> Default for Events<N> {
    fn default() -> Self {
        Self {
            seen: Mutex::default(),
            engine: Mutex::default(),
        }
    }
}

impl<N: Net> Listener for Events<N> {
    fn on_event(&self, event: Event) {
        self.seen
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .push(event);

        let engine = self
            .engine
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone();
        if let Some(engine) = engine.and_then(|weak| weak.upgrade()) {
            let _ = engine.contacts();
        }
    }
}

impl<N: Net> Events<N> {
    /// True when `event` has been seen. `event` を受け取っていれば真。
    pub fn saw(&self, event: Event) -> bool {
        self.seen
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .contains(&event)
    }

    /// Drops what was seen so far. これまでに受け取ったものを捨てる。
    pub fn forget(&self) {
        self.seen
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clear();
    }

    /// The first seen event that `pick` takes. `pick` が選んだ、最初のイベント。
    pub fn find<T>(&self, pick: impl Fn(&Event) -> Option<T>) -> Option<T> {
        self.seen
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .iter()
            .find_map(pick)
    }
}

/// One phone: a store in a directory, an engine on the shared network.
/// 端末 1 台。フォルダーにある保存と、共有のネットワークにつながる窓口。
pub struct Device<N: Net = MemNet> {
    /// The engine under test. 試験する窓口。
    pub engine: Arc<Engine<N>>,
    /// Events the engine emitted. 窓口が出したイベント。
    pub events: Arc<Events<N>>,
    /// The envelopes it carries in local mode; outlives the engine, as in
    /// the apps. ローカルモードで運ぶ封筒。アプリと同じく、窓口より長く生きる。
    pub carrier: Arc<Mutex<Carrier>>,
}

/// How a test device runs. 試験の端末の動かし方。
enum Run {
    Internet,
    Local(Arc<Mutex<Carrier>>),
}

impl Device {
    /// First run in `dir`. `dir` での初回起動。
    pub fn create(net: &MemNet, dir: &Path) -> Self {
        Self::create_on(net, dir, FAST)
    }

    /// A later run in `dir`, as after an app restart. `dir` での 2 回目以降の起動。
    pub fn reopen(net: &MemNet, dir: &Path) -> Self {
        Self::reopen_on(net, dir, FAST)
    }
}

impl<N: Net> Device<N> {
    /// First run in `dir` on any network. 任意のネットワークでの、`dir` での初回起動。
    pub fn create_on(net: &N, dir: &Path, tuning: Tuning) -> Self {
        let setup = Setup {
            passcode: PASSCODE,
            panic_pin: None,
            bridge: b"",
            wipe_days: 7,
            now: net.now(),
            cost: COST,
        };
        let store = sc_store::create(&Keystore::new(), dir, &setup).expect("create store");

        Self::start(net, store, tuning, Run::Internet)
    }

    /// First run in `dir`, in local mode (spec 18). `dir` での初回起動。ローカルモード。
    pub fn create_local(net: &N, dir: &Path) -> Self {
        let created = Self::create_on(net, dir, FAST);
        drop(created);

        Self::reopen_local(net, dir, Arc::default())
    }

    /// A later run in `dir`, in local mode, with the envelopes `carrier`
    /// went on carrying meanwhile.
    /// `dir` での 2 回目以降の起動。ローカルモード。その間 `carrier` が運び続けた封筒を使う。
    pub fn reopen_local(net: &N, dir: &Path, carrier: Arc<Mutex<Carrier>>) -> Self {
        let keystore = Keystore::new();
        let entered = sc_store::enter(&keystore, dir, PASSCODE, net.now()).expect("passcode");
        let store = entered
            .open_local(&keystore, net.now())
            .expect("open store");

        Self::start(net, store, FAST, Run::Local(carrier))
    }

    /// A later run in `dir` on any network. 任意のネットワークでの、2 回目以降の起動。
    pub fn reopen_on(net: &N, dir: &Path, tuning: Tuning) -> Self {
        let keystore = Keystore::new();
        let entered = sc_store::enter(&keystore, dir, PASSCODE, net.now()).expect("passcode");
        let time = sc_store::TorTime::at(net.now());
        let store = entered.open(&keystore, time).expect("open store");

        Self::start(net, store, tuning, Run::Internet)
    }

    fn start(net: &N, store: sc_store::Store, tuning: Tuning, run: Run) -> Self {
        let events = Arc::new(Events::default());
        let core = Core::new(store).expect("load core");
        let handle = tokio::runtime::Handle::current();
        let listener = events.clone();
        let (engine, carrier) = match run {
            Run::Internet => (
                Engine::new(core, net.clone(), listener, tuning, handle),
                Arc::default(),
            ),
            Run::Local(carrier) => {
                let kept = carrier.clone();
                let engine = Engine::new_local(core, net.clone(), listener, tuning, handle, kept);
                (engine, carrier)
            }
        };
        let engine = Arc::new(engine);
        *events
            .engine
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()) = Some(Arc::downgrade(&engine));

        Self {
            engine,
            events,
            carrier,
        }
    }

    /// The carrier, locked. 運び役。ロックを取った状態。
    pub fn carried(&self) -> MutexGuard<'_, Carrier> {
        self.carrier
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }
}

/// One side of a meeting in local mode. ローカルモードの出会いの、片方。
pub trait Party {
    /// Starts a meeting; returns its number and the first packet. 出会いを始める。
    fn open(&self, peer: &str, now: u64) -> (u64, Vec<u8>);
    /// Takes a packet of the meeting. 出会いの包みを受け取る。
    fn packet(&self, id: u64, packet: &[u8], now: u64) -> MeetStep;
}

impl<N: Net> Party for Device<N> {
    fn open(&self, peer: &str, now: u64) -> (u64, Vec<u8>) {
        self.carried().meet_open(peer, now).expect("may meet")
    }

    fn packet(&self, id: u64, packet: &[u8], _: u64) -> MeetStep {
        self.engine.local_packet(id, packet).expect("packet taken")
    }
}

/// A device whose app is locked: only its carrier works. アプリを施錠した端末。運び役だけが動く。
pub struct Locked(pub Arc<Mutex<Carrier>>);

impl Party for Locked {
    fn open(&self, peer: &str, now: u64) -> (u64, Vec<u8>) {
        let mut carrier = self.0.lock().unwrap_or_else(|poison| poison.into_inner());

        carrier.meet_open(peer, now).expect("may meet")
    }

    fn packet(&self, id: u64, packet: &[u8], now: u64) -> MeetStep {
        let mut carrier = self.0.lock().unwrap_or_else(|poison| poison.into_inner());

        carrier
            .meet_packet(id, packet, &|_| false, now)
            .expect("packet taken")
    }
}

static MEETINGS: AtomicU64 = AtomicU64::new(0);

/// Runs one meeting of two devices to its end, as their radios would
/// (spec 18.5).
/// 2 台の出会いを 1 回、最後まで行う。無線が行うのと同じ。
pub fn meet(a: &dyn Party, b: &dyn Party, now: u64) {
    // A new address each time: the same one would have to wait 30 seconds.
    // 毎回新しいアドレスにする。同じアドレスは、30 秒待つことになる。
    let peer = format!("peer {}", MEETINGS.fetch_add(1, Ordering::SeqCst));
    let (id_a, first_a) = a.open(&peer, now);
    let (id_b, first_b) = b.open(&peer, now);
    let mut to_b = vec![first_a];
    let mut to_a = vec![first_b];
    let mut done = (false, false);

    while !to_a.is_empty() || !to_b.is_empty() {
        for packet in std::mem::take(&mut to_b) {
            let step = b.packet(id_b, &packet, now);
            to_a.extend(step.send);
            done.1 |= step.finished;
        }
        for packet in std::mem::take(&mut to_a) {
            let step = a.packet(id_a, &packet, now);
            to_b.extend(step.send);
            done.0 |= step.finished;
        }
    }
    assert_eq!(done, (true, true), "both sides finish the meeting");
}

const WAIT_STEP: Duration = Duration::from_millis(10);
const WAIT_TRIES: u32 = 1000;

/// Polls until `check` holds; panics with `what` after ten seconds.
/// `check` が成り立つまで待つ。10 秒たったら `what` を付けて失敗する。
pub async fn wait_for(what: &str, mut check: impl FnMut() -> bool) {
    for _ in 0..WAIT_TRIES {
        if check() {
            return;
        }
        tokio::time::sleep(WAIT_STEP).await;
    }

    panic!("timed out waiting for: {what}");
}

/// Carries the messages of an exchange between two engines until neither
/// has more to say, as the apps do over BLE. Returns the emoji of both.
/// 2 つの窓口の間で、どちらも送るものがなくなるまで、交換のメッセージを運ぶ。アプリが BLE で
/// 行うのと同じ。双方の絵記号を返す。
pub fn carry<N: Net>(a: &Device<N>, b: &Device<N>, kx0: Vec<u8>) -> ([u8; 4], [u8; 4]) {
    let mut to_b = vec![kx0];
    let mut to_a: Vec<Vec<u8>> = Vec::new();
    let (mut sas_a, mut sas_b) = (None, None);
    while !to_a.is_empty() || !to_b.is_empty() {
        for message in std::mem::take(&mut to_b) {
            let progress = b.engine.kx_receive(&message).expect("b takes the message");
            to_a.extend(progress.send);
            sas_b = progress.sas.or(sas_b);
        }
        for message in std::mem::take(&mut to_a) {
            let progress = a.engine.kx_receive(&message).expect("a takes the message");
            to_b.extend(progress.send);
            sas_a = progress.sas.or(sas_a);
        }
    }

    (sas_a.expect("a is done"), sas_b.expect("b is done"))
}

/// Registers two devices with each other by digits; `a` shows them, so `a`
/// dials. Returns `a`'s contact for `b` and `b`'s for `a`.
/// 2 台を、番号で互いに登録する。`a` が番号を見せるので、`a` が掛ける側になる。`a` から見た
/// `b` の連絡先と、`b` から見た `a` の連絡先を返す。
pub fn register<N: Net>(a: &Device<N>, b: &Device<N>) -> (ContactId, ContactId) {
    let (digits, kx0) = a.engine.kx_start_a().expect("a starts");
    b.engine.kx_start_b(&digits).expect("b starts");
    let (sas_a, sas_b) = carry(a, b, kx0);
    assert_eq!(sas_a, sas_b);

    (
        a.engine.kx_confirm("b").expect("a stores"),
        b.engine.kx_confirm("a").expect("b stores"),
    )
}
