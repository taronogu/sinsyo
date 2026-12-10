//! Recording and decoding through the public API. 公開 API を通した録音と復号。

mod support;

use sc_voice::{DECODED_RATE, MAX_PACKED, MAX_SECONDS, Preset, Recorder, Room, VoiceError};
use support::{correlation, envelope, pitch, record, speech};

const PRESETS: [Preset; 4] = [
    Preset::Original,
    Preset::Male,
    Preset::Female,
    Preset::Machine,
];
/// Packets are 60 ms, and the encoder's look-ahead can add one more.
/// パケットは 60 ms。符号器の先読みでもう 1 つ増えることがある。
const PACKET_SECONDS: f32 = 0.06;
/// Size of an 80 s message: 1334 packets of 1 + 45 bytes behind a 2-byte header.
/// 80 秒のメッセージの大きさ。2 バイトのヘッダーと、1 + 45 バイトのパケット 1334 個。
const FULL_MESSAGE: usize = 2 + 1334 * 46;
/// Decoded silence is not exactly zero; this is about -56 dB.
/// 無音を復号しても完全な 0 にはならない。これは約 -56 dB。
const QUIET: u16 = 50;

#[test]
fn original_voice_survives_the_round_trip() {
    let voice = speech::speech(16_000, 3.0, 180.0);

    let packed = record(Preset::Original, 16_000, &voice);
    let decoded = sc_voice::decode(&packed).unwrap();

    // Length: the recording, rounded up to whole packets.
    let seconds = sc_voice::seconds_of(&packed).unwrap();
    assert!((3.0..=3.0 + 2.0 * PACKET_SECONDS).contains(&seconds));
    assert_eq!(decoded.sample_rate, DECODED_RATE);
    assert_eq!(decoded.pcm.len() as f32, seconds * DECODED_RATE as f32);

    // Pitch and loudness contour are those of the recording.
    let source = pitch::median(&pitch::track(&voice, 16_000)).unwrap();
    let heard = pitch::median(&pitch::track(&decoded.pcm, DECODED_RATE)).unwrap();
    assert!((heard / source - 1.0).abs() < 0.03, "{source} -> {heard}");
    let contour = correlation(&envelope(&voice, 1600), &envelope(&decoded.pcm, 800));
    assert!(contour > 0.9, "contour {contour}");
}

#[test]
fn message_size_depends_on_duration_only() {
    // 6 kbps constant rate: 45 bytes per 60 ms packet, whatever the content.
    let loud = record(Preset::Original, 8_000, &speech::speech(8_000, 2.0, 120.0));
    let silent = record(Preset::Original, 8_000, &[0; 16_000]);

    assert_eq!(loud.len(), 2 + 34 * 46);
    assert_eq!(silent.len(), loud.len());
}

#[test]
fn recording_stops_at_the_cap() {
    let voice = speech::speech(8_000, 85.0, 150.0);
    let mut recorder = Recorder::new(Preset::Original, 8_000).unwrap();

    let before = recorder.push(&voice[..8_000 * 79]).unwrap();
    let at = recorder.push(&voice[8_000 * 79..]).unwrap();
    let after = recorder.push(&voice[..8_000]).unwrap();

    assert_eq!([before, at, after], [Room::Open, Room::Full, Room::Full]);
    assert_eq!(recorder.seconds(), MAX_SECONDS as f32);

    let packed = recorder.finish().unwrap();
    assert_eq!(packed.len(), FULL_MESSAGE);
    assert!(packed.len() <= MAX_PACKED);
    let seconds = sc_voice::seconds_of(&packed).unwrap();
    assert!(seconds <= MAX_SECONDS as f32 + PACKET_SECONDS);
    assert!(sc_voice::decode(&packed).is_ok());
}

#[test]
fn changed_voice_fits_the_cap_from_48_khz() {
    let voice = speech::speech(48_000, 81.0, 200.0);

    let packed = record(Preset::Male, 48_000, &voice);

    assert_eq!(packed.len(), FULL_MESSAGE);
    assert!(sc_voice::decode(&packed).is_ok());
}

