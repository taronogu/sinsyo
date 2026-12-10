//! A long message is deposited as several blobs. Each one says which message
//! it belongs to and where, so the receiver can put the message together even
//! when a deposit broke off and was repeated.
//! 長いメッセージは複数の塊で預ける。塊ごとに「どのメッセージの何番目か」を入れ、預け入れが
//! 途中で切れてやり直されても、受け手が組み立てられるようにする。
//!
//! ```text
//!  blob body:  tag(8) | index(2) | bytes ...
//!
//!  box:  m1/0  m1/0  m1/1  m1/2(end)  m2/0      m1 is whole twice over: joined
//!        ────  ────  ────  ─────────  ────      once, all four deleted.
//!                                               m2 waits for its end.
//!
//!  small blobs of one message:  parts 1 2 3 4 5 6 7 8
//!                               blobs 1 2 4 4 8 8 8 8   the rest are fillers
//! ```

use std::collections::BTreeMap;

use sc_crypto::Secret;
use sc_proto::{BODY_MAX, BlockSize, DEPOSIT_INDEX_LEN, FrameKind, MSG_TAG_LEN};

use crate::{BoxDirection, Error, seal_blob};

const INDEX_LEN: usize = DEPOSIT_INDEX_LEN;
const HEADER_LEN: usize = MSG_TAG_LEN + INDEX_LEN;
const CHUNK_MAX: usize = BODY_MAX - HEADER_LEN;
// A longer message goes into one large blob: a long text or an introduction
// still fits the small ones, a voice message or a picture does not.
// これより長いメッセージは、大きい塊 1 つに入れる。長い文や紹介は小さい塊に収まり、音声や
// 画像は収まらない。
const SMALL_BLOBS_MAX: usize = 8;

/// What a box held, after sorting its parts. 箱の中身を整理した結果。
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Joined {
    /// Whole encrypted messages, in the order they were started.
    /// そろった暗号化メッセージ。預け始めた順。
    pub messages: Vec<Vec<u8>>,
    /// Blob numbers the mailbox may delete: whole messages and unusable parts.
    /// 預かり役が消してよい塊の番号。そろったメッセージの部分と、使えない部分。
    pub done: Vec<u64>,
}

#[derive(Default)]
struct Pieces<'a> {
    by_index: BTreeMap<u16, &'a [u8]>,
    last: Option<u16>,
    seqs: Vec<u64>,
}

impl Pieces<'_> {
    fn whole(&self) -> Option<Vec<u8>> {
        let last = self.last?;
        let mut bytes = Vec::new();
        for index in 0..=last {
            bytes.extend_from_slice(self.by_index.get(&index)?);
        }

        Some(bytes)
    }
}

/// Seals an encrypted message into the blobs to deposit.
/// 暗号化したメッセージを、預け入れる塊に包む。
pub fn seal_message(
    crs: &Secret,
    direction: BoxDirection,
    ciphertext: &[u8],
) -> Result<Vec<Vec<u8>>, Error> {
    let tag = sc_proto::message_tag(ciphertext);
    if ciphertext.len() > SMALL_BLOBS_MAX * CHUNK_MAX {
        return seal_large(crs, direction, &tag, ciphertext);
    }

    let mut chunks: Vec<&[u8]> = ciphertext.chunks(CHUNK_MAX).collect();
    if chunks.is_empty() {
        chunks.push(&[]);
    }
    let last = u16::try_from(chunks.len() - 1).map_err(|_| Error::Malformed)?;

    let mut blobs = Vec::new();
    for (index, chunk) in (0..=last).zip(chunks) {
        let kind = match index == last {
            true => FrameKind::MessageEnd,
            false => FrameKind::MessagePart,
        };
        let body = [&tag[..], &index.to_be_bytes(), chunk].concat();
        blobs.push(seal_blob(crs, direction, kind, &body, BlockSize::Text)?);
    }
    // The number of blobs tells the mailbox how long a text is and what
    // kind a control message is: fillers round it up to 1, 2, 4 or 8. A
    // filler is sealed like a part, and the receiver deletes it.
    // 塊の数から、文の長さや制御メッセージの種類が預かり役に分かる。詰め物を足して、
    // 1、2、4、8 のどれかに切り上げる。詰め物は部分と同じように包み、受け手が消す。
    for _ in blobs.len()..blobs.len().next_power_of_two() {
        let filler = seal_blob(crs, direction, FrameKind::Padding, &[], BlockSize::Text)?;
        blobs.push(filler);
    }

    Ok(blobs)
}

/// One blob of the smallest large size that holds the whole message.
/// メッセージ全体が入る、いちばん小さい「大きい塊」1 つ。
fn seal_large(
    crs: &Secret,
    direction: BoxDirection,
    tag: &[u8; MSG_TAG_LEN],
    ciphertext: &[u8],
) -> Result<Vec<Vec<u8>>, Error> {
    let needed = HEADER_LEN + ciphertext.len();
    let size = [BlockSize::Voice, BlockSize::Image]
        .into_iter()
        .find(|size| needed <= size.body_max())
        .ok_or(Error::Malformed)?;
    let body = [&tag[..], &0u16.to_be_bytes(), ciphertext].concat();

    Ok(vec![seal_blob(
        crs,
        direction,
        FrameKind::MessageEnd,
        &body,
        size,
    )?])
}

/// Sorts the opened blobs of one box, given as (number, kind, body), into
/// whole messages. Parts of a message that is not whole yet are left at the
/// mailbox: the sender will deposit the rest. Fillers are to be deleted.
/// 箱 1 つの開いた塊（番号、種類、本体）を、そろったメッセージに整理する。まだそろわない
/// メッセージの部分は預かり役に残す。残りは送り手が預け直す。詰め物は消させる。
pub fn join_parts(parts: &[(u64, FrameKind, Vec<u8>)]) -> Joined {
    let mut joined = Joined::default();
    let mut order: Vec<&[u8]> = Vec::new();
    let mut by_tag: BTreeMap<&[u8], Pieces<'_>> = BTreeMap::new();

    for (seq, kind, body) in parts {
        if *kind == FrameKind::Padding {
            joined.done.push(*seq);
            continue;
        }
        let Some((tag, rest)) = body.split_at_checked(MSG_TAG_LEN) else {
            joined.done.push(*seq);
            continue;
        };
        let Some((index, bytes)) = rest.split_first_chunk::<INDEX_LEN>() else {
            joined.done.push(*seq);
            continue;
        };

        let index = u16::from_be_bytes(*index);
        if !by_tag.contains_key(tag) {
            order.push(tag);
        }
        let pieces = by_tag.entry(tag).or_default();
        pieces.by_index.insert(index, bytes);
        pieces.seqs.push(*seq);
        if *kind == FrameKind::MessageEnd {
            pieces.last = Some(index);
        }
    }

    for tag in order {
        let pieces = &by_tag[tag];
        let Some(message) = pieces.whole() else {
            continue;
        };
        joined.messages.push(message);
        joined.done.extend(&pieces.seqs);
    }

    joined
}
