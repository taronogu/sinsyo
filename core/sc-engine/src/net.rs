//! The network as the engine sees it. Tor in the apps, an in-memory stand-in
//! in tests.
//! 窓口から見たネットワーク。アプリでは Tor、試験ではメモリー上の代用品。

use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime};

use sc_mailbox::{Reply, Request};
use sc_tor::{Carried, Hosted, OnionKey, Stream, Tor};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::Error;
use crate::line::Lines;

// Largest mailbox request or reply accepted; a LIST over many boxes stays far below.
// 受け付ける要求・応答の上限。多くの箱の LIST でも、これよりずっと小さい。
const RPC_MAX_BYTES: usize = 4 * 1024 * 1024;
const DIAL_TIMEOUT: Duration = Duration::from_secs(60);
/// Hosting, dialing and the trusted clock. 公開、接続、信頼できる時計。
pub trait Net: Clone + Send + Sync + 'static {
    /// A two-way byte stream to a peer. 相手との双方向のバイト列。
    type Stream: AsyncRead + AsyncWrite + Send + Unpin + 'static;
    /// A running onion service. 動作中のオニオンサービス。
    type Host: Send + 'static;

    /// Trusted time in UTC seconds (spec 7.6). 信頼できる時刻（UTC の通算秒）。
    fn now(&self) -> u64;

    /// Publishes an onion service only `allowed` keys can find.
    /// `allowed` の鍵だけが発見できるオニオンサービスを公開する。
    fn host(
        &self,
        nickname: &str,
        key: &OnionKey,
        allowed: &[[u8; 32]],
    ) -> Result<Self::Host, sc_tor::Error>;

    /// Puts back what the service `nickname` carried over from its last
    /// start, before it is hosted.
    /// サービス `nickname` が前回の起動から持ち越したものを、公開する前に戻す。
    fn restore(&self, nickname: &str, carried: &[Carried]);

    /// What the service `nickname` must carry over to its next start, to be
    /// stored.
    /// サービス `nickname` が次の起動へ持ち越すもの。保存しておく。
    fn carried(&self, nickname: &str) -> Vec<Carried>;

    /// Removes what the network layer keeps about the service `nickname`
    /// outside the encrypted store. Call it once that service is down.
    /// サービス `nickname` について、暗号化した保存の外に残るものを消す。止めた後に呼ぶ。
    fn forget_service(&self, nickname: &str);

    /// Removes what the network layer keeps about hosted services outside
    /// the encrypted store. Call it once they are down.
    /// 公開したサービスについて、暗号化した保存の外に残るものを消す。止めた後に呼ぶ。
    fn forget_services(&self);

    /// The newest descriptor known for `onion`, to be stored after a
    /// connection.
    /// `onion` の、知っているいちばん新しい記述子。接続の後に保存しておく。
    fn descriptor(&self, onion: &str) -> Option<Vec<u8>>;

    /// Hands in a descriptor stored earlier, so that the next connection to
    /// `onion` need not fetch it. A stale one does no harm.
    /// 以前に保存した記述子を渡す。`onion` への次の接続で、取得を省ける。古くても害はない。
    fn offer_descriptor(&self, onion: &str, stored: &[u8]);

    /// Where connections to mailboxes rest while the app is locked.
    /// アプリを施錠している間、預かり役との接続を置いておく場所。
    fn lines(&self) -> &Arc<Lines<Self::Stream>>;

    /// Changes which keys can find `host`, without taking it down.
    /// `host` を止めずに、発見できる鍵を変える。
    fn allow(host: &mut Self::Host, allowed: &[[u8; 32]]) -> Result<(), sc_tor::Error>;

    /// Waits for the next connection to `host`. `host` への次の接続を待つ。
    fn accept(
        host: &mut Self::Host,
    ) -> impl Future<Output = Result<Self::Stream, sc_tor::Error>> + Send;

    /// Connects to an onion service, with the client-auth secret if it needs one.
    /// オニオンサービスに接続する。必要ならクライアント認証の秘密鍵を使う。
    fn dial(
        &self,
        onion: &str,
        auth_sk: Option<[u8; 32]>,
    ) -> impl Future<Output = Result<Self::Stream, sc_tor::Error>> + Send;

    /// Connects to `onion` the way a caller new to it would, and closes.
    /// Success means the service can be found and answers right now.
    /// `onion` を初めて知った相手と同じ手順で接続し、閉じる。成功すれば、サービスは今、
    /// 発見できて応答する。
    fn probe(
        &self,
        onion: &str,
        auth_sk: [u8; 32],
    ) -> impl Future<Output = Result<(), sc_tor::Error>> + Send;

    /// Connects to an onion service that asks for no key, on circuits that
    /// only connections of the same `lane` share. The service cannot tell
    /// that two lanes come from one device (spec 6.5.5).
    /// 鍵を求めないオニオンサービスに接続する。回線を共有するのは、同じ `lane` の接続だけ。
    /// サービスには、2 つのレーンが同じ端末のものだと分からない（仕様 6.5.5）。
    fn dial_apart(
        &self,
        onion: &str,
        lane: u64,
    ) -> impl Future<Output = Result<Self::Stream, sc_tor::Error>> + Send;
}

