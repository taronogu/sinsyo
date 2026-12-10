//! Connections to mailboxes that outlive a lock.
//! 施錠をまたいで保つ、預かり役との接続。
//!
//! ```text
//!  unlocked:  engine ── Line ──▶ mailbox
//!  lock:      Line dropped ─▶ parked in Lines (the stream only, no keys)
//!  unlock:    Lines ─▶ Line ─▶ skip the replies still owed ─▶ go on
//! ```
//!
//! A new connection costs ten seconds or more on Tor, so the one the app had
//! before it was locked is worth keeping.
//! Tor では、新しい接続に 10 秒以上かかる。施錠の前に持っていた接続を、捨てずに使う。

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use sc_mailbox::{Reply, Request};
use tokio::io::{AsyncRead, AsyncWrite, WriteHalf};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use crate::Error;
use crate::net::{read_packet, write_steadily};

const REPLY_QUEUE: usize = 16;

// A hash of address and key or lane, so that no key stays in memory while
// the app is locked.
// 宛先と、鍵またはレーンのハッシュにする。施錠中に、鍵をメモリーに残さないため。
type Key = [u8; sc_crypto::SHA256_LEN];

fn key_of(onion: &str, door: Door) -> Key {
    match door {
        Door::Key(auth_sk) => sc_crypto::sha256(&[onion.as_bytes(), &auth_sk]),
        Door::Lane(lane) => sc_crypto::sha256(&[onion.as_bytes(), LANE_MARK, &lane.to_be_bytes()]),
    }
}

const LANE_MARK: &[u8] = b"lane";

/// How a mailbox lets this device in. 預かり役への入り方。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Door {
    /// With a client-auth key: a personal mailbox. クライアント認証鍵で入る。自分用の預かり役。
    Key([u8; 32]),
    /// Open to anyone: a public mailbox. Each use of it goes through a lane
    /// of its own, so the mailbox cannot link them (spec 6.5.5).
    /// 誰でも入れる。公開の預かり役。用途ごとに別のレーンを通り、預かり役が結び付けられない
    /// ようにする（仕様 6.5.5）。
    Lane(u64),
}

impl Door {
    /// The lane for one use of the mailbox at `onion`; `use_id` tells the
    /// uses apart (my registration there, or a box I deposit into).
    /// `onion` の預かり役の、用途 1 つのためのレーン。`use_id` で用途を区別する（そこでの自分の
    /// 登録、または預け入れる箱）。
    pub(crate) fn lane(onion: &str, use_id: &[u8]) -> Self {
        let hash = sc_crypto::sha256(&[LANE_MARK, onion.as_bytes(), use_id]);
        let mut lane = [0u8; 8];
        lane.copy_from_slice(&hash[..8]);

        Self::Lane(u64::from_be_bytes(lane))
    }
}

/// The stream itself. A task of its own reads the replies, so a request can
/// be written while an earlier reply is still awaited.
/// 接続そのもの。応答は別のタスクが読む。前の応答を待っている間にも、要求を書ける。
struct Wire<S> {
    writer: WriteHalf<S>,
    replies: mpsc::Receiver<Vec<u8>>,
    reading: JoinHandle<()>,
    /// Requests written whose replies were not read yet. 書いたが、応答をまだ読んでいない要求の数。
    owed: usize,
    /// Requests and replies may no longer match up. 要求と応答の対応が崩れたかもしれない。
    broken: bool,
    used: Instant,
}

impl<S> Drop for Wire<S> {
    fn drop(&mut self) {
        self.reading.abort();
    }
}

/// Parked connections, by a hash of address and door. Shared by the engines
/// that follow each other on one network client.
/// 置いてある接続。宛先と入り方のハッシュで引く。同じネットワークの上で入れ替わる窓口が共有する。
pub struct Lines<S> {
    parked: Mutex<BTreeMap<Key, Wire<S>>>,
}

impl<S> Lines<S> {
    /// No connections yet. 接続のない状態。
    pub fn new() -> Self {
        Self {
            parked: Mutex::new(BTreeMap::new()),
        }
    }

    /// Closes every parked connection. 置いてある接続を全て閉じる。
    pub fn clear(&self) {
        self.parked().clear();
    }

    /// Closes the parked connections not used for `idle`.
    /// `idle` のあいだ使われなかった接続を閉じる。
    pub(crate) fn prune(&self, idle: Duration) {
        self.parked().retain(|_, wire| wire.used.elapsed() < idle);
    }

    fn parked(&self) -> MutexGuard<'_, BTreeMap<Key, Wire<S>>> {
        self.parked
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }
}

