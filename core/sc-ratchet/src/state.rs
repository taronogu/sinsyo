use sc_crypto::{DhSecret, KEY_LEN, Label, NONCE_LEN, Secret, TAG_LEN};

use zeroize::Zeroizing;

use crate::Error;

// dh(32) || pn(4) || n(4)
const HEADER_PLAIN_LEN: usize = KEY_LEN + 8;
const PN_OFFSET: usize = KEY_LEN;
const N_OFFSET: usize = KEY_LEN + 4;

/// Size of the encrypted header at the start of every message.
/// 各メッセージの先頭にある、暗号化したヘッダーの長さ。
pub const HEADER_LEN: usize = NONCE_LEN + HEADER_PLAIN_LEN + TAG_LEN;

/// Skipped message keys kept at most (spec 8.1). 保持する飛ばした鍵の上限（仕様 8.1）。
pub const MAX_SKIP: usize = 1000;
/// Skipped keys are dropped after 7 days (spec 8.1). 飛ばした鍵は 7 日で消す。
pub const SKIP_TTL_SECS: u64 = 7 * 24 * 60 * 60;

// Inputs to the chain KDF (Signal 5.2). 鎖の KDF の入力。
const CHAIN_MESSAGE_KEY: &[u8] = &[0x01];
const CHAIN_NEXT: &[u8] = &[0x02];

struct Header {
    dh: [u8; KEY_LEN],
    pn: u32,
    n: u32,
}

/// A message key kept for a message that has not arrived yet.
/// まだ届いていないメッセージのために取っておく鍵。
#[derive(Clone)]
struct Skipped {
    header_key: Secret,
    n: u32,
    message_key: Secret,
    stored_at: u64,
}

/// One side of one conversation. 1 つの会話の片側の状態。
#[derive(Clone)]
pub struct Ratchet {
    dh_self: DhSecret,
    root: Secret,
    chain_send: Option<Secret>,
    chain_recv: Option<Secret>,
    header_send: Option<Secret>,
    header_recv: Option<Secret>,
    next_header_send: Secret,
    next_header_recv: Secret,
    n_send: u32,
    n_recv: u32,
    prev_send: u32,
    skipped: Vec<Skipped>,
}

impl Ratchet {
    /// A's state. `peer_ratchet_pk` is the key from B's contact data.
    /// A の状態。`peer_ratchet_pk` は B の連絡先データの鍵。
    pub fn new_a(crs: &Secret, peer_ratchet_pk: &[u8; KEY_LEN]) -> Result<Self, Error> {
        let dh_self = DhSecret::random().map_err(|_| Error::Random)?;
        let shared = dh_self.agree(peer_ratchet_pk).map_err(|_| Error::Dh)?;
        let start = sc_crypto::derive(crs.bytes(), Label::RatchetRoot, &[]);
        let step = Step::new(&start, &shared);

        Ok(Self {
            dh_self,
            root: step.root,
            chain_send: Some(step.chain),
            chain_recv: None,
            header_send: Some(sc_crypto::derive(crs.bytes(), Label::RatchetHeaderA, &[])),
            header_recv: None,
            next_header_send: step.next_header,
            next_header_recv: sc_crypto::derive(crs.bytes(), Label::RatchetHeaderB, &[]),
            n_send: 0,
            n_recv: 0,
            prev_send: 0,
            skipped: Vec::new(),
        })
    }

    /// B's state. `ratchet_sk` matches the key B put in its contact data.
    /// B の状態。`ratchet_sk` は、B が連絡先データに入れた鍵の秘密鍵。
    pub fn new_b(crs: &Secret, ratchet_sk: DhSecret) -> Self {
        Self {
            dh_self: ratchet_sk,
            root: sc_crypto::derive(crs.bytes(), Label::RatchetRoot, &[]),
            chain_send: None,
            chain_recv: None,
            header_send: None,
            header_recv: None,
            next_header_send: sc_crypto::derive(crs.bytes(), Label::RatchetHeaderB, &[]),
            next_header_recv: sc_crypto::derive(crs.bytes(), Label::RatchetHeaderA, &[]),
            n_send: 0,
            n_recv: 0,
            prev_send: 0,
            skipped: Vec::new(),
        }
    }

