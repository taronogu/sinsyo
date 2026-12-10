use std::collections::{BTreeMap, HashMap, VecDeque};

use crate::envelope::{EnvId, Envelope};
use crate::{
    ENVELOPE_LEN, Error, HOLD_SECS, MEET_GAP_SECS, POUCH_MAX, RELEASE_DELAY_MAX_SECS, TAKE_MAX,
    TAKE_WINDOW_SECS,
};

/// What an envelope is to this device. Never shown to other devices: on the
/// air all envelopes are treated alike (spec 18.5).
/// この端末にとっての封筒の種類。他の端末には見せない。受け渡しでは、全ての封筒を同じに扱う。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Holder {
    /// Carried for others. 他人のために運んでいる。
    Relayed = 0,
    /// Its tag is one of our contacts'. tag が自分の連絡先のもの。
    Ours = 1,
    /// Made on this device. この端末で作った。
    Sent = 2,
}

impl Holder {
    /// What an envelope from outside is: for a contact of ours, or carried.
    /// 外から来た封筒の種類。自分の連絡先宛てか、運ぶだけか。
    pub(crate) fn of(envelope: &Envelope, owns: &dyn Fn(&[u8]) -> bool) -> Self {
        if owns(envelope.tag()) {
            return Self::Ours;
        }

        Self::Relayed
    }
}

/// Whether a sent envelope has left the device. 送った封筒が、端末を出たか。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Handed {
    /// No other device has it yet. まだ、どの端末にも渡していない。
    NotYet = 0,
    /// Given to at least one device. 少なくとも 1 台に渡した。
    Once = 1,
}

/// An envelope with what this device remembers about it; the form in which
/// the caller stores it (sealed, spec 18.5).
/// 封筒と、この端末が覚えていること。呼び出し側は、この形で（暗号化して）保存する。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kept {
    /// The envelope's id. 封筒の番号。
    pub id: EnvId,
    /// The envelope, as it came. 封筒。受け取ったままの形。
    pub envelope: Envelope,
    /// What it is to this device. この端末にとっての種類。
    pub holder: Holder,
    /// When it came in. 受け取った時刻。
    pub came: u64,
    /// From when it is offered to others. 他の端末に渡し始める時刻。
    pub release: u64,
    /// Whether it has left the device. 端末を出たか。
    pub handed: Handed,
}

// came(8) || release(8) || holder(1) || handed(1) || envelope
const KEPT_HEAD_LEN: usize = 18;
const RELEASE_OFFSET: usize = 8;
const HOLDER_OFFSET: usize = 16;
const HANDED_OFFSET: usize = 17;

impl Kept {
    /// The bytes to store. 保存するバイト列。
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(KEPT_HEAD_LEN + ENVELOPE_LEN);
        bytes.extend_from_slice(&self.came.to_be_bytes());
        bytes.extend_from_slice(&self.release.to_be_bytes());
        bytes.push(self.holder as u8);
        bytes.push(self.handed as u8);
        bytes.extend_from_slice(self.envelope.bytes());

        bytes
    }

    /// Reads stored bytes. 保存したバイト列を読む。
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Error> {
        let (head, rest) = bytes
            .split_first_chunk::<KEPT_HEAD_LEN>()
            .ok_or(Error::Malformed)?;
        let envelope = Envelope::from_bytes(rest)?;
        let number = |from: usize| {
            let mut eight = [0u8; 8];
            eight.copy_from_slice(&head[from..from + 8]);
            u64::from_be_bytes(eight)
        };
        let holder = match head[HOLDER_OFFSET] {
            0 => Holder::Relayed,
            1 => Holder::Ours,
            2 => Holder::Sent,
            _ => return Err(Error::Malformed),
        };
        let handed = match head[HANDED_OFFSET] {
            0 => Handed::NotYet,
            1 => Handed::Once,
            _ => return Err(Error::Malformed),
        };

        Ok(Self {
            id: envelope.id(),
            envelope,
            holder,
            came: number(0),
            release: number(RELEASE_OFFSET),
            handed,
        })
    }
}

