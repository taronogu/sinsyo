//! What the voice changer does to the pitch (spec 8.3.1). 声の加工が高さに何をするか。

mod support;

use sc_voice::{DECODED_RATE, Preset};
use support::{correlation, envelope, pitch, power_at, record, speech};

const RATE: u32 = 16_000;
/// Source voices: a low and a high one. 元の声。低い声と高い声。
const SOURCES: [f64; 2] = [130.0, 250.0];
/// Lines of the machine voice below 1 kHz: harmonics of 110 Hz and their
/// 50 Hz ring-modulation side bands.
/// 機械音声の 1 kHz 未満の線スペクトル。110 Hz の倍音と、50 Hz のリング変調の側帯波。
const MACHINE_LINES: [f64; 24] = [
    60.0, 110.0, 160.0, 170.0, 220.0, 270.0, 280.0, 330.0, 380.0, 390.0, 440.0, 490.0, 500.0,
    550.0, 600.0, 610.0, 660.0, 710.0, 720.0, 770.0, 820.0, 830.0, 880.0, 930.0,
];
/// Half a second of decoded audio. 復号した音声の 0.5 秒分。
const WINDOW: usize = DECODED_RATE as usize / 2;
/// Offset to a frequency between the lines. 線と線の間の周波数へのずらし幅。
const BETWEEN: f64 = 25.0;

fn changed(preset: Preset, source_hz: f64) -> Vec<i16> {
    let voice = speech::speech(RATE, 4.0, source_hz);
    sc_voice::decode(&record(preset, RATE, &voice)).unwrap().pcm
}

/// Power on the machine voice's lines against power between them, in the
/// loudest half second.
/// 最も大きい 0.5 秒での、機械音声の線上のパワーと、線の間のパワーの比。
fn line_ratio(pcm: &[i16]) -> f64 {
    let energy = |frame: &&[i16; WINDOW]| frame.iter().map(|v| i64::from(*v).pow(2)).sum::<i64>();
    let frame = pcm
        .as_chunks::<WINDOW>()
        .0
        .iter()
        .max_by_key(energy)
        .unwrap();

    let total = |shift: f64| {
        MACHINE_LINES
            .iter()
            .map(|hz| power_at(frame, DECODED_RATE, hz + shift))
            .sum::<f64>()
    };
    total(0.0) / total(BETWEEN)
}

#[test]
fn male_and_female_land_on_their_target_pitch() {
    for (preset, target) in [(Preset::Male, 115.0), (Preset::Female, 220.0)] {
        for source in SOURCES {
            let track = pitch::track(&changed(preset, source), DECODED_RATE);

            let median = pitch::median(&track).unwrap();
            assert!(
                (median / target - 1.0).abs() < 0.04,
                "{preset:?} from {source}: {median}"
            );
        }
    }
}

#[test]
fn pitch_range_shrinks() {
    let voice = speech::speech(RATE, 4.0, 180.0);
    let before = pitch::spread(&pitch::track(&voice, RATE)).unwrap();

    let after = pitch::spread(&pitch::track(&changed(Preset::Male, 180.0), DECODED_RATE)).unwrap();

    // The preset keeps 0.7 of the movement.
    assert!((after / before - 0.7).abs() < 0.1, "{before} -> {after}");
}

#[test]
fn machine_voice_is_a_monotone() {
    for source in SOURCES {
        let machine = line_ratio(&changed(Preset::Machine, source));
        let male = line_ratio(&changed(Preset::Male, source));

        // A steady 110 Hz puts the power on the lines; a moving pitch does not.
        assert!(machine > 20.0, "machine from {source}: {machine}");
        assert!(male < 5.0, "male from {source}: {male}");
    }
}

#[test]
fn loudness_contour_is_kept() {
    let voice = speech::speech(RATE, 4.0, 180.0);
    let source = envelope(&voice, 1600);

    for preset in [Preset::Male, Preset::Female, Preset::Machine] {
        let contour = correlation(&source, &envelope(&changed(preset, 180.0), 800));

        assert!(contour > 0.9, "{preset:?}: {contour}");
    }
}

#[test]
fn same_input_gives_the_same_message() {
    let voice = speech::speech(RATE, 3.0, 170.0);

    for preset in [Preset::Male, Preset::Female, Preset::Machine] {
        assert!(record(preset, RATE, &voice) == record(preset, RATE, &voice));
    }
}
