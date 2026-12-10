//! The personal mailbox keeps its callers within bounds, on an in-memory
//! network: connections, silence, request size.
//! 自分用の預かり役が、接続してきた相手に歯止めをかけることを、メモリー上のネットワークで
//! 確かめる。接続数、無通信、要求の大きさ。

use std::sync::Arc;
use std::time::Duration;

use sc_crypto::Secret;
use sc_e2e::{MemNet, wait_for};
use sc_engine::{Net, read_packet, write_packet};
use sc_mailbox::{
    BLOB_TTL_SECS, BOX_TTL_SECS, BoxId, Op, OwnerKey, PairQr, Reply, Request, TENANT_BOXES_MAX,
};
use sc_mailboxd::Daemon;
use tokio::io::{AsyncWriteExt, DuplexStream};
use tokio::task::JoinHandle;

const ADMIN_PK: [u8; 32] = [3; 32];
const MRK: [u8; 32] = [5; 32];
// The longest request the mailbox reads: a deposit of one picture blob.
const LARGEST: usize = 512 * 1024 + 1024;
const SOON: Duration = Duration::from_secs(5);
const BLOB_BYTES: usize = 1024;
const UPKEEP_PACE: Duration = Duration::from_millis(50);

/// A running mailbox in pairing, and the key that finds it.
struct Home {
    net: MemNet,
    qr: PairQr,
    _dir: tempfile::TempDir,
    _running: JoinHandle<()>,
}

impl Home {
    async fn start(connections_max: usize, idle: Duration) -> Self {
        let net = MemNet::new();
        let dir = tempfile::tempdir().unwrap();
        let daemon = Daemon::open(net.clone(), dir.path()).unwrap();
        let daemon = Arc::new(daemon.with_limits(connections_max, idle));
        let qr = daemon.begin_pairing().unwrap();
        let running = tokio::spawn(async move {
            let _ = daemon.run().await;
        });
        wait_for("mailbox hosted", || net.is_hosted(&qr.onion)).await;

        Self {
            net,
            qr,
            _dir: dir,
            _running: running,
        }
    }

    async fn dial(&self) -> DuplexStream {
        let key = Some(self.qr.pair_auth_sk);

        self.net.dial(&self.qr.onion, key).await.unwrap()
    }
}

/// True when the mailbox answers a request on `stream`.
async fn is_answered(stream: &mut DuplexStream) -> bool {
    let _ = write_packet(stream, b"not a request").await;
    let reply = tokio::time::timeout(SOON, read_packet(stream)).await;

    reply.expect("neither answered nor closed").is_ok()
}

/// The mailbox serves a set number of connections; one more is closed at
/// once, and a silent one is closed after a while.
/// 預かり役が応える接続の数には上限がある。超えた接続はすぐ閉じ、黙っている接続は
/// しばらくして閉じる。
#[tokio::test(flavor = "multi_thread")]
async fn connections_are_limited_and_silent_ones_closed() {
    let home = Home::start(2, Duration::from_millis(300)).await;

    let mut first = home.dial().await;
    let mut second = home.dial().await;
    assert!(is_answered(&mut first).await);
    assert!(is_answered(&mut second).await);
    assert!(!is_answered(&mut home.dial().await).await);

    // The two that went silent are closed, and their places are free again.
    let closed = tokio::time::timeout(SOON, read_packet(&mut first)).await;
    assert!(closed.expect("a silent connection stays open").is_err());
    assert!(is_answered(&mut home.dial().await).await);
}

/// A request longer than any there is gets no memory: the connection is
/// closed when it is announced.
/// どの要求よりも長い要求には、メモリーを確保しない。長さを告げた時点で、接続を閉じる。
#[tokio::test(flavor = "multi_thread")]
async fn a_request_too_long_is_not_read() {
    let home = Home::start(8, SOON).await;
    let mut stream = home.dial().await;

    let announced = (LARGEST as u32 + 1).to_be_bytes();
    stream.write_all(&announced).await.unwrap();

    let closed = tokio::time::timeout(SOON, read_packet(&mut stream)).await;
    assert!(closed.expect("the connection stays open").is_err());
}

/// The longest request there is still gets its answer.
/// いちばん長い要求には、これまでどおり応える。
#[tokio::test(flavor = "multi_thread")]
async fn the_longest_request_is_read() {
    let home = Home::start(8, SOON).await;
    let mut stream = home.dial().await;

    write_packet(&mut stream, &vec![0; LARGEST]).await.unwrap();

    let reply = tokio::time::timeout(SOON, read_packet(&mut stream)).await;
    assert!(reply.expect("no answer").is_ok());
}

/// The longest list of boxes the owner sends in one request is read.
/// 持ち主が 1 つの要求に並べる、いちばん長い箱の一覧は読まれる。
#[tokio::test(flavor = "multi_thread")]
async fn the_longest_list_of_boxes_is_read() {
    let home = Home::start(8, SOON).await;
    let mut stream = home.dial().await;
    let pair = Request::open(Op::Pair {
        proof: home.qr.proof(&ADMIN_PK, &MRK),
        admin_pk: ADMIN_PK,
        mrk: MRK,
    });
    write_packet(&mut stream, &pair.to_bytes()).await.unwrap();
    let paired = read_packet(&mut stream).await.unwrap();
    assert_eq!(Reply::from_bytes(&paired).unwrap(), Reply::Done);

    let mut owner = OwnerKey::new(Secret::new(MRK), 0);
    let ids = (0..TENANT_BOXES_MAX).map(|n| {
        let mut id = [0u8; 32];
        id[..8].copy_from_slice(&(n as u64).to_be_bytes());

        BoxId(id)
    });
    let add = owner.sign(Op::BoxAdd { ids: ids.collect() }).to_bytes();
    assert!(add.len() < LARGEST / 2);
    write_packet(&mut stream, &add).await.unwrap();

    let reply = tokio::time::timeout(SOON, read_packet(&mut stream)).await;
    let reply = reply.expect("no answer").unwrap();
    assert_eq!(Reply::from_bytes(&reply).unwrap(), Reply::Done);
}

