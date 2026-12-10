//! Streaming sample-rate converter (polyphase windowed sinc).
//!
//! ```text
//!  input rate × UP / DOWN = output rate        e.g. 44.1 kHz × 80 / 441 = 8 kHz
//!
//!  output n sits at input time n × DOWN / UP = whole + phase / UP
//!  and is the sum of 2 × half input samples around `whole`, weighted by the
//!  taps of that phase.
//! ```
//!
//! Output n is aligned with input time n × DOWN / UP: the filter adds no delay.
//! 出力 n は入力の時刻 n × DOWN / UP に対応する。フィルターによる遅れはない。

use std::f64::consts::PI;

use zeroize::Zeroizing;

/// Zero crossings of the sinc kept on each side. 片側に残す sinc の零点の数。
const ZEROS: f64 = 16.0;
/// Cut-off as a share of the lower Nyquist frequency; the rest is the
/// transition band, so nothing folds back as aliasing.
/// 遮断周波数（低い方のナイキスト周波数に対する割合）。残りは遷移域で、
/// 折り返し雑音を出さない。
const ROLLOFF: f64 = 0.9;
/// Kaiser window shape: about 80 dB of stop-band rejection.
/// カイザー窓の形。阻止域で約 80 dB 落とす。
const KAISER_BETA: f64 = 8.0;
/// Input samples handled per step: bounds the buffer, so it never reallocates
/// and leaves a copy of the voice behind.
/// 1 回に扱う入力の数。バッファーの大きさが決まり、再確保で声の写しが残らない。
const PIECE: usize = 1024;

/// Converts a mono stream from one rate to another.
/// モノラルの信号を別のサンプリング周波数に変える。
pub(crate) struct Resampler {
    up: usize,
    down: usize,
    /// Taps on each side of the centre, in input samples. 中心の片側のタップ数。
    half: usize,
    /// `up` rows of `2 × half` taps. `up` 行、1 行が `2 × half` 個。
    taps: Vec<f32>,
    /// Input not used up yet, behind `half - 1` samples of history.
    /// まだ使い切っていない入力。先頭に `half - 1` 個の履歴がある。
    buffer: Zeroizing<Vec<f32>>,
    /// Where in `buffer` the window of the next output starts.
    /// 次の出力の窓が `buffer` のどこから始まるか。
    cursor: usize,
    phase: usize,
}

impl Resampler {
    pub(crate) fn new(from: u32, to: u32) -> Self {
        let divisor = gcd(from as usize, to as usize);
        let up = to as usize / divisor;
        let down = from as usize / divisor;

        // Same rate: one tap of 1.0 passes the samples through unchanged.
        // 同じ周波数なら、1.0 のタップ 1 つでそのまま通す。
        let (half, taps) = if up == down {
            (1, vec![1.0, 0.0])
        } else {
            design(up, down)
        };

        let mut buffer = Zeroizing::new(Vec::with_capacity(2 * half + PIECE));
        buffer.resize(half - 1, 0.0);

        Self {
            up,
            down,
            half,
            taps,
            buffer,
            cursor: 0,
            phase: 0,
        }
    }

    /// Feeds input and appends every output sample that is ready.
    /// 入力を与え、出せるようになった出力を足す。
    pub(crate) fn feed(&mut self, input: impl IntoIterator<Item = f32>, out: &mut Vec<f32>) {
        for sample in input {
            self.buffer.push(sample);

            if self.buffer.len() == self.buffer.capacity() {
                self.drain(out);
            }
        }
        self.drain(out);
    }

    /// Ends the stream: emits the outputs that still need samples after the
    /// last one. The output then holds `ceil(input × UP / DOWN)` samples.
    /// 流れを終える。最後のサンプルより後ろを必要とする出力を出し切る。
    /// 出力は全部で `ceil(入力 × UP / DOWN)` 個になる。
    pub(crate) fn finish(mut self, out: &mut Vec<f32>) {
        self.feed(std::iter::repeat_n(0.0, self.half), out);
    }

    fn drain(&mut self, out: &mut Vec<f32>) {
        let window = 2 * self.half;

        while self.cursor + window <= self.buffer.len() {
            let taps = &self.taps[self.phase * window..][..window];
            let input = &self.buffer[self.cursor..][..window];
            out.push(taps.iter().zip(input).map(|(tap, x)| tap * x).sum());

            self.phase += self.down;
            self.cursor += self.phase / self.up;
            self.phase %= self.up;
        }

        // Drop what no later output needs; zero the vacated tail.
        // 後の出力に要らない分を捨て、空いた末尾をゼロにする。
        let used = self.cursor.min(self.buffer.len());
        let kept = self.buffer.len() - used;
        self.buffer.copy_within(used.., 0);
        self.buffer[kept..].fill(0.0);
        self.buffer.truncate(kept);
        self.cursor -= used;
    }
}

/// Number of output samples for `input` samples. `input` 個の入力に対する出力の数。
pub(crate) fn output_len(input: usize, from: u32, to: u32) -> usize {
    (input * to as usize).div_ceil(from as usize)
}

