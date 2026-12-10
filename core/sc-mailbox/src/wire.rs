use minicbor::{Decode, Encode};
use sc_crypto::{KEY_LEN, SHA256_LEN, Secret};

use crate::Error;
use crate::boxes::BOX_ID_LEN;

/// One operation (spec 6.4). 操作 1 つ（仕様 6.4）。
#[derive(Debug, Clone, PartialEq, Eq, Encode, Decode)]
pub enum Op {
    /// Owner: first contact after scanning the pairing QR (spec 6.2).
    /// 持ち主: 組み合わせの QR を読んだ後の最初の接続。
    #[n(0)]
    Pair {
        /// `HMAC(pair_secret, "SC1 pair" || admin_pk || MRK)`.
        #[cbor(n(0), with = "minicbor::bytes")]
        proof: [u8; SHA256_LEN],
        /// Owner's client-auth key for later connections. 以後の接続に使う持ち主のクライアント認証鍵。
        #[cbor(n(1), with = "minicbor::bytes")]
        admin_pk: [u8; KEY_LEN],
        /// Secret that authenticates owner operations. 持ち主の操作を認証する秘密。
        #[cbor(n(2), with = "minicbor::bytes")]
        mrk: [u8; KEY_LEN],
    },
    /// Owner: boxes that may receive deposits. 持ち主: 預け入れを受け付ける箱。
    #[n(1)]
    BoxAdd {
        /// Box numbers, in shuffled order. 順不同の box_id。
        #[n(0)]
        ids: Vec<BoxId>,
    },
    /// Sender: leave one blob. 送り手: 塊を 1 つ預ける。
    #[n(2)]
    Put {
        /// Target box. 預け先の箱。
        #[n(0)]
        id: BoxId,
        /// Fixed-size encrypted blob. 固定長の暗号化済みの塊。
        #[cbor(n(1), with = "minicbor::bytes")]
        blob: Vec<u8>,
    },
    /// Owner: which blobs wait in these boxes. 持ち主: これらの箱にある塊。
    #[n(3)]
    List {
        /// Boxes to look into. 調べる箱。
        #[n(0)]
        ids: Vec<BoxId>,
    },
    /// Owner: fetch one blob. 持ち主: 塊を 1 つ取り出す。
    #[n(4)]
    Get {
        /// Box. 箱。
        #[n(0)]
        id: BoxId,
        /// Blob number from `List`. `List` で得た塊の番号。
        #[n(1)]
        seq: u64,
    },
    /// Owner: delete fetched blobs. 持ち主: 取り出した塊を消させる。
    #[n(5)]
    Ack {
        /// Box. 箱。
        #[n(0)]
        id: BoxId,
        /// Blob numbers to delete. 消す塊の番号。
        #[n(1)]
        seqs: Vec<u64>,
    },
    /// Owner: allow a deposit key. 持ち主: 預け入れ用の鍵を登録する。
    #[n(6)]
    AuthAdd {
        /// The key. 鍵。
        #[cbor(n(0), with = "minicbor::bytes")]
        pk: [u8; KEY_LEN],
    },
    /// Owner: revoke a deposit key. 持ち主: 預け入れ用の鍵を取り消す。
    #[n(7)]
    AuthDel {
        /// The key. 鍵。
        #[cbor(n(0), with = "minicbor::bytes")]
        pk: [u8; KEY_LEN],
    },
    /// Owner: like `List`, but while every box is empty the answer is held
    /// back until a blob arrives or the time is up.
    /// 持ち主: `List` と同じ。ただし、どの箱も空の間は、塊が届くか時間が来るまで応答を待たせる。
    #[n(8)]
    Wait {
        /// Boxes to look into. 調べる箱。
        #[n(0)]
        ids: Vec<BoxId>,
        /// Longest time to hold the answer, in milliseconds. 応答を待たせる上限（ミリ秒）。
        #[n(1)]
        hold_ms: u32,
    },
    /// Owner, public mailbox: take boxes back, with what they hold (spec 6.5.2).
    /// 持ち主（公開の預かり役）: 箱の登録を、中身ごと取り消す。
    #[n(9)]
    BoxDel {
        /// Box numbers, in shuffled order. 順不同の box_id。
        #[n(0)]
        ids: Vec<BoxId>,
    },
    /// Anyone, public mailbox: ask for the puzzle that registering costs
    /// (spec 6.5.2).
    /// 誰でも（公開の預かり役）: 登録に要る計算の問題を求める。
    #[n(10)]
    RegHello,
    /// Anyone, public mailbox: register with a solved puzzle.
    /// 誰でも（公開の預かり役）: 解いた問題を添えて登録する。
    #[n(11)]
    Register {
        /// The challenge as the mailbox gave it. 預かり役が出した問題。そのまま返す。
        #[cbor(n(0), with = "minicbor::bytes")]
        challenge: Vec<u8>,
        /// See [`crate::Puzzle`]. 解。
        #[cbor(n(1), with = "minicbor::bytes")]
        solution: Vec<u8>,
        /// Secret that authenticates this registration's owner operations.
        /// この登録の持ち主の操作を認証する秘密。
        #[cbor(n(2), with = "minicbor::bytes")]
        mrk: [u8; KEY_LEN],
    },
    /// Owner, public mailbox: end the registration; boxes and blobs go.
    /// 持ち主（公開の預かり役）: 登録をやめる。箱と塊は消える。
    #[n(12)]
    Unregister,
    /// Anyone, public mailbox: ask for the operator's signed list of
    /// mailboxes (spec 6.5.6).
    /// 誰でも（公開の預かり役）: 運営者が署名した預かり役の一覧を求める。
    #[n(13)]
    Directory,
}