/// The real network: Arti. 実際のネットワーク（Arti）。
#[derive(Clone)]
pub struct TorNet {
    /// Absent in local mode: then this only tells the time (spec 18.1).
    /// ローカルモードでは持たない。その場合、時刻を答えるだけ。
    tor: Option<Tor>,
    base: u64,
    since: Instant,
    /// The device's clock at `since`. `Instant` stands still while the
    /// device sleeps; the device's clock tells how long that was.
    /// `since` の時点の、端末の時計。`Instant` は、端末が眠っている間は進まない。眠っていた
    /// 長さは、端末の時計で分かる。
    started: SystemTime,
    /// The latest time told, shared by the copies: time never runs back.
    /// 答えた時刻の最大値。写しどうしで共有する。時刻は戻らない。
    latest: Arc<AtomicU64>,
    lines: Arc<Lines<Stream>>,
}

impl TorNet {
    /// Wraps a bootstrapped client. The consensus time is the base; what
    /// has passed since is added on every reading, see [`Net::now`].
    /// `floor` is the last time
    /// this device recorded: the consensus time moves in steps of an hour
    /// and may lie behind it, and time must not run backwards across
    /// restarts.
    /// 接続済みのクライアントを包む。合意文書の時刻を基準にし、経過分は単調な時計で足す。
    /// `floor` は、この端末が最後に記録した時刻。合意文書の時刻は 1 時間刻みで、それより
    /// 古いことがある。再起動で時刻が戻ってはならない。
    pub fn new(tor: Tor, floor: u64) -> Result<Self, sc_tor::Error> {
        Self::with_clock(tor, floor, None)
    }

    /// The same, with the device's own clock to close the lag of the
    /// consensus time: `clock` is what it shows now, or what it last showed
    /// in local mode if that is later. See [`clock_base`].
    /// 同じ。ただし、合意文書の時刻の遅れを、端末の時計で埋める。`clock` は、端末の時計の
    /// 今の時刻。ローカルモードで最後に示した時刻のほうが後なら、そちら。
    pub fn with_clock(tor: Tor, floor: u64, clock: Option<u64>) -> Result<Self, sc_tor::Error> {
        let base = clock_base(tor.time()?, floor, clock);

        Ok(Self {
            tor: Some(tor),
            base,
            since: Instant::now(),
            started: SystemTime::now(),
            latest: Arc::default(),
            lines: Arc::default(),
        })
    }

