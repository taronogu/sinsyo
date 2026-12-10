//! Start-up, wipe and row tests with an in-memory keystore.
//! メモリー上の鍵保管庫を使った、起動、全削除、行の試験。

use std::cell::{Cell, RefCell};
use std::path::Path;

use sc_crypto::{PwCost, Secret};
use sc_store::{
    Error, LOCAL_ROLLBACK_TOLERANCE_SECS, MAX_FAILS, Platform, PlatformError,
    ROLLBACK_TOLERANCE_SECS, Setup, Store, TorTime,
};

const PASSCODE: &[u8] = b"12345678";
const PANIC: &[u8] = b"87654321";
const NOW: u64 = 1_800_000_000;
const DAY: u64 = 86_400;
const HOUR: u64 = 3600;
// Longer than any wait after a wrong passcode. 誤りの後の、どの待ち時間よりも長い。
const LONGEST_WAIT: u64 = 10_800;
// Small cost keeps the tests fast; the logic is the same.
const COST: PwCost = PwCost {
    mem_kib: 64,
    passes: 1,
    lanes: 1,
};

/// Stand-in for the OS keystore: an AEAD key that `destroy` throws away.
struct Keystore {
    key: RefCell<Option<Secret>>,
    fails: Cell<u32>,
    count_writes: Cell<u32>,
}

impl Keystore {
    fn new() -> Self {
        Self {
            key: RefCell::new(Some(Secret::new([9; 32]))),
            fails: Cell::new(0),
            count_writes: Cell::new(0),
        }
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
        self.count_writes.set(self.count_writes.get() + 1);
        Ok(())
    }

    fn destroy(&self) -> Result<(), PlatformError> {
        *self.key.borrow_mut() = None;
        self.fails.set(0);
        Ok(())
    }
}

