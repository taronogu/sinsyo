//! Local mode through the app object (spec 18): two apps without Tor, their
//! radios played by the test. A new envelope waits up to 20 seconds of real
//! time before it is offered, so this is slow; run on request:
//! `cargo test -p sc-ffi --test local -- --ignored --nocapture`
//! アプリの入口を通したローカルモード。Tor なしの 2 つのアプリ。無線は試験が代行する。
//! 新しい封筒は実時間で最長 20 秒待つので遅い。指定したときだけ動かす。

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use sc_crypto::PwCost;
use sc_ffi::{
    App, AppError, BridgeHelper, Change, ChangeListener, Delivery, Keystore, Mode, Phase,
};
use sc_store::{Platform, PlatformError, Setup};

const PASSCODE: &str = "12345678";
const PATIENCE: Duration = Duration::from_secs(60);
const COST: PwCost = PwCost {
    mem_kib: 64,
    passes: 1,
    lanes: 1,
};

/// A keystore that seals nothing; the fail counter is shared with the app.
#[derive(Clone, Default)]
struct Plain(Arc<Mutex<u32>>);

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

impl Platform for Plain {
    fn seal(&self, plain: &[u8]) -> Result<Vec<u8>, PlatformError> {
        Ok(plain.to_vec())
    }

    fn unseal(&self, sealed: &[u8]) -> Result<Vec<u8>, PlatformError> {
        Ok(sealed.to_vec())
    }

    fn fail_count(&self) -> Result<u32, PlatformError> {
        Ok(*self.0.lock().unwrap())
    }

    fn set_fail_count(&self, count: u32) -> Result<(), PlatformError> {
        *self.0.lock().unwrap() = count;
        Ok(())
    }

    fn destroy(&self) -> Result<(), PlatformError> {
        Ok(())
    }
}

struct Quiet;

impl ChangeListener for Quiet {
    fn on_change(&self, _: Change, _: i64) {}
}

/// An app whose store exists already: first-run set-up needs Tor.
fn app() -> (Arc<App>, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let keystore = Plain::default();
    let clock = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let setup = Setup {
        passcode: PASSCODE.as_bytes(),
        panic_pin: None,
        bridge: b"",
        wipe_days: 7,
        now: clock,
        cost: COST,
    };
    drop(sc_store::create(&keystore, &dir.path().join("store"), &setup).unwrap());

    let path = dir.path().to_str().unwrap().to_owned();
    let app = App::new(
        path,
        BridgeHelper::None,
        Box::new(keystore),
        Box::new(Quiet),
    )
    .unwrap();
    app.set_mode(Mode::Local);
    app.unlock(PASSCODE.to_owned()).unwrap();

    (app, dir)
}

/// The in-person exchange, carried by hand. Returns each side's contact.
fn register(a: &App, b: &App) -> (i64, i64) {
    let start = a.kx_start_a().unwrap();
    b.kx_start_b(start.digits).unwrap();
    let mut to_b = vec![start.message];
    let mut to_a: Vec<Vec<u8>> = Vec::new();
    while !to_a.is_empty() || !to_b.is_empty() {
        for message in std::mem::take(&mut to_b) {
            to_a.extend(b.kx_receive(message).unwrap().send);
        }
        for message in std::mem::take(&mut to_a) {
            to_b.extend(a.kx_receive(message).unwrap().send);
        }
    }

    (
        a.kx_confirm("b".into()).unwrap(),
        b.kx_confirm("a".into()).unwrap(),
    )
}

static MEETINGS: AtomicU32 = AtomicU32::new(0);

/// One meeting, as the radios of two apps would run it.
fn meet(a: &App, b: &App) {
    let peer = format!("peer {}", MEETINGS.fetch_add(1, Ordering::SeqCst));
    let at_a = a.local_meet_open(peer.clone()).expect("a may meet");
    let at_b = b.local_meet_open(peer).expect("b may meet");
    let mut to_b = vec![at_a.first];
    let mut to_a = vec![at_b.first];
    while !to_a.is_empty() || !to_b.is_empty() {
        for packet in std::mem::take(&mut to_b) {
            to_a.extend(b.local_meet_packet(at_b.id, packet).unwrap().send);
        }
        for packet in std::mem::take(&mut to_a) {
            to_b.extend(a.local_meet_packet(at_a.id, packet).unwrap().send);
        }
    }
}

