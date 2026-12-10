//! Helpers shared by the integration tests. 結合試験で共有する補助。
#![allow(dead_code)]

pub mod pitch;
pub mod speech;

use sc_voice::{Preset, Recorder};

/// Samples per push, like a microphone callback. 1 回に渡す数。
const CHUNK: usize = 1024;

/// Records `pcm` with a preset and returns the packed message.
/// `pcm` をプリセットで録音し、詰めたメッセージを返す。
pub fn record(preset: Preset, rate: u32, pcm: &[i16]) -> Vec<u8> {
    let mut recorder = Recorder::new(preset, rate).unwrap();
    for chunk in pcm.chunks(CHUNK) {
        recorder.push(chunk).unwrap();
    }
    recorder.finish().unwrap()
}

/// Loudness of consecutive windows, as RMS. 連続する窓ごとの大きさ（RMS）。
pub fn envelope(pcm: &[i16], window: usize) -> Vec<f64> {
    let rms = |frame: &[i16]| {
        let power = frame.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>();
        (power / frame.len() as f64).sqrt()
    };
    pcm.chunks_exact(window).map(rms).collect()
}

/// Pearson correlation of two series over their common length.
/// 2 つの列の、共通の長さでの相関係数。
pub fn correlation(a: &[f64], b: &[f64]) -> f64 {
    let n = a.len().min(b.len());
    let mean = |x: &[f64]| x[..n].iter().sum::<f64>() / n as f64;
    let (mean_a, mean_b) = (mean(a), mean(b));

    let cross = |x: &[f64], mx: f64, y: &[f64], my: f64| {
        (0..n).map(|i| (x[i] - mx) * (y[i] - my)).sum::<f64>()
    };
    let both = cross(a, mean_a, b, mean_b);
    both / (cross(a, mean_a, a, mean_a) * cross(b, mean_b, b, mean_b)).sqrt()
}

/// Deterministic pseudo-random numbers (xorshift64). 再現できる擬似乱数。
pub struct Random(pub u64);

impl Random {
    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    /// A value below `bound`. `bound` 未満の値。
    pub fn below(&mut self, bound: usize) -> usize {
        (self.next() % bound as u64) as usize
    }
}

/// Power of `pcm` at one frequency (Hann-windowed Fourier sum).
/// `pcm` の 1 つの周波数でのパワー（ハン窓をかけたフーリエ和）。
pub fn power_at(pcm: &[i16], rate: u32, hz: f64) -> f64 {
    let step = std::f64::consts::TAU * hz / f64::from(rate);
    let hann = |n: usize| 0.5 - 0.5 * (std::f64::consts::TAU * n as f64 / pcm.len() as f64).cos();

    let (re, im) = pcm.iter().enumerate().fold((0.0, 0.0), |(re, im), (n, v)| {
        let x = f64::from(*v) * hann(n);
        (
            re + x * (step * n as f64).cos(),
            im + x * (step * n as f64).sin(),
        )
    });
    re * re + im * im
}
