//! End-to-end over the real Tor network. Slow, so run on request:
//! `cargo test -p sc-tor --test network -- --ignored --nocapture`
//! 実際の Tor での試験。時間がかかるので、指定したときだけ動かす。

use std::time::{Duration, Instant};

use sc_crypto::Secret;
use sc_proto::FrameKind;
use sc_tor::{AuthKey, Detour, OnionKey, Tor, TorDirs, Way, link};

const DIAL_TRIES: u32 = 12;
const DIAL_WAIT: Duration = Duration::from_secs(10);

async fn start(dir: &std::path::Path) -> Tor {
    let dirs = TorDirs {
        state: dir.join("state"),
        cache: dir.join("cache"),
    };

    Tor::start(&dirs, "", None).await.unwrap()
}

async fn dial(tor: &Tor, onion: &str, auth: Option<&AuthKey>) -> Option<sc_tor::Stream> {
    for _ in 0..DIAL_TRIES {
        if let Ok(stream) = tor.dial(onion, auth).await {
            return Some(stream);
        }
        tokio::time::sleep(DIAL_WAIT).await;
    }

    None
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the Tor network"]
async fn hosted_service_is_reachable_only_with_the_auth_key() {
    let started = Instant::now();
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (tor_a, tor_b) = tokio::join!(start(dir_a.path()), start(dir_b.path()));
    println!(
        "[{:5.1}s] bootstrapped, time {}",
        started.elapsed().as_secs_f64(),
        tor_a.time().unwrap()
    );

    let onion = OnionKey::generate();
    let auth = AuthKey::generate();
    let crs = Secret::new([3; 32]);
    let mut hosted = tor_a.host("contact1", &onion, &[auth.public()]).unwrap();

    let server = async {
        let stream = hosted.accept().await.unwrap();
        let (mut tx, mut rx) = link::accept(stream, &crs).await.unwrap();
        let received = rx.recv().await.unwrap();
        tx.send(FrameKind::MessageEnd, b"pong").await.unwrap();
        received
    };
    let client = async {
        let stream = dial(&tor_b, &onion.address(), Some(&auth))
            .await
            .expect("dial with the key");
        println!("[{:5.1}s] connected", started.elapsed().as_secs_f64());
        let (mut tx, mut rx) = link::initiate(stream, &crs).await.unwrap();
        tx.send(FrameKind::MessageEnd, b"ping").await.unwrap();
        rx.recv().await.unwrap()
    };
    let (at_server, at_client) = tokio::join!(server, client);
    println!("[{:5.1}s] exchanged", started.elapsed().as_secs_f64());

    assert_eq!(at_server, (FrameKind::MessageEnd, b"ping".to_vec()));
    assert_eq!(at_client, (FrameKind::MessageEnd, b"pong".to_vec()));

    // Without the key, or with another key, the service cannot be found.
    assert!(
        tor_b
            .dial(&onion.address(), Some(&AuthKey::generate()))
            .await
            .is_err()
    );

    // Closing a chat takes the service down; opening it again must bring the
    // same address back.
    drop(hosted);
    let mut hosted = host_again(&tor_a, &onion, &auth).await;
    println!("[{:5.1}s] hosted again", started.elapsed().as_secs_f64());
    let server = async {
        let stream = hosted.accept().await.unwrap();
        link::accept(stream, &crs).await.map(|_| ())
    };
    let client = async {
        let stream = dial(&tor_b, &onion.address(), Some(&auth))
            .await
            .expect("dial after re-host");
        link::initiate(stream, &crs).await.map(|_| ())
    };
    let (at_server, at_client) = tokio::join!(server, client);
    println!("[{:5.1}s] reconnected", started.elapsed().as_secs_f64());

    assert!(at_server.is_ok() && at_client.is_ok());
}

/// The old instance may still be shutting down, so allow a few tries.
async fn host_again(tor: &Tor, onion: &OnionKey, auth: &AuthKey) -> sc_tor::Hosted {
    for _ in 0..DIAL_TRIES {
        if let Ok(hosted) = tor.host("contact1", onion, &[auth.public()]) {
            return hosted;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }

    panic!("could not host the same service again");
}

/// Prints how long a fresh service takes to become reachable, and how long
/// later connections to it take. A measurement: it only fails when the
/// service is never reached.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the Tor network"]
async fn timing_of_first_and_later_connections() {
    // `RUST_LOG=info,tor_hsservice=debug` shows what the publisher does.
    let _ = env_logger::try_init();
    let started = Instant::now();
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (tor_a, tor_b) = tokio::join!(start(dir_a.path()), start(dir_b.path()));
    println!("[{:5.1}s] bootstrapped", started.elapsed().as_secs_f64());

    let onion = OnionKey::generate();
    let auth = AuthKey::generate();
    let mut hosted = tor_a.host("timing", &onion, &[auth.public()]).unwrap();
    let hosted_at = Instant::now();
    let accepting = tokio::spawn(async move {
        let mut streams = Vec::new();
        while let Ok(stream) = hosted.accept().await {
            streams.push(stream);
        }
    });

    let mut tries = 0;
    let first = loop {
        tries += 1;
        let asked = Instant::now();
        match tor_b.dial(&onion.address(), Some(&auth)).await {
            Ok(stream) => break stream,
            Err(_) => println!(
                "[{:5.1}s] try {tries} failed after {:.1}s",
                started.elapsed().as_secs_f64(),
                asked.elapsed().as_secs_f64()
            ),
        }
        assert!(
            hosted_at.elapsed() < Duration::from_secs(900),
            "never reached"
        );
        tokio::time::sleep(Duration::from_secs(5)).await;
    };
    println!(
        "reachable {:.1}s after hosting, on try {tries}",
        hosted_at.elapsed().as_secs_f64()
    );

    for round in 1..=3 {
        let asked = Instant::now();
        let again = tor_b.dial(&onion.address(), Some(&auth)).await;
        println!(
            "later connection {round}: ok={} in {:.1}s",
            again.is_ok(),
            asked.elapsed().as_secs_f64()
        );
    }

    drop(first);
    accepting.abort();
}

/// A key added while the service runs can find it, and a connection made
/// before the change stays up.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the Tor network"]
async fn allowed_keys_change_while_the_service_stays_up() {
    let _ = env_logger::try_init();
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (tor_a, tor_b) = tokio::join!(start(dir_a.path()), start(dir_b.path()));

    let onion = OnionKey::generate();
    let (first, second) = (AuthKey::generate(), AuthKey::generate());
    let crs = Secret::new([5; 32]);
    let address = onion.address();
    let mut hosted = tor_a.host("rekey", &onion, &[first.public()]).unwrap();

    let (early, early_at_host) = tokio::join!(dial(&tor_b, &address, Some(&first)), async {
        hosted.accept().await.unwrap()
    });
    let early = early.expect("dial with the first key");

    hosted.allow(&[first.public(), second.public()]).unwrap();
    let changed = Instant::now();
    let (late, _late_at_host) = tokio::join!(dial(&tor_b, &address, Some(&second)), async {
        hosted.accept().await.unwrap()
    });
    assert!(late.is_some(), "the added key never found the service");
    println!(
        "added key connected {:.1}s after the change",
        changed.elapsed().as_secs_f64()
    );

    let (at_client, at_host) = tokio::join!(
        link::initiate(early, &crs),
        link::accept(early_at_host, &crs)
    );
    assert!(at_client.is_ok() && at_host.is_ok());
}

async fn seconds_to_reach(tor: &Tor, onion: &str, auth: &AuthKey) -> f64 {
    let asked = Instant::now();
    loop {
        if tor.dial(onion, Some(auth)).await.is_ok() {
            return asked.elapsed().as_secs_f64();
        }
        assert!(asked.elapsed() < Duration::from_secs(900), "never reached");
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

// A stop that takes longer than this left the client running.
// 止めるのにこれより長くかかったら、クライアントは動いたままになっている。
const STOP_SOON: Duration = Duration::from_secs(5);

// Like the application, it goes on after a connection that could not be
// answered: only a closed service ends it.
// アプリと同じく、応答できなかった接続の後も待ち続ける。終わるのは、サービスが閉じたときだけ。
async fn accept_all(mut hosted: sc_tor::Hosted) {
    let mut streams = Vec::new();
    loop {
        match hosted.accept().await {
            Ok(stream) => streams.push(stream),
            Err(sc_tor::Error::Closed) => return,
            Err(_) => println!("a connection could not be answered"),
        }
    }
}

/// Prints how long a service takes to be reachable again after its process
/// restarted, with and without its introduction-point keys carried over. A
/// measurement: it only fails when the service is never reached.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the Tor network"]
async fn timing_after_a_restart() {
    let _ = env_logger::try_init();
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (tor_a, tor_b) = tokio::join!(start(dir_a.path()), start(dir_b.path()));

    let onion = OnionKey::generate();
    let auth = AuthKey::generate();
    let address = onion.address();
    let hosted = tor_a.host("restart", &onion, &[auth.public()]).unwrap();
    let accepting = tokio::spawn(accept_all(hosted));
    println!(
        "first publication: reached after {:.1}s",
        seconds_to_reach(&tor_b, &address, &auth).await
    );
    let mut keys = tor_a.carried("restart");
    println!("{} keys to carry over", keys.len());
    assert!(!keys.is_empty());
    accepting.abort();
    tor_a.stop().await;

    for carried in [true, false, true] {
        // The service is gone for a while, as when the app was closed.
        tokio::time::sleep(Duration::from_secs(20)).await;
        let dir_c = tempfile::tempdir().unwrap();
        let (again, fresh) = tokio::join!(start(dir_a.path()), start(dir_c.path()));
        if carried {
            again.restore("restart", &keys);
        }
        let hosted = again.host("restart", &onion, &[auth.public()]).unwrap();
        let accepting = tokio::spawn(accept_all(hosted));
        println!(
            "keys carried over: {carried}: a new caller reached it after {:.1}s",
            seconds_to_reach(&fresh, &address, &auth).await
        );
        println!(
            "keys carried over: {carried}: the old caller reached it after {:.1}s",
            seconds_to_reach(&tor_b, &address, &auth).await
        );
        keys = again.carried("restart");
        accepting.abort();
        again.forget_services();
        again.stop().await;
    }
}

/// With the directory already on disk, a start still ends only after a relay
/// answered, and it does end.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the Tor network"]
async fn start_with_a_stored_directory_reaches_a_relay() {
    let dir = tempfile::tempdir().unwrap();
    let began = Instant::now();
    drop(start(dir.path()).await);
    println!("first start: {:.1}s", began.elapsed().as_secs_f64());
    tokio::time::sleep(Duration::from_secs(3)).await;

    let dirs = TorDirs {
        state: dir.path().join("state"),
        cache: dir.path().join("cache"),
    };
    let began = Instant::now();
    let again = tokio::time::timeout(Duration::from_secs(60), Tor::start(&dirs, "", None)).await;
    println!("second start: {:.1}s", began.elapsed().as_secs_f64());

    assert!(matches!(again, Ok(Ok(_))));
}

// Only the placeholder addresses of the Snowflake bridges pass, so the direct
// way never gets an answer.
// Snowflake のブリッジの仮のアドレスだけを通す。直接のつなぎ方では応答が来ない。
const BLOCKED: &str = "[path_rules]\nreachable_addrs = [\"192.0.2.0/24:80\"]\n";

/// Where the direct way is blocked, the detour through Snowflake is taken,
/// with the directory on disk or without it. Needs `SC_TEST_BRIDGE_HELPER`
/// (the lyrebird program, `tools/build-pt.sh`).
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the Tor network"]
async fn blocked_direct_way_takes_the_detour() {
    let _ = env_logger::try_init();
    let helper = std::env::var("SC_TEST_BRIDGE_HELPER").expect("SC_TEST_BRIDGE_HELPER");
    let program = sc_tor::Helper::Program(std::path::Path::new(&helper));
    let snowflake = sc_tor::bridge_config(sc_tor::SNOWFLAKE_BRIDGES, Some(program)).unwrap();
    let snowflake = format!("{BLOCKED}{snowflake}");
    let detour = Detour {
        after: Duration::from_secs(20),
        bridges: &snowflake,
    };
    let dir = tempfile::tempdir().unwrap();
    let dirs = TorDirs {
        state: dir.path().join("state"),
        cache: dir.path().join("cache"),
    };

    for round in ["without a directory", "with a directory"] {
        let began = Instant::now();
        println!("{round}: starting");
        let tor = Tor::start(&dirs, BLOCKED, Some(detour)).await.unwrap();
        println!(
            "{round}: connected in {:.1}s",
            began.elapsed().as_secs_f64()
        );
        assert_eq!(tor.way(), Way::Detour);
        drop(tor);
        tokio::time::sleep(Duration::from_secs(3)).await;
    }

    let tor = Tor::start(&dirs, "", Some(detour)).await.unwrap();
    assert_eq!(tor.way(), Way::Planned);
}

/// Runs the helper program by hand, as an app that runs its own transports
/// does, and returns it with the port of each transport. It ends when the
/// returned handle is dropped.
/// 補助プログラムを手で動かす（自前で偽装通信を動かすアプリと同じ形）。方式ごとのポートを
/// 返す。返した値を捨てると終わる。
fn run_transports(
    program: &str,
    state: &std::path::Path,
) -> (std::process::Child, Vec<sc_tor::Listener>) {
    use std::io::BufRead;

    let mut child = std::process::Command::new(program)
        .env_clear()
        .env("TOR_PT_MANAGED_TRANSPORT_VER", "1")
        .env("TOR_PT_CLIENT_TRANSPORTS", "obfs4,snowflake")
        .env("TOR_PT_STATE_LOCATION", state)
        .env("TOR_PT_EXIT_ON_STDIN_CLOSE", "1")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("helper program starts");
    let mut lines = std::io::BufReader::new(child.stdout.take().unwrap()).lines();
    let mut running = Vec::new();

    for line in lines.by_ref().map_while(Result::ok) {
        let words: Vec<&str> = line.split_whitespace().collect();
        if line == "CMETHODS DONE" {
            break;
        }
        let ["CMETHOD", name, "socks5", address] = words[..] else {
            continue;
        };
        let transport = match name {
            "obfs4" => sc_tor::Transport::Obfs4,
            _ => sc_tor::Transport::Snowflake,
        };
        let port = address.rsplit(':').next().unwrap().parse().unwrap();
        running.push(sc_tor::Listener { transport, port });
    }
    // With its output closed, the program ends at its next line.
    // 出力を閉じると、プログラムは次の行を書くときに終わる。
    std::thread::spawn(move || lines.for_each(drop));

    (child, running)
}

/// The detour also works through a transport that already runs (iOS): Arti
/// is handed its port only when the direct way got no answer.
/// 既に動いている偽装通信（iOS）でも、切り替えが働く。Arti にポートを渡すのは、直接の
/// つなぎ方で応答がなかった後。
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the Tor network"]
async fn blocked_direct_way_takes_a_running_detour() {
    let _ = env_logger::try_init();
    let helper = std::env::var("SC_TEST_BRIDGE_HELPER").expect("SC_TEST_BRIDGE_HELPER");
    let dir = tempfile::tempdir().unwrap();
    let (_child, running) = run_transports(&helper, &dir.path().join("pt"));
    let running = sc_tor::Helper::Running(&running);
    let snowflake = sc_tor::bridge_config(sc_tor::SNOWFLAKE_BRIDGES, Some(running)).unwrap();
    let snowflake = format!("{BLOCKED}{snowflake}");
    let detour = Detour {
        after: Duration::from_secs(20),
        bridges: &snowflake,
    };
    let dirs = TorDirs {
        state: dir.path().join("state"),
        cache: dir.path().join("cache"),
    };

    let began = Instant::now();
    let tor = Tor::start(&dirs, BLOCKED, Some(detour)).await.unwrap();
    println!("connected in {:.1}s", began.elapsed().as_secs_f64());

    assert_eq!(tor.way(), Way::Detour);
}

/// A bridge that does not answer keeps the start waiting, so the user can
/// be offered another way; it must not fail at once.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the Tor network"]
async fn dead_bridge_keeps_the_start_waiting() {
    let _ = env_logger::try_init();
    let helper = std::env::var("SC_TEST_BRIDGE_HELPER").expect("SC_TEST_BRIDGE_HELPER");
    let dead = "obfs4 192.0.2.77:443 0123456789ABCDEF0123456789ABCDEF01234567 \
        cert=AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA iat-mode=0";
    let program = sc_tor::Helper::Program(std::path::Path::new(&helper));
    let bridges = sc_tor::bridge_config(dead, Some(program)).unwrap();
    let dir = tempfile::tempdir().unwrap();
    start(dir.path()).await.stop().await;
    let dirs = TorDirs {
        state: dir.path().join("state"),
        cache: dir.path().join("cache"),
    };

    let started =
        tokio::time::timeout(Duration::from_secs(40), Tor::start(&dirs, &bridges, None)).await;

    assert!(
        started.is_err(),
        "ended early: {:?}",
        started.map(|tor| tor.err())
    );
}

/// A client ends quickly, whatever it was doing: the next one in the same
/// process needs the state files, and with bridges it cannot start without.
/// クライアントは、何をしていてもすぐ終わる。同じプロセスの次のクライアントが状態のファイルを
/// 必要とし、ブリッジを使う場合は、それがないと起動できないため。
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the Tor network"]
async fn timing_of_stop() {
    let _ = env_logger::try_init();
    let dir = tempfile::tempdir().unwrap();
    let tor = start(dir.path()).await;
    let began = Instant::now();
    tor.stop().await;
    println!("stopped in {:.1}s", began.elapsed().as_secs_f64());
    assert!(began.elapsed() < STOP_SOON);

    // Once the circuits made at the start are done.
    // 起動時に作る回線ができあがった後。
    let tor = start(dir.path()).await;
    tokio::time::sleep(Duration::from_secs(45)).await;
    let began = Instant::now();
    tor.stop().await;
    println!(
        "stopped in {:.1}s after idling",
        began.elapsed().as_secs_f64()
    );
    assert!(began.elapsed() < STOP_SOON);
}

/// Prints how long a client takes to end after it hosted a service, and
/// after it reached one. A client that has not ended keeps the state files,
/// and the next one in the same process runs without them.
/// サービスを公開した後と、サービスに接続した後で、クライアントが終わるまでの時間を出す。
/// 終わっていないクライアントは状態のファイルを握り続け、同じプロセスの次のクライアントは
/// それなしで動く。
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the Tor network"]
async fn timing_of_stop_after_work() {
    let _ = env_logger::try_init();
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (tor_a, tor_b) = tokio::join!(start(dir_a.path()), start(dir_b.path()));
    let onion = OnionKey::generate();
    let auth = AuthKey::generate();
    let hosted = tor_a.host("stopping", &onion, &[auth.public()]).unwrap();
    let accepting = tokio::spawn(accept_all(hosted));
    seconds_to_reach(&tor_b, &onion.address(), &auth).await;

    accepting.abort();
    let began = Instant::now();
    tor_a.stop().await;
    println!("host stopped in {:.1}s", began.elapsed().as_secs_f64());
    assert!(began.elapsed() < STOP_SOON);
    let began = Instant::now();
    tor_b.stop().await;
    println!("caller stopped in {:.1}s", began.elapsed().as_secs_f64());
    assert!(began.elapsed() < STOP_SOON);
}

/// Prints what a hosted service leaves in the state directory, unencrypted.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the Tor network"]
async fn files_left_by_a_hosted_service() {
    let dir = tempfile::tempdir().unwrap();
    let tor = start(dir.path()).await;
    let onion = OnionKey::generate();
    let auth = AuthKey::generate();
    let hosted = tor
        .host("c00000000000000aa", &onion, &[auth.public()])
        .unwrap();
    tokio::time::sleep(Duration::from_secs(20)).await;
    drop(hosted);
    tor.forget_services();
    tor.stop().await;

    let listing = std::process::Command::new("find")
        .arg(dir.path().join("state"))
        .args(["-type", "f", "-size", "+0"])
        .output()
        .unwrap();
    println!("{}", String::from_utf8_lossy(&listing.stdout));
}

/// Prints how long connections to a long-running public onion service take,
/// each from a newly started client. Tells a slow network apart from a slow service
/// of our own. Set `SC_TEST_ONION` to its address.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the Tor network"]
async fn timing_to_a_public_onion() {
    let _ = env_logger::try_init();
    let onion = std::env::var("SC_TEST_ONION").expect("SC_TEST_ONION");
    // With `SC_TEST_KEEP_STATE`, every round uses the same guards, as an
    // installed app does; without it, every round chooses new ones.
    let kept = tempfile::tempdir().unwrap();
    for round in 1..=5 {
        let fresh = tempfile::tempdir().unwrap();
        let dir = match std::env::var_os("SC_TEST_KEEP_STATE") {
            Some(_) => &kept,
            None => &fresh,
        };
        let tor = start(dir.path()).await;
        let asked = Instant::now();
        log::info!("round {round}: dial starts");
        let reached = tokio::time::timeout(Duration::from_secs(180), tor.dial(&onion, None)).await;
        log::info!("round {round}: dial ends");
        println!(
            "round {round}: ok={} in {:.1}s",
            matches!(reached, Ok(Ok(_))),
            asked.elapsed().as_secs_f64()
        );
        tor.stop().await;
    }
}

/// Prints how much an idle wait before the dial helps: every other round
/// waits `SC_TEST_WARM_SECS` after the start, so Arti's onion circuits are
/// ready. Set `SC_TEST_ONION` to a public onion address.
/// 接続の前に待つと、どれだけ速くなるかを出す。1 回おきに、起動のあと
/// `SC_TEST_WARM_SECS` 秒待ち、Arti がオニオン用の回線を用意し終えた状態にする。
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the Tor network"]
async fn timing_with_circuits_ready() {
    let _ = env_logger::try_init();
    let onion = std::env::var("SC_TEST_ONION").expect("SC_TEST_ONION");
    let warm: u64 = std::env::var("SC_TEST_WARM_SECS")
        .ok()
        .and_then(|secs| secs.parse().ok())
        .unwrap_or(20);
    let kept = tempfile::tempdir().unwrap();
    for round in 1..=12 {
        let tor = start(kept.path()).await;
        let waits = round % 2 == 0;
        if waits {
            tokio::time::sleep(Duration::from_secs(warm)).await;
        }
        let asked = Instant::now();
        log::info!("round {round}: dial starts");
        let reached = tokio::time::timeout(Duration::from_secs(120), tor.dial(&onion, None)).await;
        log::info!("round {round}: dial ends");
        println!(
            "round {round} ({}): ok={} in {:.1}s",
            if waits { "ready" } else { "at once" },
            matches!(reached, Ok(Ok(_))),
            asked.elapsed().as_secs_f64()
        );
        tor.stop().await;
    }
}

/// Prints how much a stored descriptor helps: every round starts a new
/// client, and every other round hands in the descriptor an earlier round
/// connected with. Set `SC_TEST_ONION` to a public onion address.
/// 保存した記述子の効果を出す。毎回クライアントを起動し直し、1 回おきに、前の回で
/// つながった記述子を渡す。
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the Tor network"]
async fn timing_with_a_stored_descriptor() {
    let _ = env_logger::try_init();
    let onion = std::env::var("SC_TEST_ONION").expect("SC_TEST_ONION");
    let kept = tempfile::tempdir().unwrap();
    let mut stored: Option<Vec<u8>> = None;
    for round in 1..=12 {
        let tor = start(kept.path()).await;
        assert_eq!(tor.descriptor(&onion), None, "a stop forgets descriptors");
        let hands_in = round % 2 == 0 && stored.is_some();
        if let (true, Some(stored)) = (hands_in, &stored) {
            tor.offer_descriptor(&onion, stored);
        }
        let asked = Instant::now();
        log::info!("round {round}: dial starts");
        let reached = tokio::time::timeout(Duration::from_secs(120), tor.dial(&onion, None)).await;
        log::info!("round {round}: dial ends");
        println!(
            "round {round} ({}): ok={} in {:.1}s",
            if hands_in { "stored" } else { "fetched" },
            matches!(reached, Ok(Ok(_))),
            asked.elapsed().as_secs_f64()
        );
        if let Some(used) = tor.descriptor(&onion) {
            stored = Some(used);
        }
        tor.stop().await;
    }
}

/// Prints how soon a caller reaches a service that came back with its
/// introduction-point keys, with and without the descriptor the caller
/// stored before. A measurement: it only fails when the service is never
/// reached.
/// 紹介点の鍵を持ち越して戻ってきたサービスに、掛ける側がどれだけ早く届くかを出す。
/// 掛ける側が以前保存した記述子を渡す場合と、渡さない場合。
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the Tor network"]
async fn timing_of_a_return_with_a_stored_descriptor() {
    let _ = env_logger::try_init();
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (tor_a, mut tor_b) = tokio::join!(start(dir_a.path()), start(dir_b.path()));

    let onion = OnionKey::generate();
    let auth = AuthKey::generate();
    let address = onion.address();
    let hosted = tor_a.host("return", &onion, &[auth.public()]).unwrap();
    let accepting = tokio::spawn(accept_all(hosted));
    println!(
        "first publication: reached after {:.1}s",
        seconds_to_reach(&tor_b, &address, &auth).await
    );
    let mut stored = tor_b
        .descriptor(&address)
        .expect("known after a connection");
    let mut keys = tor_a.carried("return");
    accepting.abort();
    tor_a.stop().await;

    for hands_in in [true, false, true, false] {
        // The service is gone for a while, as when the app was closed.
        tokio::time::sleep(Duration::from_secs(20)).await;
        let again = start(dir_a.path()).await;
        again.restore("return", &keys);
        let hosted = again.host("return", &onion, &[auth.public()]).unwrap();
        let accepting = tokio::spawn(accept_all(hosted));
        // The caller is a new process: it knows what it stored, or nothing.
        // Its client is started anew, because a running one remembers the
        // service by itself.
        // 掛ける側は新しいプロセスで、保存したものしか知らない。動いているクライアントは
        // サービスを覚えているので、起動し直す。
        tor_b.stop().await;
        tor_b = start(dir_b.path()).await;
        if hands_in {
            tor_b.offer_descriptor(&address, &stored);
        }
        println!(
            "stored descriptor handed in: {hands_in}: reached after {:.1}s",
            seconds_to_reach(&tor_b, &address, &auth).await
        );
        stored = tor_b
            .descriptor(&address)
            .expect("known after a connection");
        keys = again.carried("return");
        accepting.abort();
        again.forget_services();
        again.stop().await;
    }
}

/// A stored descriptor that points at introduction points the service no
/// longer uses does not block the caller: a newer one is fetched.
/// 保存した記述子が、サービスがもう使っていない紹介点を指していても、掛ける側は止まらない。
/// 新しい記述子を取得する。
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the Tor network"]
async fn stale_stored_descriptor_is_replaced() {
    let _ = env_logger::try_init();
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (tor_a, tor_b) = tokio::join!(start(dir_a.path()), start(dir_b.path()));

    let onion = OnionKey::generate();
    let auth = AuthKey::generate();
    let address = onion.address();
    let hosted = tor_a.host("stale", &onion, &[auth.public()]).unwrap();
    let accepting = tokio::spawn(accept_all(hosted));
    seconds_to_reach(&tor_b, &address, &auth).await;
    let stored = tor_b
        .descriptor(&address)
        .expect("known after a connection");
    accepting.abort();
    tor_a.forget_services();
    tor_a.stop().await;

    // The service returns without its keys: it picks new introduction points.
    let again = start(dir_a.path()).await;
    let hosted = again.host("stale", &onion, &[auth.public()]).unwrap();
    let accepting = tokio::spawn(accept_all(hosted));
    Tor::forget_descriptors();
    tor_b.offer_descriptor(&address, &stored);
    println!(
        "reached after {:.1}s with a stale descriptor",
        seconds_to_reach(&tor_b, &address, &auth).await
    );
    assert_ne!(tor_b.descriptor(&address), Some(stored));
    accepting.abort();
}

/// Prints how long a connection with a stored descriptor takes while the
/// service is still uploading its descriptor, and after it has settled.
/// Tells whether the uploads slow the service's half of the meeting.
/// 保存した記述子での接続にかかる時間を、サービスが記述子をアップロードしている間と、
/// 落ち着いた後とで出す。アップロードが、サービス側の待ち合わせを遅くするかを見る。
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the Tor network"]
async fn timing_of_meetings_during_the_upload() {
    let _ = env_logger::try_init();
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (tor_a, tor_b) = tokio::join!(start(dir_a.path()), start(dir_b.path()));

    let onion = OnionKey::generate();
    let auth = AuthKey::generate();
    let address = onion.address();
    let hosted = tor_a.host("meeting", &onion, &[auth.public()]).unwrap();
    let accepting = tokio::spawn(accept_all(hosted));
    seconds_to_reach(&tor_b, &address, &auth).await;
    let stored = tor_b
        .descriptor(&address)
        .expect("known after a connection");
    let keys = tor_a.carried("meeting");
    accepting.abort();
    tor_a.stop().await;

    for round in 1..=3 {
        tokio::time::sleep(Duration::from_secs(20)).await;
        let again = start(dir_a.path()).await;
        again.restore("meeting", &keys);
        let hosted = again.host("meeting", &onion, &[auth.public()]).unwrap();
        let accepting = tokio::spawn(accept_all(hosted));
        Tor::forget_descriptors();
        tor_b.offer_descriptor(&address, &stored);
        // Let the introduction points come up; the upload goes on.
        tokio::time::sleep(Duration::from_secs(4)).await;
        for phase in ["during the upload", "after 90 s"] {
            let mut took = Vec::new();
            for _ in 0..4 {
                took.push(format!(
                    "{:.1}",
                    seconds_to_reach(&tor_b, &address, &auth).await
                ));
            }
            println!("round {round}, {phase}: {} s", took.join(" / "));
            tokio::time::sleep(Duration::from_secs(90)).await;
        }
        accepting.abort();
        again.forget_services();
        again.stop().await;
    }
}

/// Logs the circuits a newly published service builds, for several state
/// folders, each started twice. With `RUST_LOG=info,tor_circmgr::timeouts=trace`
/// the log tells how many circuits time out and at which hop: a state folder
/// keeps its second-hop relays (vanguards), so a folder whose circuits keep
/// failing at that hop has a bad one among them.
/// 公開したばかりのサービスが作る回線を、いくつかの状態フォルダーについて、2 回ずつ起動して
/// ログに出す。時間切れの数と区間が分かる。状態フォルダーは 2 区間目の中継（vanguards）を
/// 保つので、その区間で失敗し続けるフォルダーは、悪い中継を抱えている。
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the Tor network"]
async fn circuits_of_a_new_service_per_state() {
    let _ = env_logger::try_init();
    let auth = AuthKey::generate();
    for set in 1..=6 {
        let dir = tempfile::tempdir().unwrap();
        let onion = OnionKey::generate();
        for run in 1..=2 {
            let tor = start(dir.path()).await;
            log::info!("state {set} run {run}: begins");
            let hosted = tor.host("circuits", &onion, &[auth.public()]).unwrap();
            tokio::time::sleep(Duration::from_secs(45)).await;
            log::info!("state {set} run {run}: ends");
            drop(hosted);
            tor.forget_services();
            tor.stop().await;
        }
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn unhex<const N: usize>(text: &str) -> [u8; N] {
    let mut out = [0u8; N];
    for (index, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[index * 2..index * 2 + 2], 16).expect("hex");
    }

    out
}

/// Publishes a service for `SC_TEST_SERVE_SECS` seconds (default 900) and
/// prints its address and the key that finds it, for
/// `timing_to_a_served_onion` on another machine. The keys are made for
/// this run only.
/// サービスを `SC_TEST_SERVE_SECS` 秒（既定 900 秒）公開し、アドレスと、発見用の鍵を出す。
/// 別の機械の `timing_to_a_served_onion` から接続するためのもの。鍵は、この実行だけのもの。
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the Tor network"]
async fn serve_for_a_while() {
    let _ = env_logger::try_init();
    let secs: u64 = std::env::var("SC_TEST_SERVE_SECS")
        .ok()
        .and_then(|secs| secs.parse().ok())
        .unwrap_or(900);
    // With `SC_TEST_STATE_DIR` the state is kept, and with it the entry
    // relays: a later run meets the same ones.
    // `SC_TEST_STATE_DIR` を渡すと状態を残す。入口の中継も残り、次の実行でも同じものを使う。
    let fresh = tempfile::tempdir().unwrap();
    let dir = match std::env::var_os("SC_TEST_STATE_DIR") {
        Some(kept) => std::path::PathBuf::from(kept),
        None => fresh.path().to_owned(),
    };
    let tor = start(&dir).await;
    let onion = OnionKey::generate();
    let auth = AuthKey::generate();
    let hosted = tor.host("served", &onion, &[auth.public()]).unwrap();
    println!("SERVING {} {}", onion.address(), hex(&auth.to_bytes()));
    let accepting = tokio::spawn(accept_all(hosted));
    tokio::time::sleep(Duration::from_secs(secs)).await;
    accepting.abort();
    tor.forget_services();
    tor.stop().await;
}

/// Prints how long connections take to the service of `serve_for_a_while`
/// (`SC_TEST_ONION`, `SC_TEST_AUTH`): the first, which fetches the
/// descriptor, and `SC_TEST_ROUNDS` more (default 20), five seconds apart,
/// which use the kept one.
/// `serve_for_a_while` のサービス（`SC_TEST_ONION`、`SC_TEST_AUTH`）への接続にかかる時間を出す。
/// 記述子を取得する最初の 1 回と、覚えた記述子を使う `SC_TEST_ROUNDS` 回（既定 20 回、5 秒おき）。
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the Tor network"]
async fn timing_to_a_served_onion() {
    let _ = env_logger::try_init();
    let onion = std::env::var("SC_TEST_ONION").expect("SC_TEST_ONION");
    let auth = AuthKey::from_bytes(unhex(&std::env::var("SC_TEST_AUTH").expect("SC_TEST_AUTH")));
    let rounds: u32 = std::env::var("SC_TEST_ROUNDS")
        .ok()
        .and_then(|rounds| rounds.parse().ok())
        .unwrap_or(20);
    let dir = tempfile::tempdir().unwrap();
    let tor = start(dir.path()).await;
    println!(
        "first connection: {:.1}s",
        seconds_to_reach(&tor, &onion, &auth).await
    );

    let mut took = Vec::new();
    for _ in 0..rounds {
        tokio::time::sleep(Duration::from_secs(5)).await;
        let asked = Instant::now();
        let reached =
            tokio::time::timeout(Duration::from_secs(60), tor.dial(&onion, Some(&auth))).await;
        took.push(match reached {
            Ok(Ok(_)) => format!("{:.1}", asked.elapsed().as_secs_f64()),
            Ok(Err(_)) => format!("failed({:.0})", asked.elapsed().as_secs_f64()),
            Err(_) => "none(60)".to_owned(),
        });
    }
    println!("with the kept descriptor: {} s", took.join(" / "));
    tor.stop().await;
}

/// What a service open to anyone can link (spec 6.5.5): connections of one
/// lane share a circuit, a connection of another lane needs a circuit of its
/// own. A public mailbox must not see that one phone owns a registration
/// and deposits into boxes there.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the Tor network"]
async fn lanes_reach_a_service_on_circuits_of_their_own() {
    let started = Instant::now();
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (tor_a, tor_b) = tokio::join!(start(dir_a.path()), start(dir_b.path()));
    let onion = OnionKey::generate();
    let address = onion.address();
    let mut hosted = tor_a.host("open", &onion, &[]).unwrap();

    // The service keeps every connection open and reports, for each, how
    // many meetings callers had asked for by then.
    let (report, mut reports) = tokio::sync::watch::channel((0usize, 0u64));
    tokio::spawn(async move {
        let mut open = Vec::new();
        while let Ok(stream) = hosted.accept().await {
            open.push(stream);
            let _ = report.send((open.len(), hosted.meetings()));
        }
    });
    let mut meetings_at = async |connections: usize| {
        let arrived = reports.wait_for(|(open, _)| *open == connections);
        arrived.await.unwrap().1
    };

    let mut first = None;
    for _ in 0..DIAL_TRIES {
        first = tor_b.dial_apart(&address, 1).await.ok();
        if first.is_some() {
            break;
        }
        tokio::time::sleep(DIAL_WAIT).await;
    }
    let first = first.expect("dial on lane 1");
    let lane_1 = meetings_at(1).await;
    println!(
        "[{:5.1}s] lane 1 connected, {lane_1} meeting(s)",
        started.elapsed().as_secs_f64()
    );

    // The same lane again, at once: no new meeting, the circuit is shared.
    let again = tor_b.dial_apart(&address, 1).await.unwrap();
    let lane_1_again = meetings_at(2).await;
    assert_eq!(lane_1_again, lane_1);

    // Another lane cannot use that circuit, nor can the shared circuits of
    // the device: each asks for a meeting of its own.
    let other = tor_b.dial_apart(&address, 2).await.unwrap();
    let lane_2 = meetings_at(3).await;
    println!(
        "[{:5.1}s] lane 2 connected, {lane_2} meeting(s)",
        started.elapsed().as_secs_f64()
    );
    assert!(lane_2 > lane_1_again);
    let shared = tor_b.dial(&address, None).await.unwrap();
    let unlaned = meetings_at(4).await;
    println!(
        "[{:5.1}s] shared circuit connected, {unlaned} meeting(s)",
        started.elapsed().as_secs_f64()
    );
    assert!(unlaned > lane_2);

    drop((first, again, other, shared));
}

/// Prints how far the consensus time lags the system clock, with a fresh
/// directory and with the one Tor kept. Run on request:
/// `cargo test -p sc-tor --test network lag_of_the_consensus_time -- --ignored --nocapture`
/// 合意文書の時刻が、端末の時計からどれだけ遅れているかを出す。
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the Tor network"]
async fn lag_of_the_consensus_time() {
    let dir = tempfile::tempdir().unwrap();
    for round in ["fresh directory", "kept directory"] {
        let tor = start(dir.path()).await;
        let clock = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let lag = clock.saturating_sub(tor.time().unwrap());
        println!(
            "{round}: the consensus time lags by {} min {} s",
            lag / 60,
            lag % 60
        );
        tor.stop().await;
    }
}

/// A fresh start reports its progress while it goes on, and ends at the full
/// percentage with a relay answered.
/// 新規の起動は、進行中に進み具合を出し、最後は 100 % で中継の応答ありになる。
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the Tor network"]
async fn progress_is_reported_while_starting() {
    let dir = tempfile::tempdir().unwrap();
    let started = Instant::now();
    let watching = tokio::spawn(async move {
        let mut seen = vec![sc_tor::progress()];
        loop {
            tokio::time::sleep(Duration::from_millis(200)).await;
            let now = sc_tor::progress();
            if seen.last() != Some(&now) {
                println!("[{:5.1}s] {now:?}", started.elapsed().as_secs_f64());
                seen.push(now);
            }
        }
    });

    let tor = start(dir.path()).await;
    watching.abort();
    let end = sc_tor::progress();

    assert_eq!(end.percent, 100);
    assert!(end.answered);
    assert!(!end.detour);
    tor.stop().await;
}
