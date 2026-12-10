//! What the engine is busy with, so the screens can show that a wait is
//! work in progress and not a fault.
//! 窓口が今していること。待ち時間が、故障ではなく作業の途中だと、画面に出せるようにする。

use std::collections::{BTreeMap, BTreeSet};

use crate::records::ContactId;

/// Collecting what waits at my mailboxes. 自分の預かり役からの受け取り。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Inbox {
    /// A mailbox answers, and does not know this registration any more: no
    /// later try brings it back. First, so it shows before one that is down.
    /// 預かり役は応答するが、この登録をもう知らない。試し直しても戻らない。先頭に置き、不通より
    /// 先に出るようにする。
    Lost,
    /// A mailbox was not reached twice in a row; it is tried again. Before
    /// the stages below, so one mailbox that is down shows among others
    /// that work.
    /// 預かり役に 2 回続けて届かなかった。試し直している。下の段階より前に置き、動いている
    /// 預かり役がほかにあっても、不通が出るようにする。
    Down,
    /// Connecting to a mailbox. 預かり役に接続している。
    Connecting,
    /// Asking for, or fetching, what has arrived. 届いたものを確かめ、取り出している。
    Collecting,
    /// Everything is fetched; new arrivals come at once. 全て受け取った。新着はすぐ届く。
    Watching,
    /// I have no mailbox. 預かり役を持っていない。
    NoMailbox,
}

/// Messages on their way to one contact. 連絡先 1 人へ送る途中のメッセージ。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outbound {
    /// Nothing waits. 送出待ちはない。
    Idle,
    /// Connecting to the contact's mailbox. 相手の預かり役に接続している。
    Connecting,
    /// Handing the messages to the mailbox. 預かり役に預けている。
    Depositing,
    /// The contact has no mailbox: the messages wait for the direct link.
    /// 相手は預かり役を持たない。直接つながるまで待つ。
    NeedsLink,
    /// The user's delay runs: the next message leaves at this trusted time
    /// (UTC seconds).
    /// 利用者が選んだ時間差の途中。次のメッセージは、この時刻（信頼できる時刻の通算秒）に出る。
    Held(u64),
    /// None of the contact's mailboxes was reached: they are left alone
    /// for a while, then tried again.
    /// 相手の預かり役のどれにも届かなかった。しばらく置いてから、試し直す。
    Down,
}

/// The direct link to one contact. 連絡先 1 人との直接の接続。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkState {
    /// Not tried. 試していない。
    Closed,
    /// My onion is up; the contact has not connected. 自分のオニオンを公開し、相手の接続を待っている。
    Waiting,
    /// Connecting to the contact's onion. 相手のオニオンに接続している。
    Dialing,
    /// Connected. つながっている。
    Up,
}

/// How a message reaches the contact while no link is up.
/// 直接の接続がない間、メッセージが相手に届く経路。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Away {
    /// A mailbox of the contact takes it. 相手の預かり役が受け取る。
    Mailbox,
    /// It waits here for a link. 接続ができるまで、この端末で待つ。
    LinkOnly,
}

/// Registering at a public mailbox (spec 6.5.2). 公開の預かり役への登録の進み具合。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Joining {
    /// Connecting to the mailbox. 預かり役に接続している。
    Connecting,
    /// Solving the puzzle the mailbox asks for. It ends by chance: `tried`
    /// can pass `expected`, the average.
    /// 預かり役が求める計算の問題を解いている。終わりは運で決まる。`tried` は、平均の
    /// `expected` を超えることがある。
    Solving {
        /// Nonces tried so far. これまでに試したノンスの数。
        tried: u64,
        /// Nonces it takes on average. 平均で要るノンスの数。
        expected: u64,
    },
    /// Handing in the solution and the boxes. 解と箱を届けている。
    Registering,
}

/// A snapshot for the screens. 画面に出すための、今の状態。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Activity {
    /// Incoming. 受け取り。
    pub inbox: Inbox,
    /// Outgoing to the contact asked about. 尋ねた連絡先への送出。
    pub outbound: Outbound,
    /// The link to that contact. その連絡先との直接の接続。
    pub link: LinkState,
    /// The way to that contact without a link. 接続がないときの、その連絡先への経路。
    pub away: Away,
    /// Something the user wrote is still on this device, for whichever
    /// contact: closing the app now keeps it here.
    /// 利用者が書いたものが、まだこの端末にある（どの連絡先宛てでも）。今アプリを閉じると、
    /// ここに残る。
    pub unsent: bool,
}

/// Where the background tasks note what they do. 裏の処理が、していることを書き留める場所。
#[derive(Default)]
pub(crate) struct Board {
    /// By the number of my mailbox. 自分の預かり役の番号ごと。
    pub inboxes: BTreeMap<usize, Inbox>,
    pub outbound: BTreeMap<ContactId, Outbound>,
    /// Contacts whose onion I host. 自分がオニオンを公開している連絡先。
    pub waiting: BTreeSet<ContactId>,
    /// Contacts I am dialing. 接続を試している連絡先。
    pub dialing: BTreeSet<ContactId>,
    /// Set while a registration at a public mailbox runs.
    /// 公開の預かり役への登録が進んでいる間だけ入る。
    pub joining: Option<Joining>,
}

impl Board {
    /// The earliest stage among `count` mailboxes: one that still connects
    /// may hold messages.
    /// `count` 個の預かり役のうち、最も手前の段階。接続中のものに、メッセージがあるかもしれない。
    pub fn inbox(&self, count: usize) -> Inbox {
        (0..count)
            .map(|index| {
                self.inboxes
                    .get(&index)
                    .copied()
                    .unwrap_or(Inbox::Connecting)
            })
            .min()
            .unwrap_or(Inbox::NoMailbox)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lost_mailbox_shows_before_one_that_is_down() {
        let mut board = Board::default();
        board.inboxes.insert(0, Inbox::Watching);
        board.inboxes.insert(1, Inbox::Down);
        board.inboxes.insert(2, Inbox::Lost);

        assert_eq!(board.inbox(2), Inbox::Down);
        assert_eq!(board.inbox(3), Inbox::Lost);
    }
}
