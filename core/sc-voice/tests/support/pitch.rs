//! Small autocorrelation pitch estimator, independent of WORLD, to check
//! what the voice changer produced.
//! WORLD とは別の、自己相関による簡単な F0 推定。声の加工の結果を確かめる。

/// Search range in Hz. 探す範囲。
const LOW_HZ: f64 = 60.0;
const HIGH_HZ: f64 = 400.0;
/// Analysis window and step in seconds. 分析窓と間隔（秒）。
const WINDOW: f64 = 0.04;
const STEP: f64 = 0.01;
/// Least normalised correlation of a voiced frame. 有声とみなす相関の下限。
const VOICED: f64 = 0.6;
/// Frames quieter than this share of the loudest frame are skipped.
/// 最大のフレームに対してこの割合より小さいフレームは飛ばす。
const QUIET: f64 = 0.05;
/// A shorter lag wins when its peak is this close to the best: avoids
/// reporting half the pitch.
/// 最良に近い山があれば短い方の周期を採る。半分の高さを答えるのを避ける。
const OCTAVE_GUARD: f64 = 0.9;

/// F0 of every voiced frame, in Hz. 有声フレームごとの F0。
pub fn track(pcm: &[i16], rate: u32) -> Vec<f64> {
    let rate = f64::from(rate);
    let window = (WINDOW * rate) as usize;
    let step = (STEP * rate) as usize;
    let x: Vec<f64> = pcm.iter().map(|v| f64::from(*v)).collect();

    let energy = |frame: &[f64]| frame.iter().map(|v| v * v).sum::<f64>();
    let loudest = x
        .windows(window)
        .step_by(step)
        .map(energy)
        .fold(0.0, f64::max);

    x.windows(window)
        .step_by(step)
        .filter(|frame| energy(frame) > loudest * QUIET * QUIET)
        .filter_map(|frame| frame_pitch(frame, rate))
        .collect()
}

/// Median of a track; `None` when nothing is voiced. 中央値。有声がなければ `None`。
pub fn median(track: &[f64]) -> Option<f64> {
    let mut sorted = track.to_vec();
    sorted.sort_by(f64::total_cmp);
    sorted.get(sorted.len() / 2).copied()
}

/// Spread of a track in semitones: half the 10th–90th percentile range.
/// 列の広がり（半音）。10〜90 パーセンタイルの幅の半分。
pub fn spread(track: &[f64]) -> Option<f64> {
    let mut sorted = track.to_vec();
    sorted.sort_by(f64::total_cmp);
    let low = sorted.get(sorted.len() / 10)?;
    let high = sorted.get(sorted.len() * 9 / 10)?;
    Some(12.0 * (high / low).log2() / 2.0)
}

fn frame_pitch(frame: &[f64], rate: f64) -> Option<f64> {
    let shortest = (rate / HIGH_HZ) as usize;
    let longest = (rate / LOW_HZ) as usize;
    let correlation: Vec<f64> = (0..=longest + 1).map(|lag| correlate(frame, lag)).collect();

    let is_peak = |lag: &usize| {
        correlation[*lag] > correlation[lag - 1] && correlation[*lag] >= correlation[lag + 1]
    };
    let peaks: Vec<usize> = (shortest..=longest).filter(is_peak).collect();
    let best = peaks
        .iter()
        .map(|lag| correlation[*lag])
        .fold(f64::MIN, f64::max);
    if best < VOICED {
        return None;
    }

    let lag = *peaks
        .iter()
        .find(|lag| correlation[**lag] >= best * OCTAVE_GUARD)?;
    Some(rate / refine(&correlation, lag))
}

/// Normalised correlation of the frame with itself `lag` samples later.
/// フレームと、`lag` サンプル後の自分自身との正規化相関。
fn correlate(frame: &[f64], lag: usize) -> f64 {
    let (head, tail) = (&frame[..frame.len() - lag], &frame[lag..]);
    let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(p, q)| p * q).sum::<f64>();
    let scale = (dot(head, head) * dot(tail, tail)).sqrt();

    if scale == 0.0 {
        return 0.0;
    }
    dot(head, tail) / scale
}

/// Parabolic fit around the peak for a fractional lag. 山の周りを放物線で補間する。
fn refine(correlation: &[f64], lag: usize) -> f64 {
    let (before, at, after) = (correlation[lag - 1], correlation[lag], correlation[lag + 1]);
    let curve = before - 2.0 * at + after;

    if curve == 0.0 {
        return lag as f64;
    }
    lag as f64 + 0.5 * (before - after) / curve
}