    /// True once this side can send. 送信できる状態なら真。
    pub fn can_send(&self) -> bool {
        self.chain_send.is_some()
    }

    /// Encrypts to `encrypted header || ciphertext`. 暗号化して `暗号化ヘッダー || 暗号文` を返す。
    pub fn encrypt(&mut self, plaintext: &[u8]) -> Result<Vec<u8>, Error> {
        let (Some(chain), Some(header_key)) = (&self.chain_send, &self.header_send) else {
            return Err(Error::NotReady);
        };

        let (next_chain, message_key) = advance(chain);
        let header = Header {
            dh: self.dh_self.public(),
            pn: self.prev_send,
            n: self.n_send,
        };
        let mut out =
            sc_crypto::seal(header_key, &[], &header.to_bytes()).map_err(|_| Error::Random)?;

        // The encrypted header is authenticated along with the body.
        // 暗号化したヘッダーも、本文と一緒に認証する。
        let body = sc_crypto::seal(&message_key, &out, plaintext).map_err(|_| Error::Random)?;
        out.extend_from_slice(&body);

        self.chain_send = Some(next_chain);
        self.n_send += 1;
        Ok(out)
    }

    /// Decrypts a message received at `now` (seconds). On failure nothing changes.
    /// `now`（秒）に受け取ったメッセージを復号する。失敗したら状態は変わらない。
    pub fn decrypt(&mut self, now: u64, message: &[u8]) -> Result<Vec<u8>, Error> {
        if message.len() < HEADER_LEN {
            return Err(Error::Short);
        }

        // Work on a copy so a forged message cannot advance the ratchet.
        // 偽のメッセージでラチェットが進まないよう、写しの上で処理する。
        let mut next = self.clone();
        let plaintext = next.decrypt_inner(now, message)?;
        *self = next;

        Ok(plaintext)
    }

    /// Drops skipped keys older than 7 days. 7 日を過ぎた飛ばした鍵を消す。
    pub fn expire(&mut self, now: u64) {
        self.skipped
            .retain(|entry| now.saturating_sub(entry.stored_at) < SKIP_TTL_SECS);
    }

    fn decrypt_inner(&mut self, now: u64, message: &[u8]) -> Result<Vec<u8>, Error> {
        let (sealed_header, body) = message.split_at(HEADER_LEN);
        if let Some(plaintext) = self.try_skipped(sealed_header, body) {
            return Ok(plaintext);
        }

        let (header, turn) = self.open_header(sealed_header)?;
        if turn == Turn::Next {
            self.skip_to(header.pn, now)?;
            self.dh_step(&header)?;
        }
        self.skip_to(header.n, now)?;

        let chain = self.chain_recv.as_ref().ok_or(Error::Auth)?;
        let (next_chain, message_key) = advance(chain);
        let plaintext =
            sc_crypto::open(&message_key, sealed_header, body).map_err(|_| Error::Auth)?;

        self.chain_recv = Some(next_chain);
        self.n_recv += 1;
        Ok(plaintext)
    }

    /// A late message: its key was set aside when a later one arrived first.
    /// 遅れて届いたメッセージ。後のものが先に届いたときに鍵を取っておいた。
    fn try_skipped(&mut self, sealed_header: &[u8], body: &[u8]) -> Option<Vec<u8>> {
        let position = self.skipped.iter().position(|entry| {
            let opened = sc_crypto::open(&entry.header_key, &[], sealed_header);
            opened
                .ok()
                .and_then(|bytes| Header::from_bytes(&bytes))
                .is_some_and(|header| header.n == entry.n)
        })?;

        let plaintext =
            sc_crypto::open(&self.skipped[position].message_key, sealed_header, body).ok()?;
        self.skipped.remove(position);

        Some(plaintext)
    }

