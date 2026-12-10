//! WORLD vocoder (vendored C++, `vendor/World`) behind a safe API.
//!
//! ```text
//!  samples ──pitch()──▶ F0 per frame ─┐
//!     │                               ├─▶ caller edits F0 and Spectra
//!     └──────analyze()──▶ Spectra ────┘            │
//!                                          synthesize() ──▶ samples
//! ```
//!
//! Every length and value WORLD indexes with is checked here, so no input
//! reaches the C++ code that could make it read or write out of bounds.
//! WORLD が添字に使う長さと値はここで検査する。範囲外を読み書きさせる入力は
//! C++ に渡らない。

use std::ffi::{c_double, c_int};

/// Frame step in milliseconds (WORLD default). フレーム間隔。
pub const FRAME_MS: f64 = 5.0;
/// Lowest F0 searched, in Hz (WORLD default). 探す F0 の下限。
pub const F0_FLOOR: f64 = 71.0;
/// Highest F0 searched, in Hz (WORLD default). 探す F0 の上限。
pub const F0_CEIL: f64 = 800.0;
/// F0 value of an unvoiced frame. 無声フレームの F0。
pub const UNVOICED: f64 = 0.0;

/// Sample rates the sanitizer run covers (`sanitize/`); no other is let in.
/// サニタイザーで確かめたサンプリング周波数（`sanitize/`）。これ以外は通さない。
const RATES: [u32; 3] = [8_000, 16_000, 48_000];
/// Shortest input, in frames: the analysis windows need this much signal.
/// 入力の最短（フレーム数）。分析の窓にこれだけの信号が要る。
const MIN_FRAMES: usize = 16;
/// Longest input, in samples: keeps every C `int` size far from overflow.
/// 入力の最長。C の `int` の大きさがあふれないようにする。
const MAX_SAMPLES: usize = 1 << 24;
const MS_PER_SECOND: f64 = 1000.0;

unsafe extern "C" {
    fn sc_world_frames(fs: c_int, x_length: c_int, frame_ms: c_double) -> c_int;
    fn sc_world_fft_size(fs: c_int, f0_floor: c_double) -> c_int;
    fn sc_world_harvest(
        x: *const c_double,
        x_length: c_int,
        fs: c_int,
        frame_ms: c_double,
        f0_floor: c_double,
        f0_ceil: c_double,
        times: *mut c_double,
        f0: *mut c_double,
    );
    fn sc_world_analyze(
        x: *const c_double,
        x_length: c_int,
        fs: c_int,
        times: *const c_double,
        f0: *const c_double,
        frames: c_int,
        f0_floor: c_double,
        fft_size: c_int,
        envelope: *mut c_double,
        aperiodicity: *mut c_double,
    );
    fn sc_world_synth(
        f0: *const c_double,
        frames: c_int,
        envelope: *const c_double,
        aperiodicity: *const c_double,
        fft_size: c_int,
        frame_ms: c_double,
        fs: c_int,
        y_length: c_int,
        y: *mut c_double,
    );
}

/// Why WORLD was not called. WORLD を呼ばなかった理由。
#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    /// Sample rate other than 8, 16 or 48 kHz. 8・16・48 kHz 以外の周波数。
    Rate,
    /// Input too short or too long. 入力が短すぎるか長すぎる。
    Length,
    /// Array sizes do not match. 配列の大きさが合わない。
    Shape,
    /// A value is not finite or is out of range. 値が有限でないか範囲外。
    Value,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let text = match self {
            Error::Rate => "unsupported sample rate",
            Error::Length => "input too short or too long",
            Error::Shape => "array sizes do not match",
            Error::Value => "value not finite or out of range",
        };
        f.write_str(text)
    }
}

impl std::error::Error for Error {}

/// F0 track: one value per frame, [`UNVOICED`] where there is no pitch.
/// F0 の列。1 フレームに 1 つ。高さのないところは [`UNVOICED`]。
#[derive(Debug, Clone, PartialEq)]
pub struct Pitch {
    /// Frame centres in seconds. フレームの中心（秒）。
    pub times: Vec<f64>,
    /// F0 in Hz. F0（Hz）。
    pub f0: Vec<f64>,
}

