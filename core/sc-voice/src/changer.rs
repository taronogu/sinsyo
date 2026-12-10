//! Voice changer: WORLD analysis, a new pitch and shifted formants, then
//! WORLD synthesis (spec 8.3.1).
//!
//! ```text
//!  voice ─▶ F0 track ─▶ move the median to the target, shrink the range
//!    │                                   │
//!    └─▶ per piece: envelope ─▶ stretch along frequency ─▶ synthesis ─▶ join
//! ```
//!
//! The signal is cut into pieces so that memory stays small and the pieces
//! run on several cores. The cuts depend on the F0 track alone, never on the
//! number of cores, so the same input always gives the same output.
//! 信号を区間に分けて、メモリを抑え、複数のコアで処理する。切る位置は F0 の列
//! だけで決まり、コア数によらない。同じ入力からは必ず同じ出力になる。

use std::f64::consts::TAU;
use std::ops::Range;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread::JoinHandle;

use sc_world_sys as world;
use zeroize::Zeroizing;

use crate::VoiceError;

/// Sample rate the changer works at: keeps the band above 4 kHz that a
/// downward formant shift moves into the codec's band.
/// 加工のサンプリング周波数。フォルマントを下げると 4 kHz より上の帯域が符号化の
/// 帯域に入ってくるので、そこまで持っておく。
pub(crate) const CHANGER_RATE: u32 = 16_000;

/// Share of the speaker's pitch movement that is kept (evaluated preset).
/// 話者の抑揚のうち残す割合（評価したプリセットの値）。
const HUMAN_RANGE: f64 = 0.7;
/// Ceiling of the noise share for the machine voice: removes the breath.
/// 機械音声での雑音の割合の上限。息の成分を消す。
const MACHINE_BREATH: f64 = 0.05;
/// Ring modulation of the machine voice. 機械音声のリング変調。
const RING_HZ: f64 = 50.0;
const RING_DEPTH: f64 = 0.7;
/// Highest peak of the changed voice (-1 dB): resampling and the codec
/// overshoot a little, and this keeps them below full scale.
/// 加工後の声のピークの上限（-1 dB）。周波数変換と符号化で少し行き過ぎるので、
/// それでも最大振幅に届かないようにする。
const CEILING: f64 = 0.89;

/// Pitch is tracked in chunks of this many frames (4 s), each with a margin
/// (1 s) on both sides so that a chunk edge is not an edge for the tracker.
/// Short chunks leave little to track once the recording ends.
/// F0 はこのフレーム数（4 秒）ごとに追う。両側に余白（1 秒）を付け、区切りの端が
/// 追跡にとっての端にならないようにする。区切りが短いと、録音後に残る分が減る。
const PITCH_CHUNK: usize = 800;
const PITCH_MARGIN: usize = 200;
/// Chunks tracked at once, while recording and at the end. Tracking one
/// chunk takes about 40 MB, so these bound the memory.
/// 同時に追う区切りの数（録音中と、最後）。1 つ追うのに約 40 MB 使うので、
/// これでメモリの上限が決まる。
const EARLY_TRACKERS: usize = 2;
const LATE_TRACKERS: usize = 2;

/// Longest piece that is analysed and synthesised at once (2 s of frames).
/// 一度に分析・合成する区間の最長（2 秒分のフレーム）。
const PIECE: usize = 400;
/// Frames rendered beyond each end of a piece: longer than half a synthesis
/// window, so the joined region is complete on both sides.
/// 区間の両端の外側まで合成するフレーム数。合成窓の半分より長く、つなぎ目の
/// 両側がそろう。
const PIECE_PAD: usize = 16;
/// Unvoiced frames wanted on each side of a cut; the cross-fade stays inside.
/// 切る位置の両側に求める無声フレーム数。つなぎのフェードがこの中に収まる。
const CUT_GAP: usize = 2;
/// Pieces rendered at once; each takes about 4 MB. 同時に合成する区間の数。1 つ約 4 MB。
const RENDERERS: usize = 8;

/// How the voiced part is rebuilt. 有声部分の作り直し方。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Timbre {
    Human,
    /// No breath, plus ring modulation. 息を消し、リング変調をかける。
    Machine,
}

