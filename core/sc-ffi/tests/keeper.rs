//! The phone as a mailbox only (spec 6.1), over the real Tor network: one
//! app keeps the mailbox, another pairs with its code. Slow; run on request:
//! `cargo test -p sc-ffi --release --test keeper -- --ignored --nocapture`
//! スマホの預かり専用モードを、実際の Tor で動かす。片方が預かり役を動かし、もう片方がその
//! QR で組になる。時間がかかるので、指定したときだけ動かす。

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use sc_ffi::{App, AppError, BridgeHelper, Change, ChangeListener, KeeperReach, Keystore, Phase};

const PASSCODE: &str = "12345678";
const WIPE_DAYS: u8 = 7;
const PATIENCE: Duration = Duration::from_secs(400);

#[derive(Default)]
struct Plain(Mutex<u32>);

impl Keystore for Plain {
    fn seal(&self, plain: Vec<u8>) -> Option<Vec<u8>> {
        Some(plain)
    }

    fn unseal(&self, sealed: Vec<u8>) -> Option<Vec<u8>> {
        Some(sealed)
    }

    fn fail_count(&self) -> Option<u32> {
        Some(*self.0.lock().unwrap())
    }

    fn set_fail_count(&self, count: u32) -> bool {
        *self.0.lock().unwrap() = count;
        true
    }

    fn destroy(&self) {}
}

struct Quiet;

impl ChangeListener for Quiet {
    fn on_change(&self, _: Change, _: i64) {}
}

fn app() -> (Arc<App>, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().to_str().unwrap().to_owned();
    let app = App::new(
        path,
        BridgeHelper::None,
        Box::new(Plain::default()),
        Box::new(Quiet),
    );

    (app.unwrap(), dir)
}

fn until(what: &str, check: impl Fn() -> bool) {
    let started = Instant::now();
    while !check() {
        assert!(started.elapsed() < PATIENCE, "timed out: {what}");
        std::thread::sleep(Duration::from_secs(1));
    }
    println!("{what}: {:.0?}", started.elapsed());
}

#[test]
#[ignore = "uses the real Tor network"]
fn a_phone_keeps_a_mailbox_and_its_owner_pairs() {
    let (keeper, _keeper_dir) = app();
    let (owner, _owner_dir) = app();
    assert_eq!(keeper.phase(), Phase::Fresh);

    keeper.keeper_start(Some(String::new())).unwrap();
    assert_eq!(keeper.phase(), Phase::Keeper);
    // A mailbox-only device cannot be set up as a messenger as well.
    let refused = keeper.create(PASSCODE.into(), None, WIPE_DAYS, String::new());
    assert!(matches!(refused, Err(AppError::Invalid)));
    until("the code can be scanned", || {
        keeper.keeper_status().reach == KeeperReach::Reachable
    });
    let status = keeper.keeper_status();
    assert!(status.running && !status.paired && status.onion.ends_with(".onion"));
    let code = status.qr.expect("a code is on show");

    owner
        .create(PASSCODE.into(), None, WIPE_DAYS, String::new())
        .unwrap();
    // A messenger cannot become a mailbox without erasing first.
    assert!(matches!(
        owner.keeper_start(Some(String::new())),
        Err(AppError::Invalid)
    ));
    let started = Instant::now();
    owner.pair_mailbox("phone".into(), code).unwrap();
    println!("paired: {:.0?}", started.elapsed());
    until("the mailbox knows its owner", || {
        keeper.keeper_status().paired
    });
    assert!(keeper.keeper_status().qr.is_none());

    // After a restart it serves on with the stored way to Tor and no code.
    keeper.keeper_stop();
    assert!(!keeper.keeper_status().running);
    keeper.keeper_start(None).unwrap();
    until("it knows its owner again", || keeper.keeper_status().paired);

    // Leaving the mode erases the mailbox. モードをやめると、預かり役のデータは消える。
    keeper.wipe();
    assert_eq!(keeper.phase(), Phase::Fresh);
    assert!(!keeper.keeper_status().running);
}
