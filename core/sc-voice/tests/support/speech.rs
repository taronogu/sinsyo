//! Synthetic test voice, so the tests need no recordings.
//! 合成した試験用の声。試験に録音を使わない。

use std::f64::consts::TAU;

/// Formant frequencies and bandwidths of an "a"-like vowel, in Hz.
/// 「あ」に近い母音のフォルマントの周波数と帯域幅。
const FORMANTS: [(f64, f64); 3] = [(700.0, 90.0), (1200.0, 110.0), (2600.0, 160.0)];
/// Each phrase is voiced for this long, then silent, in seconds.
/// 1 句の有声の長さと、その後の無音の長さ（秒）。
const VOICED: f64 = 0.8;
const PAUSE: f64 = 0.2;
/// Pitch swings this far around the base, in octaves, at this rate.
/// 高さが基準の周りを揺れる幅（オクターブ）と速さ。
const SWING_OCTAVES: f64 = 0.25;
const SWING_HZ: f64 = 0.7;
const PEAK: f64 = 0.5;
const FULL_SCALE: f64 = 32_767.0;

/// Vowel-like phrases with pauses: pulses at a moving pitch around `base_hz`,
/// shaped by formant resonators.
/// 無音を挟む母音のような句。`base_hz` の周りで動く高さのパルスを、フォルマントの
/// 共振器に通す。
pub fn speech(rate: u32, seconds: f64, base_hz: f64) -> Vec<i16> {
    let rate = f64::from(rate);
    let mut phase = 0.0;
    let mut resonators = FORMANTS.map(|(hz, width)| Resonator::new(hz, width, rate));

    let samples: Vec<f64> = (0..(seconds * rate) as usize)
        .map(|n| {
            let time = n as f64 / rate;
            let hz = base_hz * 2f64.powf(SWING_OCTAVES * (TAU * SWING_HZ * time).sin());
            phase += hz / rate;

            // One pulse each time the phase wraps, only inside a phrase.
            // 位相が 1 周するたびにパルスを 1 つ。句の中だけ。
            let wrapped = phase >= 1.0;
            phase = phase.fract();
            let is_voiced = time % (VOICED + PAUSE) < VOICED;
            let pulse = if wrapped && is_voiced { 1.0 } else { 0.0 };

            resonators.iter_mut().fold(pulse, |x, r| r.step(x))
        })
        .collect();

    let peak = samples.iter().fold(0.0f64, |peak, v| peak.max(v.abs()));
    samples
        .iter()
        .map(|v| (v / peak * PEAK * FULL_SCALE) as i16)
        .collect()
}

/// Two-pole resonator. 2 極の共振器。
struct Resonator {
    feedback: [f64; 2],
    past: [f64; 2],
}

impl Resonator {
    fn new(hz: f64, width: f64, rate: f64) -> Self {
        let radius = (-TAU / 2.0 * width / rate).exp();
        Self {
            feedback: [2.0 * radius * (TAU * hz / rate).cos(), -radius * radius],
            past: [0.0; 2],
        }
    }

    fn step(&mut self, x: f64) -> f64 {
        let y = x + self.feedback[0] * self.past[0] + self.feedback[1] * self.past[1];
        self.past = [y, self.past[0]];
        y
    }
}