/// Size of a registration's number at a public mailbox. 公開の預かり役での登録の番号の長さ。
pub const TENANT_ID_LEN: usize = 16;

/// Names one registration at a public mailbox (spec 6.5.2). The mailbox
/// picks it at random.
/// 公開の預かり役での登録 1 つを指す番号。預かり役が乱数で決める。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Encode, Decode)]
#[cbor(transparent)]
pub struct TenantId(#[cbor(with = "minicbor::bytes")] pub [u8; TENANT_ID_LEN]);

/// A box number on the wire. 通信に載せる box_id。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Encode, Decode)]
#[cbor(transparent)]
pub struct BoxId(#[cbor(with = "minicbor::bytes")] pub [u8; BOX_ID_LEN]);

/// Proof that an operation comes from the owner. 操作が持ち主からのものである証明。
#[derive(Debug, Clone, PartialEq, Eq, Encode, Decode)]
struct OwnerProof {
    /// Must be larger than any counter used before. これまでのどの番号より大きいこと。
    #[n(0)]
    counter: u64,
    #[cbor(n(1), with = "minicbor::bytes")]
    mac: [u8; SHA256_LEN],
}

/// What travels to the mailbox. 預かり役に送るもの。
#[derive(Debug, Clone, PartialEq, Eq, Encode, Decode)]
pub struct Request {
    /// The operation. 操作。
    #[n(0)]
    pub op: Op,
    #[n(1)]
    proof: Option<OwnerProof>,
    /// Which registration the owner speaks for; public mailboxes only. Left
    /// out otherwise, so requests to a personal mailbox read as before.
    /// 持ち主の登録の番号。公開の預かり役だけで使う。それ以外では省くので、自分用の預かり役
    /// への要求は、これまでと同じバイト列になる。
    #[n(2)]
    tenant: Option<TenantId>,
}

/// Why the mailbox said no. 預かり役が断った理由。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Encode, Decode)]
#[cbor(index_only)]
pub enum Refusal {
    /// Not the owner, or a replayed counter. 持ち主ではない、または番号の再利用。
    #[n(0)]
    NotOwner,
    /// The box is full. 箱が一杯。
    #[n(2)]
    Full,
    /// Wrong blob size or unknown blob. 塊の大きさが違う、または塊がない。
    #[n(3)]
    BadBlob,
    /// Pairing is not open, expired, or already used. 組み合わせを受け付けていない。
    #[n(4)]
    NoPairing,
    /// The request could not be read. 要求を解釈できない。
    #[n(5)]
    Malformed,
    /// A public mailbox that is nearly full takes no registration or no
    /// deposit (spec 6.5.3).
    /// 公開の預かり役が一杯に近く、登録または預け入れを受け付けない。
    #[n(6)]
    NoRoom,
    /// The challenge is not this mailbox's, is too old or was used, or the
    /// solution is wrong.
    /// 問題がこの預かり役のものでない、古い、使用済み、または解が誤り。
    #[n(7)]
    BadPuzzle,
    /// More boxes than one registration may have. 登録 1 つが持てる箱の数を超える。
    #[n(8)]
    TooMany,
}

/// What the mailbox answers. 預かり役の応答。
#[derive(Debug, Clone, PartialEq, Eq, Encode, Decode)]
pub enum Reply {
    /// Done. 完了。
    #[n(0)]
    Done,
    /// Blob numbers per box, in the order asked. 箱ごとの塊の番号。問い合わせた順。
    #[n(1)]
    Listed(#[n(0)] Vec<Vec<u64>>),
    /// One blob. 塊 1 つ。
    #[n(2)]
    Blob(#[cbor(n(0), with = "minicbor::bytes")] Vec<u8>),
    /// Refused. 拒否。
    #[n(3)]
    Refused(#[n(0)] Refusal),
    /// The puzzle to solve before registering. 登録の前に解く問題。
    #[n(4)]
    Challenge {
        /// To be sent back unchanged. そのまま送り返すもの。
        #[cbor(n(0), with = "minicbor::bytes")]
        challenge: Vec<u8>,
        /// How hard the puzzle is; see [`crate::Puzzle`]. 問題の重さ。
        #[n(1)]
        effort: u32,
    },
    /// Registered under this number. この番号で登録した。
    #[n(5)]
    Registered(#[n(0)] TenantId),
    /// The signed list as the operator left it; empty when there is none.
    /// 運営者が置いた署名つきの一覧。なければ空。
    #[n(6)]
    Directory(#[cbor(n(0), with = "minicbor::bytes")] Vec<u8>),
}

/// The owner's signing state: the shared secret and a counter that only grows.
/// 持ち主の署名の状態。共有の秘密と、増える一方の番号。
pub struct OwnerKey {
    mrk: Secret,
    counter: u64,
    tenant: Option<TenantId>,
}

impl OwnerKey {
    /// `counter` is the last value used. `counter` は最後に使った番号。
    pub fn new(mrk: Secret, counter: u64) -> Self {
        Self {
            mrk,
            counter,
            tenant: None,
        }
    }

    /// The owner of registration `tenant` at a public mailbox.
    /// 公開の預かり役での登録 `tenant` の持ち主。
    pub fn for_tenant(mrk: Secret, counter: u64, tenant: TenantId) -> Self {
        Self {
            mrk,
            counter,
            tenant: Some(tenant),
        }
    }

    /// The last counter used, to be stored. 最後に使った番号。保存しておく。
    pub fn counter(&self) -> u64 {
        self.counter
    }

    /// Wraps an owner operation with a fresh counter and MAC.
    /// 持ち主の操作に、新しい番号と MAC を付ける。
    pub fn sign(&mut self, op: Op) -> Request {
        self.counter += 1;
        let mac = owner_mac(&self.mrk, self.counter, self.tenant.as_ref(), &op);

        Request {
            op,
            proof: Some(OwnerProof {
                counter: self.counter,
                mac,
            }),
            tenant: self.tenant,
        }
    }
}

impl Request {
    /// An operation that needs no owner proof (`Pair`, `Put`).
    /// 持ち主の証明が要らない操作（`Pair`、`Put`）。
    pub fn open(op: Op) -> Self {
        Self {
            op,
            proof: None,
            tenant: None,
        }
    }

    /// The registration an owner request names. 持ち主の要求が指す登録。
    pub fn tenant(&self) -> Option<TenantId> {
        self.tenant
    }

    /// Encodes for sending. 送るために符号化する。
    pub fn to_bytes(&self) -> Vec<u8> {
        minicbor::to_vec(self).expect("writing to a Vec cannot fail")
    }

    /// Decodes a received request. 受け取った要求を復号する。
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Error> {
        minicbor::decode(bytes).map_err(|_| Error::Malformed)
    }

    /// The counter, when the MAC is right for `mrk`. MAC が正しければ番号を返す。
    pub(crate) fn owner_counter(&self, mrk: &Secret) -> Option<u64> {
        let proof = self.proof.as_ref()?;
        let op_bytes = minicbor::to_vec(&self.op).ok()?;
        let counter = proof.counter.to_be_bytes();
        let parts = mac_parts(&counter, self.tenant.as_ref(), &op_bytes);
        if !sc_crypto::mac_matches(mrk, &parts, &proof.mac) {
            return None;
        }

        Some(proof.counter)
    }
}

impl Reply {
    /// Encodes for sending. 送るために符号化する。
    pub fn to_bytes(&self) -> Vec<u8> {
        minicbor::to_vec(self).expect("writing to a Vec cannot fail")
    }

    /// Decodes a received reply. 受け取った応答を復号する。
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Error> {
        minicbor::decode(bytes).map_err(|_| Error::Malformed)
    }
}

fn owner_mac(mrk: &Secret, counter: u64, tenant: Option<&TenantId>, op: &Op) -> [u8; SHA256_LEN] {
    let op_bytes = minicbor::to_vec(op).expect("writing to a Vec cannot fail");

    sc_crypto::mac(mrk, &mac_parts(&counter.to_be_bytes(), tenant, &op_bytes))
}

/// `counter || op` for a personal mailbox, `counter || tenant_id || op` for a
/// public one. Both prefixes have a fixed length, so the parts cannot run
/// into each other.
/// 自分用は `番号 || 操作`、公開は `番号 || tenant_id || 操作`。前の部分はどちらも固定長
/// なので、境目は取り違えようがない。
fn mac_parts<'a>(
    counter: &'a [u8; 8],
    tenant: Option<&'a TenantId>,
    op_bytes: &'a [u8],
) -> [&'a [u8]; 3] {
    let tenant: &[u8] = tenant.map_or(&[], |tenant| &tenant.0);

    [counter, tenant, op_bytes]
}