/// What became of an envelope another device gave. 他の端末から渡された封筒が、どうなったか。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Taken {
    /// Stored; `dropped` made room for it. 保存した。`dropped` は、場所を空けるために消したもの。
    New {
        /// The stored envelope. 保存した封筒。
        kept: Box<Kept>,
        /// Envelopes removed to stay within the limit. 上限を守るために消した封筒。
        dropped: Vec<EnvId>,
    },
    /// Already held. 既に持っている。
    Known,
    /// The device gave too many in a short time (spec 18.5). 短時間に、渡された数が多すぎる。
    Refused,
}

/// Numbers for the status screen. 状態の画面に出す数。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Counts {
    /// Envelopes held. 持っている封筒。
    pub held: u32,
    /// Of those, addressed to our contacts. そのうち、自分の連絡先宛て。
    pub ours: u32,
    /// Of those, made here. そのうち、この端末で作ったもの。
    pub sent: u32,
    /// The most a device holds. 持てる上限。
    pub capacity: u32,
}

/// The envelopes a device carries (spec 18.5). Kept in memory; every change
/// is returned so the caller can store it.
/// 端末が運ぶ封筒。メモリー上に置く。変更は全て返すので、呼び出し側が保存する。
#[derive(Default)]
pub struct Pouch {
    // Ordered by id, so lists say nothing about age or origin.
    // 番号の順に並べる。一覧からは、古さも出どころも分からない。
    entries: BTreeMap<EnvId, Kept>,
    takes: HashMap<String, VecDeque<u64>>,
    met: HashMap<String, u64>,
}

impl Pouch {
    /// A pouch with what was stored before. 以前に保存したものを入れた状態で作る。
    pub fn restore(kept: Vec<Kept>) -> Self {
        Self {
            entries: kept.into_iter().map(|one| (one.id, one)).collect(),
            ..Self::default()
        }
    }

    /// A random wait before a new envelope is offered, so that its first
    /// appearance says less about who wrote it (spec 18.5).
    /// 新しい封筒を渡し始めるまでの、乱数の待ち時間。最初に現れた時刻から書いた人を
    /// 推測しにくくする。
    pub fn release_delay() -> Result<u64, Error> {
        let mut byte = [0u8; 1];
        sc_crypto::fill(&mut byte).map_err(|_| Error::Random)?;

        Ok(u64::from(byte[0]) % (RELEASE_DELAY_MAX_SECS + 1))
    }

    /// Adds an envelope made on this device. この端末で作った封筒を足す。
    pub fn add_sent(&mut self, envelope: Envelope, now: u64, delay: u64) -> (Kept, Vec<EnvId>) {
        let kept = Kept {
            id: envelope.id(),
            envelope,
            holder: Holder::Sent,
            came: now,
            release: now + delay,
            handed: Handed::NotYet,
        };
        self.entries.insert(kept.id, kept.clone());

        (kept, self.shed())
    }

    /// Takes an envelope from `peer`. `holder` says whether its tag is one of
    /// our contacts'.
    /// `peer` から封筒を受け取る。`holder` は、tag が自分の連絡先のものかどうか。
    pub fn take(&mut self, peer: &str, envelope: &Envelope, holder: Holder, now: u64) -> Taken {
        let id = envelope.id();
        if self.entries.contains_key(&id) {
            return Taken::Known;
        }

        let recent = self.takes.entry(peer.to_owned()).or_default();
        while recent
            .front()
            .is_some_and(|&at| at + TAKE_WINDOW_SECS <= now)
        {
            recent.pop_front();
        }
        if recent.len() >= TAKE_MAX {
            return Taken::Refused;
        }
        recent.push_back(now);

        let kept = Kept {
            id,
            envelope: envelope.clone(),
            holder,
            came: now,
            release: now,
            handed: Handed::NotYet,
        };
        self.entries.insert(id, kept.clone());

        Taken::New {
            kept: Box::new(kept),
            dropped: self.shed(),
        }
    }

