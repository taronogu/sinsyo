//! Recording side: microphone PCM in, packed message out.

use zeroize::Zeroizing;

use crate::changer::{self, CHANGER_RATE, Tracker, Voice};
use crate::codec::{CODEC_RATE, Packer};
use crate::resample::{self, Resampler};
use crate::{MAX_SECONDS, Preset, VoiceError};

/// Microphone sample rates accepted. 受け付けるマイクのサンプリング周波数。
const INPUT_RATES: [u32; 7] = [8_000, 16_000, 22_050, 24_000, 32_000, 44_100, 48_000];
/// 16-bit full scale. 16 ビットの最大振幅。
const FULL_SCALE: f32 = 32_768.0;
/// Input samples resampled per step: bounds the scratch buffer.
/// 1 回に変換する入力の数。作業用バッファーの大きさが決まる。
const PIECE: usize = 1024;

/// Level shown as 0 on the meter, in dB below full scale.
/// メーターで 0 と表示する大きさ（最大振幅からの dB）。
const METER_FLOOR_DB: f32 = -60.0;
/// Time the meter takes to fall back after a loud sound, in seconds.
/// 大きな音の後、メーターが戻るまでの時間（秒）。
const METER_RELEASE: f32 = 0.3;

/// Whether the recorder still takes audio. まだ録音を受け付けるか。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Room {
    /// More audio fits. まだ入る。
    Open,
    /// The 80 s cap is reached; further audio is dropped (spec 8.3.1).
    /// 80 秒の上限に達した。以後の音声は捨てる。
    Full,
}

/// One voice message being recorded. Dropping it discards the recording.
/// 録音中の音声メッセージ 1 件。捨てると録音も消える。
pub struct Recorder {
    rate: u32,
    /// Input samples the message holds at most. 1 件に入る入力の数の上限。
    limit: usize,
    /// Input samples taken so far. これまでに受け取った入力の数。
    taken: usize,
    level: f32,
    path: Path,
}

enum Path {
    /// Original voice: encoded as it arrives, so the raw recording is never
    /// kept (spec 8.4).
    /// 原音。届いた順に符号化し、元の録音を持たない（仕様 8.4）。
    Direct {
        resampler: Resampler,
        scratch: Zeroizing<Vec<f32>>,
        packer: Packer,
    },
    /// Changed voice: kept until the end, because the new pitch depends on
    /// the median pitch of the whole message.
    /// 声を変える場合。新しい高さが全体の中央値で決まるので、最後まで持つ。
    Changed {
        voice: Voice,
        resampler: Resampler,
        pcm: Zeroizing<Vec<f32>>,
        tracker: Tracker,
    },
}

impl Recorder {
    /// Starts a recording of 16-bit mono PCM at `sample_rate`.
    /// `sample_rate` の 16 ビット・モノラル PCM の録音を始める。
    pub fn new(preset: Preset, sample_rate: u32) -> Result<Self, VoiceError> {
        Self::with_limit(preset, sample_rate, MAX_SECONDS)
    }

    /// The same, for a message of at most `seconds` seconds: local mode
    /// carries less (spec 18.4).
    /// 同じ。ただし、長さは最長 `seconds` 秒。ローカルモードは、運べる量が少ない。
    pub fn with_limit(preset: Preset, sample_rate: u32, seconds: u32) -> Result<Self, VoiceError> {
        if !INPUT_RATES.contains(&sample_rate) {
            return Err(VoiceError::Rate);
        }
        let limit = max_input(sample_rate, seconds.min(MAX_SECONDS));

        let voice = match preset {
            Preset::Original => None,
            Preset::Male => Some(Voice::MALE),
            Preset::Female => Some(Voice::FEMALE),
            Preset::Machine => Some(Voice::MACHINE),
        };
        let path = match voice {
            None => Path::Direct {
                resampler: Resampler::new(sample_rate, CODEC_RATE),
                scratch: Zeroizing::new(Vec::with_capacity(PIECE + 1)),
                packer: Packer::new()?,
            },
            // Sized for the cap up front, so the buffer never moves and
            // leaves a copy of the voice behind.
            // 最初から上限の大きさで確保する。バッファーが移動して声の写しを
            // 残すことがない。
            Some(voice) => Path::Changed {
                voice,
                resampler: Resampler::new(sample_rate, CHANGER_RATE),
                pcm: Zeroizing::new(Vec::with_capacity(resample::output_len(
                    limit,
                    sample_rate,
                    CHANGER_RATE,
                ))),
                tracker: Tracker::new(),
            },
        };

        Ok(Self {
            rate: sample_rate,
            limit,
            taken: 0,
            level: 0.0,
            path,
        })
    }

