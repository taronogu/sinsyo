//! Deposits into boxes the mailbox does not know, held for a short while.
//! A new contact may deposit a moment before the owner has registered its
//! box, and the answer must not say so (spec 6.4): the blob waits here for
//! the registration instead of being lost.
//! 預かり役が知らない箱への預け入れを、短い間だけ持っておく。新しい連絡先は、持ち主が箱を
//! 登録する少し前に預けることがあり、応答でそれを知らせてはならない（仕様 6.4）。塊は失わず、
//! ここで登録を待たせる。
//!
//! ```text
//!  PUT(unknown box) ─▶ held in memory ── BOX_ADD(that box) within 10 min ─▶ into the box
//!                           └── older than 10 min, or over 1 MiB in all ─▶ dropped
//! ```

use std::collections::VecDeque;

use crate::wire::BoxId;

/// How long a deposit waits for its box to be registered.
/// 預け入れが、箱の登録を待つ時間。
pub const STRAY_HOLD_SECS: u64 = 600;
/// Bytes held for unknown boxes at most; the oldest go first. In memory
/// only: anyone can deposit, so it must stay small.
/// 知らない箱のために持つバイト数の上限。超えたら古いものから捨てる。メモリーにだけ持つ。
/// 誰でも預けられるので、小さく保つ。
pub const STRAYS_MAX_BYTES: usize = 1024 * 1024;

struct Stray {
    id: BoxId,
    blob: Vec<u8>,
    until: u64,
}

/// The deposits held for boxes not registered yet. まだ登録のない箱への預け入れ。
#[derive(Default)]
pub(crate) struct Strays {
    held: VecDeque<Stray>,
    bytes: usize,
}

impl Strays {
    /// Holds `blob` for box `id`. 箱 `id` 宛ての `blob` を持っておく。
    pub(crate) fn hold(&mut self, now: u64, id: BoxId, blob: &[u8]) {
        self.bytes += blob.len();
        self.held.push_back(Stray {
            id,
            blob: blob.to_vec(),
            until: now + STRAY_HOLD_SECS,
        });

        while self.bytes > STRAYS_MAX_BYTES {
            let Some(oldest) = self.held.pop_front() else {
                break;
            };
            self.bytes -= oldest.blob.len();
        }
    }

    /// Hands over what is held for box `id`, oldest first; what waited too
    /// long is dropped.
    /// 箱 `id` 宛てに持っているものを、古い順に渡す。待ちすぎたものは捨てる。
    pub(crate) fn claim(&mut self, now: u64, id: &BoxId) -> Vec<Vec<u8>> {
        let mut claimed = Vec::new();
        self.held.retain_mut(|stray| {
            if stray.until <= now {
                return false;
            }
            if stray.id != *id {
                return true;
            }
            claimed.push(std::mem::take(&mut stray.blob));
            false
        });
        self.bytes = self.held.iter().map(|stray| stray.blob.len()).sum();

        claimed
    }
}