fn setup(panic_pin: Option<&'static [u8]>) -> Setup<'static> {
    Setup {
        passcode: PASSCODE,
        panic_pin,
        bridge: b"bridge line",
        wipe_days: 7,
        now: NOW,
        cost: COST,
    }
}

fn fresh(panic_pin: Option<&'static [u8]>) -> (tempfile::TempDir, Keystore) {
    let dir = tempfile::tempdir().unwrap();
    let keystore = Keystore::new();
    let mut store = sc_store::create(&keystore, dir.path(), &setup(panic_pin)).unwrap();

    let batch = store.batch().unwrap();
    batch.put_contact(1, b"alice").unwrap();
    batch.put_message(1, 10, b"hello").unwrap();
    batch.put_setting("mailbox", b"onion").unwrap();
    batch.commit().unwrap();

    (dir, keystore)
}

fn reopen(keystore: &Keystore, dir: &Path, now: u64) -> Result<Store, Error> {
    reopen_at(keystore, dir, TorTime::at(now))
}

fn reopen_at(keystore: &Keystore, dir: &Path, time: TorTime) -> Result<Store, Error> {
    sc_store::enter(keystore, dir, PASSCODE, NOW)?.open(keystore, time)
}

fn is_wiped(dir: &Path, keystore: &Keystore) -> bool {
    !sc_store::exists(dir) && keystore.key.borrow().is_none()
}

#[test]
fn data_survives_reopen() {
    let (dir, keystore) = fresh(None);
    let store = reopen(&keystore, dir.path(), NOW + 60).unwrap();

    assert_eq!(store.contacts().unwrap()[0].1.as_slice(), b"alice");
    assert_eq!(store.messages(1).unwrap()[0].1.as_slice(), b"hello");
    assert_eq!(
        store.setting("mailbox").unwrap().unwrap().as_slice(),
        b"onion"
    );
    assert_eq!(store.setting("absent").unwrap(), None);
    assert_eq!(store.bridge(), b"bridge line");
}

#[test]
fn bridge_is_readable_before_the_database() {
    let (dir, keystore) = fresh(None);
    let entered = sc_store::enter(&keystore, dir.path(), PASSCODE, NOW).unwrap();

    assert_eq!(entered.bridge(), b"bridge line");
}

/// The way to Tor can be changed with the passcode alone: when the stored
/// way no longer works, the database cannot be opened to change it.
#[test]
fn bridge_can_be_replaced_before_the_database() {
    let (dir, keystore) = fresh(None);
    let mut entered = sc_store::enter(&keystore, dir.path(), PASSCODE, NOW).unwrap();
    entered.set_bridge(b"another bridge").unwrap();
    drop(entered);

    let entered = sc_store::enter(&keystore, dir.path(), PASSCODE, NOW).unwrap();
    assert_eq!(entered.bridge(), b"another bridge");
    let store = entered.open(&keystore, TorTime::at(NOW + 60)).unwrap();
    assert_eq!(store.bridge(), b"another bridge");
}

#[test]
fn wrong_passcode_counts_down_and_right_one_resets() {
    let (dir, keystore) = fresh(None);

    let first = sc_store::enter(&keystore, dir.path(), b"00000000", NOW).err();
    let second = sc_store::enter(&keystore, dir.path(), b"00000001", NOW).err();
    assert_eq!(
        first,
        Some(Error::WrongPasscode {
            left: MAX_FAILS - 1
        })
    );
    assert_eq!(
        second,
        Some(Error::WrongPasscode {
            left: MAX_FAILS - 2
        })
    );

    reopen(&keystore, dir.path(), NOW).unwrap();
    assert_eq!(keystore.fails.get(), 0);
}

/// The count is written before the passcode is checked, so stopping the app
/// during the check cannot buy extra attempts.
#[test]
fn attempt_is_counted_before_the_check() {
    let (dir, keystore) = fresh(None);
    keystore.count_writes.set(0);

    let _ = sc_store::enter(&keystore, dir.path(), b"00000000", NOW);

    assert_eq!((keystore.fails.get(), keystore.count_writes.get()), (1, 1));
}

#[test]
fn tenth_wrong_passcode_wipes() {
    let (dir, keystore) = fresh(None);

    let mut clock = NOW;
    for _ in 1..MAX_FAILS {
        assert!(matches!(
            sc_store::enter(&keystore, dir.path(), b"00000000", clock),
            Err(Error::WrongPasscode { .. })
        ));
        clock += LONGEST_WAIT;
    }

    assert_eq!(
        sc_store::enter(&keystore, dir.path(), b"00000000", clock).err(),
        Some(Error::Wiped)
    );
    assert!(is_wiped(dir.path(), &keystore));
    assert_eq!(
        sc_store::enter(&keystore, dir.path(), PASSCODE, NOW).err(),
        Some(Error::Missing)
    );
}

#[test]
fn panic_pin_wipes_at_once() {
    let (dir, keystore) = fresh(Some(PANIC));

    assert_eq!(
        sc_store::enter(&keystore, dir.path(), PANIC, NOW).err(),
        Some(Error::Wiped)
    );
    assert!(is_wiped(dir.path(), &keystore));
}

#[test]
fn panic_pin_can_be_set_later() {
    let (dir, keystore) = fresh(None);
    let mut store = reopen(&keystore, dir.path(), NOW).unwrap();

    assert_eq!(
        store.set_panic_pin(&keystore, PASSCODE, PASSCODE, NOW),
        Err(Error::SamePin)
    );
    assert_eq!(
        store.set_panic_pin(&keystore, PANIC, b"99999999", NOW),
        Err(Error::WrongPasscode {
            left: MAX_FAILS - 1
        })
    );
    store
        .set_panic_pin(&keystore, PANIC, PASSCODE, NOW)
        .unwrap();
    drop(store);

    assert_eq!(
        sc_store::enter(&keystore, dir.path(), PANIC, NOW).err(),
        Some(Error::Wiped)
    );
}

#[test]
fn clock_rollback_within_tolerance_opens() {
    let (dir, keystore) = fresh(None);

    assert!(reopen(&keystore, dir.path(), NOW - ROLLBACK_TOLERANCE_SECS).is_ok());
}

#[test]
fn clock_rollback_beyond_tolerance_wipes() {
    let (dir, keystore) = fresh(None);

    assert_eq!(
        reopen(&keystore, dir.path(), NOW - ROLLBACK_TOLERANCE_SECS - 1).err(),
        Some(Error::Wiped)
    );
    assert!(is_wiped(dir.path(), &keystore));
}

/// The app keeps the trusted time from going back: it starts from the last
/// one recorded. A directory that was replayed to turn the clock back then
/// shows in the consensus time alone, and must still erase.
/// アプリは、信頼できる時刻を戻さない（最後に記録した時刻から始める）。時計を戻すために
/// 古いディレクトリを使わされたことは、合意文書の時刻にだけ現れる。それでも全削除する。
#[test]
fn an_older_consensus_wipes_though_the_time_does_not_go_back() {
    let (dir, keystore) = fresh(None);
    let seen = TorTime {
        now: NOW + DAY + 2 * HOUR,
        consensus: NOW + DAY,
    };
    drop(reopen_at(&keystore, dir.path(), seen));

    let replayed = TorTime {
        now: seen.now,
        consensus: seen.consensus - ROLLBACK_TOLERANCE_SECS - 1,
    };
    assert_eq!(
        reopen_at(&keystore, dir.path(), replayed).err(),
        Some(Error::Wiped)
    );
    assert!(is_wiped(dir.path(), &keystore));
}

/// The consensus moves in steps of an hour and a client may start with the
/// one it kept: an older one within the tolerance is no rollback, however
/// far the trusted time ran ahead.
/// 合意文書は 1 時間刻みで、クライアントは保存していたものから始めることがある。許容幅の
/// 中で古いだけなら、信頼できる時刻がどれだけ先へ進んでいても、巻き戻しではない。
#[test]
fn an_older_consensus_within_the_tolerance_opens() {
    let (dir, keystore) = fresh(None);
    let seen = TorTime {
        now: NOW + DAY + ROLLBACK_TOLERANCE_SECS + 5 * HOUR,
        consensus: NOW + DAY,
    };
    drop(reopen_at(&keystore, dir.path(), seen));

    let kept = TorTime {
        now: seen.now,
        consensus: seen.consensus - ROLLBACK_TOLERANCE_SECS,
    };
    assert!(reopen_at(&keystore, dir.path(), kept).is_ok());
}

#[test]
fn idle_longer_than_the_period_wipes() {
    let (dir, keystore) = fresh(None);
    assert!(reopen(&keystore, dir.path(), NOW + 7 * DAY).is_ok());

    // The last open moved the record forward; count from there.
    assert_eq!(
        reopen(&keystore, dir.path(), NOW + 14 * DAY + 1).err(),
        Some(Error::Wiped)
    );
    assert!(is_wiped(dir.path(), &keystore));
}

#[test]
fn wipe_period_can_be_changed() {
    let (dir, keystore) = fresh(None);
    let mut store = reopen(&keystore, dir.path(), NOW).unwrap();

    assert_eq!(store.set_wipe_days(0), Err(Error::Invalid));
    assert_eq!(store.set_wipe_days(31), Err(Error::Invalid));
    store.set_wipe_days(30).unwrap();
    drop(store);

    assert!(reopen(&keystore, dir.path(), NOW + 30 * DAY).is_ok());
}

#[test]
fn passcode_format_is_enforced() {
    let dir = tempfile::tempdir().unwrap();
    let keystore = Keystore::new();

    for bad in [&b"12345"[..], b"12345a", &[b'1'; 33]] {
        let result = sc_store::create(
            &keystore,
            dir.path(),
            &Setup {
                passcode: bad,
                ..setup(None)
            },
        );
        assert_eq!(result.err(), Some(Error::Invalid));
    }
}

#[test]
fn copied_files_are_useless_without_the_keystore() {
    let (dir, _) = fresh(None);
    let other_device = Keystore::new();
    *other_device.key.borrow_mut() = Some(Secret::new([1; 32]));

    assert_eq!(
        sc_store::enter(&other_device, dir.path(), PASSCODE, NOW).err(),
        Some(Error::Platform)
    );
}

#[test]
fn nothing_readable_is_left_in_the_files() {
    let (dir, keystore) = fresh(None);
    drop(reopen(&keystore, dir.path(), NOW).unwrap());

    for name in ["boot", "data.db"] {
        let bytes = std::fs::read(dir.path().join(name)).unwrap();
        for needle in [&b"alice"[..], b"hello", b"onion", b"bridge line"] {
            assert!(
                !bytes.windows(needle.len()).any(|window| window == needle),
                "{name}"
            );
        }
    }
}

#[test]
fn rows_update_and_delete() {
    let (dir, keystore) = fresh(None);
    let mut store = reopen(&keystore, dir.path(), NOW).unwrap();

    let batch = store.batch().unwrap();
    batch.put_contact(1, b"alice v2").unwrap();
    batch.put_message(1, 10, b"edited").unwrap();
    batch.put_message(1, 11, b"second").unwrap();
    batch.commit().unwrap();
    let bodies: Vec<Vec<u8>> = store
        .messages(1)
        .unwrap()
        .into_iter()
        .map(|row| row.1.to_vec())
        .collect();
    assert_eq!(store.contacts().unwrap()[0].1.as_slice(), b"alice v2");
    assert_eq!(bodies, [b"edited".to_vec(), b"second".to_vec()]);

    let batch = store.batch().unwrap();
    batch.delete_message(10).unwrap();
    batch.commit().unwrap();
    assert_eq!(store.messages(1).unwrap().len(), 1);

    let batch = store.batch().unwrap();
    batch.delete_contact(1).unwrap();
    batch.commit().unwrap();
    assert!(store.contacts().unwrap().is_empty());
    assert!(store.messages(1).unwrap().is_empty());
}

#[test]
fn uncommitted_batch_changes_nothing() {
    let (dir, keystore) = fresh(None);
    let mut store = reopen(&keystore, dir.path(), NOW).unwrap();

    let batch = store.batch().unwrap();
    batch.put_message(1, 99, b"lost").unwrap();
    drop(batch);

    assert_eq!(store.messages(1).unwrap().len(), 1);
}

#[test]
fn explicit_wipe_removes_everything() {
    let (dir, keystore) = fresh(None);
    reopen(&keystore, dir.path(), NOW).unwrap().wipe(&keystore);

    assert!(is_wiped(dir.path(), &keystore));
}

/// Row ids are random; messages must still come back in the order stored.
#[test]
fn messages_keep_their_order() {
    let (dir, keystore) = fresh(None);
    let mut store = reopen(&keystore, dir.path(), NOW).unwrap();
    let ids = [500, -3, 77, i64::MIN, 12];

    let batch = store.batch().unwrap();
    for id in ids {
        batch.put_message(2, id, &id.to_be_bytes()).unwrap();
    }
    batch.put_message(2, 77, b"edited in place").unwrap();
    batch.commit().unwrap();

    let stored: Vec<i64> = store
        .messages(2)
        .unwrap()
        .into_iter()
        .map(|row| row.0)
        .collect();
    assert_eq!(stored, ids);
}

const NEW_PASSCODE: &[u8] = b"24682468";

#[test]
fn passcode_can_be_changed() {
    let (dir, keystore) = fresh(Some(PANIC));
    let mut store = reopen(&keystore, dir.path(), NOW).unwrap();
    store
        .change_passcode(&keystore, PASSCODE, NEW_PASSCODE, None, NOW)
        .unwrap();
    // Still open: rows are read and written under the new key.
    // 開いたまま。行の読み書きは、新しい鍵で続く。
    assert_eq!(store.contacts().unwrap()[0].1.as_slice(), b"alice");
    let batch = store.batch().unwrap();
    batch.put_contact(2, b"bob").unwrap();
    batch.commit().unwrap();
    drop(store);

    let left = MAX_FAILS - 1;
    assert_eq!(
        reopen(&keystore, dir.path(), NOW).err(),
        Some(Error::WrongPasscode { left })
    );
    let entered = sc_store::enter(&keystore, dir.path(), NEW_PASSCODE, NOW).unwrap();
    assert_eq!(entered.bridge(), b"bridge line");
    let store = entered.open(&keystore, TorTime::at(NOW)).unwrap();
    assert_eq!(store.contacts().unwrap().len(), 2);
    assert_eq!(store.messages(1).unwrap()[0].1.as_slice(), b"hello");
    assert_eq!(
        store.setting("mailbox").unwrap().unwrap().as_slice(),
        b"onion"
    );
    assert_eq!(store.wipe_days(), 7);
    drop(store);

    // The panic PIN outlives the change. パニック削除 PIN は、変更の後も働く。
    assert_eq!(
        sc_store::enter(&keystore, dir.path(), PANIC, NOW).err(),
        Some(Error::Wiped)
    );
}

#[test]
fn passcode_change_checks_its_input() {
    let (dir, keystore) = fresh(Some(PANIC));
    let mut store = reopen(&keystore, dir.path(), NOW).unwrap();
    let mut change = |old, new| store.change_passcode(&keystore, old, new, None, NOW).err();

    assert_eq!(change(PASSCODE, b"123"), Some(Error::Invalid));
    assert_eq!(change(PASSCODE, PANIC), Some(Error::SamePin));
    drop(store);
    assert!(reopen(&keystore, dir.path(), NOW).is_ok());
}

/// A new PIN that is refused stops the whole change, and is no attempt.
/// 断られる新しい PIN は、変更の全体を止める。試行にも数えない。
#[test]
fn a_refused_pin_leaves_the_passcode() {
    let (dir, keystore) = fresh(None);
    let mut store = reopen(&keystore, dir.path(), NOW).unwrap();
    let mut change = |old, pin| {
        store
            .change_passcode(&keystore, old, NEW_PASSCODE, Some(pin), NOW)
            .err()
    };

    assert_eq!(change(PASSCODE, b"12"), Some(Error::Invalid));
    assert_eq!(change(PASSCODE, NEW_PASSCODE), Some(Error::SamePin));
    assert_eq!(change(b"00000000", b"12"), Some(Error::Invalid));
    assert_eq!(keystore.fails.get(), 0);
    drop(store);
    assert!(reopen(&keystore, dir.path(), NOW).is_ok());
}

#[test]
fn passcode_and_pin_change_together() {
    let (dir, keystore) = fresh(None);
    let mut store = reopen(&keystore, dir.path(), NOW).unwrap();
    store
        .change_passcode(&keystore, PASSCODE, NEW_PASSCODE, Some(PANIC), NOW)
        .unwrap();
    drop(store);

    assert!(sc_store::enter(&keystore, dir.path(), NEW_PASSCODE, NOW).is_ok());
    assert_eq!(
        sc_store::enter(&keystore, dir.path(), PANIC, NOW).err(),
        Some(Error::Wiped)
    );
}

/// The open app asks for the passcode before a change. A wrong one counts
/// as at the lock screen, and the right one clears the count.
/// 開いているアプリは、変更の前にパスコードを求める。誤りは施錠の画面と同じに数え、正しければ
/// 回数を消す。
#[test]
fn a_wrong_passcode_counts_in_the_open_app_too() {
    let (dir, keystore) = fresh(None);
    let mut store = reopen(&keystore, dir.path(), NOW).unwrap();
    let wrong = |left| Some(Error::WrongPasscode { left });

    let changed = store.change_passcode(&keystore, b"00000000", NEW_PASSCODE, None, NOW);
    assert_eq!(changed.err(), wrong(MAX_FAILS - 1));
    let set = store.set_panic_pin(&keystore, PANIC, b"00000000", NOW);
    assert_eq!(set.err(), wrong(MAX_FAILS - 2));
    assert_eq!(keystore.fails.get(), 2);

    // A slip in the new input is no attempt. 新しい入力の打ち間違いは、試行ではない。
    let slip = store.set_panic_pin(&keystore, b"12", b"00000000", NOW);
    assert_eq!(slip.err(), Some(Error::Invalid));
    assert_eq!(keystore.fails.get(), 2);

    store
        .set_panic_pin(&keystore, PANIC, PASSCODE, NOW)
        .unwrap();
    assert_eq!(keystore.fails.get(), 0);
}

#[test]
fn the_tenth_wrong_passcode_in_the_open_app_wipes() {
    let (dir, keystore) = fresh(None);
    let mut store = reopen(&keystore, dir.path(), NOW).unwrap();
    let mut clock = NOW;

    for _ in 1..MAX_FAILS {
        let changed = store.change_passcode(&keystore, b"00000000", NEW_PASSCODE, None, clock);
        assert!(matches!(changed, Err(Error::WrongPasscode { .. })));
        clock += LONGEST_WAIT;
    }

    let last = store.change_passcode(&keystore, b"00000000", NEW_PASSCODE, None, clock);
    assert_eq!(last.err(), Some(Error::Wiped));
    assert!(is_wiped(dir.path(), &keystore));
}

/// From the fifth wrong passcode on, the next attempt has to wait, longer
/// each time. An attempt made too soon is neither checked nor counted.
/// 5 回目の誤りから、次の試行は待たされ、待ち時間は毎回延びる。早すぎる試行は、照合も
/// 加算もされない。
#[test]
fn wrong_passcodes_make_the_next_attempt_wait() {
    let (dir, keystore) = fresh(None);
    let enter = |passcode, clock| sc_store::enter(&keystore, dir.path(), passcode, clock).err();
    let mut clock = NOW;

    for _ in 0..4 {
        assert!(matches!(
            enter(b"00000000", clock),
            Some(Error::WrongPasscode { .. })
        ));
    }
    for secs in [60, 300, 900, 3600, 10_800] {
        assert!(matches!(
            enter(b"00000000", clock),
            Some(Error::WrongPasscode { .. })
        ));
        let fails = keystore.fails.get();

        // Even the right passcode waits. 正しいパスコードでも待つ。
        assert_eq!(enter(PASSCODE, clock), Some(Error::Wait { secs }));
        assert_eq!(
            enter(PASSCODE, clock + secs - 1),
            Some(Error::Wait { secs: 1 })
        );
        assert_eq!(keystore.fails.get(), fails);
        assert_eq!(
            sc_store::wait_secs(&keystore, dir.path(), clock + 1),
            Ok(secs - 1)
        );
        clock += secs;
    }

    assert!(sc_store::enter(&keystore, dir.path(), PASSCODE, clock).is_ok());
    assert_eq!(keystore.fails.get(), 0);
    assert_eq!(sc_store::wait_secs(&keystore, dir.path(), clock), Ok(0));
}

#[test]
fn a_clock_set_back_does_not_shorten_the_wait() {
    let (dir, keystore) = fresh(None);
    let enter = |passcode, clock| sc_store::enter(&keystore, dir.path(), passcode, clock).err();
    for _ in 0..5 {
        let _ = enter(b"00000000", NOW);
    }

    // The whole wait runs again from the earlier time. 待ち時間は、戻った時刻から数え直す。
    assert_eq!(enter(PASSCODE, NOW - DAY), Some(Error::Wait { secs: 60 }));
    assert_eq!(
        enter(PASSCODE, NOW - DAY + 59),
        Some(Error::Wait { secs: 1 })
    );
    assert_eq!(enter(PASSCODE, NOW - DAY + 60), None);
}

#[test]
fn old_files_are_useless_after_a_passcode_change() {
    let (dir, keystore) = fresh(None);
    let copy = tempfile::tempdir().unwrap();
    for name in ["boot", "data.db"] {
        std::fs::copy(dir.path().join(name), copy.path().join(name)).unwrap();
    }
    let mut store = reopen(&keystore, dir.path(), NOW).unwrap();
    store
        .change_passcode(&keystore, PASSCODE, NEW_PASSCODE, None, NOW)
        .unwrap();
    drop(store);

    // The old boot file with the old passcode yields the old key, which
    // opens no row of the current database.
    // 古い起動用ファイルと古いパスコードからは、古い鍵しか作れない。今のデータベースの行は、
    // 1 つも開けない。
    std::fs::copy(copy.path().join("boot"), dir.path().join("boot")).unwrap();
    let left = MAX_FAILS;
    assert_eq!(
        reopen(&keystore, dir.path(), NOW).err(),
        Some(Error::WrongPasscode { left })
    );
}

fn reopen_local(keystore: &Keystore, dir: &Path, clock: u64) -> Result<Store, Error> {
    sc_store::enter(keystore, dir, PASSCODE, NOW)?.open_local(keystore, clock)
}

#[test]
fn local_mode_opens_with_the_devices_clock() {
    let (dir, keystore) = fresh(None);

    assert!(reopen_local(&keystore, dir.path(), NOW + 60).is_ok());
    // Ten minutes back is ignored. 10 分以内の戻りは無視する。
    let back = NOW + 60 - LOCAL_ROLLBACK_TOLERANCE_SECS;
    assert!(reopen_local(&keystore, dir.path(), back).is_ok());
}

#[test]
fn local_mode_refuses_a_clock_set_back_and_erases_nothing() {
    let (dir, keystore) = fresh(None);
    drop(reopen_local(&keystore, dir.path(), NOW + DAY));

    let back = NOW + DAY - LOCAL_ROLLBACK_TOLERANCE_SECS - 1;
    assert_eq!(
        reopen_local(&keystore, dir.path(), back).err(),
        Some(Error::Clock)
    );
    assert!(!is_wiped(dir.path(), &keystore));

    // With the clock right again, the data opens. 時計を直せば、データは開く。
    assert!(reopen_local(&keystore, dir.path(), NOW + DAY).is_ok());
}

#[test]
fn local_mode_counts_the_idle_period_with_the_devices_clock() {
    let (dir, keystore) = fresh(None);
    drop(reopen_local(&keystore, dir.path(), NOW + 6 * DAY));

    // Seven days after the last use in local mode, not after set-up.
    assert!(reopen_local(&keystore, dir.path(), NOW + 13 * DAY).is_ok());
    let late = reopen_local(&keystore, dir.path(), NOW + 20 * DAY + 1);
    assert_eq!(late.err(), Some(Error::Wiped));
    assert!(is_wiped(dir.path(), &keystore));
}

#[test]
fn use_in_local_mode_counts_when_tor_is_back() {
    let (dir, keystore) = fresh(None);
    drop(reopen_local(&keystore, dir.path(), NOW + 6 * DAY));

    // Ten days after set-up, four after the last use: not idle for seven.
    assert!(reopen(&keystore, dir.path(), NOW + 10 * DAY).is_ok());
}

#[test]
fn a_clock_that_ran_ahead_in_local_mode_does_not_erase_when_tor_is_back() {
    let (dir, keystore) = fresh(None);
    // The device's clock was five days ahead. 端末の時計が 5 日進んでいた。
    drop(reopen_local(&keystore, dir.path(), NOW + 5 * DAY));

    // Tor's time lies before the local record: that is no rollback.
    assert!(reopen(&keystore, dir.path(), NOW + DAY).is_ok());
    // Tor's time has taken over: local mode opens with the right clock.
    assert!(reopen_local(&keystore, dir.path(), NOW + DAY + 60).is_ok());
}

#[test]
fn a_clock_ahead_by_more_than_the_period_erases_in_local_mode() {
    let (dir, keystore) = fresh(None);

    let ahead = reopen_local(&keystore, dir.path(), NOW + 365 * DAY);
    assert_eq!(ahead.err(), Some(Error::Wiped));
}

#[test]
fn settings_are_listed_by_prefix() {
    let (dir, keystore) = fresh(None);
    let mut store = reopen(&keystore, dir.path(), NOW).unwrap();
    let batch = store.batch().unwrap();
    for (name, value) in [("env/b", b"2"), ("env/a", b"1"), ("other", b"3")] {
        batch.put_setting(name, value).unwrap();
    }
    batch.commit().unwrap();

    let found = store.settings("env/").unwrap();
    let pairs: Vec<(&str, &[u8])> = found
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_slice()))
        .collect();
    assert_eq!(
        pairs,
        [("env/a", b"1".as_slice()), ("env/b", b"2".as_slice())]
    );
}
