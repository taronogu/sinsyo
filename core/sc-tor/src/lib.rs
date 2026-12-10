//! Arti wrapper: per-contact onion services, link key, bridges (spec 9).
//!
//! ```text
//!  Tor::start ─▶ time()            trusted time from the consensus (spec 7.6)
//!            ├─▶ host(onion key)   my onion for one contact, client auth required
//!            └─▶ dial(onion)       the contact's onion for me
//!  either stream ─▶ link::initiate / link::accept ─▶ fixed-size frames (spec 7.5)
//! ```

mod bridges;
mod client;
mod keys;
pub mod link;
mod progress;

pub use bridges::{Helper, Listener, SNOWFLAKE_BRIDGES, Transport, bridge_config, transports_of};
pub use client::{
    Carried, Detour, Hosted, ONION_PORT, STATE_PREFIX, Stream, Tor, TorDirs, Way, check_config,
};
pub use keys::{AUTH_KEY_LEN, AuthKey, ONION_SECRET_LEN, OnionKey, SERVICE_KEY_LEN, is_onion};
pub use progress::{Progress, progress};

/// Why a Tor or link operation failed. Tor またはリンクの操作が失敗した理由。
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum Error {
    /// Bridge or directory settings do not parse. ブリッジや保存先の設定を解釈できない。
    #[error("bad Tor configuration")]
    Config,
    /// Could not reach the Tor network. Tor のネットワークに接続できない。
    #[error("Tor bootstrap failed")]
    Bootstrap,
    /// No usable consensus yet, so no trusted time. 合意文書がなく、時刻を得られない。
    #[error("no trusted time")]
    NoTime,
    /// The onion address or a key is malformed. .onion アドレスまたは鍵が不正。
    #[error("bad onion key or address")]
    Key,
    /// The onion service could not be started. オニオンサービスを起動できない。
    #[error("onion service failed")]
    Service,
    /// The peer could not be reached. 相手に接続できない。
    #[error("connection failed")]
    Connect,
    /// The peer does not hold the shared secret. 相手が共有の秘密を持っていない。
    #[error("peer not authenticated")]
    Auth,
    /// The stream closed or failed. 接続が切れた。
    #[error("stream closed")]
    Closed,
    /// A block was refused. 塊を拒んだ。
    #[error("bad frame: {0}")]
    Frame(sc_proto::Error),
    /// The OS random source failed. OS の乱数が失敗した。
    #[error("random source failed")]
    Random,
}
