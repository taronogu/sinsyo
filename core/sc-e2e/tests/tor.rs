//! Two phones and a mailbox over the real Tor network. Slow, so run on request:
//! `cargo test -p sc-e2e --test tor -- --ignored --nocapture`
//! To go through bridges, set `SC_TEST_BRIDGE_LINES` to a file of bridge lines
//! and `SC_TEST_BRIDGE_HELPER` to the lyrebird program (`tools/build-pt.sh`).
//! 実際の Tor で、端末 2 台と預かり役を動かす。時間がかかるので、指定したときだけ動かす。
//! `SC_TEST_BRIDGE_LINES` にブリッジの行のファイル、`SC_TEST_BRIDGE_HELPER` に lyrebird の
//! プログラムを渡すと、ブリッジ経由になる。

// The engine's futures over the Tor client nest deeper than the
// compiler's default allows when it computes their size.
// Tor のクライアントを使う窓口の future は入れ子が深く、大きさを計算するときに、
// コンパイラの既定の上限を超える。
#![recursion_limit = "256"]

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use sc_e2e::Device;
use sc_engine::{ContactId, Joining, MessageState, Net, TorNet, Tuning};
use sc_mailboxd::{Daemon, PublicConfig, PublicDaemon};
use sc_tor::{Tor, TorDirs};

const WAIT_STEP: Duration = Duration::from_secs(1);
const WAIT_MAX: Duration = Duration::from_secs(300);
// The spec's timing, without the random deposit delay.
// 仕様どおりの時間。預け入れ前のランダムな遅延だけ省く。
const TUNING: Tuning = Tuning {
    delay_second: Duration::ZERO,
    ..Tuning::SPEC
};

/// Prints the engine's diagnostics, so a failed run can be explained.
struct Stderr;

impl log::Log for Stderr {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.target().starts_with("sc_")
    }

    fn log(&self, record: &log::Record) {
        if self.enabled(record.metadata()) {
            eprintln!("        {}: {}", record.target(), record.args());
        }
    }

    fn flush(&self) {}
}

async fn start(dir: &Path, bridges: &str) -> TorNet {
    let dirs = TorDirs {
        state: dir.join("tor-state"),
        cache: dir.join("tor-cache"),
    };
    let tor = Tor::start(&dirs, bridges, None).await.expect("bootstrap");

    TorNet::new(tor, 0).expect("consensus time")
}

async fn until(started: Instant, what: &str, mut check: impl FnMut() -> bool) {
    let waiting = Instant::now();
    while waiting.elapsed() < WAIT_MAX {
        if check() {
            println!("[{:6.1}s] {what}", started.elapsed().as_secs_f64());
            return;
        }
        tokio::time::sleep(WAIT_STEP).await;
    }

    panic!("timed out waiting for: {what}");
}

fn exchange(a: &Device<TorNet>, b: &Device<TorNet>) -> (ContactId, ContactId) {
    let (digits, kx0) = a.engine.kx_start_a().unwrap();
    b.engine.kx_start_b(&digits).unwrap();

    let mut to_b = vec![kx0];
    let mut to_a: Vec<Vec<u8>> = Vec::new();
    while !to_a.is_empty() || !to_b.is_empty() {
        for message in std::mem::take(&mut to_b) {
            to_a.extend(b.engine.kx_receive(&message).unwrap().send);
        }
        for message in std::mem::take(&mut to_a) {
            to_b.extend(a.engine.kx_receive(&message).unwrap().send);
        }
    }

    (
        a.engine.kx_confirm("bob").unwrap(),
        b.engine.kx_confirm("alice").unwrap(),
    )
}

fn texts(device: &Device<TorNet>, contact: ContactId) -> Vec<String> {
    let messages = device.engine.messages(contact).unwrap();

    messages.into_iter().map(|message| message.text).collect()
}

/// The same settings the apps build from what the user enters.
fn bridges_from_env() -> String {
    let Ok(lines) = std::env::var("SC_TEST_BRIDGE_LINES") else {
        return String::new();
    };
    let lines = std::fs::read_to_string(lines).expect("bridge lines file");
    let helper = std::env::var("SC_TEST_BRIDGE_HELPER").expect("helper program");

    sc_tor::bridge_config(&lines, Some(sc_tor::Helper::Program(Path::new(&helper))))
        .expect("bridge lines")
}