    /// The time of the consensus itself (spec 7.6): unlike [`Net::now`] it
    /// goes back when an old directory is replayed.
    /// 合意文書そのものの時刻。`Net::now` と違い、古いディレクトリを使わされると戻る。
    pub fn consensus(&self) -> Result<u64, sc_tor::Error> {
        let tor = self.tor.as_ref().ok_or(sc_tor::Error::Service)?;

        tor.time()
    }

    /// Local mode: no Tor at all. The time runs on from `clock`, the
    /// device's own clock when the app was opened (spec 18.2).
    /// ローカルモード。Tor を全く使わない。時刻は、アプリを開いたときの端末の時計 `clock`
    /// から進める。
    pub fn offline(clock: u64) -> Self {
        Self {
            tor: None,
            base: clock,
            since: Instant::now(),
            started: SystemTime::now(),
            latest: Arc::default(),
            lines: Arc::default(),
        }
    }
}

impl TorNet {
    /// Closes the kept connections and ends the Tor client, so that another
    /// one can start on the same files.
    /// 保ってある接続を閉じ、Tor のクライアントを終える。同じファイルで次のクライアントを
    /// 起動できるようにする。
    pub async fn stop(self) {
        self.lines.clear();
        let Self { tor, lines, .. } = self;
        drop(lines);
        if let Some(tor) = tor {
            tor.stop().await;
        }
    }
}

impl Net for TorNet {
    type Stream = Stream;
    type Host = Hosted;

    // Worked out on every reading, not once at the start: the monotonic
    // clock stops while the device sleeps, and a client that lives across
    // lock and unlock would stay behind by all the time it slept. A day
    // behind, the wrong day's boxes are asked for at the mailbox.
    // 起動時に 1 回ではなく、読むたびに計算する。単調な時計は、端末が眠っている間は止まる。
    // 施錠と解錠をまたいで生きるクライアントは、眠っていた分だけ遅れたままになる。1 日
    // 遅れると、預かり役に、違う日の箱を照会する。
    fn now(&self) -> u64 {
        let awake = self.since.elapsed().as_secs();
        let by_clock = self
            .started
            .elapsed()
            .map_or(awake, |passed| passed.as_secs());
        let bound = match &self.tor {
            None => Bound::DeviceClock,
            Some(tor) => tor.time().map_or(Bound::Unknown, Bound::Consensus),
        };
        let now = time_after(self.base, Passed { awake, by_clock }, bound);

        self.latest.fetch_max(now, Ordering::Relaxed).max(now)
    }

    fn host(
        &self,
        nickname: &str,
        key: &OnionKey,
        allowed: &[[u8; 32]],
    ) -> Result<Hosted, sc_tor::Error> {
        let tor = self.tor.as_ref().ok_or(sc_tor::Error::Service)?;

        tor.host(nickname, key, allowed)
    }

    fn restore(&self, nickname: &str, carried: &[Carried]) {
        if let Some(tor) = &self.tor {
            tor.restore(nickname, carried);
        }
    }

    fn carried(&self, nickname: &str) -> Vec<Carried> {
        let Some(tor) = &self.tor else {
            return Vec::new();
        };

        tor.carried(nickname)
    }

    fn forget_service(&self, nickname: &str) {
        if let Some(tor) = &self.tor {
            tor.forget_service(nickname);
        }
    }

    fn forget_services(&self) {
        if let Some(tor) = &self.tor {
            tor.forget_services();
        }
    }

    fn descriptor(&self, onion: &str) -> Option<Vec<u8>> {
        self.tor.as_ref()?.descriptor(onion)
    }

    fn offer_descriptor(&self, onion: &str, stored: &[u8]) {
        if let Some(tor) = &self.tor {
            tor.offer_descriptor(onion, stored);
        }
    }

    fn lines(&self) -> &Arc<Lines<Stream>> {
        &self.lines
    }

    fn allow(host: &mut Hosted, allowed: &[[u8; 32]]) -> Result<(), sc_tor::Error> {
        host.allow(allowed)
    }

