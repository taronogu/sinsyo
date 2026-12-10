//! The link layer inside a Tor stream (spec 7.5): a handshake that proves
//! both sides hold the contact secret, then fixed-size encrypted blocks.
//!
//! ```text
//!  initiator                               responder
//!  Ni ────────────────────────────────────▶
//!  ◀──────────── Nr, HMAC(K, "R" || Ni || Nr)
//!  HMAC(K, "I" || Ni || Nr) ──────────────▶         K = HKDF(CRS, "SC1 link" || Ni || Nr)
//! ```
//!
//! Tor's client auth is a denial-of-service defence, not access control, so
//! this check is what actually identifies the peer.
//! Tor のクライアント認証は DoS 対策であってアクセス制御ではない。相手の確認はこの検査が担う。

use sc_crypto::{Label, SHA256_LEN, Secret};
use sc_proto::{BLOCK_LEN, Direction, FrameKind};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadHalf, WriteHalf};

use crate::Error;

const NONCE_LEN: usize = 32;
const TAG_INITIATOR: &[u8] = b"I";
const TAG_RESPONDER: &[u8] = b"R";

/// Sending half of a link. リンクの送信側。
pub struct LinkTx<S> {
    stream: WriteHalf<S>,
    key: Secret,
    direction: Direction,
}

/// Receiving half of a link. リンクの受信側。
pub struct LinkRx<S> {
    stream: ReadHalf<S>,
    key: Secret,
    direction: Direction,
}

/// Runs the handshake as the side that opened the connection.
/// 接続を始めた側としてハンドシェイクを行う。
pub async fn initiate<S>(stream: S, crs: &Secret) -> Result<(LinkTx<S>, LinkRx<S>), Error>
where
    S: AsyncRead + AsyncWrite,
{
    let (mut reader, mut writer) = tokio::io::split(stream);
    let ni = nonce()?;
    send(&mut writer, &ni).await?;

    let mut nr = [0u8; NONCE_LEN];
    let mut proof = [0u8; SHA256_LEN];
    recv(&mut reader, &mut nr).await?;
    recv(&mut reader, &mut proof).await?;

    let key = link_key(crs, &ni, &nr);
    if !sc_crypto::mac_matches(&key, &[TAG_RESPONDER, &ni, &nr], &proof) {
        return Err(Error::Auth);
    }

    send(
        &mut writer,
        &sc_crypto::mac(&key, &[TAG_INITIATOR, &ni, &nr]),
    )
    .await?;
    Ok(halves(reader, writer, key, Direction::ToResponder))
}

/// Runs the handshake as the side that accepted the connection.
/// 接続を受けた側としてハンドシェイクを行う。
pub async fn accept<S>(stream: S, crs: &Secret) -> Result<(LinkTx<S>, LinkRx<S>), Error>
where
    S: AsyncRead + AsyncWrite,
{
    let (mut reader, mut writer) = tokio::io::split(stream);
    let mut ni = [0u8; NONCE_LEN];
    recv(&mut reader, &mut ni).await?;

    let nr = nonce()?;
    let key = link_key(crs, &ni, &nr);
    send(&mut writer, &nr).await?;
    send(
        &mut writer,
        &sc_crypto::mac(&key, &[TAG_RESPONDER, &ni, &nr]),
    )
    .await?;

    let mut proof = [0u8; SHA256_LEN];
    recv(&mut reader, &mut proof).await?;
    if !sc_crypto::mac_matches(&key, &[TAG_INITIATOR, &ni, &nr], &proof) {
        return Err(Error::Auth);
    }

    Ok(halves(reader, writer, key, Direction::ToInitiator))
}

impl<S: AsyncWrite> LinkTx<S> {
    /// Sends one block. 塊を 1 つ送る。
    pub async fn send(&mut self, kind: FrameKind, body: &[u8]) -> Result<(), Error> {
        let block =
            sc_proto::seal_frame(&self.key, self.direction, kind, body).map_err(Error::Frame)?;

        send(&mut self.stream, &block).await
    }
}

impl<S: AsyncRead> LinkRx<S> {
    /// Waits for one block. 塊を 1 つ待つ。
    pub async fn recv(&mut self) -> Result<(FrameKind, Vec<u8>), Error> {
        let mut block = [0u8; BLOCK_LEN];
        recv(&mut self.stream, &mut block).await?;

        sc_proto::open_frame(&self.key, self.direction, &block).map_err(Error::Frame)
    }
}

fn halves<S>(
    reader: ReadHalf<S>,
    writer: WriteHalf<S>,
    key: Secret,
    outgoing: Direction,
) -> (LinkTx<S>, LinkRx<S>) {
    let incoming = match outgoing {
        Direction::ToResponder => Direction::ToInitiator,
        Direction::ToInitiator => Direction::ToResponder,
    };

    (
        LinkTx {
            stream: writer,
            key: key.clone(),
            direction: outgoing,
        },
        LinkRx {
            stream: reader,
            key,
            direction: incoming,
        },
    )
}

fn link_key(crs: &Secret, ni: &[u8; NONCE_LEN], nr: &[u8; NONCE_LEN]) -> Secret {
    sc_crypto::derive(crs.bytes(), Label::Link, &[ni, nr])
}

fn nonce() -> Result<[u8; NONCE_LEN], Error> {
    let mut out = [0u8; NONCE_LEN];
    sc_crypto::fill(&mut out).map_err(|_| Error::Random)?;

    Ok(out)
}

async fn send<W: AsyncWrite>(writer: &mut WriteHalf<W>, bytes: &[u8]) -> Result<(), Error> {
    writer.write_all(bytes).await.map_err(|_| Error::Closed)?;

    writer.flush().await.map_err(|_| Error::Closed)
}

async fn recv<R: AsyncRead>(reader: &mut ReadHalf<R>, out: &mut [u8]) -> Result<(), Error> {
    reader
        .read_exact(out)
        .await
        .map(|_| ())
        .map_err(|_| Error::Closed)
}
