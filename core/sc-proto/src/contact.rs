use minicbor::{Decode, Encode};

use crate::{Error, codec};

/// X25519 and client-auth key size. X25519 とクライアント認証鍵の長さ。
pub const KEY_LEN: usize = 32;

/// Who runs the mailbox (spec 6.5). 預かり役の種別（仕様 6.5）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Encode, Decode)]
#[cbor(index_only)]
pub enum MailboxKind {
    /// The owner's own mailbox; needs a deposit key. 自分用。預け入れ用の鍵が要る。
    #[n(0)]
    Own,
    /// Open to anyone who knows a box number. 公開。box_id を知っていれば預けられる。
    #[n(1)]
    Public,
}

/// Where to leave messages for the sender of this entry (spec 5.4).
/// この項目の送り手宛ての預け入れ先（仕様 5.4）。
#[derive(Clone, PartialEq, Eq, Encode, Decode)]
#[cbor(map)]
pub struct Mailbox {
    /// The mailbox onion address. 預かり役の .onion。
    #[n(1)]
    pub onion: String,
    /// Deposit key issued to this contact only; absent for public mailboxes.
    /// この相手専用の預け入れ用の鍵。公開の預かり役では省く。
    #[cbor(n(2), with = "minicbor::bytes")]
    pub auth_sk: Option<[u8; KEY_LEN]>,
    /// Own or public. 自分用か公開か。
    #[n(3)]
    pub kind: MailboxKind,
}

impl std::fmt::Debug for Mailbox {
    // The deposit key is a secret; keep it out of logs.
    // 預け入れ用の鍵は秘密なので、ログに出さない。
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Mailbox")
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

/// What each side hands over in KX7 and KX8 (spec 5.4). Carries no name and
/// no device information.
/// KX7・KX8 で渡す連絡先データ（仕様 5.4）。名前も端末の情報も含めない。
#[derive(Debug, Clone, PartialEq, Eq, Encode, Decode)]
#[cbor(map)]
pub struct ContactPayload {
    #[n(1)]
    version: u64,
    /// Onion the sender created for the receiver alone. 受け手だけのために作った .onion。
    #[n(2)]
    pub peer_onion: String,
    /// Sender's client-auth public key for the receiver's onion.
    /// 受け手の .onion に接続するための、送り手のクライアント認証公開鍵。
    #[cbor(n(3), with = "minicbor::bytes")]
    pub auth_pk: [u8; KEY_LEN],
    /// Initial Double Ratchet public key. Double Ratchet の初期公開鍵。
    #[cbor(n(4), with = "minicbor::bytes")]
    pub ratchet_pk: [u8; KEY_LEN],
    /// Zero or more mailboxes. 預け入れ先。0 件でもよい。
    #[n(5)]
    pub mailboxes: Vec<Mailbox>,
    /// Feature bits. 対応機能のビット。
    #[n(6)]
    pub features: u64,
}

impl ContactPayload {
    /// Builds a payload at the current protocol version. 現在の版で作る。
    pub fn new(
        peer_onion: String,
        auth_pk: [u8; KEY_LEN],
        ratchet_pk: [u8; KEY_LEN],
        mailboxes: Vec<Mailbox>,
        features: u64,
    ) -> Self {
        Self {
            version: u64::from(crate::VERSION),
            peer_onion,
            auth_pk,
            ratchet_pk,
            mailboxes,
            features,
        }
    }

    /// Deterministic CBOR. 決定的な CBOR。
    pub fn to_bytes(&self) -> Vec<u8> {
        codec::encode(self)
    }

    /// Strict decode; see [`Error`]. 厳密に復号する。
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Error> {
        let payload: Self = codec::decode(bytes)?;
        codec::check_version(payload.version)?;

        Ok(payload)
    }
}
