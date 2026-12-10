//! Link-layer tests over an in-memory pipe; no network needed.
//! メモリー上のパイプでのリンク層の試験。ネットワークは使わない。

use sc_crypto::Secret;
use sc_proto::{BODY_MAX, FrameKind};
use sc_tor::{Error, link};
use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream};

const PIPE_BYTES: usize = 64 * 1024;

fn crs(byte: u8) -> Secret {
    Secret::new([byte; 32])
}

fn pipe() -> (DuplexStream, DuplexStream) {
    tokio::io::duplex(PIPE_BYTES)
}

#[tokio::test]
async fn both_sides_exchange_frames() {
    let (left, right) = pipe();
    let (a_key, b_key) = (crs(1), crs(1));
    let (a, b) = tokio::join!(link::initiate(left, &a_key), link::accept(right, &b_key));
    let ((mut a_tx, mut a_rx), (mut b_tx, mut b_rx)) = (a.unwrap(), b.unwrap());

    a_tx.send(FrameKind::MessageEnd, b"to b").await.unwrap();
    b_tx.send(FrameKind::Padding, b"").await.unwrap();
    b_tx.send(FrameKind::MessagePart, &[5u8; BODY_MAX])
        .await
        .unwrap();

    assert_eq!(
        b_rx.recv().await.unwrap(),
        (FrameKind::MessageEnd, b"to b".to_vec())
    );
    assert_eq!(a_rx.recv().await.unwrap(), (FrameKind::Padding, Vec::new()));
    assert_eq!(
        a_rx.recv().await.unwrap(),
        (FrameKind::MessagePart, vec![5u8; BODY_MAX])
    );
}

#[tokio::test]
async fn different_secrets_fail_the_handshake() {
    let (left, right) = pipe();
    let (a_key, b_key) = (crs(1), crs(2));
    let (a, b) = tokio::join!(link::initiate(left, &a_key), link::accept(right, &b_key));

    assert_eq!(a.err(), Some(Error::Auth));
    assert!(b.is_err());
}

/// Someone without the secret answers the initiator with random bytes.
#[tokio::test]
async fn impostor_responder_is_refused() {
    let (left, mut right) = pipe();
    let key = crs(1);
    let impostor = async {
        let mut ni = [0u8; 32];
        right.read_exact(&mut ni).await.unwrap();
        right.write_all(&[7u8; 64]).await.unwrap();
    };
    let (a, ()) = tokio::join!(link::initiate(left, &key), impostor);

    assert_eq!(a.err(), Some(Error::Auth));
}

#[tokio::test]
async fn closed_stream_is_reported() {
    let (left, right) = pipe();
    drop(right);

    assert_eq!(
        link::initiate(left, &crs(1)).await.err(),
        Some(Error::Closed)
    );
}