/// Lets the two meet once a second until `check` holds.
fn meet_until(what: &str, a: &App, b: &App, check: impl Fn() -> bool) {
    let started = Instant::now();
    while !check() {
        assert!(started.elapsed() < PATIENCE, "timed out: {what}");
        std::thread::sleep(Duration::from_secs(1));
        meet(a, b);
    }
    println!("{what}: {:.0?}", started.elapsed());
}

fn texts(app: &App, contact: i64) -> Vec<String> {
    let messages = app.messages(contact).unwrap();

    messages.into_iter().map(|message| message.text).collect()
}

/// A keystore that stops once inside `unseal`, until the test lets it go on.
/// `unseal` の中で 1 回止まり、試験が進めるまで待つ鍵保管庫。
struct Gated {
    inner: Plain,
    inside: Mutex<Option<mpsc::Sender<()>>>,
    go_on: Mutex<mpsc::Receiver<()>>,
}

impl Keystore for Gated {
    fn seal(&self, plain: Vec<u8>) -> Option<Vec<u8>> {
        Keystore::seal(&self.inner, plain)
    }

    fn unseal(&self, sealed: Vec<u8>) -> Option<Vec<u8>> {
        if let Some(inside) = self.inside.lock().unwrap().take() {
            inside.send(()).unwrap();
            self.go_on.lock().unwrap().recv().unwrap();
        }

        Keystore::unseal(&self.inner, sealed)
    }

    fn fail_count(&self) -> Option<u32> {
        Keystore::fail_count(&self.inner)
    }

    fn set_fail_count(&self, count: u32) -> bool {
        Keystore::set_fail_count(&self.inner, count)
    }

    fn destroy(&self) {}
}

/// The user types the passcode and leaves at once: the lock that follows
/// must hold. An unlock that finishes after it must not open the app in the
/// background, to be found open without a passcode.
/// 利用者がパスコードを入力し、すぐアプリを離れた。その後の施錠は、効いていなければ
/// ならない。施錠の後に終わった解錠が、裏でアプリを開けてはならない（戻ったときに、
/// パスコードなしで開いている）。
#[test]
fn a_lock_during_an_unlock_holds() {
    let dir = tempfile::tempdir().unwrap();
    let keystore = Plain::default();
    let clock = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let setup = Setup {
        passcode: PASSCODE.as_bytes(),
        panic_pin: None,
        bridge: b"",
        wipe_days: 7,
        now: clock,
        cost: COST,
    };
    drop(sc_store::create(&keystore, &dir.path().join("store"), &setup).unwrap());
    let (inside, is_inside) = mpsc::channel();
    let (go_on, may_go_on) = mpsc::channel();
    let gated = Gated {
        inner: keystore,
        inside: Mutex::new(Some(inside)),
        go_on: Mutex::new(may_go_on),
    };
    let path = dir.path().to_str().unwrap().to_owned();
    let app = App::new(path, BridgeHelper::None, Box::new(gated), Box::new(Quiet)).unwrap();
    app.set_mode(Mode::Local);

    let unlocking = {
        let app = app.clone();
        std::thread::spawn(move || app.unlock(PASSCODE.to_owned()))
    };
    is_inside.recv_timeout(PATIENCE).unwrap();
    app.lock();
    go_on.send(()).unwrap();

    assert!(unlocking.join().unwrap().is_err());
    assert_eq!(app.phase(), Phase::Locked);
}

/// A wrong passcode typed into the open app counts as one typed at the
/// lock screen: after five, the open app and the lock screen both wait.
/// 開いているアプリに入力した誤ったパスコードは、施錠の画面での誤りと同じに数える。5 回の後は、
/// 開いているアプリも、施錠の画面も、待たされる。
#[test]
fn wrong_passcodes_in_the_open_app_make_the_lock_wait() {
    const NEW: &str = "24682468";
    let (app, _dir) = app();
    assert_eq!(app.passcode_wait(), 0);

    for expected in [9, 8, 7, 6, 5] {
        let changed = app.change_passcode("00000000".to_owned(), NEW.to_owned(), None);
        assert!(matches!(changed, Err(AppError::WrongPasscode { left }) if left == expected));
    }

    let changed = app.change_passcode(PASSCODE.to_owned(), NEW.to_owned(), None);
    assert!(matches!(changed, Err(AppError::Wait { .. })));
    let set = app.set_panic_pin("87654321".to_owned(), PASSCODE.to_owned());
    assert!(matches!(set, Err(AppError::Wait { .. })));
    assert!((1..=60).contains(&app.passcode_wait()));

    app.lock();
    let unlocked = app.unlock(PASSCODE.to_owned());
    assert!(matches!(unlocked, Err(AppError::Wait { .. })));
}

