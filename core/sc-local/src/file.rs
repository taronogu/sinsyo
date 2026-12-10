use crate::envelope::{EnvId, Envelope};
use crate::pouch::{Holder, Kept, Pouch, Taken};
use crate::{ENVELOPE_LEN, Error};

const MAGIC: &[u8; 4] = b"SC1X";
const VERSION: u8 = 1;
// magic(4) || version(1) || count(2)
const HEAD_LEN: usize = 7;
const VERSION_OFFSET: usize = 4;
const COUNT_OFFSET: usize = 5;
// The limits of one device apply to one file (spec 19). 1 台ぶんの上限を、ファイル 1 つに当てる。
const FILE_PEER: &str = "file";

/// What reading a file did. ファイルの読み込みで起きたこと。
#[derive(Debug, Default)]
pub struct FileTaken {
    /// Envelopes in the file. ファイルの中の封筒。
    pub read: u32,
    /// Of those, already held. そのうち、既に持っていたもの。
    pub known: u32,
    /// Newly stored. 新しく保存したもの。
    pub stored: Vec<Kept>,
    /// Removed to stay within the limit. 上限を守るために消したもの。
    pub dropped: Vec<EnvId>,
}

/// Every envelope held, as one file (spec 19). There is no
/// way to choose: our own are among those carried for others.
///
/// ```text
///  "SC1X" | version(1) | count(2) | envelope × count
/// ```
/// 持っている封筒の全てを、1 つのファイルにする。選ぶ方法はない。自分の封筒は、他人のために
/// 運ぶ封筒に混ざる。
pub fn export_file(pouch: &Pouch) -> Vec<u8> {
    let envelopes: Vec<&Kept> = pouch.all().collect();

    let mut bytes = Vec::with_capacity(HEAD_LEN + envelopes.len() * ENVELOPE_LEN);
    bytes.extend_from_slice(MAGIC);
    bytes.push(VERSION);
    bytes.extend_from_slice(&(envelopes.len() as u16).to_be_bytes());
    for kept in envelopes {
        bytes.extend_from_slice(kept.envelope.bytes());
    }

    bytes
}

/// Reads a file under the limits of a meeting (spec 19): repeats are
/// skipped.
/// 出会いと同じ上限で、ファイルを読む。重複は飛ばす。
pub fn import_file(
    pouch: &mut Pouch,
    owns: &dyn Fn(&[u8]) -> bool,
    bytes: &[u8],
    now: u64,
) -> Result<FileTaken, Error> {
    let (head, body) = bytes
        .split_first_chunk::<HEAD_LEN>()
        .ok_or(Error::Malformed)?;
    if &head[..VERSION_OFFSET] != MAGIC {
        return Err(Error::Malformed);
    }
    if head[VERSION_OFFSET] > VERSION {
        return Err(Error::Newer);
    }
    let count = usize::from(u16::from_be_bytes([
        head[COUNT_OFFSET],
        head[COUNT_OFFSET + 1],
    ]));
    if body.len() != count * ENVELOPE_LEN {
        return Err(Error::Malformed);
    }

    let mut taken = FileTaken {
        read: count as u32,
        ..FileTaken::default()
    };
    for chunk in body.chunks(ENVELOPE_LEN) {
        let envelope = Envelope::from_bytes(chunk)?;
        let holder = Holder::of(&envelope, owns);
        match pouch.take(FILE_PEER, &envelope, holder, now) {
            Taken::New { kept, dropped } => {
                taken.stored.push(*kept);
                taken.dropped.extend(dropped);
            }
            Taken::Known => taken.known += 1,
            Taken::Refused => {}
        }
    }

    Ok(taken)
}
