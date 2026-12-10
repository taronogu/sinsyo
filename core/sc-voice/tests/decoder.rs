//! The decoder against damaged and hostile input. 壊れた入力・悪意ある入力に対する復号。

mod support;

use sc_voice::{DECODED_RATE, MAX_PACKED, MAX_SECONDS, Preset, VoiceError};
use support::{Random, record, speech};

const HEADER: [u8; 2] = [1, 60];
/// Most packets of 60 ms a message may hold: 80 s, plus one for the
/// encoder's look-ahead.
/// 60 ms のパケットの最大数。80 秒分と、符号器の先読みの 1 つ。
const MAX_PACKETS: usize = (MAX_SECONDS as usize * 1000) / 60 + 1;
const MAX_SAMPLES: usize = MAX_PACKETS * 480;
const ROUNDS: usize = 3000;

fn valid_message() -> Vec<u8> {
    record(Preset::Original, 8_000, &speech::speech(8_000, 1.5, 150.0))
}

/// Decoding must agree with the duration query and stay within the cap.
/// 復号は、長さの問い合わせと一致し、上限に収まること。
fn check(packed: &[u8]) {
    let seconds = sc_voice::seconds_of(packed);

    match sc_voice::decode(packed) {
        Ok(decoded) => {
            assert!(decoded.pcm.len() <= MAX_SAMPLES);
            assert_eq!(
                seconds.unwrap(),
                decoded.pcm.len() as f32 / DECODED_RATE as f32
            );
        }
        Err(error) => assert!(seconds.is_err() || error == VoiceError::Malformed),
    }
}

#[test]
fn random_bytes_never_panic() {
    let mut random = Random(1);

    for _ in 0..ROUNDS {
        let length = random.below(400);
        let mut packed: Vec<u8> = (0..length).map(|_| random.next() as u8).collect();
        check(&packed);

        // With a valid header the packets themselves get parsed.
        packed.splice(0..packed.len().min(2), HEADER);
        check(&packed);
    }
}

#[test]
fn damaged_messages_never_panic() {
    let valid = valid_message();
    let mut random = Random(2);

    for _ in 0..ROUNDS {
        let mut packed = valid.clone();
        for _ in 0..=random.below(4) {
            let at = random.below(packed.len());
            packed[at] ^= 1 << random.below(8);
        }
        packed.truncate(packed.len() - random.below(3) * random.below(packed.len() / 2));

        check(&packed);
    }
}

#[test]
fn well_formed_packets_with_random_payload_never_panic() {
    let mut random = Random(3);

    for _ in 0..ROUNDS {
        let mut packed = HEADER.to_vec();
        for _ in 0..random.below(20) {
            let length = 1 + random.below(60);
            packed.push(length as u8);
            packed.extend((0..length).map(|_| random.next() as u8));
        }

        check(&packed);
    }
}

#[test]
fn truncation_at_every_byte_is_handled() {
    let valid = valid_message();

    for length in 0..valid.len() {
        check(&valid[..length]);
    }
    assert!(sc_voice::decode(&valid).is_ok());
}

#[test]
fn wrong_version_is_refused() {
    let mut packed = valid_message();
    packed[0] = 2;

    assert_eq!(sc_voice::decode(&packed), Err(VoiceError::Version));
    assert_eq!(sc_voice::seconds_of(&packed), Err(VoiceError::Version));
}

#[test]
fn packets_of_another_duration_are_refused() {
    // The header says 20 ms, the packets last 60 ms.
    let mut packed = valid_message();
    packed[1] = 20;

    assert_eq!(sc_voice::decode(&packed), Err(VoiceError::Malformed));
    assert_eq!(sc_voice::seconds_of(&packed), Err(VoiceError::Malformed));
}

#[test]
fn stereo_packets_are_refused() {
    // TOC 0x1c: SILK narrowband, 60 ms, stereo, one frame.
    let packed = [HEADER.as_slice(), &[1, 0x1c]].concat();

    assert_eq!(sc_voice::decode(&packed), Err(VoiceError::Malformed));
}

#[test]
fn a_message_cannot_claim_more_than_the_cap() {
    // One-byte packets (TOC only: 60 ms of nothing) are the cheapest way to
    // claim a long duration.
    let silent_packet = [1, 0x18];
    let within: Vec<u8> = [HEADER.as_slice(), &silent_packet.repeat(MAX_PACKETS)].concat();
    let beyond: Vec<u8> = [HEADER.as_slice(), &silent_packet.repeat(MAX_PACKETS + 1)].concat();

    assert_eq!(sc_voice::decode(&within).unwrap().pcm.len(), MAX_SAMPLES);
    assert_eq!(sc_voice::decode(&beyond), Err(VoiceError::Malformed));
}

#[test]
fn oversized_input_is_refused() {
    let packed = [HEADER.as_slice(), &[1, 0x18].repeat(MAX_PACKED / 2)].concat();

    assert!(packed.len() > MAX_PACKED);
    assert_eq!(sc_voice::decode(&packed), Err(VoiceError::Malformed));
}

#[test]
fn header_alone_is_an_empty_message() {
    assert_eq!(sc_voice::seconds_of(&HEADER), Ok(0.0));
    assert!(sc_voice::decode(&HEADER).unwrap().pcm.is_empty());
}
