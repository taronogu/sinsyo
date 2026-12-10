/// Domain-separation labels, one per derived key (spec 4 to 18).
/// 鍵の用途ごとの分離ラベル（仕様 4〜18 章）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Label {
    /// Contact root secret from the in-person exchange. 対面交換の CRS。
    ContactRoot,
    /// Contact root secret from an introduction. 紹介による CRS。
    ContactRootIntro,
    /// Key-confirmation MAC key. 鍵確認の MAC 鍵。
    KxConfirm,
    /// Authenticates A's ML-KEM message. A の ML-KEM のやり取りを認証する。
    KxKemA,
    /// Authenticates B's ML-KEM message. B の ML-KEM のやり取りを認証する。
    KxKemB,
    /// Encrypts A's contact payload. A の連絡先データを暗号化する。
    KxPayloadA,
    /// Encrypts B's contact payload. B の連絡先データを暗号化する。
    KxPayloadB,
    /// Short authentication string. 確認用の絵記号。
    Sas,
    /// Contact fingerprint shown on screen. 画面に出す連絡先の指紋。
    Fingerprint,
    /// Mailbox box number. 私書箱の番号。
    MailBox,
    /// Key that wraps messages into fixed-size mailbox blobs. メッセージを固定長の塊に包む鍵。
    MailBlob,
    /// Mailbox box number before the CRS exists. CRS ができる前の私書箱の番号。
    MailBoxIntro,
    /// Mailbox pairing proof. 預かり役との組み合わせの証明。
    Pair,
    /// Data storage key. データ保存鍵。
    Dsk,
    /// Bridge settings key. ブリッジ設定の鍵。
    Bsk,
    /// Per-connection link key. 接続ごとのリンク鍵。
    Link,
    /// Initial Double Ratchet root key. Double Ratchet の根の鍵の初期値。
    RatchetRoot,
    /// A's first sending header key. A の最初の送信用ヘッダー鍵。
    RatchetHeaderA,
    /// B's first sending header key, once B has a chain. B の最初の送信用ヘッダー鍵。
    RatchetHeaderB,
    /// Root key after a DH step. DH の手順の後の根の鍵。
    RatchetStepRoot,
    /// Chain key after a DH step. DH の手順の後の鎖の鍵。
    RatchetStepChain,
    /// Next header key after a DH step. DH の手順の後の、次のヘッダー鍵。
    RatchetStepHeader,
    /// Local-mode envelope tag. ローカルモードの封筒の tag。
    LocalTag,
    /// Key that seals the body of local-mode envelopes. ローカルモードの封筒の本体を暗号化する鍵。
    LocalBody,
    /// Names a contact two introduced sides already share. 紹介された 2 人が既に持つ連絡先の目印。
    IntroKnown,
    /// Keys a mailbox derives from its storage key (spec 6.4). 預かり役が保存鍵から作る鍵。
    MailStore,
    /// Box numbers that pad the list at a public mailbox (spec 6.5.2).
    /// 公開の預かり役で、一覧を埋めるための box_id。
    MailBoxPad,
}

impl Label {
    /// The exact byte string from the spec. 仕様書どおりのバイト列。
    pub fn bytes(self) -> &'static [u8] {
        match self {
            Self::ContactRoot => b"SC1 contact root",
            Self::ContactRootIntro => b"SC1 contact root intro",
            Self::KxConfirm => b"SC1 kx confirm",
            Self::KxKemA => b"SC1 kx kem A",
            Self::KxKemB => b"SC1 kx kem B",
            Self::KxPayloadA => b"SC1 kx payload A",
            Self::KxPayloadB => b"SC1 kx payload B",
            Self::Sas => b"SC1 sas",
            Self::Fingerprint => b"SC1 fingerprint",
            Self::MailBox => b"SC1 box",
            Self::MailBlob => b"SC1 box blob",
            Self::MailBoxIntro => b"SC1 box intro",
            Self::Pair => b"SC1 pair",
            Self::Dsk => b"SC1 dsk",
            Self::Bsk => b"SC1 bsk",
            Self::Link => b"SC1 link",
            Self::RatchetRoot => b"SC1 ratchet root",
            Self::RatchetHeaderA => b"SC1 ratchet header A",
            Self::RatchetHeaderB => b"SC1 ratchet header B",
            Self::RatchetStepRoot => b"SC1 ratchet step root",
            Self::RatchetStepChain => b"SC1 ratchet step chain",
            Self::RatchetStepHeader => b"SC1 ratchet step header",
            Self::LocalTag => b"SC1 local tag",
            Self::LocalBody => b"SC1 local body",
            Self::IntroKnown => b"SC1 intro known",
            Self::MailStore => b"SC1 mailbox store",
            Self::MailBoxPad => b"SC1 box pad",
        }
    }
}