/// Spectral envelope and aperiodicity, row-major, [`Spectra::width`] per frame.
/// スペクトル包絡と非周期性。行優先で、1 フレームが [`Spectra::width`] 個。
#[derive(Debug, Clone, PartialEq)]
pub struct Spectra {
    /// Values per frame: `fft_size / 2 + 1`. 1 フレームの個数。
    pub width: usize,
    /// Power spectral envelope. パワースペクトルの包絡。
    pub envelope: Vec<f64>,
    /// Noise share per bin, 0..1. ビンごとの雑音の割合。
    pub aperiodicity: Vec<f64>,
}

/// Samples per frame step. フレーム間隔のサンプル数。
pub fn hop(rate: u32) -> usize {
    (f64::from(rate) * FRAME_MS / MS_PER_SECOND) as usize
}

/// Estimates F0 over the whole signal (Harvest). 信号全体の F0 を推定する。
pub fn pitch(x: &[f64], rate: u32) -> Result<Pitch, Error> {
    let (fs, x_length) = signal_dims(x, rate)?;

    // SAFETY: plain integers in, a count out.
    let frames = unsafe { sc_world_frames(fs, x_length, FRAME_MS) };
    let frames = usize::try_from(frames).map_err(|_| Error::Length)?;
    let mut times = vec![0.0; frames];
    let mut f0 = vec![0.0; frames];

    // SAFETY: `x` holds `x_length` finite samples; `times` and `f0` hold the
    // frame count WORLD itself reported for this length.
    unsafe {
        sc_world_harvest(
            x.as_ptr(),
            x_length,
            fs,
            FRAME_MS,
            F0_FLOOR,
            F0_CEIL,
            times.as_mut_ptr(),
            f0.as_mut_ptr(),
        );
    }

    Ok(Pitch { times, f0 })
}

/// Envelope and aperiodicity at the given frames of `x`.
/// `x` の指定フレームでの包絡と非周期性。
pub fn analyze(x: &[f64], rate: u32, times: &[f64], f0: &[f64]) -> Result<Spectra, Error> {
    let (fs, x_length) = signal_dims(x, rate)?;
    let frames = frame_dims(times, f0)?;
    let duration = x.len() as f64 / f64::from(rate);

    if !times.iter().all(|t| (0.0..=duration).contains(t)) {
        return Err(Error::Value);
    }
    check_f0(f0, rate)?;

    let fft = fft_size(rate)?;
    let width = fft / 2 + 1;
    let mut envelope = vec![0.0; frames * width];
    let mut aperiodicity = vec![0.0; frames * width];

    // SAFETY: `x`, `times` and `f0` have the stated lengths and hold finite,
    // in-range values; both outputs hold `frames * (fft / 2 + 1)` values.
    unsafe {
        sc_world_analyze(
            x.as_ptr(),
            x_length,
            fs,
            times.as_ptr(),
            f0.as_ptr(),
            frames as c_int,
            F0_FLOOR,
            fft as c_int,
            envelope.as_mut_ptr(),
            aperiodicity.as_mut_ptr(),
        );
    }

    Ok(Spectra {
        width,
        envelope,
        aperiodicity,
    })
}