    // Over the limit, the oldest go first, whatever they are to this device.
    // Sparing our own would show which they are to a device that floods
    // this one and then reads the list (spec 18.6). One made here that no
    // device took yet is not lost: the caller makes it anew.
    // 上限を超えたら、古いものから消す。この端末にとっての種類では区別しない。自分のものを
    // 残すと、大量に送り付けてから一覧を読む端末に、どれが自分のものかが分かる。この端末で
    // 作り、まだどの端末にも渡っていないものは、失われない。呼び出し側が作り直す。
    fn shed(&mut self) -> Vec<EnvId> {
        let mut dropped = Vec::new();
        while self.entries.len() > POUCH_MAX {
            let oldest = self.entries.values().min_by_key(|kept| kept.came);
            let Some(id) = oldest.map(|kept| kept.id) else {
                break;
            };
            self.entries.remove(&id);
            dropped.push(id);
        }

        dropped
    }

    /// Puts back a stored envelope, unless it is held already.
    /// 保存してあった封筒を戻す。既に持っていれば、何もしない。
    pub fn put_back(&mut self, kept: Kept) {
        self.entries.entry(kept.id).or_insert(kept);
    }

    /// Marks a carried envelope as one for our contacts, when its tag turns
    /// out to be theirs; returns it changed.
    /// 運んでいた封筒の tag が自分の連絡先のものと分かったら、その印を付け、変えたものを返す。
    pub fn claim(&mut self, id: &EnvId) -> Option<Kept> {
        let kept = self.entries.get_mut(id)?;
        if kept.holder != Holder::Relayed {
            return None;
        }
        kept.holder = Holder::Ours;

        Some(kept.clone())
    }

    /// Removes what has been carried long enough; returns the ids.
    /// 十分な時間運んだものを消し、番号を返す。
    pub fn expire(&mut self, now: u64) -> Vec<EnvId> {
        let old: Vec<EnvId> = self
            .entries
            .values()
            .filter(|kept| kept.came + HOLD_SECS <= now)
            .map(|kept| kept.id)
            .collect();
        for id in &old {
            self.entries.remove(id);
        }

        old
    }

    /// Ids of the envelopes offered to another device now, in id order.
    /// 今、他の端末に渡せる封筒の番号。番号の順。
    pub fn offered(&self, now: u64) -> Vec<EnvId> {
        self.entries
            .values()
            .filter(|kept| kept.release <= now)
            .map(|kept| kept.id)
            .collect()
    }

    /// One held envelope. 持っている封筒 1 通。
    pub fn get(&self, id: &EnvId) -> Option<&Kept> {
        self.entries.get(id)
    }

    /// Every held envelope, in id order. 持っている封筒の全て。番号の順。
    pub fn all(&self) -> impl Iterator<Item = &Kept> {
        self.entries.values()
    }

    /// Notes that an envelope went to another device. Returns it when this
    /// was the first time for one made here, so the caller can store that.
    /// 封筒が他の端末に渡ったことを記録する。この端末で作ったものが初めて出たときは、
    /// 保存できるよう、その封筒を返す。
    pub fn note_handed(&mut self, id: &EnvId) -> Option<Kept> {
        let kept = self.entries.get_mut(id)?;
        let first = kept.holder == Holder::Sent && kept.handed == Handed::NotYet;
        if !first {
            return None;
        }
        kept.handed = Handed::Once;

        Some(kept.clone())
    }

    /// Whether enough time has passed since `peer` was last met (spec 18.5).
    /// `peer` と前に会ってから、十分な時間が過ぎたか。
    pub fn may_meet(&self, peer: &str, now: u64) -> bool {
        self.met
            .get(peer)
            .is_none_or(|&at| at + MEET_GAP_SECS <= now)
    }

    /// Notes a meeting with `peer`. `peer` と会ったことを記録する。
    pub fn note_met(&mut self, peer: &str, now: u64) {
        // Addresses change; old ones are of no use. アドレスは変わる。古いものは要らない。
        self.met.retain(|_, at| *at + TAKE_WINDOW_SECS > now);
        self.takes
            .retain(|_, times| times.back().is_some_and(|&at| at + TAKE_WINDOW_SECS > now));
        self.met.insert(peer.to_owned(), now);
    }

    /// Numbers for the status screen. 状態の画面に出す数。
    pub fn counts(&self) -> Counts {
        let of = |holder: Holder| {
            self.entries
                .values()
                .filter(|kept| kept.holder == holder)
                .count() as u32
        };

        Counts {
            held: self.entries.len() as u32,
            ours: of(Holder::Ours),
            sent: of(Holder::Sent),
            capacity: POUCH_MAX as u32,
        }
    }
}
