//! The app's interface to public mailboxes (spec 6.5): the operator's list,
//! registering, removing.
//! アプリの入口のうち、公開の預かり役（仕様 6.5）の部分。運営者の一覧、登録、取り外し。

use sc_engine::Joining;
use sc_mailbox::Standing;
use sc_proto::MailboxKind;

use crate::{App, AppError};

/// A mailbox this device uses, with its kind. この端末が使う預かり役と、その種別。
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct OwnedMailbox {
    /// Local name. 呼び名。
    pub label: String,
    /// Onion address. .onion アドレス。
    pub onion: String,
    /// True for a public mailbox, false for a personal one.
    /// 公開の預かり役なら真、自分用なら偽。
    pub is_public: bool,
    /// True while it answers and does not know this registration any more
    /// ([`crate::InboxState::Lost`]): it has to be removed and set up again.
    /// 応答はするが、この登録をもう知らない間は真。取り除いて、設定し直す必要がある。
    pub is_lost: bool,
}

/// How far a registration at a public mailbox is. 公開の預かり役への登録の進み具合。
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum JoinProgress {
    /// Connecting to the mailbox. 預かり役に接続している。
    Connecting,
    /// Solving the puzzle the mailbox asks for. It ends by chance: `tried`
    /// can pass `expected`.
    /// 預かり役が求める計算の問題を解いている。終わりは運で決まる。`tried` は `expected` を
    /// 超えることがある。
    Solving {
        /// Tries so far. これまでに試した回数。
        tried: u64,
        /// Tries it takes on average. 平均で要る回数。
        expected: u64,
    },
    /// Handing in the solution. 解を届けている。
    Registering,
}

impl From<Joining> for JoinProgress {
    fn from(joining: Joining) -> Self {
        match joining {
            Joining::Connecting => Self::Connecting,
            Joining::Solving { tried, expected } => Self::Solving { tried, expected },
            Joining::Registering => Self::Registering,
        }
    }
}

/// One of the operator's public mailboxes (spec 6.5.6). 運営者の公開の預かり役 1 台。
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct OfficialEntry {
    /// Onion address. .onion アドレス。
    pub onion: String,
    /// True when it is going away and takes no new registration.
    /// 終了予定で、新しい登録を受けないなら真。
    pub is_closing: bool,
}

/// True when `text` is a well-formed onion address, checksum included: a
/// mistyped one is caught before any connection is tried.
/// `text` が、チェックサムまで含めて正しい形の .onion なら真。打ち間違いを、接続を試す前に
/// 見つける。
#[uniffi::export]
pub fn is_onion_address(text: String) -> bool {
    sc_tor::is_onion(&text.trim().to_ascii_lowercase())
}

#[uniffi::export]
impl App {
    /// Registers at the public mailbox at `onion` (spec 6.5.2) and tells the
    /// contacts. Blocks while the puzzle is solved, tens of seconds on a
    /// phone; [`App::public_mailbox_progress`] tells how far it is, and an
    /// activity change is reported as it moves on.
    /// `onion` の公開の預かり役に登録し（仕様 6.5.2）、連絡先に伝える。計算の問題を解く間
    /// （スマホで数十秒）ブロックする。進み具合は `public_mailbox_progress` で分かり、進む
    /// たびに「していることの変化」が通知される。
    pub fn add_public_mailbox(&self, label: String, onion: String) -> Result<(), AppError> {
        self.engine(|engine| engine.add_public_mailbox(&label, &onion))
    }

    /// Ends an `add_public_mailbox` that is connecting or solving: it
    /// returns a network error and leaves nothing. While the mailbox's
    /// answer to the solution is awaited it is too late: that registration
    /// is finished. Does nothing when none runs.
    /// 接続中または問題を解いている `add_public_mailbox` を終える。ネットワークのエラーが返り、
    /// 何も残らない。解への応答を待つ間は間に合わず、その登録は最後まで行う。登録の途中で
    /// なければ、何もしない。
    pub fn stop_public_join(&self) {
        if let Some((_call, engine)) = self.entered() {
            engine.stop_public_join();
        }
    }

    /// The operator's public mailboxes as last learned; the user picks from
    /// these or types another address.
    /// 運営者の公開の預かり役。最後に知った内容。利用者は、ここから選ぶか、別のアドレスを
    /// 入力する。
    pub fn official_mailboxes(&self) -> Result<Vec<OfficialEntry>, AppError> {
        let list = self.engine(|engine| Ok(engine.official_mailboxes()))?;
        let entry = |own: sc_engine::OfficialMailbox| OfficialEntry {
            onion: own.onion,
            is_closing: own.standing == Standing::Closing,
        };

        Ok(list.into_iter().map(entry).collect())
    }

    /// Asks the operator's mailboxes for a newer list. Blocks while it
    /// connects.
    /// 運営者の預かり役に、新しい一覧を求める。接続の間ブロックする。
    pub fn refresh_official_mailboxes(&self) -> Result<(), AppError> {
        self.engine(|engine| engine.refresh_official_mailboxes())
    }

    /// How far the registration is; nothing when none runs.
    /// 登録の進み具合。登録の途中でなければ、何も返さない。
    pub fn public_mailbox_progress(&self) -> Result<Option<JoinProgress>, AppError> {
        self.engine(|engine| Ok(engine.joining().map(JoinProgress::from)))
    }

    /// The mailboxes this device uses, with their kind, in the order
    /// [`App::remove_mailbox`] counts them.
    /// この端末が使う預かり役と、その種別。`remove_mailbox` が数える順。
    pub fn owned_mailboxes(&self) -> Result<Vec<OwnedMailbox>, AppError> {
        self.engine(|engine| {
            let row = |(index, own): (usize, sc_engine::OwnMailboxInfo)| OwnedMailbox {
                label: own.label,
                onion: own.onion,
                is_public: own.kind == MailboxKind::Public,
                is_lost: engine.is_mailbox_lost(index),
            };
            let list = engine.mailboxes().into_iter().enumerate();

            Ok(list.map(row).collect())
        })
    }

    /// Stops using the mailbox at position `index` of
    /// [`App::owned_mailboxes`] and tells the contacts. A public mailbox is
    /// asked to end the registration; if it cannot be reached, the
    /// registration lapses there after 37 days. Blocks while it connects.
    /// `owned_mailboxes` の `index` 番目の預かり役を使うのをやめ、連絡先に伝える。公開の
    /// 預かり役には、登録の終了を求める。届かなければ、登録は 37 日で預かり役の側から消える。
    /// 接続の間ブロックする。
    pub fn remove_mailbox(&self, index: u32) -> Result<(), AppError> {
        self.engine(|engine| engine.remove_mailbox(index as usize))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_typed_address_is_checked() {
        let address = sc_tor::OnionKey::generate().address();
        let typed = format!("  {}\n", address.to_uppercase());

        assert!(is_onion_address(typed));
        assert!(!is_onion_address(address.replace(".onion", ".com")));
        assert!(!is_onion_address(String::new()));
    }

    #[test]
    fn progress_is_passed_on_as_it_is() {
        let solving = Joining::Solving {
            tried: 3,
            expected: 500,
        };

        assert_eq!(
            JoinProgress::from(solving),
            JoinProgress::Solving {
                tried: 3,
                expected: 500
            }
        );
        assert_eq!(
            JoinProgress::from(Joining::Connecting),
            JoinProgress::Connecting
        );
    }
}
