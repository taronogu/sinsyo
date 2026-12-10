//! A passcode change that stops half-way must leave one passcode that works.
//! パスコードの変更が途中で止まっても、使えるパスコードが 1 つ残ること。

use std::cell::Cell;
use std::path::Path;

use sc_crypto::{PwCost, Secret};

use crate::{Error, MAX_FAILS, Platform, PlatformError, Setup, Store};

const OLD: &[u8] = b"12345678";
const NEW: &[u8] = b"24682468";
const NOW: u64 = 1_800_000_000;
const COST: PwCost = PwCost {
    mem_kib: 64,
    passes: 1,
    lanes: 1,
};

struct Keystore {
    key: Secret,
    fails: Cell<u32>,
}

impl Platform for Keystore {
    fn seal(&self, plain: &[u8]) -> Result<Vec<u8>, PlatformError> {
        sc_crypto::seal(&self.key, b"hwk", plain).map_err(|_| PlatformError)
    }

    fn unseal(&self, sealed: &[u8]) -> Result<Vec<u8>, PlatformError> {
        sc_crypto::open(&self.key, b"hwk", sealed).map_err(|_| PlatformError)
    }

    fn fail_count(&self) -> Result<u32, PlatformError> {
        Ok(self.fails.get())
    }

    fn set_fail_count(&self, count: u32) -> Result<(), PlatformError> {
        self.fails.set(count);
        Ok(())
    }

    fn destroy(&self) -> Result<(), PlatformError> {
        Ok(())
    }
}

fn fresh() -> (tempfile::TempDir, Keystore, Store) {
    let dir = tempfile::tempdir().unwrap();
    let keystore = Keystore {
        key: Secret::new([9; 32]),
        fails: Cell::new(0),
    };
    let setup = Setup {
        passcode: OLD,
        panic_pin: None,
        bridge: b"bridge line",
        wipe_days: 7,
        now: NOW,
        cost: COST,
    };
    let mut store = crate::create(&keystore, dir.path(), &setup).unwrap();
    let batch = store.batch().unwrap();
    batch.put_contact(1, b"alice").unwrap();
    batch.put_message(1, 10, b"hello").unwrap();
    batch.put_setting("mailbox", b"onion").unwrap();
    batch.commit().unwrap();

    (dir, keystore, store)
}

fn open(keystore: &Keystore, dir: &Path, passcode: &[u8]) -> Result<Store, Error> {
    crate::enter(keystore, dir, passcode, NOW)?.open(keystore, crate::TorTime::at(NOW))
}

fn holds_the_rows(store: &Store) -> bool {
    let contact = store.contacts().unwrap();
    let message = store.messages(1).unwrap();
    let setting = store.setting("mailbox").unwrap();

    contact[0].1.as_slice() == b"alice"
        && message[0].1.as_slice() == b"hello"
        && setting.unwrap().as_slice() == b"onion"
}

const REFUSED: Option<Error> = Some(Error::WrongPasscode { left: MAX_FAILS });

#[test]
fn stopped_before_the_rows_the_old_passcode_still_works() {
    let (dir, keystore, mut store) = fresh();
    store
        .boot
        .begin_passcode(&keystore, OLD, NEW, None, NOW)
        .unwrap();
    drop(store);

    // The new one opens the boot data, yet not the rows. 新しい方は、起動用のデータは開けるが、行は開けない。
    assert_eq!(open(&keystore, dir.path(), NEW).err(), REFUSED);
    let store = open(&keystore, dir.path(), OLD).unwrap();
    assert!(holds_the_rows(&store));
    drop(store);

    // That opening tidied up: the new one is unknown now. その起動で片付いた。新しい方は、もう通らない。
    let left = MAX_FAILS - 1;
    let refused = Some(Error::WrongPasscode { left });
    assert_eq!(open(&keystore, dir.path(), NEW).err(), refused);
}

/// The old passcode may become the panic PIN: it must not erase while it
/// is still the one that opens.
/// 古いパスコードをパニック削除 PIN にしてもよい。それで開く間は、消してはならない。
#[test]
fn stopped_before_the_rows_the_new_pin_is_not_set() {
    let (dir, keystore, mut store) = fresh();
    store
        .boot
        .begin_passcode(&keystore, OLD, NEW, Some(OLD), NOW)
        .unwrap();
    drop(store);

    let store = open(&keystore, dir.path(), OLD).unwrap();
    assert!(holds_the_rows(&store));
}

#[test]
fn stopped_after_the_rows_the_new_passcode_works() {
    let (dir, keystore, mut store) = fresh();
    let keys = store
        .boot
        .begin_passcode(&keystore, OLD, NEW, None, NOW)
        .unwrap();
    store.rekey(&keys.dsk).unwrap();
    drop(store);

    assert_eq!(open(&keystore, dir.path(), OLD).err(), REFUSED);
    let store = open(&keystore, dir.path(), NEW).unwrap();
    assert!(holds_the_rows(&store));
    drop(store);

    let left = MAX_FAILS - 1;
    let refused = Some(Error::WrongPasscode { left });
    assert_eq!(open(&keystore, dir.path(), OLD).err(), refused);
    assert!(open(&keystore, dir.path(), NEW).is_ok());
}

#[test]
fn bridge_set_before_opening_survives_either_way() {
    let (dir, keystore, mut store) = fresh();
    let keys = store
        .boot
        .begin_passcode(&keystore, OLD, NEW, None, NOW)
        .unwrap();
    store.rekey(&keys.dsk).unwrap();
    drop(store);

    let mut entered = crate::enter(&keystore, dir.path(), NEW, NOW).unwrap();
    entered.set_bridge(b"another line").unwrap();
    let store = entered.open(&keystore, crate::TorTime::at(NOW)).unwrap();

    assert_eq!(store.bridge(), b"another line");
    drop(store);
    let entered = crate::enter(&keystore, dir.path(), NEW, NOW).unwrap();
    assert_eq!(entered.bridge(), b"another line");
}