/// Builds `samples` of audio from frames that start at time zero.
/// 時刻 0 から始まるフレームの列から、`samples` 個の音声を作る。
pub fn synthesize(
    f0: &[f64],
    spectra: &Spectra,
    rate: u32,
    samples: usize,
) -> Result<Vec<f64>, Error> {
    if !RATES.contains(&rate) {
        return Err(Error::Rate);
    }
    let frames = f0.len();
    let fft = fft_size(rate)?;

    let is_shaped = spectra.width == fft / 2 + 1
        && spectra.envelope.len() == frames * spectra.width
        && spectra.aperiodicity.len() == frames * spectra.width;
    if !is_shaped {
        return Err(Error::Shape);
    }

    // WORLD interpolates F0 up to the end of the last frame and no further.
    // WORLD が F0 を補間するのは最後のフレームの終わりまで。
    let is_sized = (MIN_FRAMES..=MAX_SAMPLES).contains(&frames)
        && (2..=frames * hop(rate) + 1).contains(&samples)
        && samples <= MAX_SAMPLES;
    if !is_sized {
        return Err(Error::Length);
    }

    check_f0(f0, rate)?;
    let is_finite = |values: &[f64]| values.iter().all(|v| v.is_finite());
    if !is_finite(&spectra.envelope) || !is_finite(&spectra.aperiodicity) {
        return Err(Error::Value);
    }

    let mut y = vec![0.0; samples];

    // SAFETY: the three inputs hold `frames` rows of `fft / 2 + 1` finite
    // values, F0 is finite and in range, and `y` holds `samples` values.
    unsafe {
        sc_world_synth(
            f0.as_ptr(),
            frames as c_int,
            spectra.envelope.as_ptr(),
            spectra.aperiodicity.as_ptr(),
            fft as c_int,
            FRAME_MS,
            rate as c_int,
            samples as c_int,
            y.as_mut_ptr(),
        );
    }

    Ok(y)
}

fn fft_size(rate: u32) -> Result<usize, Error> {
    if !RATES.contains(&rate) {
        return Err(Error::Rate);
    }

    // SAFETY: plain numbers in, a size out.
    let size = unsafe { sc_world_fft_size(rate as c_int, F0_FLOOR) };
    usize::try_from(size).map_err(|_| Error::Rate)
}

/// Checks the signal and returns `(fs, x_length)` as WORLD takes them.
/// 信号を検査し、WORLD に渡す形の `(fs, x_length)` を返す。
fn signal_dims(x: &[f64], rate: u32) -> Result<(c_int, c_int), Error> {
    if !RATES.contains(&rate) {
        return Err(Error::Rate);
    }
    if !(MIN_FRAMES * hop(rate)..=MAX_SAMPLES).contains(&x.len()) {
        return Err(Error::Length);
    }
    if !x.iter().all(|v| v.is_finite()) {
        return Err(Error::Value);
    }

    Ok((rate as c_int, x.len() as c_int))
}

fn frame_dims(times: &[f64], f0: &[f64]) -> Result<usize, Error> {
    if times.len() != f0.len() {
        return Err(Error::Shape);
    }
    if !(1..=MAX_SAMPLES).contains(&f0.len()) {
        return Err(Error::Length);
    }

    Ok(f0.len())
}