/// The run that failed on the phones: B pairs with a mailbox, chats with A,
/// goes away; A writes; B comes back with a new Tor client and collects.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the Tor network"]
async fn direct_chat_then_mailbox_delivery_after_unlock() {
    let bridges = bridges_from_env();
    let _ = log::set_logger(&Stderr).map(|()| log::set_max_level(log::LevelFilter::Info));
    let started = Instant::now();
    let dirs = [(); 3].map(|()| tempfile::tempdir().unwrap());
    let (net_a, net_b, net_m) = tokio::join!(
        start(dirs[0].path(), &bridges),
        start(dirs[1].path(), &bridges),
        start(dirs[2].path(), &bridges),
    );
    println!("[{:6.1}s] bootstrapped", started.elapsed().as_secs_f64());

    let a = Device::create_on(&net_a, dirs[0].path(), TUNING);
    let b = Device::create_on(&net_b, dirs[1].path(), TUNING);
    let (bob, alice) = exchange(&a, &b);

    let daemon = Arc::new(Daemon::open(net_m.clone(), &dirs[2].path().join("mailbox")).unwrap());
    let qr = daemon.begin_pairing().unwrap().to_text();
    let runner = daemon.clone();
    tokio::spawn(async move { runner.run().await });
    let pairing = b.engine.clone();
    tokio::task::spawn_blocking(move || pairing.pair_mailbox("home pc", &qr))
        .await
        .unwrap()
        .expect("pairing");
    println!("[{:6.1}s] B paired", started.elapsed().as_secs_f64());

    a.engine.open_chat(bob).unwrap();
    b.engine.open_chat(alice).unwrap();
    a.engine.send_text(bob, "while linked").unwrap();
    until(started, "direct text at B", || {
        texts(&b, alice) == ["while linked"]
    })
    .await;
    until(started, "A knows B's mailbox", || {
        a.engine
            .with_core(|core| !core.deposit_targets(bob, 0).unwrap().0.is_empty())
    })
    .await;

    // B locks; its Tor client stays up, as in the apps.
    b.engine.stop().await;
    drop(b);
    tokio::time::sleep(Duration::from_secs(5)).await;
    a.engine.send_text(bob, "while locked").unwrap();
    until(started, "deposited", || {
        let messages = a.engine.messages(bob).unwrap();
        messages.last().map(|message| message.state) == Some(MessageState::Sent)
    })
    .await;

    // A restarted app has a new Tor client, which knows nothing about the
    // mailbox from the time of pairing.
    // 起動し直したアプリは新しい Tor のクライアントを使う。組み合わせのときに得た
    // 預かり役の情報は持っていない。
    drop(net_b);
    let fresh = tempfile::tempdir().unwrap();
    let net_b = start(fresh.path(), &bridges).await;
    let b = Device::reopen_on(&net_b, dirs[1].path(), TUNING);
    until(started, "collected after unlock", || {
        texts(&b, alice) == ["while linked", "while locked"]
    })
    .await;
    assert!(net_b.now() > 0);
}

