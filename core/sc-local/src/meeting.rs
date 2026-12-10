use std::collections::HashSet;

use crate::envelope::{EnvId, Envelope};
use crate::pouch::{Holder, Kept, Pouch, Taken};
use crate::{ENV_ID_LEN, ENVELOPE_LEN, Error, POUCH_MAX, TAKE_MAX};

const VERSION: u8 = 1;
// version(1) || kind(1)
const HEAD_LEN: usize = 2;
const KIND_HAVE: u8 = 1;
const KIND_ENVELOPE: u8 = 2;
const KIND_DONE: u8 = 3;

/// What one packet from the other device led to. 相手の端末からの 1 個の包みで起きたこと。
#[derive(Debug, Default)]
pub struct Step {
    /// Packets to send, in order. 送る包み。この順に送る。
    pub send: Vec<Vec<u8>>,
    /// Envelopes newly stored. 新しく保存した封筒。
    pub stored: Vec<Kept>,
    /// Envelopes removed to stay within the limit. 上限を守るために消した封筒。
    pub dropped: Vec<EnvId>,
    /// Our own envelopes that left the device for the first time.
    /// 初めて端末を出た、自分の封筒。
    pub handed: Vec<Kept>,
    /// Both sides are done: disconnect. 双方が終えた。切断する。
    pub finished: bool,
}

/// One meeting of two devices (spec 18.5). Both run the same steps; neither
/// leads.
///
/// ```text
///  HAVE(ids) ─▶        ◀─ HAVE(ids)
///  ENVELOPE × n ─▶     ◀─ ENVELOPE × m     what the other side lacks
///  DONE ─▶             ◀─ DONE
/// ```
/// 2 台の出会い 1 回。双方が同じ手順を行い、主従はない。
pub struct Meeting {
    peer: String,
    we_done: bool,
    peer_done: bool,
}

fn packet(kind: u8, body: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(HEAD_LEN + body.len());
    bytes.push(VERSION);
    bytes.push(kind);
    bytes.extend_from_slice(body);

    bytes
}

impl Meeting {
    /// Starts a meeting with the device at `peer`; the packet is sent first.
    /// `peer` の端末との出会いを始める。返した包みを最初に送る。
    pub fn open(pouch: &mut Pouch, peer: &str, now: u64) -> (Self, Vec<u8>) {
        pouch.note_met(peer, now);
        let ids = pouch.offered(now).concat();
        let meeting = Self {
            peer: peer.to_owned(),
            we_done: false,
            peer_done: false,
        };

        (meeting, packet(KIND_HAVE, &ids))
    }

    /// Handles a packet. `owns` tells whether a tag is one of our contacts'.
    /// 包みを処理する。`owns` は、tag が自分の連絡先のものかを答える。
    pub fn receive(
        &mut self,
        pouch: &mut Pouch,
        owns: &dyn Fn(&[u8]) -> bool,
        bytes: &[u8],
        now: u64,
    ) -> Result<Step, Error> {
        let (head, body) = bytes
            .split_first_chunk::<HEAD_LEN>()
            .ok_or(Error::Malformed)?;
        if head[0] > VERSION {
            return Err(Error::Newer);
        }

        let mut step = match head[1] {
            KIND_HAVE => self.give(pouch, body, now)?,
            KIND_ENVELOPE => self.take(pouch, owns, body, now)?,
            KIND_DONE => {
                self.peer_done = true;
                Step::default()
            }
            _ => return Err(Error::Malformed),
        };
        step.finished = self.we_done && self.peer_done;

        Ok(step)
    }

    // The other side told what it has: send what it lacks, then DONE.
    // 相手が持っているものを知らせてきた。相手にないものを送り、DONE を送る。
    fn give(&mut self, pouch: &mut Pouch, body: &[u8], now: u64) -> Result<Step, Error> {
        let well_formed =
            body.len().is_multiple_of(ENV_ID_LEN) && body.len() <= POUCH_MAX * ENV_ID_LEN;
        if !well_formed || self.we_done {
            return Err(Error::Malformed);
        }
        let theirs: HashSet<&[u8]> = body.chunks(ENV_ID_LEN).collect();

        let mut step = Step::default();
        // In id order, at most what the other side accepts from one device.
        // 番号の順に、相手が 1 台から受け取る上限まで。
        let lacking = pouch
            .offered(now)
            .into_iter()
            .filter(|id| !theirs.contains(id.as_slice()))
            .take(TAKE_MAX);
        for id in lacking {
            let Some(kept) = pouch.get(&id) else {
                continue;
            };
            step.send.push(packet(KIND_ENVELOPE, kept.envelope.bytes()));
            step.handed.extend(pouch.note_handed(&id));
        }
        step.send.push(packet(KIND_DONE, &[]));
        self.we_done = true;

        Ok(step)
    }

    fn take(
        &mut self,
        pouch: &mut Pouch,
        owns: &dyn Fn(&[u8]) -> bool,
        body: &[u8],
        now: u64,
    ) -> Result<Step, Error> {
        if body.len() != ENVELOPE_LEN || self.peer_done {
            return Err(Error::Malformed);
        }
        let envelope = Envelope::from_bytes(body)?;
        let holder = Holder::of(&envelope, owns);

        let mut step = Step::default();
        // One over the limit is dropped without a word (spec 18.5).
        // 上限を超えた分は、何も返さずに捨てる。
        if let Taken::New { kept, dropped } = pouch.take(&self.peer, &envelope, holder, now) {
            step.stored.push(*kept);
            step.dropped = dropped;
        }

        Ok(step)
    }
}
