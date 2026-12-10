//! Command-line driver for evaluation: runs the recorder and the decoder on
//! WAV files and reports sizes, timings and pitch.
//! 評価用のコマンド。WAV に対して録音側と復号側を動かし、大きさ・時間・F0 を出す。
//!
//! ```text
//! voice_tool encode <original|male|female|machine> <in.wav> <out.bin> [speed]
//! voice_tool decode <in.bin> <out.wav>
//! voice_tool pitch  <in.wav>
//! ```

#[path = "../tests/support/pitch.rs"]
mod pitch;

use std::time::{Duration, Instant};

use sc_voice::{Preset, Recorder};

/// Samples per push, like a microphone callback. 1 回に渡す数。マイクの呼び出しに似せる。
const CHUNK: usize = 1024;
const WAV_HEADER: usize = 44;
const PCM_FORMAT: u16 = 1;
const BITS: u16 = 16;

type Fallible<T> = Result<T, Box<dyn std::error::Error>>;

fn main() -> Fallible<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();

    match args[..] {
        ["encode", preset, input, output] => encode(preset, input, output, "0"),
        ["encode", preset, input, output, speed] => encode(preset, input, output, speed),
        ["decode", input, output] => decode(input, output),
        ["pitch", input] => report_pitch(input),
        _ => Err("usage: voice_tool encode|decode|pitch ...".into()),
    }
}

/// `speed` feeds the recording that many times faster than real time, so the
/// background pitch tracking overlaps the recording as it does on a slower
/// device; 0 feeds it all at once.
/// `speed` は、録音を実時間の何倍の速さで与えるか。裏の F0 の追跡と録音の重なり方が、
/// 遅い端末でのものに近くなる。0 は一度に全部与える。
fn encode(preset: &str, input: &str, output: &str, speed: &str) -> Fallible<()> {
    let preset = match preset {
        "original" => Preset::Original,
        "male" => Preset::Male,
        "female" => Preset::Female,
        "machine" => Preset::Machine,
        _ => return Err("unknown preset".into()),
    };
    let (rate, pcm) = read_wav(input)?;
    let speed: f64 = speed.parse()?;
    let pause = if speed > 0.0 {
        Duration::from_secs_f64(CHUNK as f64 / f64::from(rate) / speed)
    } else {
        Duration::ZERO
    };

    let mut recorder = Recorder::new(preset, rate)?;
    let mut pushing = Duration::ZERO;
    for chunk in pcm.chunks(CHUNK) {
        let started = Instant::now();
        recorder.push(chunk)?;
        pushing += started.elapsed();
        std::thread::sleep(pause);
    }

    let seconds = recorder.seconds();
    let finishing = Instant::now();
    let packed = recorder.finish()?;

    println!(
        "{seconds:.2} s -> {} bytes; push {:.0} ms, finish {:.0} ms",
        packed.len(),
        pushing.as_secs_f64() * 1e3,
        finishing.elapsed().as_secs_f64() * 1e3,
    );
    std::fs::write(output, packed)?;
    Ok(())
}

fn decode(input: &str, output: &str) -> Fallible<()> {
    let packed = std::fs::read(input)?;
    let decoded = sc_voice::decode(&packed)?;

    println!(
        "{:.2} s at {} Hz",
        sc_voice::seconds_of(&packed)?,
        decoded.sample_rate
    );
    write_wav(output, decoded.sample_rate, &decoded.pcm)
}

fn report_pitch(input: &str) -> Fallible<()> {
    let (rate, pcm) = read_wav(input)?;
    let track = pitch::track(&pcm, rate);
    let (Some(median), Some(spread)) = (pitch::median(&track), pitch::spread(&track)) else {
        println!("no voiced frames");
        return Ok(());
    };

    println!(
        "median {median:.1} Hz, spread ±{spread:.2} semitones, {} frames",
        track.len()
    );
    Ok(())
}

/// Reads 16-bit mono PCM from a RIFF file, skipping chunks it does not know.
/// RIFF から 16 ビット・モノラルの PCM を読む。知らないチャンクは飛ばす。
fn read_wav(path: &str) -> Fallible<(u32, Vec<i16>)> {
    let bytes = std::fs::read(path)?;
    let mut rest = bytes.get(12..).ok_or("not a WAV file")?;
    let mut rate = None;

    while let Some((header, body)) = rest.split_first_chunk::<8>() {
        let size = u32::from_le_bytes([header[4], header[5], header[6], header[7]]) as usize;
        let size = size.min(body.len());
        let (chunk, tail) = body.split_at(size);

        match &header[..4] {
            b"fmt " => rate = Some(read_format(chunk)?),
            b"data" => {
                let pairs = chunk.as_chunks::<2>().0;
                let pcm = pairs.iter().map(|pair| i16::from_le_bytes(*pair)).collect();
                return Ok((rate.ok_or("no fmt chunk")?, pcm));
            }
            _ => {}
        }
        rest = tail.get(size % 2..).unwrap_or_default();
    }
    Err("no data chunk".into())
}

fn read_format(chunk: &[u8]) -> Fallible<u32> {
    let field = |at: usize| Some(u16::from_le_bytes([*chunk.get(at)?, *chunk.get(at + 1)?]));
    let is_mono_pcm =
        field(0) == Some(PCM_FORMAT) && field(2) == Some(1) && field(14) == Some(BITS);
    if !is_mono_pcm {
        return Err("need 16-bit mono PCM".into());
    }

    let rate = chunk.get(4..8).ok_or("short fmt chunk")?;
    Ok(u32::from_le_bytes([rate[0], rate[1], rate[2], rate[3]]))
}

fn write_wav(path: &str, rate: u32, pcm: &[i16]) -> Fallible<()> {
    let data = (pcm.len() * 2) as u32;
    let mut bytes = Vec::with_capacity(WAV_HEADER + pcm.len() * 2);

    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(data + WAV_HEADER as u32 - 8).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&PCM_FORMAT.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&rate.to_le_bytes());
    bytes.extend_from_slice(&(rate * 2).to_le_bytes());
    bytes.extend_from_slice(&2u16.to_le_bytes());
    bytes.extend_from_slice(&BITS.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&data.to_le_bytes());
    for sample in pcm {
        bytes.extend_from_slice(&sample.to_le_bytes());
    }

    std::fs::write(path, bytes)?;
    Ok(())
}