/// Times what the user waits for: the first message to a contact registered
/// a moment ago, and the ones after it, all through the mailbox.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the Tor network"]
async fn timing_of_messages_through_the_mailbox() {
    let bridges = bridges_from_env();
    let _ = log::set_logger(&Stderr).map(|()| log::set_max_level(log::LevelFilter::Info));
    let started = Instant::now();
    let dirs = [(); 3].map(|()| tempfile::tempdir().unwrap());
    let (net_a, net_b, net_m) = tokio::join!(
        start(dirs[0].path(), &bridges),
        start(dirs[1].path(), &bridges),
        start(dirs[2].path(), &bridges),
    );
    let a = Device::create_on(&net_a, dirs[0].path(), TUNING);
    let b = Device::create_on(&net_b, dirs[1].path(), TUNING);

    let daemon = Arc::new(Daemon::open(net_m.clone(), &dirs[2].path().join("mailbox")).unwrap());
    let qr = daemon.begin_pairing().unwrap().to_text();
    let runner = daemon.clone();
    tokio::spawn(async move { runner.run().await });
    let pairing = b.engine.clone();
    tokio::task::spawn_blocking(move || pairing.pair_mailbox("home pc", &qr))
        .await
        .unwrap()
        .expect("pairing");
    println!("[{:6.1}s] B paired", started.elapsed().as_secs_f64());
    // As a user would: the contact is added some time after the mailbox.
    tokio::time::sleep(Duration::from_secs(90)).await;

    let (bob, alice) = exchange(&a, &b);
    println!("[{:6.1}s] registered", started.elapsed().as_secs_f64());
    let mut expected = Vec::new();
    for text in ["one", "two", "three", "four"] {
        expected.push(text.to_owned());
        let sent = Instant::now();
        a.engine.send_text(bob, text).unwrap();
        let waiting = Instant::now();
        while texts(&b, alice) != expected {
            assert!(waiting.elapsed() < WAIT_MAX, "never arrived: {text}");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        println!(
            "\"{text}\" arrived after {:.1}s",
            sent.elapsed().as_secs_f64()
        );
        tokio::time::sleep(Duration::from_secs(10)).await;
    }
}

/// A public mailbox over Tor (spec 6.5): B registers from afar, solving the
/// puzzle at its real effort; A, registered afterwards, deposits without a
/// link; B collects, once while it is running and once after it was away.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the Tor network"]
async fn public_mailbox_registration_deposit_and_collection() {
    let bridges = bridges_from_env();
    let _ = log::set_logger(&Stderr).map(|()| log::set_max_level(log::LevelFilter::Info));
    let started = Instant::now();
    let dirs = [(); 3].map(|()| tempfile::tempdir().unwrap());
    let (net_a, net_b, net_m) = tokio::join!(
        start(dirs[0].path(), &bridges),
        start(dirs[1].path(), &bridges),
        start(dirs[2].path(), &bridges),
    );
    println!("[{:6.1}s] bootstrapped", started.elapsed().as_secs_f64());

    let mailbox_dir = dirs[2].path().join("mailbox");
    // The disk of a development machine may be fuller than a mailbox
    // accepts (80 %); the gauge itself is tested apart.
    // 開発機のディスクは、預かり役が受け付ける上限（80%）より埋まっていることがある。
    // 使用率の測定そのものは、別に試験する。
    let config = PublicConfig {
        disk: Arc::new(|| 10),
        ..PublicConfig::new(&mailbox_dir)
    };
    println!("effort {}", config.settings.effort);
    let daemon = Arc::new(PublicDaemon::open(net_m.clone(), &mailbox_dir, config).unwrap());
    let onion = daemon.onion();
    let runner = daemon.clone();
    tokio::spawn(async move { runner.run().await });

    let a = Device::create_on(&net_a, dirs[0].path(), TUNING);
    let b = Device::create_on(&net_b, dirs[1].path(), TUNING);

    // B registers; the times of the steps are taken from what the screens see.
    let asked = Instant::now();
    let joining = b.engine.clone();
    let address = onion.clone();
    let joined =
        tokio::task::spawn_blocking(move || joining.add_public_mailbox("public", &address));
    let (mut solving_at, mut registering_at) = (None, None);
    while !joined.is_finished() {
        match b.engine.joining() {
            Some(Joining::Solving { .. }) => solving_at = solving_at.or(Some(asked.elapsed())),
            Some(Joining::Registering) => {
                registering_at = registering_at.or(Some(asked.elapsed()));
            }
            _ => {}
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    joined.await.unwrap().expect("registration");
    println!(
        "[{:6.1}s] B registered: connected after {:.1?}, solved after {:.1?}, done after {:.1?}",
        started.elapsed().as_secs_f64(),
        solving_at.unwrap_or_default(),
        registering_at.unwrap_or_default(),
        asked.elapsed()
    );
    until(started, "the mailbox holds B's boxes", || {
        daemon.boxes() == 8 * 39
    })
    .await;
    assert_eq!(daemon.tenants(), 1);

    // A is registered now and learns of the mailbox in the exchange.
    let (bob, alice) = exchange(&a, &b);
    let sent = Instant::now();
    a.engine.send_text(bob, "to a running phone").unwrap();
    until(started, "collected while B runs", || {
        texts(&b, alice) == ["to a running phone"]
    })
    .await;
    println!("first message arrived after {:.1?}", sent.elapsed());

    // B goes away, and comes back with a new Tor client.
    b.engine.stop().await;
    drop(b);
    drop(net_b);
    tokio::time::sleep(Duration::from_secs(5)).await;
    let sent = Instant::now();
    a.engine.send_text(bob, "while away").unwrap();
    until(started, "deposited", || {
        let messages = a.engine.messages(bob).unwrap();
        messages.last().map(|message| message.state) == Some(MessageState::Sent)
    })
    .await;
    println!("second message deposited after {:.1?}", sent.elapsed());

    let fresh = tempfile::tempdir().unwrap();
    let net_b = start(fresh.path(), &bridges).await;
    let back = Instant::now();
    let b = Device::reopen_on(&net_b, dirs[1].path(), TUNING);
    until(started, "collected after B came back", || {
        texts(&b, alice) == ["to a running phone", "while away"]
    })
    .await;
    println!("collected {:.1?} after B came back", back.elapsed());
    assert_eq!(daemon.tenants(), 1);
}