/// F0 is finite, not negative and below the Nyquist frequency.
/// F0 が有限で、負でなく、ナイキスト周波数より低い。
fn check_f0(f0: &[f64], rate: u32) -> Result<(), Error> {
    let nyquist = f64::from(rate) / 2.0;
    if f0.iter().all(|v| (UNVOICED..nyquist).contains(v)) {
        return Ok(());
    }

    Err(Error::Value)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 16_000;

    /// Pulse train at `hz` with the high end rolled off, like a voiced sound.
    /// `hz` のパルス列。有声音のように高域を落としてある。
    fn pulses(hz: f64, samples: usize) -> Vec<f64> {
        let period = (f64::from(RATE) / hz).round() as usize;
        let mut held = 0.0;

        (0..samples)
            .map(|n| {
                let pulse = if n % period == 0 { 0.2 } else { 0.0 };
                held = pulse + 0.9 * held;
                held
            })
            .collect()
    }

    #[test]
    fn finds_the_pitch_of_a_pulse_train() {
        let x = pulses(200.0, RATE as usize);

        let pitch = pitch(&x, RATE).unwrap();

        assert_eq!(pitch.f0.len(), x.len() / hop(RATE) + 1);
        assert_eq!(pitch.times[3], 3.0 * FRAME_MS / 1000.0);
        let middle = &pitch.f0[50..150];
        assert!(
            middle.iter().all(|hz| (hz - 200.0).abs() < 2.0),
            "{middle:?}"
        );
    }

    #[test]
    fn silence_is_unvoiced() {
        let pitch = pitch(&vec![0.0; RATE as usize], RATE).unwrap();

        assert!(pitch.f0.iter().all(|hz| *hz == UNVOICED));
    }

    #[test]
    fn resynthesis_keeps_the_pitch_it_is_given() {
        let x = pulses(200.0, RATE as usize);
        let source = pitch(&x, RATE).unwrap();
        let spectra = analyze(&x, RATE, &source.times, &source.f0).unwrap();
        let lowered: Vec<f64> = source.f0.iter().map(|hz| hz / 2.0).collect();

        let y = synthesize(&lowered, &spectra, RATE, x.len()).unwrap();

        assert_eq!(y.len(), x.len());
        assert!(y.iter().all(|v| v.is_finite()));
        let heard = pitch(&y, RATE).unwrap();
        let middle = &heard.f0[50..150];
        assert!(
            middle.iter().all(|hz| (hz - 100.0).abs() < 2.0),
            "{middle:?}"
        );
    }

    #[test]
    fn analysis_of_a_frame_subset_matches_the_whole() {
        let x = pulses(150.0, RATE as usize);
        let source = pitch(&x, RATE).unwrap();
        let whole = analyze(&x, RATE, &source.times, &source.f0).unwrap();

        let part = analyze(&x, RATE, &source.times[40..60], &source.f0[40..60]).unwrap();

        // The envelope differs only by WORLD's tiny random safeguard.
        let rows = 40 * whole.width..60 * whole.width;
        let close = |a: &f64, b: &f64| (a - b).abs() <= 1e-6 * a.abs().max(*b);
        assert!(
            part.envelope
                .iter()
                .zip(&whole.envelope[rows])
                .all(|(a, b)| close(a, b))
        );
    }

    #[test]
    fn refuses_what_world_cannot_take() {
        let x = pulses(150.0, RATE as usize);
        let source = pitch(&x, RATE).unwrap();
        let spectra = analyze(&x, RATE, &source.times, &source.f0).unwrap();
        let mut bad_x = x.clone();
        bad_x[10] = f64::NAN;
        let mut bad_f0 = source.f0.clone();
        bad_f0[3] = f64::INFINITY;

        assert_eq!(pitch(&x[..1279], RATE), Err(Error::Length));
        assert_eq!(pitch(&x, 7_999), Err(Error::Rate));
        assert_eq!(pitch(&bad_x, RATE), Err(Error::Value));

        assert_eq!(
            analyze(&x, RATE, &source.times[..5], &source.f0[..4]),
            Err(Error::Shape)
        );
        assert_eq!(analyze(&x, RATE, &[], &[]), Err(Error::Length));
        assert_eq!(analyze(&x, RATE, &[2.0], &[100.0]), Err(Error::Value));
        assert_eq!(analyze(&x, RATE, &[-0.1], &[100.0]), Err(Error::Value));
        assert_eq!(analyze(&x, RATE, &source.times, &bad_f0), Err(Error::Value));

        let frames = source.f0.len();
        assert_eq!(
            synthesize(&source.f0[1..], &spectra, RATE, 100),
            Err(Error::Shape)
        );
        assert_eq!(synthesize(&bad_f0, &spectra, RATE, 100), Err(Error::Value));
        assert_eq!(
            synthesize(&source.f0, &spectra, RATE, 1),
            Err(Error::Length)
        );
        assert_eq!(
            synthesize(&source.f0, &spectra, RATE, frames * hop(RATE) + 2),
            Err(Error::Length)
        );

        let mut bad_spectra = spectra.clone();
        bad_spectra.envelope[7] = f64::NAN;
        assert_eq!(
            synthesize(&source.f0, &bad_spectra, RATE, 100),
            Err(Error::Value)
        );
    }
}