/// One preset's parameters. プリセット 1 つの値。
#[derive(Debug, Clone, Copy)]
pub(crate) struct Voice {
    /// Median F0 to move to, in Hz. 移す先の F0 の中央値。
    target_hz: f64,
    /// Formant scale: below 1 lowers them. フォルマントの倍率。1 未満で下がる。
    formant: f64,
    /// Share of the pitch movement kept; 0 is a monotone. 残す抑揚の割合。0 は一本調子。
    range: f64,
    timbre: Timbre,
}

impl Voice {
    pub(crate) const MALE: Voice = Voice {
        target_hz: 115.0,
        formant: 0.88,
        range: HUMAN_RANGE,
        timbre: Timbre::Human,
    };
    pub(crate) const FEMALE: Voice = Voice {
        target_hz: 220.0,
        formant: 1.15,
        range: HUMAN_RANGE,
        timbre: Timbre::Human,
    };
    pub(crate) const MACHINE: Voice = Voice {
        target_hz: 110.0,
        formant: 0.95,
        range: 0.0,
        timbre: Timbre::Machine,
    };
}

/// Changes the voice of `pcm` (at [`CHANGER_RATE`], -1..1); same length out.
/// `tracker` must have followed this same `pcm`.
/// `pcm`（[`CHANGER_RATE`]、-1〜1）の声を変える。出力は同じ長さ。`tracker` は
/// この `pcm` を追ってきたものであること。
pub(crate) fn change(voice: &Voice, pcm: &[f32], tracker: Tracker) -> Result<Vec<f32>, VoiceError> {
    let x = Zeroizing::new(widen(pcm));

    // Too short to analyse: send silence, never the unchanged voice.
    // 分析できないほど短いときは無音にする。元の声のままは送らない。
    let source = match tracker.finish(&x) {
        Ok(f0) => f0,
        Err(world::Error::Length) => return Ok(vec![0.0; pcm.len()]),
        Err(_) => return Err(VoiceError::Changer),
    };
    let target = retune(&source, voice);

    let pieces = pieces(&cut_points(&target));
    let rendered = par_map(&pieces, RENDERERS, |piece| {
        render(&x, &source, &target, piece, voice)
    });

    let mut y = vec![0.0f64; x.len()];
    for (piece, samples) in pieces.iter().zip(rendered) {
        mix(&mut y, piece, &samples.map_err(|_| VoiceError::Changer)?);
    }

    if voice.timbre == Timbre::Machine {
        ring_modulate(&mut y);
    }
    fit_ceiling(&mut y);
    Ok(y.iter().map(|v| *v as f32).collect())
}

/// Tracks F0 while the recording is still running, chunk by chunk in the
/// background, so little of this slow step is left for the end.
///
/// ```text
///  seconds  0 ........ 4 ........ 8 ........ 12
///  chunk 0  [=========]+1 s             starts when 5 s are recorded
///  chunk 1       1 s+[=========]+1 s    starts when 9 s are recorded
///  the rest: tracked in `finish`
/// ```
///
/// A chunk gives the same F0 whether it runs early or at the end. Each job
/// works on its own copy of the samples and wipes it when done, also after
/// the recording is dropped.
/// 録音中から F0 を区切りごとに裏で追い、時間のかかるこの処理を最後に残さない。
/// 区切りの結果は、先に走らせても最後に走らせても同じ。各処理はサンプルの写しを
/// 持ち、終わると消す。録音が捨てられた後でも同じ。
pub(crate) struct Tracker {
    /// One running or finished job per chunk, in order. 区切りごとの処理。順に並ぶ。
    jobs: Vec<JoinHandle<Tracked>>,
}

type Tracked = Result<Vec<f64>, world::Error>;

impl Tracker {
    pub(crate) fn new() -> Self {
        Self { jobs: Vec::new() }
    }

