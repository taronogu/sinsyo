//! Voice messages (spec 8.3.1): voice changer, Opus codec, packed format.
//!
//! ```text
//!                                        ┌─ 原音 ─────────────────────┐
//!  microphone ─▶ Recorder::push ─▶ resample                           ├─▶ Opus ─▶ packed
//!                                        └─ 男性 / 女性 / 機械:        │
//!                                           held, changed in finish ──┘
//!
//!  packed ─▶ decode ─▶ 8 kHz PCM for playback
//! ```
//!
//! Nothing is written to a file. The original voice is encoded as it
//! arrives. A changed voice stays in memory until [`Recorder::finish`],
//! because its new pitch depends on the whole message, and is wiped there
//! (spec 8.4). Memory that WORLD and libopus free is not wiped.
//! ファイルには何も書かない。原音は届いた順に符号化する。声を変えるときは、新しい
//! 高さがメッセージ全体で決まるので [`Recorder::finish`] までメモリに置き、そこで
//! 消す（仕様 8.4）。WORLD と libopus が解放したメモリは消去されない。

mod changer;
mod codec;
mod format;
mod recorder;
mod resample;

pub use recorder::{Recorder, Room};

/// VOICE_MAX (spec 11): longest message in seconds. 1 件の最長（秒）。
pub const MAX_SECONDS: u32 = 80;
/// Largest packed message in bytes; fits VOICE_BLOB (64 KiB) with room for
/// the framing around it.
/// 詰めたメッセージの最大バイト数。VOICE_BLOB（64 KiB）に、外側の枠の分を
/// 残して収まる。
pub const MAX_PACKED: usize = 65_000;
/// Sample rate of decoded audio. 復号した音声のサンプリング周波数。
pub const DECODED_RATE: u32 = codec::CODEC_RATE;

/// Voice the message is sent in (spec 8.3.1). 送る声。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Preset {
    /// 原音: unchanged.
    Original,
    /// 男性: median pitch 115 Hz, formants ×0.88.
    Male,
    /// 女性: median pitch 220 Hz, formants ×1.15.
    Female,
    /// 機械: monotone 110 Hz, formants ×0.95, no breath, ring modulation.
    Machine,
}

/// Decoded audio: 16-bit mono. 復号した音声。16 ビットのモノラル。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decoded {
    /// Samples per second. 1 秒あたりのサンプル数。
    pub sample_rate: u32,
    /// The samples. サンプルの列。
    pub pcm: Vec<i16>,
}

/// Why a voice operation failed. 音声の処理が失敗した理由。
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum VoiceError {
    /// The microphone sample rate is not supported. 対応していないサンプリング周波数。
    #[error("unsupported sample rate")]
    Rate,
    /// The packed message is damaged or too long. 詰めたメッセージが壊れているか長すぎる。
    #[error("malformed voice message")]
    Malformed,
    /// The packed message has an unknown version. 知らない版のメッセージ。
    #[error("unknown voice message version")]
    Version,
    /// The Opus encoder or decoder failed. Opus の符号化か復号に失敗。
    #[error("codec failure")]
    Codec,
    /// The voice changer failed. 声の加工に失敗。
    #[error("voice changer failure")]
    Changer,
}

impl From<opus::Error> for VoiceError {
    fn from(_: opus::Error) -> Self {
        VoiceError::Codec
    }
}

/// Decodes a packed message. Never panics on damaged input.
/// 詰めたメッセージを復号する。壊れた入力でもパニックしない。
pub fn decode(packed: &[u8]) -> Result<Decoded, VoiceError> {
    Ok(Decoded {
        sample_rate: DECODED_RATE,
        pcm: codec::decode(packed)?,
    })
}

/// Length of a packed message in seconds, without decoding it.
/// 詰めたメッセージの長さ（秒）。復号はしない。
pub fn seconds_of(packed: &[u8]) -> Result<f32, VoiceError> {
    codec::seconds_of(packed)
}
