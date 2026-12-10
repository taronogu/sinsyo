//! Descriptors kept between connections. SC addition, see `CHANGES.md`.
//!
//! Upstream keeps a descriptor only inside one connection record, and a
//! record is never shared when a discovery key is used: every connection
//! fetches the descriptor again. Here the text of the newest descriptor
//! known for a service is kept, and the application may hand in a text it
//! stored earlier. A kept text is parsed and checked like a fetched one.
//!
//! 記述子を、接続をまたいで覚えておく場所（SC の追加）。上流は、発見用の鍵を使う接続では
//! 記述子を毎回取得し直す。ここではサービスごとに、知っているいちばん新しい本文を覚え、
//! アプリが以前保存した本文も受け取る。覚えた本文は、取得したものと同じ検査を通してから使う。

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use tor_hscrypto::pk::HsId;

/// How long to go on with a kept text that leads nowhere before the network
/// is asked for a newer one; doubled after every such question, up to
/// [`CHECK_PAUSE_MAX`].
///
/// A service that is down answers at no introduction point. Asking the
/// HsDirs takes 10 to 20 s in which no attempt runs, and tells them each
/// time that someone looks for the service.
const CHECK_PAUSE_FIRST: Duration = Duration::from_secs(30);

/// Longest pause between two questions to the network.
const CHECK_PAUSE_MAX: Duration = Duration::from_secs(8 * 60);

/// How long after it was made a circuit to a service is handed to another
/// connection. Within this time a connection picks up a circuit whose first
/// caller gave up waiting. Later, a circuit may lead to a service that went
/// away without closing it, so a new one is made.
/// 回線ができてからこの時間の内は、ほかの接続にも同じ回線を渡す（待つのをやめた呼び出しの
/// 回線を、次の呼び出しが拾える）。それより後は、黙っていなくなった相手の回線かもしれない
/// ので、作り直す。
const CIRCUIT_SHARE: Duration = Duration::from_secs(20);

/// When the network was last asked for a newer text, and how long to wait
/// before the next question.
struct Check {
    /// When the network was asked.
    at: Instant,
    /// How long to go on without asking.
    pause: Duration,
}

/// What is kept, for every client in the process.
#[derive(Default)]
struct Shelf {
    /// Text of the descriptor to try first, per service.
    kept: HashMap<HsId, String>,
    /// Questions to the network after failures with a kept text.
    checked: HashMap<HsId, Check>,
    /// When the newest circuit to a service was made.
    made: HashMap<HsId, Instant>,
}

/// The one shelf of the process.
static SHELF: LazyLock<Mutex<Shelf>> = LazyLock::new(Mutex::default);

/// Lock the shelf.
fn shelf() -> MutexGuard<'static, Shelf> {
    SHELF.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Hand in a descriptor text stored by the application.
///
/// Ignored when a text is already kept for the service: that one was
/// fetched or handed in during this process, and is no older.
pub fn offer(hsid: HsId, text: String) {
    shelf().kept.entry(hsid).or_insert(text);
}

/// Return the text kept for a service, for the application to store.
pub fn kept(hsid: &HsId) -> Option<String> {
    shelf().kept.get(hsid).cloned()
}

/// Forget everything, as when the application locks.
pub fn clear() {
    let mut shelf = shelf();
    shelf.kept.clear();
    shelf.checked.clear();
    shelf.made.clear();
}

/// Forget what is kept for one service: the next connection asks the
/// network for its descriptor and makes a circuit of its own.
///
/// For a service that checks whether a caller new to it gets through.
/// サービス 1 つについて覚えたものを忘れる。次の接続は、記述子をネットワークに尋ね、回線を
/// 新しく作る。初めての相手が接続できるかを、サービスが自分で確かめるためのもの。
pub fn forget(hsid: &HsId) {
    let mut shelf = shelf();
    shelf.kept.remove(hsid);
    shelf.checked.remove(hsid);
    shelf.made.remove(hsid);
}

/// Tell that a connection over the newest circuit to a service failed: the
/// circuit is not handed to another connection.
///
/// A circuit can be up while the service does not answer on it. The next
/// connection would wait on it again.
/// いちばん新しい回線での接続が失敗したことを伝える。その回線は、ほかの接続には渡さない。
/// 回線はできていても、相手がその上で応答しないことがある。次の接続も、同じ回線で待つことになる。
pub fn circuit_failed(hsid: HsId) {
    shelf().made.remove(&hsid);
}

