//! The envelopes a device carries in local mode and its meetings with other
//! devices (spec 18.5). It needs neither the store nor any key, so it goes
//! on carrying while the app is locked; what changed meanwhile is stored
//! and read at the next unlock.
//! ローカルモードで端末が運ぶ封筒と、他の端末との出会い（仕様 18.5）。保存も鍵も使わないので、
//! 施錠中も運び続ける。その間に変わったものは、次の解錠で保存し、読む。
//!
//! ```text
//!  radio ──▶ meet_packet ──▶ Pouch ──▶ unsaved ── drain (unlocked) ──▶ store, Reader
//! ```

use std::collections::{BTreeSet, HashMap};

use sc_local::{EnvId, Envelope, Error as LocalError, Kept, Meeting, Pouch};

// A meeting the radio never closed is dropped after this long.
// 無線の側が閉じなかった出会いは、この時間で捨てる。
const MEETING_MAX_SECS: u64 = 120;

/// What to do after a packet from the other device. 相手の端末からの包みの後に、すること。
#[derive(Debug, Default)]
pub struct MeetStep {
    /// Packets to send, in order. 送る包み。この順に送る。
    pub send: Vec<Vec<u8>>,
    /// Both sides are done: disconnect. 双方が終えた。切断する。
    pub finished: bool,
}

/// Numbers for the status screen. 状態の画面に出す数。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CarrierStatus {
    /// Envelopes held. 持っている封筒。
    pub held: u32,
    /// Of those, for our contacts. そのうち、自分の連絡先宛て。
    pub ours: u32,
    /// Of those, made here. そのうち、この端末で作ったもの。
    pub sent: u32,
    /// The most a device holds. 持てる上限。
    pub capacity: u32,
    /// Envelopes given to other devices since the app started. アプリの起動から、他の端末に渡した数。
    pub given: u64,
    /// Envelopes taken from other devices since the app started. アプリの起動から、他の端末から受けた数。
    pub taken: u64,
}

/// What reading a file did (spec 19). ファイルの読み込みで起きたこと。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileRead {
    /// Envelopes in the file. ファイルの中の封筒。
    pub read: u32,
    /// Of those, already held. そのうち、既に持っていたもの。
    pub known: u32,
    /// Newly stored. 新しく保存したもの。
    pub stored: u32,
    /// Of the new ones, for our contacts. 新しいもののうち、自分の連絡先宛て。
    pub ours: u32,
}

/// Changes that are not stored yet. まだ保存していない変更。
#[derive(Debug, Default)]
pub struct Unsaved {
    /// New or changed envelopes. 新しい封筒と、変わった封筒。
    pub stored: Vec<Kept>,
    /// Envelopes that are gone. なくなった封筒。
    pub removed: Vec<EnvId>,
    /// Our own envelopes that left the device for the first time. 初めて端末を出た、自分の封筒。
    pub handed: Vec<EnvId>,
}

struct Open {
    meeting: Meeting,
    since: u64,
}

/// See the module text. モジュールの説明を参照。
#[derive(Default)]
pub struct Carrier {
    pouch: Pouch,
    meetings: HashMap<u64, Open>,
    last_id: u64,
    unsaved: Unsaved,
    given: u64,
    taken: u64,
}

impl Carrier {
    /// Puts back what the store holds; what is in memory already stays.
    /// 保存にあるものを戻す。既にメモリー上にあるものは、そのまま。
    pub fn load(&mut self, kept: Vec<Kept>) {
        kept.into_iter().for_each(|one| self.pouch.put_back(one));
    }

    /// Adds envelopes made on this device; each waits a random time before
    /// it is offered (spec 18.5).
    /// この端末で作った封筒を足す。それぞれ、渡し始めるまで乱数の時間だけ待つ。
    pub fn add_sent(&mut self, envelopes: Vec<Envelope>, now: u64) -> Result<(), LocalError> {
        for envelope in envelopes {
            let delay = Pouch::release_delay()?;
            let (kept, dropped) = self.pouch.add_sent(envelope, now, delay);
            self.unsaved.stored.push(kept);
            self.unsaved.removed.extend(dropped);
        }

        Ok(())
    }

    /// Starts a meeting with the device at `peer`, unless it was met a
    /// moment ago. Returns the meeting's number and the first packet.
    /// `peer` の端末との出会いを始める。少し前に会ったばかりなら、始めない。出会いの番号と、
    /// 最初の包みを返す。
    pub fn meet_open(&mut self, peer: &str, now: u64) -> Option<(u64, Vec<u8>)> {
        self.meetings
            .retain(|_, open| open.since + MEETING_MAX_SECS > now);
        if !self.pouch.may_meet(peer, now) {
            return None;
        }

        let (meeting, first) = Meeting::open(&mut self.pouch, peer, now);
        self.last_id += 1;
        self.meetings.insert(
            self.last_id,
            Open {
                meeting,
                since: now,
            },
        );

        Some((self.last_id, first))
    }