    /// Starts the next chunks whose samples, margin included, are all in
    /// `pcm`, as long as fewer than [`EARLY_TRACKERS`] are running.
    /// 余白も含めて `pcm` に入りきった次の区切りの処理を始める。同時に走るのは
    /// [`EARLY_TRACKERS`] 個まで。
    pub(crate) fn advance(&mut self, pcm: &[f32]) {
        let hop = world::hop(CHANGER_RATE);

        loop {
            let start = self.jobs.len() * PITCH_CHUNK;
            let chunk = start..start + PITCH_CHUNK;
            let window = chunk_window(&chunk, hop);
            let running = self.jobs.iter().filter(|job| !job.is_finished()).count();
            if window.end > pcm.len() || running >= EARLY_TRACKERS {
                return;
            }

            let x = Zeroizing::new(widen(&pcm[window]));
            let job = move || track_chunk(&x, &chunk, hop);
            // If no thread can start now, `finish` tracks the chunk instead.
            // 今スレッドを作れなければ、この区切りは `finish` で追う。
            let Ok(handle) = std::thread::Builder::new().spawn(job) else {
                return;
            };
            self.jobs.push(handle);
        }
    }

    /// F0 of every frame of `x`: collects the early chunks, tracks the rest.
    /// `x` の全フレームの F0。先に追った区切りを集め、残りをここで追う。
    fn finish(self, x: &[f64]) -> Tracked {
        let hop = world::hop(CHANGER_RATE);
        let frames = x.len() / hop + 1;
        let chunks: Vec<Range<usize>> = (0..frames)
            .step_by(PITCH_CHUNK)
            .map(|start| start..(start + PITCH_CHUNK).min(frames))
            .collect();

        let late = &chunks[self.jobs.len().min(chunks.len())..];
        let tracked_late = par_map(late, LATE_TRACKERS, |chunk| {
            let window = chunk_window(chunk, hop);
            track_chunk(&x[window.start..window.end.min(x.len())], chunk, hop)
        });
        let tracked_early = self
            .jobs
            .into_iter()
            .map(|job| job.join().unwrap_or(Err(world::Error::Value)));

        let mut f0 = Vec::with_capacity(frames);
        for chunk in tracked_early.chain(tracked_late) {
            f0.extend(chunk?);
        }
        Ok(f0)
    }
}

/// Samples a chunk is tracked from: its frames plus the margin on both sides.
/// 区切りを追うのに使うサンプル。自分のフレームと両側の余白。
fn chunk_window(chunk: &Range<usize>, hop: usize) -> Range<usize> {
    chunk.start.saturating_sub(PITCH_MARGIN) * hop..(chunk.end + PITCH_MARGIN) * hop
}

/// F0 of the chunk's own frames, given the samples of its window.
/// 区切りの窓のサンプルから、区切り自身のフレームの F0 を求める。
fn track_chunk(window: &[f64], chunk: &Range<usize>, hop: usize) -> Tracked {
    let skipped = chunk.start - chunk_window(chunk, hop).start / hop;
    let pitch = world::pitch(window, CHANGER_RATE)?;

    Ok(pitch.f0[skipped..skipped + chunk.len()].to_vec())
}

fn widen(pcm: &[f32]) -> Vec<f64> {
    pcm.iter().map(|v| f64::from(*v)).collect()
}

/// Moves the median of log F0 to the target and scales the movement around
/// it: removes the speaker's own pitch level and part of the intonation.
/// 対数 F0 の中央値を目標へ移し、その周りの動きを縮める。話者固有の高さと、
/// 抑揚の一部を消す。
fn retune(f0: &[f64], voice: &Voice) -> Vec<f64> {
    let is_voiced = |hz: &f64| *hz > world::UNVOICED;
    let mut logs: Vec<f64> = f0
        .iter()
        .filter(|hz| is_voiced(hz))
        .map(|hz| hz.ln())
        .collect();
    if logs.is_empty() {
        return f0.to_vec();
    }

    let median = median(&mut logs);
    let move_one = |hz: &f64| {
        if !is_voiced(hz) {
            return world::UNVOICED;
        }
        (voice.target_hz.ln() + (hz.ln() - median) * voice.range).exp()
    };
    f0.iter().map(move_one).collect()
}

/// Median; the mean of the two middle values for an even count.
/// 中央値。偶数個なら中央の 2 つの平均。
fn median(values: &mut [f64]) -> f64 {
    values.sort_by(f64::total_cmp);
    let middle = values.len() / 2;

    if values.len() % 2 == 1 {
        return values[middle];
    }
    (values[middle - 1] + values[middle]) / 2.0
}