/// Keep the text of a descriptor just fetched, in place of an older one.
pub(crate) fn put(hsid: HsId, text: &str) {
    shelf().kept.insert(hsid, text.to_owned());
}

/// Drop the kept text of a service: it did not pass the checks.
pub(crate) fn discard(hsid: &HsId) {
    shelf().kept.remove(hsid);
}

/// Tell whether a failure with the kept text may ask the network for a
/// newer one now, and note that it does.
///
/// The first failure after a connection does not ask: a service that is
/// down for a moment comes back at the same introduction points, and no
/// attempt runs while the HsDirs are asked.
/// 接続の後の最初の失敗では尋ねない。少しの間止まっていた相手は、同じ紹介点に戻ってくる。
/// 置き場に尋ねている間は、接続を試せない。
pub(crate) fn check_due(hsid: &HsId) -> bool {
    due_at(hsid, Instant::now())
}

/// As [`check_due`], at a given time.
fn due_at(hsid: &HsId, now: Instant) -> bool {
    let mut shelf = shelf();
    let Some(last) = shelf.checked.get_mut(hsid) else {
        let first = Check {
            at: now,
            pause: CHECK_PAUSE_FIRST,
        };
        shelf.checked.insert(*hsid, first);
        return false;
    };
    if now.duration_since(last.at) < last.pause {
        return false;
    }
    last.at = now;
    last.pause = (last.pause * 2).min(CHECK_PAUSE_MAX);

    true
}

/// Note a connection to a service: the pauses start over.
pub(crate) fn settled(hsid: &HsId) {
    shelf().checked.remove(hsid);
}

/// Note that a circuit to a service was made just now.
pub(crate) fn circuit_made(hsid: &HsId) {
    shelf().made.insert(*hsid, Instant::now());
}

/// Tell whether the newest circuit to a service may serve another connection.
pub(crate) fn circuit_is_young(hsid: &HsId) -> bool {
    young_at(hsid, Instant::now())
}

/// As [`circuit_is_young`], at a given time.
fn young_at(hsid: &HsId, now: Instant) -> bool {
    let shelf = shelf();
    let Some(made) = shelf.made.get(hsid) else {
        return false;
    };

    now.duration_since(*made) < CIRCUIT_SHARE
}

#[cfg(test)]
mod test {
    #![allow(clippy::unwrap_used)]
    use super::*;

    /// A service of its own for each test: the shelf is shared.
    fn service(seed: u8) -> HsId {
        HsId::from([seed; 32])
    }

    #[test]
    fn offered_text_is_kept_until_discarded() {
        let hsid = service(1);
        offer(hsid, "stored".into());
        assert_eq!(kept(&hsid).as_deref(), Some("stored"));

        discard(&hsid);
        assert_eq!(kept(&hsid), None);
    }

    #[test]
    fn network_is_asked_once_in_a_while() {
        let hsid = service(3);
        let start = Instant::now();
        // The first failures do not ask: the service is likely just down.
        // 最初の失敗では尋ねない。相手が止まっているだけのことが多い。
        assert!(!due_at(&hsid, start));
        assert!(!due_at(&hsid, start + CHECK_PAUSE_FIRST / 2));
        assert!(due_at(&hsid, start + CHECK_PAUSE_FIRST));
        assert!(!due_at(&hsid, start + CHECK_PAUSE_FIRST * 2));
        assert!(due_at(&hsid, start + CHECK_PAUSE_FIRST * 3));
        // After a connection, the count starts over.
        // 接続できたら、数え直す。
        settled(&hsid);
        assert!(!due_at(&hsid, start + CHECK_PAUSE_FIRST * 4));
    }

    #[test]
    fn circuit_is_shared_for_a_short_time() {
        let hsid = service(5);
        assert!(!circuit_is_young(&hsid));

        circuit_made(&hsid);
        let now = Instant::now();
        assert!(young_at(&hsid, now));
        assert!(!young_at(&hsid, now + CIRCUIT_SHARE));

        // A circuit on which a connection failed is not handed out again.
        // 接続に失敗した回線は、もう渡さない。
        circuit_made(&hsid);
        circuit_failed(hsid);
        assert!(!circuit_is_young(&hsid));
    }

    #[test]
    fn fetched_text_replaces_an_offer_and_stays() {
        let hsid = service(2);
        offer(hsid, "stored".into());
        put(hsid, "fetched");
        offer(hsid, "stored".into());
        assert_eq!(kept(&hsid).as_deref(), Some("fetched"));
    }
}