    /// Handles a packet of meeting `id`. `owns` tells whether a tag is one
    /// of our contacts'; while locked nobody can tell, and it says no.
    /// 出会い `id` の包みを処理する。`owns` は、tag が自分の連絡先のものかを答える。施錠中は
    /// 誰にも分からないので、常に「いいえ」。
    pub fn meet_packet(
        &mut self,
        id: u64,
        packet: &[u8],
        owns: &dyn Fn(&[u8]) -> bool,
        now: u64,
    ) -> Result<MeetStep, LocalError> {
        let open = self.meetings.get_mut(&id).ok_or(LocalError::Malformed)?;
        let step = open.meeting.receive(&mut self.pouch, owns, packet, now)?;

        // The last packet is DONE; the rest are envelopes. 最後の包みは DONE。残りは封筒。
        self.given += step.send.len().saturating_sub(1) as u64;
        self.taken += step.stored.len() as u64;
        self.unsaved
            .handed
            .extend(step.handed.iter().map(|kept| kept.id));
        self.unsaved.stored.extend(step.handed);
        self.unsaved.stored.extend(step.stored);
        self.unsaved.removed.extend(step.dropped);
        if step.finished {
            self.meetings.remove(&id);
        }

        Ok(MeetStep {
            send: step.send,
            finished: step.finished,
        })
    }

    /// The connection of meeting `id` is gone. 出会い `id` の接続が切れた。
    pub fn meet_close(&mut self, id: u64) {
        self.meetings.remove(&id);
    }

    /// Drops what has been carried for a day. 1 日運んだものを捨てる。
    pub fn expire(&mut self, now: u64) {
        let old = self.pouch.expire(now);
        self.unsaved.removed.extend(old);
    }

    /// Marks the carried envelopes whose tag is one of our contacts': those
    /// taken while locked could not be told apart.
    /// 運んでいる封筒のうち、tag が自分の連絡先のものに印を付ける。施錠中に受けたものは、
    /// 区別できなかった。
    pub fn claim(&mut self, owns: &dyn Fn(&[u8]) -> bool) {
        let ours: Vec<EnvId> = self
            .pouch
            .all()
            .filter(|kept| owns(kept.envelope.tag()))
            .map(|kept| kept.id)
            .collect();
        for id in ours {
            self.unsaved.stored.extend(self.pouch.claim(&id));
        }
    }

    /// Hands over the changes to store, and forgets them. 保存する変更を渡し、手元からは消す。
    pub fn drain(&mut self) -> Unsaved {
        let mut unsaved = std::mem::take(&mut self.unsaved);
        // An envelope that came and went again needs no row. 届いて、また消えた封筒に、行は要らない。
        let gone: BTreeSet<EnvId> = unsaved.removed.iter().copied().collect();
        unsaved.stored.retain(|kept| !gone.contains(&kept.id));

        unsaved
    }

    /// Takes back changes that could not be stored, ahead of the newer ones.
    /// 保存できなかった変更を、新しい変更の前に戻す。
    pub fn put_back(&mut self, mut unsaved: Unsaved) {
        let newer = std::mem::take(&mut self.unsaved);
        unsaved.stored.extend(newer.stored);
        unsaved.removed.extend(newer.removed);
        unsaved.handed.extend(newer.handed);
        self.unsaved = unsaved;
    }

    /// Every envelope held. 持っている封筒の全て。
    pub fn envelopes(&self) -> Vec<Envelope> {
        self.pouch.all().map(|kept| kept.envelope.clone()).collect()
    }

    /// All envelopes as one file (spec 19). 全ての封筒を、1 つのファイルにする。
    pub fn export(&self) -> Vec<u8> {
        sc_local::export_file(&self.pouch)
    }

    /// Reads a file of envelopes (spec 19). 封筒のファイルを読む。
    pub fn import(
        &mut self,
        bytes: &[u8],
        owns: &dyn Fn(&[u8]) -> bool,
        now: u64,
    ) -> Result<FileRead, LocalError> {
        let taken = sc_local::import_file(&mut self.pouch, owns, bytes, now)?;
        let ours = taken
            .stored
            .iter()
            .filter(|kept| kept.holder == sc_local::Holder::Ours);
        let read = FileRead {
            read: taken.read,
            known: taken.known,
            stored: taken.stored.len() as u32,
            ours: ours.count() as u32,
        };
        self.taken += u64::from(read.stored);
        self.unsaved.stored.extend(taken.stored);
        self.unsaved.removed.extend(taken.dropped);

        Ok(read)
    }

    /// Numbers for the status screen. 状態の画面に出す数。
    pub fn status(&self) -> CarrierStatus {
        let counts = self.pouch.counts();

        CarrierStatus {
            held: counts.held,
            ours: counts.ours,
            sent: counts.sent,
            capacity: counts.capacity,
            given: self.given,
            taken: self.taken,
        }
    }
}