    async fn accept(host: &mut Hosted) -> Result<Stream, sc_tor::Error> {
        host.accept().await
    }

    // Arti keeps trying for a long time when a service is not published yet;
    // give up after a while so the caller can retry or tell the user.
    // 公開がまだのサービスに対して、Arti は長く試し続ける。一定時間であきらめ、呼び出し側が
    // やり直すか、利用者に伝えられるようにする。
    async fn dial(&self, onion: &str, auth_sk: Option<[u8; 32]>) -> Result<Stream, sc_tor::Error> {
        let tor = self.tor.as_ref().ok_or(sc_tor::Error::Connect)?;
        let auth = auth_sk.map(sc_tor::AuthKey::from_bytes);
        let dialing = tor.dial(onion, auth.as_ref());

        match tokio::time::timeout(DIAL_TIMEOUT, dialing).await {
            Ok(answer) => answer,
            Err(_) => Err(sc_tor::Error::Connect),
        }
    }

    async fn probe(&self, onion: &str, auth_sk: [u8; 32]) -> Result<(), sc_tor::Error> {
        let tor = self.tor.as_ref().ok_or(sc_tor::Error::Connect)?;
        let auth = sc_tor::AuthKey::from_bytes(auth_sk);
        let probing = tor.probe(onion, &auth);

        match tokio::time::timeout(DIAL_TIMEOUT, probing).await {
            Ok(answer) => answer,
            Err(_) => Err(sc_tor::Error::Connect),
        }
    }

    async fn dial_apart(&self, onion: &str, lane: u64) -> Result<Stream, sc_tor::Error> {
        let tor = self.tor.as_ref().ok_or(sc_tor::Error::Connect)?;
        let dialing = tor.dial_apart(onion, lane);

        match tokio::time::timeout(DIAL_TIMEOUT, dialing).await {
            Ok(answer) => answer,
            Err(_) => Err(sc_tor::Error::Connect),
        }
    }
}

/// Where the trusted clock starts. The consensus time moves in steps of an
/// hour and lags the real time, by more than an hour as a rule; local mode
/// goes by the device's clock, which does not. Left as it is, the lag makes
/// the two modes disagree: what was read in one is past its time, or far
/// from it, in the other. So the device's clock is believed up to the
/// rollback tolerance past the consensus time, and no further: a clock set
/// far ahead cannot drag the trusted time with it, and one set back
/// changes nothing.
/// 信頼できる時計の開始点。合意文書の時刻は 1 時間刻みで、実際の時刻より遅れる（ふつう
/// 1 時間以上）。ローカルモードは端末の時計を使い、遅れない。そのままでは 2 つのモードの
/// 時刻が食い違い、片方で読んだものが、もう片方では期限を過ぎている、または期限から遠い。
/// そこで、端末の時計を、合意文書の時刻から「時刻の戻りの許容幅」先までは信用する。それより
/// 先は信用しない。大きく進めた時計が、信頼できる時刻を引きずることはなく、戻した時計は
/// 何も変えない。
fn clock_base(consensus: u64, floor: u64, clock: Option<u64>) -> u64 {
    let believed = clock.map_or(0, |clock| {
        clock.min(consensus + sc_store::ROLLBACK_TOLERANCE_SECS)
    });

    consensus.max(floor).max(believed)
}

/// Time since the clock's start, by two clocks. 時計の開始からの経過。2 つの時計で測る。
#[derive(Clone, Copy)]
struct Passed {
    /// By the monotonic clock: without the time asleep. 単調な時計。眠っていた時間を含まない。
    awake: u64,
    /// By the device's clock: with it, and with what the user changed.
    /// 端末の時計。眠っていた時間と、利用者が変えた分を含む。
    by_clock: u64,
}