/// Low-pass taps for every phase, each row summing to 1 so a constant input
/// keeps its level.
/// 位相ごとの低域通過フィルター。各行の和を 1 にして、一定の入力の大きさを保つ。
fn design(up: usize, down: usize) -> (usize, Vec<f32>) {
    let cutoff = ROLLOFF * (up as f64 / down as f64).min(1.0);
    let half = (ZEROS / cutoff).ceil() as usize;
    let window = 2 * half;
    let mut taps = Vec::with_capacity(up * window);

    for phase in 0..up {
        let offset = phase as f64 / up as f64;
        let row: Vec<f64> = (0..window)
            .map(|tap| {
                let distance = tap as f64 - (half as f64 - 1.0) - offset;
                sinc(cutoff * distance) * kaiser(distance / half as f64)
            })
            .collect();

        let sum: f64 = row.iter().sum();
        taps.extend(row.iter().map(|tap| (tap / sum) as f32));
    }
    (half, taps)
}

fn sinc(x: f64) -> f64 {
    if x.abs() < 1e-12 {
        return 1.0;
    }
    (PI * x).sin() / (PI * x)
}

/// Kaiser window over -1..1, zero outside. -1〜1 のカイザー窓。外は 0。
fn kaiser(x: f64) -> f64 {
    if x.abs() >= 1.0 {
        return 0.0;
    }
    bessel_i0(KAISER_BETA * (1.0 - x * x).sqrt()) / bessel_i0(KAISER_BETA)
}

/// Modified Bessel function of the first kind, order 0 (power series).
/// 第 1 種変形ベッセル関数の 0 次（べき級数）。
fn bessel_i0(x: f64) -> f64 {
    let mut sum = 1.0;
    let mut term = 1.0;
    let mut k = 1.0;

    while term > sum * 1e-16 {
        term *= (x / (2.0 * k)) * (x / (2.0 * k));
        sum += term;
        k += 1.0;
    }
    sum
}

fn gcd(a: usize, b: usize) -> usize {
    if b == 0 {
        return a;
    }
    gcd(b, a % b)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATES: [u32; 7] = [8_000, 16_000, 22_050, 24_000, 32_000, 44_100, 48_000];
    const TARGETS: [u32; 2] = [8_000, 16_000];

    fn tone(hz: f64, rate: u32, samples: usize) -> Vec<f32> {
        (0..samples)
            .map(|n| (2.0 * PI * hz * n as f64 / f64::from(rate)).sin() as f32)
            .collect()
    }

    fn convert(input: &[f32], from: u32, to: u32) -> Vec<f32> {
        let mut out = Vec::new();
        let mut resampler = Resampler::new(from, to);
        resampler.feed(input.iter().copied(), &mut out);
        resampler.finish(&mut out);
        out
    }

    fn rms(x: &[f32]) -> f64 {
        (x.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>() / x.len() as f64).sqrt()
    }

    #[test]
    fn keeps_a_tone_in_place() {
        // A 1 kHz tone must come out as the same tone, sample for sample.
        for (from, to) in RATES.into_iter().flat_map(|f| TARGETS.map(|t| (f, t))) {
            let input = tone(1_000.0, from, from as usize);
            let out = convert(&input, from, to);
            let ideal = tone(1_000.0, to, out.len());

            assert_eq!(out.len(), output_len(input.len(), from, to));
            let middle = to as usize / 10..out.len() - to as usize / 10;
            let worst = middle
                .map(|n| (out[n] - ideal[n]).abs())
                .fold(0.0, f32::max);
            assert!(worst < 2e-3, "{from} -> {to}: error {worst}");
        }
    }

    #[test]
    fn removes_what_would_alias() {
        // 5 kHz cannot exist at 8 kHz; it must not fold back to 3 kHz.
        for from in [16_000, 44_100, 48_000] {
            let out = convert(&tone(5_000.0, from, from as usize), from, 8_000);

            let level = 20.0 * (rms(&out[800..7_200]) * 2f64.sqrt()).log10();
            assert!(level < -70.0, "{from}: {level} dB");
        }
    }

    #[test]
    fn same_rate_is_untouched() {
        let input = tone(440.0, 8_000, 1_000);

        assert_eq!(convert(&input, 8_000, 8_000), input);
    }

    #[test]
    fn chunking_does_not_change_the_output() {
        let input = tone(700.0, 44_100, 30_000);
        let whole = convert(&input, 44_100, 8_000);

        let mut out = Vec::new();
        let mut resampler = Resampler::new(44_100, 8_000);
        for (index, chunk) in input.chunks(337).enumerate() {
            let (head, tail) = chunk.split_at(index % chunk.len());
            resampler.feed(head.iter().copied(), &mut out);
            resampler.feed(tail.iter().copied(), &mut out);
        }
        resampler.finish(&mut out);

        assert_eq!(out, whole);
    }

    #[test]
    fn short_and_empty_inputs_work() {
        assert!(convert(&[], 48_000, 8_000).is_empty());
        assert_eq!(convert(&[0.5], 48_000, 8_000).len(), 1);
        assert_eq!(convert(&[0.5; 7], 8_000, 16_000).len(), 14);
    }
}