/// The owner's `Wait` is held longer than a silent connection is kept: the
/// silence that counts is the caller's, not the mailbox's.
/// 持ち主の `Wait` は、黙っている接続を閉じるまでの時間より長く待たせられる。数えるのは
/// 相手が黙っている時間で、預かり役が応答を待たせている時間ではない。
#[tokio::test(flavor = "multi_thread")]
async fn a_held_wait_outlasts_the_idle_time() {
    const HOLD_MS: u32 = 900;
    let home = Home::start(8, Duration::from_millis(300)).await;
    let mut stream = home.dial().await;
    let pair = Request::open(Op::Pair {
        proof: home.qr.proof(&ADMIN_PK, &MRK),
        admin_pk: ADMIN_PK,
        mrk: MRK,
    });
    write_packet(&mut stream, &pair.to_bytes()).await.unwrap();
    let paired = read_packet(&mut stream).await.unwrap();
    assert_eq!(Reply::from_bytes(&paired).unwrap(), Reply::Done);

    let mut owner = OwnerKey::new(Secret::new(MRK), 0);
    let wait = owner.sign(Op::Wait {
        ids: Vec::new(),
        hold_ms: HOLD_MS,
    });
    let asked = tokio::time::Instant::now();
    write_packet(&mut stream, &wait.to_bytes()).await.unwrap();
    let listed = read_packet(&mut stream).await.unwrap();

    assert_eq!(Reply::from_bytes(&listed).unwrap(), Reply::Listed(vec![]));
    assert!(asked.elapsed() >= Duration::from_millis(HOLD_MS.into()));
}

/// How many blob files lie in the mailbox folder. 預かり役のフォルダーにある塊のファイルの数。
fn blob_files(dir: &std::path::Path) -> usize {
    let entries_of = |dir: &std::path::Path| match std::fs::read_dir(dir) {
        Ok(entries) => entries.flatten().map(|entry| entry.path()).collect(),
        Err(_) => Vec::new(),
    };
    let folders: Vec<std::path::PathBuf> = entries_of(&dir.join("blobs"));

    folders.iter().map(|folder| entries_of(folder).len()).sum()
}

/// Applies `op` as the owner and expects it done. 持ち主として `op` を適用し、完了を確かめる。
fn done(daemon: &Daemon<MemNet>, request: Request) {
    let reply = daemon.apply(&request.to_bytes());

    assert_eq!(Reply::from_bytes(&reply).unwrap(), Reply::Done);
}

/// Blobs older than 7 days and lapsed boxes leave the disk while no request
/// arrives (spec 6.3).
/// 7 日を過ぎた塊と期限の切れた箱は、要求が来ない間もディスクから消える（仕様 6.3）。
#[tokio::test(flavor = "multi_thread")]
async fn blobs_go_after_seven_days_without_a_request() {
    let net = MemNet::new();
    let dir = tempfile::tempdir().unwrap();
    let daemon = Daemon::open(net.clone(), dir.path()).unwrap();
    let daemon = Arc::new(daemon.with_upkeep_pace(UPKEEP_PACE));
    let qr = daemon.begin_pairing().unwrap();
    done(
        &daemon,
        Request::open(Op::Pair {
            proof: qr.proof(&ADMIN_PK, &MRK),
            admin_pk: ADMIN_PK,
            mrk: MRK,
        }),
    );
    let mut owner = OwnerKey::new(Secret::new(MRK), 0);
    let id = BoxId([9; 32]);
    done(&daemon, owner.sign(Op::BoxAdd { ids: vec![id] }));
    let blob = vec![7; BLOB_BYTES];
    done(&daemon, Request::open(Op::Put { id, blob }));
    assert_eq!((daemon.kept(), blob_files(dir.path())), (1, 1));

    let running = daemon.clone();
    let _running = tokio::spawn(async move {
        let _ = running.run().await;
    });
    wait_for("mailbox hosted", || net.is_hosted(&qr.onion)).await;

    // Kept up to the last second. 最後の 1 秒までは残す。
    net.advance(BLOB_TTL_SECS - 1);
    tokio::time::sleep(UPKEEP_PACE * 4).await;
    assert_eq!((daemon.kept(), blob_files(dir.path())), (1, 1));

    net.advance(1);
    wait_for("the old blob to go", || blob_files(dir.path()) == 0).await;
    assert_eq!(daemon.kept(), 0);

    // The box itself goes after 39 days: a deposit there is no longer kept.
    // 箱そのものは 39 日で消える。その箱への預け入れは、もう保管されない。
    let stored = daemon.stored_bytes();
    net.advance(BOX_TTL_SECS);
    wait_for("the lapsed box to go", || daemon.stored_bytes() < stored).await;
}