/// How far the device's clock is believed. 端末の時計を、どこまで信用するか。
#[derive(Clone, Copy)]
enum Bound {
    /// Local mode: it is the clock (spec 18.2). ローカルモード。端末の時計が、時計そのもの。
    DeviceClock,
    /// Up to the rollback tolerance past this consensus time (spec 7.6).
    /// この合意文書の時刻から、「時刻の戻りの許容幅」先まで。
    Consensus(u64),
    /// No consensus at hand: only the time awake counts.
    /// 合意文書が手元にない。起きていた時間だけを数える。
    Unknown,
}

/// The trusted time, `passed` after the clock started at `base`. The time
/// awake always counts; the time asleep counts as far as `bound` lets the
/// device's clock be believed.
/// `base` で始めた時計の、`passed` だけ後の信頼できる時刻。起きていた時間は、必ず数える。
/// 眠っていた時間は、`bound` が端末の時計を信用する範囲で数える。
fn time_after(base: u64, passed: Passed, bound: Bound) -> u64 {
    let awake = base + passed.awake;
    let by_clock = base + passed.by_clock;

    match bound {
        Bound::DeviceClock => awake.max(by_clock),
        Bound::Consensus(consensus) => clock_base(consensus, awake, Some(by_clock)),
        Bound::Unknown => awake,
    }
}

/// Sends one mailbox request and reads the reply. Both are length-prefixed.
/// 預かり役に要求を 1 つ送り、応答を読む。どちらも長さを前置する。
pub async fn call<S>(stream: &mut S, request: &Request) -> Result<Reply, Error>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    write_packet(stream, &request.to_bytes()).await?;
    let bytes = read_packet(stream).await?;

    Reply::from_bytes(&bytes).map_err(|_| Error::Mailbox)
}

/// Writes `len(4) || bytes`. `長さ(4) || バイト列` を書く。
pub async fn write_packet<S: AsyncWrite + Unpin>(
    stream: &mut S,
    bytes: &[u8],
) -> Result<(), Error> {
    let closed = |_| Error::Tor(sc_tor::Error::Closed);
    stream
        .write_all(&(bytes.len() as u32).to_be_bytes())
        .await
        .map_err(closed)?;
    stream.write_all(bytes).await.map_err(closed)?;

    stream.flush().await.map_err(closed)
}

// On Tor even a slow circuit passes this much in a few seconds.
// Tor の遅い回線でも、この量は数秒で通る。
const STEADY_CHUNK: usize = 16 * 1024;

/// Like [`write_packet`], but gives up once the far end takes nothing for
/// `stall`: a peer that vanished without a word stops reading, and the
/// write would wait for good.
/// `write_packet` と同じ。ただし、相手が `stall` のあいだ何も受け取らなければ、あきらめる。
/// 黙って消えた相手は読まなくなり、書き込みが終わらなくなる。
pub(crate) async fn write_steadily<S: AsyncWrite + Unpin>(
    stream: &mut S,
    bytes: &[u8],
    stall: Duration,
) -> Result<(), Error> {
    let len = (bytes.len() as u32).to_be_bytes();
    moving(stall, stream.write_all(&len)).await?;
    for piece in bytes.chunks(STEADY_CHUNK) {
        moving(stall, stream.write_all(piece)).await?;
    }

    moving(stall, stream.flush()).await
}

async fn moving(
    stall: Duration,
    step: impl Future<Output = std::io::Result<()>>,
) -> Result<(), Error> {
    match tokio::time::timeout(stall, step).await {
        Ok(Ok(())) => Ok(()),
        _ => Err(Error::Tor(sc_tor::Error::Closed)),
    }
}

