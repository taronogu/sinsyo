//! Packed voice message: Opus packets, each behind its length (spec 8.3.1).
//!
//! ```text
//!  byte 0   VERSION (1)
//!  byte 1   frame duration in ms: 20, 40 or 60
//!  then, until the end:
//!           length L (1 byte, 1..=255) ‖ one Opus packet of L bytes
//! ```
//!
//! Every packet is mono and lasts exactly the frame duration, so the length
//! of the message is `packets × frame duration`.
//! どのパケットもモノラルで、長さはフレーム長ちょうど。メッセージの長さは
//! 「パケット数 × フレーム長」になる。

use crate::VoiceError;

/// Format version in byte 0. 先頭バイトの版。
pub(crate) const VERSION: u8 = 1;
/// Bytes before the first packet. 最初のパケットの前のバイト数。
pub(crate) const HEADER_LEN: usize = 2;
/// Longest Opus packet the 1-byte length can carry. 1 バイトの長さで表せる最大。
pub(crate) const MAX_PACKET: usize = u8::MAX as usize;

const MS_PER_SECOND: u32 = 1000;

/// Frame durations the format allows. 形式が許すフレーム長。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FrameMs {
    Ms20 = 20,
    Ms40 = 40,
    Ms60 = 60,
}

impl FrameMs {
    fn from_byte(byte: u8) -> Option<Self> {
        [FrameMs::Ms20, FrameMs::Ms40, FrameMs::Ms60]
            .into_iter()
            .find(|frame| *frame as u8 == byte)
    }

    pub(crate) const fn ms(self) -> u32 {
        self as u32
    }

    /// Samples per frame at `rate`. `rate` での 1 フレームのサンプル数。
    pub(crate) const fn samples(self, rate: u32) -> usize {
        (rate * self.ms() / MS_PER_SECOND) as usize
    }

    /// Most packets a message holds: the cap plus one frame, because the
    /// encoder's look-ahead spills past the last recorded sample.
    /// 1 件のパケット数の上限。符号器の先読み分が最後のサンプルの後ろに
    /// はみ出すので、上限より 1 フレーム多い。
    pub(crate) const fn max_packets(self) -> usize {
        (crate::MAX_SECONDS * MS_PER_SECOND / self.ms()) as usize + 1
    }
}

/// Starts a packed message. 詰めたメッセージを書き始める。
pub(crate) fn header(frame: FrameMs) -> Vec<u8> {
    vec![VERSION, frame as u8]
}

/// Appends one packet behind its length. パケットを長さ付きで足す。
pub(crate) fn append(packed: &mut Vec<u8>, packet: &[u8]) -> Result<(), VoiceError> {
    let length = u8::try_from(packet.len()).map_err(|_| VoiceError::Codec)?;
    if length == 0 {
        return Err(VoiceError::Codec);
    }

    packed.push(length);
    packed.extend_from_slice(packet);
    Ok(())
}

/// Splits a packed message into its frame duration and packets.
/// 詰めたメッセージを、フレーム長とパケットの列に分ける。
pub(crate) fn split(packed: &[u8]) -> Result<(FrameMs, Vec<&[u8]>), VoiceError> {
    if packed.len() > crate::MAX_PACKED {
        return Err(VoiceError::Malformed);
    }
    let Some((&[version, frame_byte], mut rest)) = packed.split_first_chunk::<HEADER_LEN>() else {
        return Err(VoiceError::Malformed);
    };
    if version != VERSION {
        return Err(VoiceError::Version);
    }
    let frame = FrameMs::from_byte(frame_byte).ok_or(VoiceError::Malformed)?;

    let mut packets = Vec::new();
    while let Some((&length, tail)) = rest.split_first() {
        let length = usize::from(length);
        if length == 0 || length > tail.len() {
            return Err(VoiceError::Malformed);
        }

        let (packet, tail) = tail.split_at(length);
        packets.push(packet);
        rest = tail;
    }

    if packets.len() > frame.max_packets() {
        return Err(VoiceError::Malformed);
    }
    Ok((frame, packets))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_what_it_appends() {
        let mut packed = header(FrameMs::Ms60);
        append(&mut packed, &[1, 2, 3]).unwrap();
        append(&mut packed, &[4]).unwrap();

        let (frame, packets) = split(&packed).unwrap();

        assert_eq!(frame, FrameMs::Ms60);
        assert_eq!(packets, [&[1u8, 2, 3][..], &[4][..]]);
    }

    #[test]
    fn rejects_bad_input() {
        let cut_short = [VERSION, 60, 3, 1, 2];
        let empty_packet = [VERSION, 60, 0];
        let odd_frame = [VERSION, 50];

        assert_eq!(split(&[]), Err(VoiceError::Malformed));
        assert_eq!(split(&[VERSION]), Err(VoiceError::Malformed));
        assert_eq!(split(&[VERSION + 1, 60]), Err(VoiceError::Version));
        assert_eq!(split(&odd_frame), Err(VoiceError::Malformed));
        assert_eq!(split(&cut_short), Err(VoiceError::Malformed));
        assert_eq!(split(&empty_packet), Err(VoiceError::Malformed));
    }

    #[test]
    fn rejects_too_many_packets() {
        let mut packed = header(FrameMs::Ms60);
        for _ in 0..=FrameMs::Ms60.max_packets() {
            append(&mut packed, &[0]).unwrap();
        }

        assert_eq!(split(&packed), Err(VoiceError::Malformed));
    }

    #[test]
    fn refuses_packets_the_length_cannot_carry() {
        let mut packed = header(FrameMs::Ms60);

        assert_eq!(append(&mut packed, &[]), Err(VoiceError::Codec));
        assert_eq!(
            append(&mut packed, &[0; MAX_PACKET + 1]),
            Err(VoiceError::Codec)
        );
    }
}