/// A panic PIN the store refuses leaves the old passcode working.
/// 保存が断るパニック削除 PIN では、元のパスコードが使えるまま。
#[test]
fn a_refused_panic_pin_keeps_the_passcode() {
    const NEW: &str = "24682468";
    let (app, _dir) = app();
    let change =
        |pin: &str| app.change_passcode(PASSCODE.to_owned(), NEW.to_owned(), Some(pin.to_owned()));

    assert!(matches!(change("12"), Err(AppError::Invalid)));
    assert!(matches!(change(NEW), Err(AppError::Invalid)));

    app.lock();
    app.unlock(PASSCODE.to_owned()).unwrap();
}

#[test]
fn a_panic_pin_is_set_with_the_new_passcode() {
    const NEW: &str = "24682468";
    const PIN: &str = "87654321";
    let (app, _dir) = app();

    app.change_passcode(PASSCODE.to_owned(), NEW.to_owned(), Some(PIN.to_owned()))
        .unwrap();

    app.lock();
    app.unlock(NEW.to_owned()).unwrap();
    app.lock();
    assert!(matches!(app.unlock(PIN.to_owned()), Err(AppError::Wiped)));
}

#[test]
#[ignore = "waits for the release delays in real time"]
fn two_apps_talk_without_tor_and_a_locked_one_carries() {
    let (a, _dir_a) = app();
    let (b, _dir_b) = app();
    assert_eq!((a.mode(), a.phase()), (Mode::Local, Phase::Open));
    assert_eq!(a.voice_limit(), 10);
    assert!(a.now() > 1_700_000_000);
    let (bob, alice) = register(&a, &b);

    // What needs Tor is refused; the radio is not. Tor が要るものは断る。無線は使える。
    assert!(matches!(a.invite_create(), Err(AppError::NotAvailable)));
    assert!(matches!(
        a.send_picture(bob, vec![0; 4], 1, 1),
        Err(AppError::NotAvailable)
    ));

    a.send_text(bob, "hello".into()).unwrap();
    meet_until("B has the text", &a, &b, || texts(&b, alice) == ["hello"]);
    meet_until("A sees it arrived", &a, &b, || {
        a.messages(bob).unwrap()[0].delivery == Delivery::Delivered
    });

    // B locks: its keys are gone, its envelopes are not. B が施錠する。鍵は消え、封筒は残る。
    let held = b.local_status().held;
    b.lock();
    assert_eq!(b.phase(), Phase::Locked);
    assert_eq!(b.local_status().held, held);
    a.send_text(bob, "while locked".into()).unwrap();
    meet_until("the locked B took it", &a, &b, || {
        a.messages(bob)
            .unwrap()
            .iter()
            .all(|message| message.delivery != Delivery::Waiting)
    });

    b.unlock(PASSCODE.to_owned()).unwrap();
    let started = Instant::now();
    while texts(&b, alice) != ["hello", "while locked"] {
        assert!(started.elapsed() < PATIENCE, "B reads it after unlocking");
        std::thread::sleep(Duration::from_millis(100));
    }

    // A file carries the same envelopes; a wipe forgets them. ファイルでも運べる。全削除で消える。
    let file = a.local_export().unwrap();
    assert_eq!(b.local_import(file).unwrap().stored, 0);
    b.wipe();
    assert_eq!(b.local_status().held, 0);
    assert_eq!((b.phase(), b.mode()), (Phase::Fresh, Mode::Internet));

    // Back to Tor: the mode changes only by the user's choice, and locks.
    a.set_mode(Mode::Internet);
    assert_eq!((a.mode(), a.phase()), (Mode::Internet, Phase::Locked));
    assert!(a.local_meet_open("x".into()).is_none());
}
