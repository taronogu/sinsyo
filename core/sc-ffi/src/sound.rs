//! Voice messages (spec 8.3.1): the app records and plays 16-bit samples;
//! the voice changer and the codec run here, in memory.
//! 音声（仕様 8.3.1）。アプリは 16 ビットの音を録音・再生し、声の加工と符号化は、ここで
//! メモリー上で行う。

use std::sync::{Arc, Mutex};

use sc_engine::MediaType;
use sc_voice::{Preset, Recorder, Room};

use crate::{App, AppError};

const MSG_ID_LEN: usize = 16;
const VOICE_SETTING: &str = "voice_preset";

/// The voice a message is sent in. 送る声。
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum VoicePreset {
    /// 原音: unchanged.
    Original,
    /// 男性.
    Male,
    /// 女性.
    Female,
    /// 機械.
    Machine,
}

impl VoicePreset {
    const ALL: [Self; 4] = [Self::Original, Self::Male, Self::Female, Self::Machine];

    fn preset(self) -> Preset {
        match self {
            Self::Original => Preset::Original,
            Self::Male => Preset::Male,
            Self::Female => Preset::Female,
            Self::Machine => Preset::Machine,
        }
    }
}

/// Whether the recording may go on. 録音を続けられるか。
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum VoiceRoom {
    /// There is room for more. まだ入る。
    Open,
    /// The longest message is reached: stop and send or cancel.
    /// 上限に達した。録音を止め、送信か取消を待つ。
    Full,
}

/// Decoded sound for playback: 16-bit mono. 再生用に復号した音。16 ビットのモノラル。
#[derive(Debug, Clone, uniffi::Record)]
pub struct VoicePcm {
    /// Samples per second. 1 秒あたりのサンプル数。
    pub sample_rate: u32,
    /// The samples. サンプルの列。
    pub pcm: Vec<i16>,
}

/// One recording in progress. Nothing of it is written to a file; dropping
/// it discards the sound.
/// 進行中の録音 1 件。ファイルには何も書かない。破棄すると、音は捨てられる。
#[derive(uniffi::Object)]
pub struct VoiceRecorder(Mutex<Option<Recorder>>);

#[uniffi::export]
impl VoiceRecorder {
    /// Starts a recording in the given voice at the microphone's sample
    /// rate, of at most `seconds` seconds ([`App::voice_limit`]).
    /// 指定の声と、マイクのサンプリング周波数で、録音を始める。長さは最長 `seconds` 秒。
    #[uniffi::constructor]
    pub fn new(preset: VoicePreset, sample_rate: u32, seconds: u32) -> Result<Arc<Self>, AppError> {
        let recorder = Recorder::with_limit(preset.preset(), sample_rate, seconds)
            .map_err(|_| AppError::Invalid)?;

        Ok(Arc::new(Self(Mutex::new(Some(recorder)))))
    }

    /// Hands over the next samples from the microphone. マイクからの次のサンプルを渡す。
    pub fn push(&self, pcm: Vec<i16>) -> Result<VoiceRoom, AppError> {
        let mut slot = self.slot();
        let recorder = slot.as_mut().ok_or(AppError::NotAvailable)?;

        match recorder.push(&pcm).map_err(|_| AppError::Device)? {
            Room::Open => Ok(VoiceRoom::Open),
            Room::Full => Ok(VoiceRoom::Full),
        }
    }

    /// Seconds recorded so far. 録音済みの秒数。
    pub fn seconds(&self) -> f32 {
        self.slot().as_ref().map_or(0.0, Recorder::seconds)
    }

    /// Input level from 0 to 1, for the meter. 入力の大きさ（0〜1）。表示用。
    pub fn level(&self) -> f32 {
        self.slot().as_ref().map_or(0.0, Recorder::level)
    }

