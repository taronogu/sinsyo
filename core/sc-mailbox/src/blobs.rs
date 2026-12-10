//! Where a mailbox keeps the blobs themselves. Its state holds only their
//! numbers, times and sizes, so that a change to the state never rewrites a
//! blob.
//! 預かり役が、塊そのものを置く場所。状態には番号、時刻、大きさだけを持つ。状態を書き直しても、
//! 塊は書き直さない。
//!
//! ```text
//!  PUT ─▶ state: box ─▶ (seq, stored_at, len)      small, rewritten on every change
//!     └─▶ Blobs: seq ─▶ bytes                      written once, deleted on ACK or expiry
//! ```

use std::collections::BTreeMap;

use minicbor::{Decode, Encode};
use sc_proto::BlockSize;

use crate::Error;

/// Blobs are kept for 7 days (spec 6.4). 塊の保存期間は 7 日。
pub const BLOB_TTL_SECS: u64 = 7 * 86_400;
/// Capacity of one box (spec 6.4, provisional). 箱 1 つの容量（暫定）。
pub const BOX_QUOTA_BYTES: usize = 16 * 1024 * 1024;
/// A personal mailbox keeps at most this much in all its boxes together
/// (spec 6.4): its disk is the owner's own.
/// 自分用の預かり役が、全ての箱を合わせて保管する上限（仕様 6.4）。ディスクは持ち主のもの。
pub const MAILBOX_QUOTA_BYTES: usize = 2 * 1024 * 1024 * 1024;
// A blob has one of the sizes of spec 7.5, so its size says only which kind
// of message it is part of.
// 塊は、仕様 7.5 の大きさのどれか。大きさから分かるのは、メッセージの種類だけ。
const BLOB_SIZES: [BlockSize; 3] = [BlockSize::Text, BlockSize::Voice, BlockSize::Image];

/// Keeps blobs by number. The mailbox app stores them in files; tests keep
/// them in memory.
/// 塊を番号で保管する。預かり専用アプリはファイルに、試験はメモリーに置く。
pub trait Blobs {
    /// Keeps `blob` under `seq`. `blob` を `seq` の名で保管する。
    fn put(&mut self, seq: u64, blob: &[u8]) -> Result<(), Error>;

    /// The blob kept under `seq`. `seq` の名で保管した塊。
    fn get(&self, seq: u64) -> Option<Vec<u8>>;

    /// Forgets the blob kept under `seq`. `seq` の名で保管した塊を捨てる。
    fn delete(&mut self, seq: u64);
}

/// Blobs in memory. メモリー上の保管場所。
#[derive(Default)]
pub struct MemBlobs(BTreeMap<u64, Vec<u8>>);

impl Blobs for MemBlobs {
    fn put(&mut self, seq: u64, blob: &[u8]) -> Result<(), Error> {
        self.0.insert(seq, blob.to_vec());

        Ok(())
    }

    fn get(&self, seq: u64) -> Option<Vec<u8>> {
        self.0.get(&seq).cloned()
    }

    fn delete(&mut self, seq: u64) {
        self.0.remove(&seq);
    }
}

/// What the state remembers of one blob. 状態が塊 1 つについて覚えておくもの。
#[derive(Clone, Encode, Decode)]
#[cbor(map)]
pub(crate) struct Stored {
    #[n(1)]
    pub seq: u64,
    #[n(2)]
    pub stored_at: u64,
    #[n(3)]
    pub len: u32,
}

impl Stored {
    fn is_old(&self, now: u64) -> bool {
        now.saturating_sub(self.stored_at) >= BLOB_TTL_SECS
    }
}

/// One registered box. 登録された箱 1 つ。
#[derive(Clone, Default, Encode, Decode)]
#[cbor(map)]
pub(crate) struct Slot {
    #[n(1)]
    pub expires: u64,
    #[n(2)]
    pub blobs: Vec<Stored>,
}

impl Slot {
    pub(crate) fn used(&self) -> usize {
        self.blobs.iter().map(|stored| stored.len as usize).sum()
    }

    pub(crate) fn seqs(&self) -> Vec<u64> {
        self.blobs.iter().map(|stored| stored.seq).collect()
    }

    pub(crate) fn holds(&self, seq: u64) -> bool {
        self.blobs.iter().any(|stored| stored.seq == seq)
    }

    /// Notes a blob that was just kept. 保管したばかりの塊を書き留める。
    pub(crate) fn note(&mut self, seq: u64, now: u64, len: usize) {
        self.blobs.push(Stored {
            seq,
            stored_at: now,
            len: len as u32,
        });
    }

    /// Takes out the blobs older than 7 days and returns their numbers.
    /// 7 日を過ぎた塊を外し、その番号を返す。
    pub(crate) fn expire(&mut self, now: u64) -> Vec<u64> {
        self.take(|stored| stored.is_old(now))
    }

    /// True when [`Self::expire`] would take a blob out.
    /// `expire` が外す塊があれば真。
    pub(crate) fn has_old(&self, now: u64) -> bool {
        self.blobs.iter().any(|stored| stored.is_old(now))
    }

    /// Takes out the blobs named in `seqs` and returns the numbers found.
    /// `seqs` にある塊を外し、見つかった番号を返す。
    pub(crate) fn remove(&mut self, seqs: &[u64]) -> Vec<u64> {
        self.take(|stored| seqs.contains(&stored.seq))
    }

    fn take(&mut self, mut gone: impl FnMut(&Stored) -> bool) -> Vec<u64> {
        let taken: Vec<u64> = self
            .blobs
            .iter()
            .filter(|stored| gone(stored))
            .map(|stored| stored.seq)
            .collect();
        if !taken.is_empty() {
            self.blobs.retain(|stored| !taken.contains(&stored.seq));
        }

        taken
    }
}

/// True for the three blob sizes of spec 7.5. 仕様 7.5 の 3 通りの大きさなら真。
pub(crate) fn is_blob_size(len: usize) -> bool {
    BLOB_SIZES.iter().any(|size| size.bytes() == len)
}