/// Frame indices where the signal is cut, from 0 to the frame count. A cut
/// goes into an unvoiced gap when one is near, where a join cannot be heard.
/// 信号を切るフレーム番号の列（0 からフレーム数まで）。近くに無声の隙間があれば
/// そこで切る。そこならつなぎ目は聞こえない。
fn cut_points(f0: &[f64]) -> Vec<usize> {
    let is_gap = |cut: &usize| {
        f0[cut - CUT_GAP..cut + CUT_GAP]
            .iter()
            .all(|hz| *hz == world::UNVOICED)
    };
    let mut cuts = vec![0];
    let mut start = 0;

    // Stop while the rest still makes a piece of at least half the length.
    // 残りが区間の半分以上の長さになるところで止める。
    while f0.len() - start > PIECE + PIECE / 2 {
        let latest = start + PIECE;
        let cut = (start + PIECE / 2..=latest)
            .rev()
            .find(is_gap)
            .unwrap_or(latest);

        cuts.push(cut);
        start = cut;
    }

    cuts.push(f0.len());
    cuts
}

/// A stretch of frames rendered in one go. 一度に合成するフレームの範囲。
struct Piece {
    /// Frames this piece is responsible for. この区間が受け持つフレーム。
    core: Range<usize>,
    /// Frames rendered, with padding. 余白を含めて合成するフレーム。
    padded: Range<usize>,
    first: Edge,
    last: Edge,
}

/// Whether a piece end touches the signal's end or another piece.
/// 区間の端が、信号の端か、隣の区間か。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Edge {
    Signal,
    Joined,
}

fn pieces(cuts: &[usize]) -> Vec<Piece> {
    let frames = cuts[cuts.len() - 1];
    let edge = |frame: usize| {
        if frame == 0 || frame == frames {
            return Edge::Signal;
        }
        Edge::Joined
    };

    cuts.windows(2)
        .map(|pair| Piece {
            core: pair[0]..pair[1],
            padded: pair[0].saturating_sub(PIECE_PAD)..(pair[1] + PIECE_PAD).min(frames),
            first: edge(pair[0]),
            last: edge(pair[1]),
        })
        .collect()
}

/// Analyses one piece of `x`, applies the voice and synthesises it.
/// `x` の 1 区間を分析し、声を変えて合成する。
fn render(
    x: &[f64],
    source: &[f64],
    target: &[f64],
    piece: &Piece,
    voice: &Voice,
) -> Result<Vec<f64>, world::Error> {
    let seconds_per_frame = world::FRAME_MS / 1000.0;
    let times: Vec<f64> = piece
        .padded
        .clone()
        .map(|frame| frame as f64 * seconds_per_frame)
        .collect();

    let mut spectra = world::analyze(x, CHANGER_RATE, &times, &source[piece.padded.clone()])?;
    shift_formants(&mut spectra, voice.formant);
    if voice.timbre == Timbre::Machine {
        // Fully periodic buzz: drops breathiness, a speaker cue.
        // 完全に周期的な音にして、息の成分（話者の手掛かり）を消す。
        for share in &mut spectra.aperiodicity {
            *share = share.min(MACHINE_BREATH);
        }
    }

    let hop = world::hop(CHANGER_RATE);
    let samples = (piece.padded.len() * hop).min(x.len() - piece.padded.start * hop);
    world::synthesize(
        &target[piece.padded.clone()],
        &spectra,
        CHANGER_RATE,
        samples,
    )
}

/// Stretches every envelope along frequency by `scale`.
/// 包絡を周波数方向に `scale` 倍に伸縮する。
fn shift_formants(spectra: &mut world::Spectra, scale: f64) {
    let last = spectra.width - 1;
    let mut row = vec![0.0; spectra.width];

    for envelope in spectra.envelope.chunks_exact_mut(spectra.width) {
        row.copy_from_slice(envelope);

        for (bin, value) in envelope.iter_mut().enumerate() {
            let from = (bin as f64 / scale).min(last as f64);
            let low = from.floor() as usize;
            let high = (low + 1).min(last);
            let share = from - low as f64;
            *value = row[low] * (1.0 - share) + row[high] * share;
        }
    }
}