/// Reads `len(4) || bytes`. `長さ(4) || バイト列` を読む。
pub async fn read_packet<S: AsyncRead + Unpin>(stream: &mut S) -> Result<Vec<u8>, Error> {
    let closed = |_| Error::Tor(sc_tor::Error::Closed);
    let mut len = [0u8; 4];
    stream.read_exact(&mut len).await.map_err(closed)?;
    let len = u32::from_be_bytes(len) as usize;
    if len > RPC_MAX_BYTES {
        return Err(Error::Mailbox);
    }

    let mut bytes = vec![0u8; len];
    stream.read_exact(&mut bytes).await.map_err(closed)?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{Bound, Net, Passed, TorNet, clock_base, time_after};

    const NOW: u64 = 1_800_000_000;
    const HOUR: u64 = 3600;
    const DAY: u64 = 24 * HOUR;
    // Awake for a minute, asleep for the rest of a day. 1 分だけ起きていて、残りの 1 日は眠っていた。
    const SLEPT_A_DAY: Passed = Passed {
        awake: 60,
        by_clock: DAY,
    };

    /// The trusted time must not stay a day behind after a day asleep: the
    /// boxes of the wrong day would be asked for.
    /// 1 日眠った後に、信頼できる時刻が 1 日遅れたままではならない。違う日の箱を照会する。
    #[test]
    fn time_asleep_counts_once_a_fresh_consensus_is_there() {
        let consensus = Bound::Consensus(NOW + DAY - HOUR);

        assert_eq!(time_after(NOW, SLEPT_A_DAY, consensus), NOW + DAY);
        assert_eq!(
            sc_mailbox::epoch_of(time_after(NOW, SLEPT_A_DAY, consensus)),
            sc_mailbox::epoch_of(NOW) + 1
        );
    }

    /// The whole clock, in local mode: the device slept a day, and the user
    /// then set its clock back.
    /// 時計の全体。ローカルモード。端末が 1 日眠り、その後、利用者が時計を戻した。
    #[test]
    fn the_clock_follows_a_sleep_and_never_runs_back() {
        let mut net = TorNet::offline(NOW);
        let opened = net.started;

        net.started = opened - Duration::from_secs(DAY);
        let after_sleep = net.now();
        assert!((NOW + DAY..NOW + DAY + 60).contains(&after_sleep));

        net.started = opened;
        assert!(net.now() >= after_sleep);
    }

    #[test]
    fn a_stale_consensus_holds_the_devices_clock_back() {
        // Tor has not fetched a new directory yet. Tor が、まだ新しいディレクトリを取っていない。
        let stale = Bound::Consensus(NOW - HOUR);
        assert_eq!(time_after(NOW, SLEPT_A_DAY, stale), NOW + 2 * HOUR);

        assert_eq!(time_after(NOW, SLEPT_A_DAY, Bound::Unknown), NOW + 60);
    }

    #[test]
    fn local_mode_goes_by_the_devices_clock() {
        assert_eq!(time_after(NOW, SLEPT_A_DAY, Bound::DeviceClock), NOW + DAY);
        // Set back while the app ran: the time awake still counts.
        // 動作中に時計を戻された。起きていた時間は、そのまま数える。
        let set_back = Passed {
            awake: HOUR,
            by_clock: 0,
        };
        assert_eq!(time_after(NOW, set_back, Bound::DeviceClock), NOW + HOUR);
    }

    #[test]
    fn the_consensus_time_and_the_recorded_time_set_the_base() {
        assert_eq!(clock_base(NOW, 0, None), NOW);
        assert_eq!(clock_base(NOW, NOW + 60, None), NOW + 60);
    }

    #[test]
    fn the_devices_clock_closes_the_lag_of_the_consensus_time() {
        // Local mode ended 50 minutes after the consensus was made.
        assert_eq!(
            clock_base(NOW, NOW - HOUR, Some(NOW + 50 * 60)),
            NOW + 50 * 60
        );
        // A clock behind changes nothing. 遅れた時計は、何も変えない。
        assert_eq!(clock_base(NOW, 0, Some(NOW - HOUR)), NOW);
    }

    #[test]
    fn a_clock_far_ahead_is_believed_only_up_to_the_tolerance() {
        assert_eq!(
            clock_base(NOW, 0, Some(NOW + 30 * 24 * HOUR)),
            NOW + 3 * HOUR
        );
    }
}