    /// Adds microphone samples; any chunk size. Audio past the cap is dropped.
    /// With a changed voice this starts a background thread now and then.
    /// マイクのサンプルを足す。塊の大きさは問わない。上限を超えた分は捨てる。
    /// 声を変える場合は、ときどき裏でスレッドを始める。
    pub fn push(&mut self, pcm: &[i16]) -> Result<Room, VoiceError> {
        let room = self.limit - self.taken;
        let pcm = &pcm[..pcm.len().min(room)];
        self.taken += pcm.len();
        self.meter(pcm);

        for piece in pcm.chunks(PIECE) {
            self.take(piece)?;
        }

        if self.taken == self.limit {
            return Ok(Room::Full);
        }
        Ok(Room::Open)
    }

    /// Seconds recorded so far. これまでに録音した秒数。
    pub fn seconds(&self) -> f32 {
        self.taken as f32 / self.rate as f32
    }

    /// Input level for the meter: 0 (silence) to 1 (full scale).
    /// メーター用の入力の大きさ。0（無音）〜 1（最大）。
    pub fn level(&self) -> f32 {
        self.level
    }

    /// Ends the recording and returns the packed message (at most
    /// [`crate::MAX_PACKED`] bytes). With a changed voice this runs the voice
    /// changer and can take seconds: call it off the UI thread.
    /// 録音を終え、詰めたメッセージ（最大 [`crate::MAX_PACKED`] バイト）を返す。
    /// 声を変える場合はここで加工するので数秒かかりうる。UI のスレッドで呼ばない。
    pub fn finish(self) -> Result<Vec<u8>, VoiceError> {
        match self.path {
            Path::Direct {
                resampler,
                mut scratch,
                mut packer,
            } => {
                resampler.finish(&mut scratch);
                packer.push(&scratch)?;
                packer.finish()
            }
            Path::Changed {
                voice,
                resampler,
                mut pcm,
                tracker,
            } => {
                resampler.finish(&mut pcm);
                let changed = changer::change(&voice, &pcm, tracker)?;
                drop(pcm);
                pack(&changed)
            }
        }
    }

    fn take(&mut self, piece: &[i16]) -> Result<(), VoiceError> {
        let input = piece.iter().map(|sample| f32::from(*sample) / FULL_SCALE);

        match &mut self.path {
            Path::Direct {
                resampler,
                scratch,
                packer,
            } => {
                resampler.feed(input, scratch);
                let pushed = packer.push(scratch);

                // Zero before clearing, so the voice does not stay behind.
                // 空にする前にゼロで埋める。声を残さない。
                scratch.fill(0.0);
                scratch.clear();
                pushed
            }
            Path::Changed {
                resampler,
                pcm,
                tracker,
                ..
            } => {
                resampler.feed(input, pcm);
                tracker.advance(pcm);
                Ok(())
            }
        }
    }

    /// Follows the loudness: jumps up at once, falls back slowly.
    /// 音の大きさを追う。上がるときは即座に、下がるときはゆっくり。
    fn meter(&mut self, pcm: &[i16]) {
        if pcm.is_empty() {
            return;
        }

        let square = |sample: &i16| (f32::from(*sample) / FULL_SCALE).powi(2);
        let power = pcm.iter().map(square).sum::<f32>() / pcm.len() as f32;
        let db = 10.0 * power.max(f32::MIN_POSITIVE).log10();
        let now = (1.0 - db / METER_FLOOR_DB).clamp(0.0, 1.0);

        let elapsed = pcm.len() as f32 / self.rate as f32;
        let held = self.level * (-elapsed / METER_RELEASE).exp();
        self.level = now.max(held);
    }
}

/// Input samples in `seconds` seconds at `rate`. `rate` での `seconds` 秒の入力数。
fn max_input(rate: u32, seconds: u32) -> usize {
    (seconds * rate) as usize
}

/// Encodes changed audio (at [`CHANGER_RATE`]) into a packed message.
/// 加工後の音声（[`CHANGER_RATE`]）を符号化して詰める。
fn pack(changed: &[f32]) -> Result<Vec<u8>, VoiceError> {
    let mut at_codec_rate = Vec::new();
    let mut resampler = Resampler::new(CHANGER_RATE, CODEC_RATE);
    resampler.feed(changed.iter().copied(), &mut at_codec_rate);
    resampler.finish(&mut at_codec_rate);

    let mut packer = Packer::new()?;
    packer.push(&at_codec_rate)?;
    packer.finish()
}