    /// Ends the recording and returns the packed message. Takes a moment
    /// when the voice is changed: call it off the screen's thread.
    /// 録音を終え、詰めたメッセージを返す。声を変えるときは時間がかかるので、画面のスレッド
    /// 以外から呼ぶ。
    pub fn finish(&self) -> Result<Vec<u8>, AppError> {
        let recorder = self.slot().take().ok_or(AppError::NotAvailable)?;

        recorder.finish().map_err(|_| AppError::Device)
    }

    /// Discards the recording. 録音を捨てる。
    pub fn cancel(&self) {
        self.slot().take();
    }
}

impl VoiceRecorder {
    fn slot(&self) -> std::sync::MutexGuard<'_, Option<Recorder>> {
        self.0.lock().unwrap_or_else(|poison| poison.into_inner())
    }
}

/// Longest voice message in seconds. 音声 1 件の上限（秒）。
#[uniffi::export]
pub fn voice_max_seconds() -> u32 {
    sc_voice::MAX_SECONDS
}

#[uniffi::export]
impl App {
    /// The voice messages are sent in; `None` until the user has chosen one
    /// (spec 8.3.1: asked at first use).
    /// 音声を送るときの声。利用者が選ぶまでは `None`（初めて使うときに尋ねる）。
    pub fn voice_preset(&self) -> Result<Option<VoicePreset>, AppError> {
        let stored = self.engine(|engine| {
            let read = engine.with_core(|core| core.store_mut().setting(VOICE_SETTING));

            Ok(read?)
        })?;
        let index = stored.as_deref().and_then(|bytes| bytes.first().copied());

        Ok(index.and_then(|index| VoicePreset::ALL.get(usize::from(index)).copied()))
    }

    /// Stores the voice to send in. 送る声を保存する。
    pub fn set_voice_preset(&self, preset: VoicePreset) -> Result<(), AppError> {
        let index = VoicePreset::ALL.iter().position(|known| *known == preset);
        let stored = [index.unwrap_or_default() as u8];

        self.engine(|engine| {
            let written = engine.with_core(|core| {
                let batch = core.store_mut().batch()?;
                batch.put_setting(VOICE_SETTING, &stored)?;
                batch.commit()
            });

            Ok(written?)
        })
    }

    /// Sends a packed voice message. 詰めた音声を送る。
    pub fn send_voice(&self, contact: i64, packed: Vec<u8>) -> Result<(), AppError> {
        let seconds = whole_seconds(&packed)?;

        self.engine(|engine| engine.send_voice(contact, &packed, seconds).map(|_| ()))
    }

    /// Sends a packed voice message to a group. グループに、詰めた音声を送る。
    pub fn group_send_voice(&self, chat: i64, packed: Vec<u8>) -> Result<(), AppError> {
        let seconds = whole_seconds(&packed)?;
        let kind = MediaType::Voice;

        self.engine(|engine| {
            engine
                .group_send_media(chat, kind, &packed, seconds)
                .map(|_| ())
        })
    }

    /// The sound of a voice message in a chat, decoded for playback.
    /// トークの音声を、再生用に復号して返す。
    pub fn voice(&self, chat: i64, msg_id: Vec<u8>) -> Result<VoicePcm, AppError> {
        let id: [u8; MSG_ID_LEN] = msg_id
            .as_slice()
            .try_into()
            .map_err(|_| AppError::Invalid)?;
        let packed = self.engine(|engine| engine.media(chat, &id))?;
        let decoded = sc_voice::decode(&packed).map_err(|_| AppError::Invalid)?;

        Ok(VoicePcm {
            sample_rate: decoded.sample_rate,
            pcm: decoded.pcm,
        })
    }
}

/// The length the chat shows: the nearest second, and never zero.
/// トークに出す長さ。いちばん近い秒数。0 秒にはしない。
fn whole_seconds(packed: &[u8]) -> Result<u16, AppError> {
    let seconds = sc_voice::seconds_of(packed).map_err(|_| AppError::Invalid)?;

    Ok(seconds.round().max(1.0) as u16)
}