#[test]
fn chunk_size_does_not_change_the_message() {
    // 7 s: long enough for the pitch tracking to start while recording.
    let voice = speech::speech(44_100, 7.0, 160.0);

    for preset in [Preset::Original, Preset::Male] {
        let whole = record(preset, 44_100, &voice);

        let mut recorder = Recorder::new(preset, 44_100).unwrap();
        let mut rest = &voice[..];
        let mut size = 1;
        while !rest.is_empty() {
            let (chunk, tail) = rest.split_at(size.min(rest.len()));
            recorder.push(chunk).unwrap();
            rest = tail;
            size = size * 3 % 4099 + 1;
        }

        assert!(recorder.finish().unwrap() == whole, "{preset:?}");
    }
}

#[test]
fn every_supported_rate_records() {
    for rate in [8_000, 16_000, 22_050, 24_000, 32_000, 44_100, 48_000] {
        let voice = speech::speech(rate, 1.0, 140.0);

        let packed = record(Preset::Original, rate, &voice);

        let seconds = sc_voice::seconds_of(&packed).unwrap();
        assert!(
            (1.0..=1.0 + 2.0 * PACKET_SECONDS).contains(&seconds),
            "{rate}"
        );
        let decoded = sc_voice::decode(&packed).unwrap();
        let source = pitch::median(&pitch::track(&voice, rate)).unwrap();
        let heard = pitch::median(&pitch::track(&decoded.pcm, DECODED_RATE)).unwrap();
        assert!(
            (heard / source - 1.0).abs() < 0.03,
            "{rate}: {source} -> {heard}"
        );
    }
}

#[test]
fn unsupported_rate_is_refused() {
    for rate in [0, 7_999, 11_025, 96_000] {
        assert!(matches!(
            Recorder::new(Preset::Original, rate),
            Err(VoiceError::Rate)
        ));
    }
}

#[test]
fn level_follows_the_input() {
    let mut recorder = Recorder::new(Preset::Original, 16_000).unwrap();
    assert_eq!(recorder.level(), 0.0);

    recorder.push(&[0; 1600]).unwrap();
    assert_eq!(recorder.level(), 0.0);

    let loud: Vec<i16> = (0..1600)
        .map(|n| if n % 80 < 40 { 30_000 } else { -30_000 })
        .collect();
    recorder.push(&loud).unwrap();
    let peak = recorder.level();
    assert!(peak > 0.95, "{peak}");

    // Falls back slowly, not at once.
    recorder.push(&[0; 1600]).unwrap();
    let falling = recorder.level();
    assert!(falling < peak && falling > 0.5, "{falling}");
    recorder.push(&[0; 32_000]).unwrap();
    assert!(recorder.level() < 0.01);
}

#[test]
fn odd_inputs_do_not_panic() {
    let noise = {
        let mut random = support::Random(7);
        (0..16_000)
            .map(|_| random.next() as i16)
            .collect::<Vec<i16>>()
    };
    let square: Vec<i16> = (0..16_000)
        .map(|n| if n % 100 < 50 { i16::MAX } else { i16::MIN })
        .collect();
    let inputs: [&[i16]; 9] = [
        &[],
        &[1],
        &[1000; 800],
        &[1000; 1584],
        &[0; 1280],
        &[0; 16_000],
        &[i16::MIN; 16_000],
        &noise,
        &square,
    ];

    for preset in PRESETS {
        for input in inputs {
            let packed = record(preset, 16_000, input);
            let decoded = sc_voice::decode(&packed).unwrap();

            let expected = input.len() / 2;
            assert!(decoded.pcm.len() >= expected, "{preset:?} {}", input.len());
            assert!(decoded.pcm.len() <= expected + 2 * 480);
        }
    }
}

#[test]
fn silence_stays_silent() {
    for preset in PRESETS {
        let packed = record(preset, 16_000, &[0; 32_000]);
        let decoded = sc_voice::decode(&packed).unwrap();

        let peak = decoded.pcm.iter().map(|v| v.unsigned_abs()).max().unwrap();
        assert!(peak < QUIET, "{preset:?}: {peak}");
    }
}

#[test]
fn too_short_for_the_changer_becomes_silence() {
    // 50 ms cannot be analysed; the unchanged voice must not be sent.
    let voice = speech::speech(16_000, 0.05, 150.0);

    let packed = record(Preset::Male, 16_000, &voice);
    let decoded = sc_voice::decode(&packed).unwrap();

    let peak = decoded.pcm.iter().map(|v| v.unsigned_abs()).max().unwrap();
    assert!(peak < QUIET, "{peak}");
}

#[test]
fn recorder_can_move_between_threads() {
    // The app records on one thread and finishes on another.
    fn assert_send<T: Send>() {}
    assert_send::<Recorder>();
}