/// Adds a rendered piece into `y`, cross-fading over the joins.
/// 合成した区間を `y` に足す。つなぎ目はクロスフェードする。
fn mix(y: &mut [f64], piece: &Piece, samples: &[f64]) {
    let hop = world::hop(CHANGER_RATE);
    let fade = (CUT_GAP * hop) as f64;
    let offset = piece.padded.start * hop;
    let start = (piece.core.start * hop) as f64;
    let end = (piece.core.end * hop) as f64;

    for (index, sample) in samples.iter().enumerate() {
        let at = (offset + index) as f64;
        let rise = match piece.first {
            Edge::Signal => 1.0,
            Edge::Joined => ramp((at - (start - fade)) / (2.0 * fade)),
        };
        let fall = match piece.last {
            Edge::Signal => 1.0,
            Edge::Joined => ramp(((end + fade) - at) / (2.0 * fade)),
        };

        y[offset + index] += sample * rise * fall;
    }
}

fn ramp(x: f64) -> f64 {
    x.clamp(0.0, 1.0)
}

/// Partial ring modulation gives the metallic timbre.
/// 部分的なリング変調で金属的な音色にする。
fn ring_modulate(y: &mut [f64]) {
    for (index, sample) in y.iter_mut().enumerate() {
        let phase = TAU * RING_HZ * index as f64 / f64::from(CHANGER_RATE);
        *sample *= (1.0 - RING_DEPTH) + RING_DEPTH * phase.sin();
    }
}

/// Scales the whole signal down when its peak passes the ceiling, so nothing
/// is clipped.
/// ピークが上限を超えたら全体を下げる。クリップさせない。
fn fit_ceiling(y: &mut [f64]) {
    let peak = y.iter().fold(0.0f64, |peak, v| peak.max(v.abs()));
    if peak <= CEILING {
        return;
    }

    for sample in y {
        *sample *= CEILING / peak;
    }
}

/// Runs `work` on every item, on at most `limit` cores at once; results keep
/// the item order.
/// 各要素の `work` を、同時に最大 `limit` 個のコアで実行する。結果は要素の順に並ぶ。
fn par_map<T: Sync, R: Send>(items: &[T], limit: usize, work: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let cores = std::thread::available_parallelism().map_or(1, usize::from);
    let threads = cores.min(limit).min(items.len());
    let next = AtomicUsize::new(0);

    let claim_all = || {
        let mut done = Vec::new();
        loop {
            let index = next.fetch_add(1, Ordering::Relaxed);
            let Some(item) = items.get(index) else {
                return done;
            };
            done.push((index, work(item)));
        }
    };

    let mut done: Vec<(usize, R)> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..threads).map(|_| scope.spawn(claim_all)).collect();
        workers
            .into_iter()
            .flat_map(|worker| match worker.join() {
                Ok(done) => done,
                Err(panic) => std::panic::resume_unwind(panic),
            })
            .collect()
    });

    done.sort_by_key(|(index, _)| *index);
    done.into_iter().map(|(_, result)| result).collect()
}

#[cfg(test)]
#[path = "../tests/support/speech.rs"]
mod speech;

#[cfg(test)]
mod tests {
    use super::*;

    fn voice(seconds: f64) -> Vec<f32> {
        speech::speech(CHANGER_RATE, seconds, 170.0)
            .iter()
            .map(|v| f32::from(*v) / 32_768.0)
            .collect()
    }

    #[test]
    fn early_tracking_gives_the_same_voice() {
        // 11 s: two chunks are tracked while "recording", the third at the end.
        let pcm = voice(11.0);
        let mut early = Tracker::new();
        for end in (0..=pcm.len()).step_by(4000) {
            early.advance(&pcm[..end]);
        }
        assert_eq!(early.jobs.len(), 2);

        let with_early = change(&Voice::MALE, &pcm, early).unwrap();
        let all_late = change(&Voice::MALE, &pcm, Tracker::new()).unwrap();

        assert!(with_early == all_late);
    }

    #[test]
    fn output_is_finite_and_within_full_scale() {
        let pcm = voice(2.0);

        for preset in [Voice::MALE, Voice::FEMALE, Voice::MACHINE] {
            let out = change(&preset, &pcm, Tracker::new()).unwrap();

            assert_eq!(out.len(), pcm.len());
            assert!(
                out.iter()
                    .all(|v| v.is_finite() && v.abs() <= CEILING as f32)
            );
        }
    }

