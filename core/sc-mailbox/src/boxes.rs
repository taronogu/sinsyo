use sc_crypto::{KEY_LEN, Label, Secret};
use sc_proto::{BlockSize, Direction, FrameKind};

use crate::Error;

/// Box number size. box_id の長さ。
pub const BOX_ID_LEN: usize = KEY_LEN;
/// Box numbers change once per UTC day (spec 6.3). box_id は UTC の 1 日ごとに変わる。
pub const EPOCH_SECS: u64 = 86_400;

/// Which way the messages in a box travel (spec 6.3). 箱の中のメッセージの向き。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoxDirection {
    /// From A to B. A から B へ。
    AToB = 1,
    /// From B to A. B から A へ。
    BToA = 2,
}

/// The day number of a trusted time. 信頼できる時刻の日の番号。
pub fn epoch_of(now: u64) -> u32 {
    (now / EPOCH_SECS) as u32
}

/// `box_id = HKDF(CRS, "SC1 box" || direction || epoch || mailbox onion)`.
/// The mailbox sees only this number, which changes daily and tells nothing
/// about the pair. It differs at every mailbox: two mailboxes that compare
/// their lists find nothing in common.
/// 預かり役に見えるのはこの番号だけ。日ごとに変わり、誰と誰の箱かは分からない。預かり役ごとに
/// 違う番号になるので、預かり役 2 台が一覧を突き合わせても、共通のものはない。
pub fn box_id(
    crs: &Secret,
    direction: BoxDirection,
    epoch: u32,
    mailbox: &str,
) -> [u8; BOX_ID_LEN] {
    *sc_crypto::derive(
        crs.bytes(),
        Label::MailBox,
        &[&[direction as u8], &epoch.to_be_bytes(), mailbox.as_bytes()],
    )
    .bytes()
}

/// Wraps one part of an encrypted message into a blob of a fixed size, so
/// the mailbox cannot tell a short message from a long one of its kind.
/// 暗号化したメッセージの一部を固定長の塊に包む。預かり役には、同じ種類の中での長さの違いが
/// 分からない。
pub fn seal_blob(
    crs: &Secret,
    direction: BoxDirection,
    kind: FrameKind,
    part: &[u8],
    size: BlockSize,
) -> Result<Vec<u8>, Error> {
    sc_proto::seal_block(&blob_key(crs), frame_direction(direction), kind, part, size)
        .map_err(|_| Error::Random)
}

/// Reverses [`seal_blob`]. `seal_blob` の逆。
pub fn open_blob(
    crs: &Secret,
    direction: BoxDirection,
    blob: &[u8],
) -> Result<(FrameKind, Vec<u8>), Error> {
    sc_proto::open_frame(&blob_key(crs), frame_direction(direction), blob).map_err(|_| Error::Blob)
}

fn blob_key(crs: &Secret) -> Secret {
    sc_crypto::derive(crs.bytes(), Label::MailBlob, &[])
}

fn frame_direction(direction: BoxDirection) -> Direction {
    match direction {
        BoxDirection::AToB => Direction::ToResponder,
        BoxDirection::BToA => Direction::ToInitiator,
    }
}
