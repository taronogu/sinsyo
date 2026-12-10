//! Opus at 6 kbps, 8 kHz, mono, tuned for voice (spec 8.3.1).

use opus::{Application, Bitrate, Channels, Decoder, Encoder, Signal};
use zeroize::Zeroizing;

use crate::VoiceError;
use crate::format::{self, FrameMs};

/// Sample rate the codec runs at (spec 8.3.1). 符号化のサンプリング周波数。
pub(crate) const CODEC_RATE: u32 = 8_000;
/// VOICE_BITRATE (spec 11). 仕様 11 章の VOICE_BITRATE。
const BITRATE: i32 = 6_000;
/// Three SILK frames share one packet header, which leaves more bits for the
/// voice than 20 ms packets do.
/// SILK の 3 フレームが 1 つのヘッダーを共有し、20 ms のパケットより声に
/// 使えるビットが増える。
const FRAME: FrameMs = FrameMs::Ms60;
/// Highest encoder effort; encoding is still far faster than real time.
/// 符号器の手間は最大。それでも実時間よりずっと速い。
const COMPLEXITY: i32 = 10;
/// 16-bit full scale. 16 ビットの最大振幅。
const FULL_SCALE: f32 = 32_768.0;
const FRAME_SAMPLES: usize = FRAME.samples(CODEC_RATE);

/// Encodes 8 kHz samples as they arrive and packs the packets.
/// 届いた 8 kHz のサンプルを順に符号化し、パケットを詰める。
pub(crate) struct Packer {
    encoder: Encoder,
    /// Samples that do not fill a frame yet. まだ 1 フレームに満たない分。
    pending: Zeroizing<Vec<i16>>,
    packed: Vec<u8>,
    packets: usize,
}

impl Packer {
    pub(crate) fn new() -> Result<Self, VoiceError> {
        let mut encoder = Encoder::new(CODEC_RATE, Channels::Mono, Application::Voip)?;
        encoder.set_bitrate(Bitrate::Bits(BITRATE))?;
        encoder.set_signal(Signal::Voice)?;
        encoder.set_complexity(COMPLEXITY)?;

        // Constant rate: the size depends on the duration alone, so the
        // longest message always fits the fixed blob.
        // 固定レート。大きさが長さだけで決まり、最長でも固定の塊に必ず収まる。
        encoder.set_vbr(false)?;
        encoder.set_dtx(false)?;

        Ok(Self {
            encoder,
            // Never grows past one frame, so no copy of the voice is left
            // behind by a reallocation.
            // 1 フレームを超えない。再確保で声の写しが残ることがない。
            pending: Zeroizing::new(Vec::with_capacity(FRAME_SAMPLES)),
            packed: format::header(FRAME),
            packets: 0,
        })
    }

    /// Takes samples in -1..1 at [`CODEC_RATE`]. [`CODEC_RATE`] の -1〜1 のサンプルを受け取る。
    pub(crate) fn push(&mut self, pcm: &[f32]) -> Result<(), VoiceError> {
        for sample in pcm {
            // The cast saturates, which clips anything beyond full scale.
            // キャストは飽和するので、最大振幅を超えた分は切り詰められる。
            self.pending.push((sample * FULL_SCALE).round() as i16);

            if self.pending.len() == FRAME_SAMPLES {
                self.encode_pending()?;
            }
        }
        Ok(())
    }

    /// Flushes the encoder's look-ahead and returns the packed message.
    /// 符号器の先読み分を流し出し、詰めたメッセージを返す。
    pub(crate) fn finish(mut self) -> Result<Vec<u8>, VoiceError> {
        if self.pending.is_empty() && self.packets == 0 {
            return Ok(self.packed);
        }

        let lookahead = usize::try_from(self.encoder.get_lookahead()?).unwrap_or(0);
        let end = (self.pending.len() + lookahead).next_multiple_of(FRAME_SAMPLES);
        let silence = vec![0.0; end - self.pending.len()];
        self.push(&silence)?;

        Ok(std::mem::take(&mut self.packed))
    }

    fn encode_pending(&mut self) -> Result<(), VoiceError> {
        // The recorder stops at the cap, so this only guards the format.
        // 録音側が上限で止めるので、ここは形式を守るための歯止め。
        if self.packets == FRAME.max_packets() {
            return Err(VoiceError::Codec);
        }

        let mut packet = [0u8; format::MAX_PACKET];
        let length = self.encoder.encode(&self.pending, &mut packet)?;
        self.packets += 1;

        // Zero before clearing, so the voice does not stay in the buffer.
        // 空にする前にゼロで埋める。声をバッファーに残さない。
        self.pending.fill(0);
        self.pending.clear();
        format::append(&mut self.packed, &packet[..length])
    }
}

/// Seconds of audio in a packed message, without decoding it.
/// 詰めたメッセージの長さ（秒）。復号はしない。
pub(crate) fn seconds_of(packed: &[u8]) -> Result<f32, VoiceError> {
    let (frame, packets) = checked_split(packed)?;
    let ms = packets.len() as u32 * frame.ms();
    Ok(ms as f32 / 1000.0)
}

/// Decodes a packed message to 8 kHz samples. 詰めたメッセージを 8 kHz に復号する。
pub(crate) fn decode(packed: &[u8]) -> Result<Vec<i16>, VoiceError> {
    let (frame, packets) = checked_split(packed)?;
    let samples = frame.samples(CODEC_RATE);
    let mut decoder = Decoder::new(CODEC_RATE, Channels::Mono)?;
    let mut pcm = vec![0i16; packets.len() * samples];

    for (packet, out) in packets.iter().zip(pcm.chunks_exact_mut(samples)) {
        let decoded = decoder
            .decode(packet, out, false)
            .map_err(|_| VoiceError::Malformed)?;
        if decoded != samples {
            return Err(VoiceError::Malformed);
        }
    }
    Ok(pcm)
}

/// Splits the message and checks that every packet is mono and lasts one
/// frame, so the duration can be trusted and the decoded size is bounded.
/// メッセージを分け、どのパケットもモノラルで 1 フレーム分であることを確かめる。
/// 長さを信用でき、復号結果の大きさにも上限がつく。
fn checked_split(packed: &[u8]) -> Result<(FrameMs, Vec<&[u8]>), VoiceError> {
    let (frame, packets) = format::split(packed)?;
    let samples = frame.samples(CODEC_RATE);

    let is_ours = |packet: &&[u8]| {
        opus::packet::get_nb_samples(packet, CODEC_RATE).ok() == Some(samples)
            && opus::packet::get_nb_channels(packet).ok() == Some(Channels::Mono)
    };
    if !packets.iter().all(is_ours) {
        return Err(VoiceError::Malformed);
    }
    Ok((frame, packets))
}