    #[test]
    fn too_short_input_becomes_silence() {
        for samples in [0, 1, 1279] {
            let out = change(&Voice::MALE, &vec![0.3; samples], Tracker::new()).unwrap();

            assert_eq!(out, vec![0.0; samples]);
        }
    }

    #[test]
    fn peak_is_brought_down_to_the_ceiling() {
        let mut loud = [0.5, -2.0, 1.0];
        let mut quiet = [0.5, -0.25];

        fit_ceiling(&mut loud);
        fit_ceiling(&mut quiet);

        assert_eq!(loud, [0.25 * CEILING, -CEILING, 0.5 * CEILING]);
        assert_eq!(quiet, [0.5, -0.25]);
    }

    #[test]
    fn retune_moves_the_median_and_shrinks_the_range() {
        let f0 = [0.0, 100.0, 200.0, 400.0, 0.0];

        let tuned = retune(&f0, &Voice::MALE);

        // Median 200 -> 115; one octave away becomes 0.7 octave away.
        assert_eq!(tuned[0], 0.0);
        assert!((tuned[2] - 115.0).abs() < 1e-9);
        assert!((tuned[3] / tuned[2] - 2f64.powf(0.7)).abs() < 1e-9);
        assert!((tuned[2] / tuned[1] - 2f64.powf(0.7)).abs() < 1e-9);
    }

    #[test]
    fn machine_is_a_monotone() {
        let tuned = retune(&[90.0, 0.0, 180.0, 333.0], &Voice::MACHINE);

        assert!((tuned[0] - 110.0).abs() < 1e-9);
        assert_eq!(tuned[1], 0.0);
        assert!((tuned[2] - 110.0).abs() < 1e-9);
        assert!((tuned[3] - 110.0).abs() < 1e-9);
    }

    #[test]
    fn median_of_even_count_is_the_middle_mean() {
        assert_eq!(median(&mut [3.0, 1.0, 2.0]), 2.0);
        assert_eq!(median(&mut [4.0, 1.0, 3.0, 2.0]), 2.5);
    }

    #[test]
    fn cuts_fall_into_unvoiced_gaps() {
        let mut f0 = vec![150.0; 1000];
        f0[330..340].fill(0.0);

        let cuts = cut_points(&f0);

        // 338 is the latest frame in 200..=400 with two unvoiced on each side;
        // no gap follows, so the next cut is forced one piece later.
        assert_eq!(cuts, [0, 338, 738, 1000]);
    }

    #[test]
    fn short_signals_are_one_piece() {
        assert_eq!(cut_points(&[0.0; 17]), [0, 17]);
        assert_eq!(cut_points(&vec![0.0; PIECE + PIECE / 2]), [0, 600]);
    }

    #[test]
    fn formant_shift_moves_a_peak() {
        let width = 513;
        let mut envelope = vec![1.0; width];
        envelope[100] = 9.0;
        let mut spectra = world::Spectra {
            width,
            envelope,
            aperiodicity: vec![0.0; width],
        };

        shift_formants(&mut spectra, 1.15);

        let peak = (0..width)
            .max_by(|a, b| spectra.envelope[*a].total_cmp(&spectra.envelope[*b]))
            .unwrap();
        assert_eq!(peak, 115);
    }

    #[test]
    fn joined_pieces_sum_to_one() {
        let cuts = [0, 300, 700, 1000];
        let hop = world::hop(CHANGER_RATE);
        let mut y = vec![0.0; (cuts[3] - 1) * hop + 40];

        for piece in pieces(&cuts) {
            let samples = (piece.padded.len() * hop).min(y.len() - piece.padded.start * hop);
            mix(&mut y, &piece, &vec![1.0; samples]);
        }

        assert!(y.iter().all(|v| (v - 1.0).abs() < 1e-12));
    }

    #[test]
    fn par_map_keeps_the_order() {
        let items: Vec<usize> = (0..100).collect();

        let doubled: Vec<usize> = (0..200).step_by(2).collect();

        assert_eq!(par_map(&items, 8, |n| n * 2), doubled);
        assert_eq!(par_map(&items, 1, |n| n * 2), doubled);
        assert!(par_map(&[] as &[usize], 8, |n| *n).is_empty());
    }
}
