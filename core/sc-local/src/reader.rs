use std::collections::{HashMap, HashSet};
use std::hash::Hash;

use sc_crypto::Secret;

use crate::envelope::{EnvId, Envelope, NAME_LEN, Part, Way, epoch_hour, open_part, tag_for};
use crate::{ENV_TAG_LEN, POUCH_MAX, TAG_HOURS_AHEAD, TAG_HOURS_BACK};

// Unfinished messages kept per contact. 連絡先ごとに持つ、未完成のメッセージの数。
const PARTIAL_MAX: usize = 32;
// Ids of envelopes already read; cleared when it grows past this.
// 読み終えた封筒の番号。これを超えたら消す。
const READ_MAX: usize = 4 * POUCH_MAX;

/// A whole encrypted message (spec 8) from a contact. 連絡先からの、暗号化したメッセージの全体。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Whole<C> {
    /// The contact whose tag the envelopes had. 封筒の tag の持ち主である連絡先。
    pub contact: C,
    /// The message, still encrypted by the ratchet. メッセージ。ラチェットで暗号化されたまま。
    pub message: Vec<u8>,
}

struct Peer {
    crs: Secret,
    incoming: Way,
}

struct Partial {
    parts: Vec<Option<Vec<u8>>>,
    // Order of arrival, to drop the oldest. 届いた順。古いものから捨てるために使う。
    seq: u64,
}

/// Finds the envelopes addressed to our contacts and joins their parts
/// (spec 18.4). `C` names a contact.
/// 自分の連絡先宛ての封筒を見つけ、部分をつなぐ。`C` は連絡先を表す。
pub struct Reader<C> {
    peers: HashMap<C, Peer>,
    tags: HashMap<[u8; ENV_TAG_LEN], C>,
    hour: u64,
    partial: HashMap<(C, [u8; NAME_LEN]), Partial>,
    read: HashSet<EnvId>,
    seq: u64,
}

impl<C: Copy + Eq + Hash> Default for Reader<C> {
    fn default() -> Self {
        Self {
            peers: HashMap::new(),
            tags: HashMap::new(),
            hour: 0,
            partial: HashMap::new(),
            read: HashSet::new(),
            seq: 0,
        }
    }
}

impl<C: Copy + Eq + Hash> Reader<C> {
    /// Replaces the contacts; `incoming` is the way their messages travel.
    /// 連絡先を置き換える。`incoming` は、相手からのメッセージの向き。
    pub fn set_contacts(&mut self, contacts: Vec<(C, Secret, Way)>, now: u64) {
        self.peers = contacts
            .into_iter()
            .map(|(contact, crs, incoming)| (contact, Peer { crs, incoming }))
            .collect();
        self.partial
            .retain(|(contact, _), _| self.peers.contains_key(contact));
        self.rebuild(epoch_hour(now));
    }

    /// Works the tags out again when the hour has changed. 時間が変わっていたら、tag を計算し直す。
    pub fn refresh(&mut self, now: u64) {
        let hour = epoch_hour(now);
        if hour != self.hour {
            self.rebuild(hour);
        }
    }

    // Tags from 26 hours back to 2 hours ahead: an envelope is carried for
    // 24 hours, and clocks differ (spec 18.4).
    // 26 時間前から 2 時間先までの tag。封筒は 24 時間運ばれ、時計はずれる。
    fn rebuild(&mut self, hour: u64) {
        self.hour = hour;
        self.tags.clear();
        let first = hour.saturating_sub(TAG_HOURS_BACK);
        for (contact, peer) in &self.peers {
            for at in first..=hour + TAG_HOURS_AHEAD {
                self.tags
                    .insert(tag_for(&peer.crs, peer.incoming, at), *contact);
            }
        }
    }

    /// Whether a tag is one of our contacts'. tag が自分の連絡先のものか。
    pub fn owns(&self, tag: &[u8]) -> bool {
        <[u8; ENV_TAG_LEN]>::try_from(tag).is_ok_and(|tag| self.tags.contains_key(&tag))
    }

    /// Reads one envelope; returns a message when this was its last missing
    /// part. Envelopes of others, forgeries and repeats give `None`.
    /// 封筒を 1 通読む。足りなかった最後の部分なら、メッセージを返す。他人の封筒、偽物、
    /// 重複は `None`。
    pub fn read(&mut self, envelope: &Envelope) -> Option<Whole<C>> {
        let tag: [u8; ENV_TAG_LEN] = envelope.tag().try_into().ok()?;
        let contact = *self.tags.get(&tag)?;
        let id = envelope.id();
        if self.read.contains(&id) {
            return None;
        }

        let peer = self.peers.get(&contact)?;
        let part = open_part(&peer.crs, peer.incoming, envelope)?;
        // Remembered only once a contact's key opened it: forgeries under
        // the tag would otherwise push the real ones out.
        // 連絡先の鍵で開けたものだけを覚える。そうしないと、tag を付けた偽物が本物を押し出す。
        if self.read.len() >= READ_MAX {
            self.read.clear();
        }
        self.read.insert(id);

        self.join(contact, part)
    }

    /// Forgets which envelopes were read: a message that came out of them
    /// could not be stored, and must come out again.
    /// どの封筒を読んだかを忘れる。封筒から出たメッセージを保存できなかったので、もう一度
    /// 出せるようにする。
    pub fn forget_read(&mut self) {
        self.read.clear();
    }

    fn join(&mut self, contact: C, part: Part) -> Option<Whole<C>> {
        let key = (contact, part.name);
        let count = usize::from(part.count);
        self.seq += 1;
        let seq = self.seq;
        let partial = self.partial.entry(key).or_insert_with(|| Partial {
            parts: vec![None; count],
            seq,
        });
        // Parts that disagree on the count belong to no message. 部分の数が食い違うものは、捨てる。
        if partial.parts.len() != count {
            self.partial.remove(&key);
            return None;
        }
        partial.parts[usize::from(part.index)] = Some(part.chunk);
        if partial.parts.iter().any(Option::is_none) {
            self.trim(contact);
            return None;
        }

        let message = self
            .partial
            .remove(&key)?
            .parts
            .into_iter()
            .flatten()
            .flatten()
            .collect::<Vec<u8>>();
        // The name is the start of the message's hash: parts of different
        // messages cannot be mixed.
        // 名前はメッセージのハッシュの先頭。別のメッセージの部分は混ざらない。
        let digest = sc_crypto::sha256(&[&message]);
        if digest[..NAME_LEN] != part.name {
            return None;
        }

        Some(Whole { contact, message })
    }

    // A contact cannot fill the memory with messages that never complete.
    // 連絡先が、完成しないメッセージでメモリーを埋めることはできない。
    fn trim(&mut self, contact: C) {
        let mine = |key: &(C, [u8; NAME_LEN])| key.0 == contact;
        if self.partial.keys().filter(|key| mine(key)).count() <= PARTIAL_MAX {
            return;
        }
        let oldest = self
            .partial
            .iter()
            .filter(|(key, _)| mine(key))
            .min_by_key(|(_, partial)| partial.seq)
            .map(|(key, _)| *key);
        if let Some(key) = oldest {
            self.partial.remove(&key);
        }
    }
}
