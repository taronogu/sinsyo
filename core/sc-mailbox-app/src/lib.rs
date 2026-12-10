//! The PC mailbox app (spec 6.1): what runs behind the window. The window
//! itself and the mode without one live in the binary.
//!
//! ```text
//!  main.rs ─▶ ui / headless ─▶ service ─▶ sc-mailboxd (Daemon) ─▶ sc-tor
//!                                 ├─ route   the way to Tor, stored
//!                                 └─ paths   data folder, lock, bridge program
//! ```
//! PC の預かり専用アプリ（仕様 6.1）の、画面の裏で動く部分。画面と、画面なしのモードは
//! 実行ファイル側にある。

pub mod paths;
pub mod qr;
pub mod route;
pub mod service;
