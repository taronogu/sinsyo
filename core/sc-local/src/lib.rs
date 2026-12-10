//! Local mode (spec 18, 19): devices that meet hand each other every
//! envelope they hold, so a message reaches its receiver through people who
//! cannot read it. This crate is the part without radio or disk.
//! ローカルモード（仕様 18、19）。出会った端末どうしが、持っている封筒を全て渡し合う。
//! メッセージは、中身を読めない人々の端末を経て届く。この部品は、電波と保存を含まない。
//!
//! ```text
//!  ciphertext ─▶ seal_parts ─▶ envelopes ─▶ Pouch ◀──▶ Meeting ◀──▶ other device
//!                                             │            (or a file, spec 19)
//!  ciphertext ◀── Reader ◀── envelopes with one of our tags
//! ```

mod envelope;
mod file;
mod meeting;
mod pouch;
mod reader;

pub use envelope::{EnvId, Envelope, Part, Way, epoch_hour, open_part, seal_parts, tag_for};
pub use file::{FileTaken, export_file, import_file};
pub use meeting::{Meeting, Step};
pub use pouch::{Counts, Handed, Holder, Kept, Pouch, Taken};
pub use reader::{Reader, Whole};

/// Bytes of one envelope (spec 18.4). 封筒 1 通の大きさ。
pub const ENVELOPE_LEN: usize = 1024;
/// Bytes of the tag in front. 先頭の tag の長さ。
pub const ENV_TAG_LEN: usize = 16;
/// Bytes of the sealed body. 暗号化した本体の長さ。
pub const BODY_LEN: usize = ENVELOPE_LEN - ENV_TAG_LEN;
/// Bytes of an envelope's id. 封筒の番号の長さ。
pub const ENV_ID_LEN: usize = 16;
/// How long an envelope is carried after it came in. 受け取ってから運ぶ時間。
pub const HOLD_SECS: u64 = 24 * 60 * 60;
/// Envelopes a device holds at most. 端末が持つ封筒の上限。
pub const POUCH_MAX: usize = 2000;
/// Envelopes taken from one device per window. 1 台から、一定時間に受け取る上限。
pub const TAKE_MAX: usize = 200;
/// The window of [`TAKE_MAX`]. `TAKE_MAX` を数える時間。
pub const TAKE_WINDOW_SECS: u64 = 10 * 60;
/// Wait before meeting the same address again. 同じアドレスの端末と、次に会うまでの間隔。
pub const MEET_GAP_SECS: u64 = 30;
/// A new envelope waits up to this long before it is offered.
/// 新しい封筒は、渡し始めるまで最長でこれだけ待つ。
pub const RELEASE_DELAY_MAX_SECS: u64 = 20;
/// Tags are worked out this many hours back. tag を計算する、過去の時間数。
pub const TAG_HOURS_BACK: u64 = 26;
/// Tags are worked out this many hours ahead. tag を計算する、未来の時間数。
pub const TAG_HOURS_AHEAD: u64 = 2;
/// Envelopes one message is cut into at most. 1 件のメッセージを分ける封筒の上限。
pub const PARTS_MAX: usize = 16;
/// The numbers of envelopes a message leaves in, fillers included: a voice
/// message of up to about 5 s takes 5, the longest (10 s) takes 9.
/// メッセージ 1 件が出ていくときの封筒の数（詰め物を含む）。約 5 秒までの音声は 5 通、
/// 最長（10 秒）は 9 通。
pub const PARTS_STEPS: [usize; 4] = [1, 5, 9, PARTS_MAX];
/// Bytes of a message one envelope carries. 封筒 1 通が運ぶ、メッセージのバイト数。
pub const CHUNK_MAX: usize =
    BODY_LEN - sc_crypto::NONCE_LEN - sc_crypto::TAG_LEN - envelope::PART_HEADER_LEN;
/// The longest message local mode carries. ローカルモードで運べる、最も長いメッセージ。
pub const MESSAGE_MAX: usize = CHUNK_MAX * PARTS_MAX;

/// Failures of local mode. ローカルモードの失敗。
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// The message does not fit in [`PARTS_MAX`] envelopes. メッセージが封筒の上限に収まらない。
    #[error("message too long for local mode")]
    TooLong,
    /// Bytes that are not what the format says. 形式に合わないバイト列。
    #[error("malformed data")]
    Malformed,
    /// Written by a newer version. 新しい版が書いたもの。
    #[error("newer version")]
    Newer,
    /// No random bytes from the OS. OS から乱数を得られない。
    #[error("no random bytes")]
    Random,
}