impl<S> Default for Lines<S> {
    fn default() -> Self {
        Self::new()
    }
}

/// A connection to a mailbox in use. Dropping it parks the connection, unless
/// it broke.
/// 使用中の、預かり役との接続。破棄すると、壊れていなければ置いておく。
pub(crate) struct Line<S> {
    wire: Option<Wire<S>>,
    key: Key,
    home: Arc<Lines<S>>,
}

impl<S: AsyncRead + AsyncWrite + Send + 'static> Line<S> {
    /// Takes over a new connection to `onion`, replacing one parked for the
    /// same door.
    /// `onion` への新しい接続を受け持つ。置いてあったものは捨てる。
    pub(crate) fn new(stream: S, home: &Arc<Lines<S>>, onion: &str, door: Door) -> Self {
        let key = key_of(onion, door);
        home.parked().remove(&key);

        let (mut reader, writer) = tokio::io::split(stream);
        let (queue, replies) = mpsc::channel(REPLY_QUEUE);
        let reading = tokio::spawn(async move {
            while let Ok(reply) = read_packet(&mut reader).await {
                if queue.send(reply).await.is_err() {
                    return;
                }
            }
        });
        let wire = Wire {
            writer,
            replies,
            reading,
            owed: 0,
            broken: false,
            used: Instant::now(),
        };

        Self {
            wire: Some(wire),
            key,
            home: home.clone(),
        }
    }

    /// The connection parked for this address and door, if its stream is open.
    /// この宛先と入り方のために置いてある接続。ストリームが開いていれば返す。
    pub(crate) fn parked(home: &Arc<Lines<S>>, onion: &str, door: Door) -> Option<Self> {
        let key = key_of(onion, door);
        let wire = home.parked().remove(&key)?;
        if wire.replies.is_closed() {
            return None;
        }

        Some(Self {
            wire: Some(wire),
            key,
            home: home.clone(),
        })
    }

    /// Ends the connection instead of parking it. 接続を、置かずに終える。
    pub(crate) fn close(mut self) {
        self.wire = None;
    }

    /// Replies still to come for requests written earlier.
    /// 以前に書いた要求のうち、応答がまだ来ていない数。
    pub(crate) fn owed(&self) -> usize {
        self.wire.as_ref().map_or(0, |wire| wire.owed)
    }

    /// Writes a request. A mailbox that takes nothing for `stall` is given
    /// up.
    /// 要求を書く。預かり役が `stall` のあいだ何も受け取らなければ、あきらめる。
    pub(crate) async fn send(&mut self, request: &Request, stall: Duration) -> Result<(), Error> {
        let wire = self.wire.as_mut().ok_or(Error::Mailbox)?;
        // Stopped half-way, the write leaves a torn request behind.
        // 途中で止まると、書きかけの要求が残る。
        wire.broken = true;
        write_steadily(&mut wire.writer, &request.to_bytes(), stall).await?;
        wire.broken = false;
        wire.owed += 1;
        wire.used = Instant::now();

        Ok(())
    }

    /// The next reply. A mailbox that stays silent must not hold up what
    /// follows, so the wait is bounded.
    /// 次の応答。答えない預かり役が後の処理を止めないよう、待つ時間に上限を置く。
    pub(crate) async fn reply(&mut self, within: Duration) -> Result<Reply, Error> {
        let wire = self.wire.as_mut().ok_or(Error::Mailbox)?;
        let received = match tokio::time::timeout(within, wire.replies.recv()).await {
            Ok(Some(bytes)) => Reply::from_bytes(&bytes).map_err(|_| Error::Mailbox),
            Ok(None) => Err(Error::Tor(sc_tor::Error::Closed)),
            Err(_) => Err(Error::Mailbox),
        };

        match received {
            Ok(_) => wire.owed = wire.owed.saturating_sub(1),
            Err(_) => wire.broken = true,
        }
        received
    }

    /// Reads and drops `count` replies, those to requests of an earlier user.
    /// 応答を `count` 個読んで捨てる。前の使い手の要求への応答。
    pub(crate) async fn skip(&mut self, count: usize, within: Duration) -> Result<(), Error> {
        for _ in 0..count {
            self.reply(within).await?;
        }

        Ok(())
    }
}

impl<S> Drop for Line<S> {
    fn drop(&mut self) {
        let Some(wire) = self.wire.take() else { return };
        if wire.broken || wire.replies.is_closed() {
            return;
        }

        self.home.parked().insert(self.key, wire);
    }
}