    /// The current header key means the same chain; the next one means the
    /// peer has moved to a new DH key.
    /// 今のヘッダー鍵で開ければ同じ鎖。次のヘッダー鍵で開ければ、相手が新しい DH 鍵に移った。
    fn open_header(&self, sealed: &[u8]) -> Result<(Header, Turn), Error> {
        let current = self
            .header_recv
            .as_ref()
            .and_then(|key| open_header_with(key, sealed));
        if let Some(header) = current {
            return Ok((header, Turn::Same));
        }

        let header = open_header_with(&self.next_header_recv, sealed).ok_or(Error::Auth)?;
        Ok((header, Turn::Next))
    }

    /// Sets aside keys for messages numbered below `until` in the current
    /// receiving chain. One gap may not be longer than the store; when the
    /// store is full the oldest keys go, so that losses on the way cannot
    /// stop the conversation.
    /// 今の受信の鎖で、番号が `until` より小さいメッセージの鍵を取っておく。1 回の飛びは、
    /// 保持の上限を超えられない。上限に達したら古い鍵から捨てる。途中の欠落で、会話が
    /// 止まらないようにするため。
    fn skip_to(&mut self, until: u32, now: u64) -> Result<(), Error> {
        let gap = until.saturating_sub(self.n_recv) as usize;
        if gap > MAX_SKIP {
            return Err(Error::Skip);
        }

        let (Some(mut chain), Some(header_key)) =
            (self.chain_recv.clone(), self.header_recv.clone())
        else {
            return Ok(());
        };

        while self.n_recv < until {
            let (next_chain, message_key) = advance(&chain);
            let entry = Skipped {
                header_key: header_key.clone(),
                n: self.n_recv,
                message_key,
                stored_at: now,
            };
            self.skipped.push(entry);
            chain = next_chain;
            self.n_recv += 1;
        }
        let over = self.skipped.len().saturating_sub(MAX_SKIP);
        self.skipped.drain(..over);

        self.chain_recv = Some(chain);
        Ok(())
    }

    /// The DH ratchet step (Signal 4.3, `DHRatchetHE`). DH ラチェットの 1 手順。
    fn dh_step(&mut self, header: &Header) -> Result<(), Error> {
        self.prev_send = self.n_send;
        self.n_send = 0;
        self.n_recv = 0;
        self.header_send = Some(self.next_header_send.clone());
        self.header_recv = Some(self.next_header_recv.clone());

        let received = self.dh_self.agree(&header.dh).map_err(|_| Error::Dh)?;
        let recv = Step::new(&self.root, &received);
        self.chain_recv = Some(recv.chain);
        self.next_header_recv = recv.next_header;

        self.dh_self = DhSecret::random().map_err(|_| Error::Random)?;
        let sent = self.dh_self.agree(&header.dh).map_err(|_| Error::Dh)?;
        let send = Step::new(&recv.root, &sent);
        self.root = send.root;
        self.chain_send = Some(send.chain);
        self.next_header_send = send.next_header;

        Ok(())
    }
}

// Stored layout: version, DH key, root, presence flags, optional keys,
// next header keys, counters, skipped keys.
// 保存の形: 版、DH 鍵、根の鍵、有無の印、任意の鍵、次のヘッダー鍵、番号、飛ばした鍵。
const STATE_VERSION: u8 = 1;
const FLAG_CHAIN_SEND: u8 = 1;
const FLAG_CHAIN_RECV: u8 = 2;
const FLAG_HEADER_SEND: u8 = 4;
const FLAG_HEADER_RECV: u8 = 8;

// Version, own DH key, root key, flags, two next header keys, four counters.
// 版、自分の DH 鍵、根の鍵、フラグ、次のヘッダー鍵 2 つ、数 4 つ。
const STATE_FIXED_LEN: usize = 1 + KEY_LEN + KEY_LEN + 1 + 2 * KEY_LEN + 4 * 4;
// Header key, number, message key, time. ヘッダー鍵、番号、メッセージ鍵、時刻。
const SKIPPED_LEN: usize = KEY_LEN + 4 + KEY_LEN + 8;

