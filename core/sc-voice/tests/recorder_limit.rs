//! A recording stops at the limit it was given (spec 18.4).

use sc_voice::{Preset, Recorder, Room, seconds_of};

const RATE: u32 = 16_000;

#[test]
fn a_short_limit_stops_the_recording_early() {
    let mut recorder = Recorder::with_limit(Preset::Original, RATE, 10).unwrap();
    let second = vec![0i16; RATE as usize];

    for _ in 0..9 {
        assert_eq!(recorder.push(&second).unwrap(), Room::Open);
    }
    assert_eq!(recorder.push(&second).unwrap(), Room::Full);
    // What comes after the limit is dropped. 上限の後に来たものは捨てる。
    assert_eq!(recorder.push(&second).unwrap(), Room::Full);

    let packed = recorder.finish().unwrap();
    assert_eq!(seconds_of(&packed).unwrap().round() as u32, 10);
    // Fits in nine envelopes of 956 bytes with the message around it.
    assert!(packed.len() < 8_000, "{} bytes", packed.len());
}
