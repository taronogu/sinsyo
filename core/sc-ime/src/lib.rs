//! Text input engine for the in-app keyboard (spec 7.7): kana-kanji
//! conversion, romaji to kana, and the 12-key flick layout.
//!
//! **No learning, no history.** Every function is a pure function of its
//! arguments and the dictionary file. The crate writes no files, has no
//! global mutable state, and an [`Engine`] is never modified after loading,
//! so what a user typed cannot be recovered from it.
//!
//! アプリ内キーボードの入力エンジン（仕様 7.7）。かな漢字変換、ローマ字→かな、12 キーの
//! フリック配列。
//!
//! **学習しない。履歴を持たない。** どの関数も、引数と辞書ファイルだけで結果が決まる。
//! ファイルを書かず、書き換え可能な大域の状態を持たず、[`Engine`] は読み込み後に変化
//! しない。打った内容をここから取り出すことはできない。
//!
//! ```text
//!  keys ──▶ romaji_feed / flick_keys ──▶ hiragana ──▶ Engine::convert ──▶ segments
//!                                                         │
//!                                    dictionary file (tools/build-ime-dict.sh)
//! ```
//!
//! The dictionary is built from the Mozc open-source dictionary; see
//! `licenses/` for the notices that must ship with the apps.
//! 辞書は Mozc のオープンソース辞書から作る。アプリに同梱する表示は `licenses/` にある。

pub mod builder;
mod compose;
mod dict;
mod engine;
mod flick;
mod format;
mod kana;
mod lattice;
mod nbest;
mod romaji;

pub use compose::{Composer, Erase, View};
pub use dict::DictError;
pub use engine::{Engine, Resize, Segment};
pub use flick::{FLICK_COLUMNS, FlickAction, FlickKey, flick_keys, kana_cycle, kana_cycle_last};
pub use kana::{to_hiragana, to_katakana};
pub use romaji::{RomajiStep, romaji_feed, romaji_flush, romaji_to_kana};