impl Ratchet {
    /// The exact size of [`Ratchet::to_bytes`]. `to_bytes` のちょうどの大きさ。
    fn room(&self) -> usize {
        let optional = [
            &self.chain_send,
            &self.chain_recv,
            &self.header_send,
            &self.header_recv,
        ];
        let present = optional.iter().filter(|key| key.is_some()).count();

        STATE_FIXED_LEN + present * KEY_LEN + self.skipped.len() * SKIPPED_LEN
    }

    /// Serialises the state for encrypted storage. 暗号化して保存するために直列化する。
    pub fn to_bytes(&self) -> Zeroizing<Vec<u8>> {
        let optional = [
            (&self.chain_send, FLAG_CHAIN_SEND),
            (&self.chain_recv, FLAG_CHAIN_RECV),
            (&self.header_send, FLAG_HEADER_SEND),
            (&self.header_recv, FLAG_HEADER_RECV),
        ];
        let flags = optional
            .iter()
            .filter(|(key, _)| key.is_some())
            .fold(0, |acc, (_, flag)| acc | flag);

        // Sized once: a buffer that grows frees its earlier copies of the
        // keys without wiping them.
        // 大きさを最初に決める。伸びるバッファーは、鍵の前の写しを消さずに手放す。
        let mut out = Zeroizing::new(Vec::with_capacity(self.room()));
        out.push(STATE_VERSION);
        out.extend_from_slice(&self.dh_self.to_bytes());
        out.extend_from_slice(self.root.bytes());
        out.push(flags);
        for key in optional.iter().filter_map(|(key, _)| key.as_ref()) {
            out.extend_from_slice(key.bytes());
        }

        out.extend_from_slice(self.next_header_send.bytes());
        out.extend_from_slice(self.next_header_recv.bytes());
        for number in [
            self.n_send,
            self.n_recv,
            self.prev_send,
            self.skipped.len() as u32,
        ] {
            out.extend_from_slice(&number.to_be_bytes());
        }

        for entry in &self.skipped {
            out.extend_from_slice(entry.header_key.bytes());
            out.extend_from_slice(&entry.n.to_be_bytes());
            out.extend_from_slice(entry.message_key.bytes());
            out.extend_from_slice(&entry.stored_at.to_be_bytes());
        }

        out
    }

    /// Restores a state written by [`Ratchet::to_bytes`]. 保存した状態を復元する。
    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let mut reader = Reader(bytes);
        if reader.byte()? != STATE_VERSION {
            return None;
        }

        let dh_self = DhSecret::from_bytes(reader.array()?);
        let root = reader.key()?;
        let flags = reader.byte()?;
        let chain_send = reader.key_if(flags & FLAG_CHAIN_SEND != 0)?;
        let chain_recv = reader.key_if(flags & FLAG_CHAIN_RECV != 0)?;
        let header_send = reader.key_if(flags & FLAG_HEADER_SEND != 0)?;
        let header_recv = reader.key_if(flags & FLAG_HEADER_RECV != 0)?;
        let next_header_send = reader.key()?;
        let next_header_recv = reader.key()?;
        let (n_send, n_recv, prev_send, count) =
            (reader.u32()?, reader.u32()?, reader.u32()?, reader.u32()?);
        if count as usize > MAX_SKIP {
            return None;
        }

        let mut skipped = Vec::with_capacity(count as usize);
        for _ in 0..count {
            let (header_key, n, message_key) = (reader.key()?, reader.u32()?, reader.key()?);
            let stored_at = u64::from_be_bytes(reader.array()?);
            skipped.push(Skipped {
                header_key,
                n,
                message_key,
                stored_at,
            });
        }

        if !reader.0.is_empty() {
            return None;
        }

        Some(Self {
            dh_self,
            root,
            chain_send,
            chain_recv,
            header_send,
            header_recv,
            next_header_send,
            next_header_recv,
            n_send,
            n_recv,
            prev_send,
            skipped,
        })
    }
}

