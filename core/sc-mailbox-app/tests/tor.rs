//! A phone pairs with the app's mailbox by the QR it draws, and collects
//! what was deposited while it was away. Real Tor network, so run on request:
//! `cargo test --test tor -- --ignored --nocapture`
//! With `SC_TEST_QR_PNG` set to a screenshot of the running app, the phone
//! pairs with that app instead of a mailbox started here.
//! 端末が、アプリの描いた QR で預かり役と組になり、留守の間に預けられたものを受け取る。
//! 実際の Tor を使うので、指定したときだけ動かす。`SC_TEST_QR_PNG` に動作中のアプリの
//! スクリーンショットを渡すと、ここで起動する預かり役の代わりに、そのアプリと組になる。

// The engine's futures over the Tor client nest deeper than the
// compiler's default allows when it computes their size.
// Tor のクライアントを使う窓口の future は入れ子が深く、大きさを計算するときに、
// コンパイラの既定の上限を超える。
#![recursion_limit = "256"]

use std::path::Path;
use std::time::{Duration, Instant};

use sc_e2e::Device;
use sc_engine::{ContactId, MessageState, TorNet, Tuning};
use sc_mailbox_app::qr;
use sc_mailbox_app::service::{Phase, Reach, Service, Setup, Ways};
use sc_tor::{Tor, TorDirs};

const WAIT_STEP: Duration = Duration::from_secs(1);
const WAIT_MAX: Duration = Duration::from_secs(300);
const SCREENSHOT_VAR: &str = "SC_TEST_QR_PNG";
// Screen pixels per module, as the window draws the code.
// 升目 1 つあたりの画面の画素数。ウィンドウが QR を描くときと同じ。
const DRAWN_SCALE: usize = 8;
// The spec's timing, without the random deposit delay.
// 仕様どおりの時間。預け入れ前のランダムな遅延だけ省く。
const TUNING: Tuning = Tuning {
    delay_second: Duration::ZERO,
    ..Tuning::SPEC
};

async fn start(dir: &Path) -> TorNet {
    let dirs = TorDirs {
        state: dir.join("tor-state"),
        cache: dir.join("tor-cache"),
    };
    let tor = Tor::start(&dirs, "", None).await.expect("bootstrap");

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

/// Reads the one QR code in a greyscale picture, as the phone's camera does.
/// 白黒の画像にある QR を 1 つ読む。端末のカメラの代わり。
fn scan(width: usize, height: usize, grey: impl Fn(usize, usize) -> u8) -> String {
    let mut image = rqrr::PreparedImage::prepare_from_greyscale(width, height, grey);
    let found = image.detect_grids();
    assert_eq!(found.len(), 1, "one QR code in the picture");

    found[0].decode().expect("readable QR").1
}

fn scan_screenshot(path: &str) -> String {
    let shot = image::open(path).expect("screenshot").to_luma8();
    let (width, height) = (shot.width() as usize, shot.height() as usize);

    scan(width, height, |x, y| {
        shot.get_pixel(x as u32, y as u32).0[0]
    })
}

/// Draws `text` the way the window does and reads it back from the pixels.
/// ウィンドウと同じ方法で `text` を描き、画素から読み戻す。
fn scan_drawn(text: &str) -> String {
    let grid = qr::grid(text).expect("fits a QR code");
    let size = grid.side * DRAWN_SCALE;

    scan(size, size, |x, y| {
        grid.grey[(y / DRAWN_SCALE) * grid.side + x / DRAWN_SCALE]
    })
}

fn pairing_text(service: &Service) -> Option<String> {
    let status = service.status();
    match status.phase {
        Phase::Pairing(pairing) if status.reach == Reach::Reachable => Some(pairing.text),
        _ => None,
    }
}

/// B pairs with the mailbox by its QR, chats with A, goes away; A writes;
/// B comes back with a new Tor client and collects.
/// B が QR で預かり役と組になり、A と話してから離れる。A が書く。B が新しい Tor の
/// クライアントで戻り、受け取る。
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the Tor network"]
async fn phone_pairs_by_the_drawn_qr_and_collects_a_deposit() {
    let _ = env_logger::Builder::from_env("SC_MAILBOX_LOG").try_init();
    let started = Instant::now();
    let dirs = [(); 3].map(|()| tempfile::tempdir().unwrap());
    let (net_a, net_b) = tokio::join!(start(dirs[0].path()), start(dirs[1].path()));
    println!(
        "[{:6.1}s] phones bootstrapped",
        started.elapsed().as_secs_f64()
    );

    // The mailbox: the app in the screenshot, or the app's service started here.
    // 預かり役。スクリーンショットのアプリか、ここで起動するアプリのサービス。
    let screenshot = std::env::var(SCREENSHOT_VAR).ok();
    let service = match screenshot {
        Some(_) => None,
        None => Some(
            Service::start(Setup {
                dir: dirs[2].path().join("mailbox"),
                helper: None,
                ways: Ways::Fixed(String::new()),
            })
            .unwrap(),
        ),
    };
    let scanned = match (&screenshot, &service) {
        (Some(path), _) => scan_screenshot(path),
        (None, Some(service)) => {
            until(started, "QR on show and reachable", || {
                pairing_text(service).is_some()
            })
            .await;
            let shown = pairing_text(service).unwrap();
            let scanned = scan_drawn(&shown);
            assert_eq!(scanned, shown);
            scanned
        }
        (None, None) => unreachable!(),
    };

    let a = Device::create_on(&net_a, dirs[0].path(), TUNING);
    let b = Device::create_on(&net_b, dirs[1].path(), TUNING);
    let (bob, alice) = exchange(&a, &b);

    let pairing = b.engine.clone();
    tokio::task::spawn_blocking(move || pairing.pair_mailbox("home pc", &scanned))
        .await
        .unwrap()
        .expect("pairing");
    println!("[{:6.1}s] B paired", started.elapsed().as_secs_f64());
    if let Some(service) = &service {
        until(started, "app shows an owner", || {
            service.status().phase == Phase::Keeping
        })
        .await;
        // Pairing does not take the service down: no second wait.
        // 組み合わせでサービスは止まらない。待ち直しはない。
        assert_eq!(service.status().reach, Reach::Reachable);
        assert_eq!(service.status().kept, 0);
    }
    let stored_empty = service
        .as_ref()
        .map(|service| service.status().stored_bytes);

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
    // B が施錠する。Tor のクライアントは、アプリと同じく動いたまま。
    b.engine.stop().await;
    drop(b);
    tokio::time::sleep(Duration::from_secs(5)).await;
    a.engine.send_text(bob, "while locked").unwrap();
    until(started, "deposited", || {
        let messages = a.engine.messages(bob).unwrap();
        messages.last().map(|message| message.state) == Some(MessageState::Sent)
    })
    .await;
    if let (Some(service), Some(empty)) = (&service, stored_empty) {
        until(started, "app shows the blob kept", || {
            service.status().stored_bytes > empty
        })
        .await;
        assert_eq!(service.status().kept, 1);
    }

    // A restarted app has a new Tor client, which knows nothing about the
    // mailbox from the time of pairing.
    // 起動し直したアプリは新しい Tor のクライアントを使う。組み合わせのときに得た
    // 預かり役の情報は持っていない。
    drop(net_b);
    let fresh = tempfile::tempdir().unwrap();
    let net_b = start(fresh.path()).await;
    let b = Device::reopen_on(&net_b, dirs[1].path(), TUNING);
    until(started, "collected after unlock", || {
        texts(&b, alice) == ["while linked", "while locked"]
    })
    .await;
}