/// Cursor over stored bytes; every read fails cleanly at the end.
/// 保存したバイト列を順に読む。末尾を越える読み取りは失敗になる。
struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (head, rest) = self.0.split_at_checked(N)?;
        self.0 = rest;

        head.try_into().ok()
    }

    fn byte(&mut self) -> Option<u8> {
        self.array::<1>().map(|bytes| bytes[0])
    }

    fn u32(&mut self) -> Option<u32> {
        self.array().map(u32::from_be_bytes)
    }

    fn key(&mut self) -> Option<Secret> {
        self.array().map(Secret::new)
    }

    /// `Some(None)` when the key is absent; `None` when the data is cut short.
    fn key_if(&mut self, present: bool) -> Option<Option<Secret>> {
        if !present {
            return Some(None);
        }

        self.key().map(Some)
    }
}

#[derive(PartialEq, Eq)]
enum Turn {
    Same,
    Next,
}

/// Output of the root KDF (Signal `KDF_RK_HE`). 根の KDF の出力。
struct Step {
    root: Secret,
    chain: Secret,
    next_header: Secret,
}

impl Step {
    fn new(root: &Secret, dh_out: &Secret) -> Self {
        let part = |label| sc_crypto::derive_salted(root.bytes(), dh_out.bytes(), label, &[]);

        Self {
            root: part(Label::RatchetStepRoot),
            chain: part(Label::RatchetStepChain),
            next_header: part(Label::RatchetStepHeader),
        }
    }
}

/// The chain KDF (Signal `KDF_CK`): returns the next chain key and a message key.
/// 鎖の KDF。次の鎖の鍵と、メッセージ鍵を返す。
fn advance(chain: &Secret) -> (Secret, Secret) {
    let next = Secret::new(sc_crypto::mac(chain, &[CHAIN_NEXT]));
    let message_key = Secret::new(sc_crypto::mac(chain, &[CHAIN_MESSAGE_KEY]));

    (next, message_key)
}

fn open_header_with(key: &Secret, sealed: &[u8]) -> Option<Header> {
    let bytes = sc_crypto::open(key, &[], sealed).ok()?;

    Header::from_bytes(&bytes)
}

impl Header {
    fn to_bytes(&self) -> [u8; HEADER_PLAIN_LEN] {
        let mut out = [0u8; HEADER_PLAIN_LEN];
        out[..KEY_LEN].copy_from_slice(&self.dh);
        out[PN_OFFSET..N_OFFSET].copy_from_slice(&self.pn.to_be_bytes());
        out[N_OFFSET..].copy_from_slice(&self.n.to_be_bytes());

        out
    }

    fn from_bytes(bytes: &[u8]) -> Option<Self> {
        if bytes.len() != HEADER_PLAIN_LEN {
            return None;
        }

        Some(Self {
            dh: bytes[..KEY_LEN].try_into().ok()?,
            pn: u32::from_be_bytes(bytes[PN_OFFSET..N_OFFSET].try_into().ok()?),
            n: u32::from_be_bytes(bytes[N_OFFSET..].try_into().ok()?),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The serialised state holds every key. A buffer that grows while it
    /// is filled leaves its earlier copies behind, unwiped.
    /// 直列化した状態は、全ての鍵を含む。詰めている途中で伸びるバッファーは、前の写しを
    /// 消さずに残す。
    #[test]
    fn the_serialised_state_never_moves_while_it_is_filled() {
        const SKIPPED: u32 = 40;
        let crs = Secret::new([7; KEY_LEN]);
        let b_key = DhSecret::random().unwrap();
        let mut a = Ratchet::new_a(&crs, &b_key.public()).unwrap();
        let mut b = Ratchet::new_b(&crs, b_key);
        let sealed: Vec<_> = (0..=SKIPPED).map(|_| a.encrypt(b"x").unwrap()).collect();
        b.decrypt(0, sealed.last().unwrap()).unwrap();
        assert_eq!(b.skipped.len(), SKIPPED as usize);

        for state in [&a, &b] {
            let bytes = state.to_bytes();
            assert_eq!(bytes.len(), state.room());
            assert_eq!(bytes.capacity(), state.room());
        }
    }
}
