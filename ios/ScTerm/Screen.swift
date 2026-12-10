/// A wait the user may end with "stop". 利用者が「中止」で打ち切れる待ち。
enum Stoppable {
    /// The first connection to Tor: a new device, or the mailbox. Tor への最初の接続。新しい端末と、預かり役。
    case connection
    /// The other device of a key exchange. 鍵交換の相手の端末。
    case exchange
    /// A registration at a public mailbox, until its solution is sent. 公開の預かり役への登録。解を送るまで。
    case join
}

/// Which screen is shown. 表示する画面。
indirect enum Screen: Equatable {
    case setup
    case lock
    case busy(String)
    case contacts
    case kxRole
    case kxShow
    case kxPick
    case kxInput
    case kxVerify
    case kxName
    case chat(contact: Int64, label: String)
    case mailboxes
    case scan
    case settings
    case reroute
    /// The ways to register a contact (spec 14). 連絡先の登録方法の一覧。
    case add
    case qrRole
    /// QR codes on show; see `Model.qrCodes`. QR を表示中。
    case qrShow
    case invites
    case inviteShow(InviteRow)
    case inviteOpen
    case inviteDigits
    /// An exchange over Tor runs; see `Model.enrolText`. Tor の上の交換が進行中。
    case enrolWait
    case contact(Int64)
    case compare(Int64)
    case introduce(Int64)
    case offers
    case offerName(OfferRow)
    case groupNew
    case groupInvite(GroupRow)
    case group(chat: Int64, name: String)
    case groupInfo(chat: Int64, name: String)
    case groupAdd(chat: Int64, name: String)
    case broadcast
    case picture(back: Screen)
    case passcode
    case help(page: Int)
    /// The components shipped with the app; `at` is the row to return to.
    /// 同梱した部品の一覧。`at` は、戻ったときに見せる行。
    case licenses(at: Int?)
    /// The licence texts of one component. 部品 1 つのライセンス文。
    case licenseText(Int)
    /// A public mailbox is added by its address (spec 6.5). 公開の預かり役を、アドレスで追加する。
    case publicAdd
    /// Asks before a mailbox is given up. 預かり役をやめる前に確かめる。
    case mailboxDrop(index: Int, mailbox: OwnedMailbox)
    /// The device is set up as a mailbox only (spec 6.1). この端末を、預かり専用にする。
    case keeperSetup
    /// The mailbox this device keeps. この端末が動かしている預かり役。
    case keeper
    /// Asks before the mailbox is erased. 預かり役を消す前に確かめる。
    case keeperLeave
    /// Asks before a vault that cannot be opened is erased. 開けなくなった保存領域を消す前に確かめる。
    case lockErase
    /// Tor or local mode (spec 18.1). Tor か、ローカルモードか。
    case modeChoice
    /// What this device carries in local mode (spec 18.5). ローカルモードで、この端末が運んでいるもの。
    case relay
    /// The voice to send in is chosen, at first use or from the settings. 送る声を選ぶ。初回、または設定から。
    case voiceSetup(back: Screen)
    /// A voice message is being recorded for the chat behind. 後ろのトークのために、音声を録音中。
    case record(back: Screen)
    /// Why the app wants a device function, before the OS asks. 端末の機能を使う理由。OS が尋ねる前に出す。
    case reason(Purpose, back: Screen)
}

/// How a QR code on show goes on. 表示中の QR の、続きの進め方。
/// What the reader was opened for: a code of another kind is refused, so a
/// swapped code cannot pair a mailbox or start an exchange unasked.
/// 読み取りを開いた用途。別の種類の QR は断る（すり替えで預かり役を組ませない）。
enum ScanFor {
    case exchange
    case invite
    case mailbox
}

/// Where the peer of an exchange is. 鍵交換の相手の居場所。
enum PeerPlace {
    case inPerson
    case remote
}

enum QrNext {
    /// Bluetooth carries the rest by itself. 続きは Bluetooth が自動で運ぶ。
    case bluetooth
    /// The user reads the peer's code next. 次は、利用者が相手の QR を読む。
    case readPeer
    /// The emoji are ready: on to comparing them. 絵記号ができた。照合へ進む。
    case compare
}

/// How the app reaches the Tor network (spec 9). Tor のネットワークへのつなぎ方（仕様 9）。
enum Route {
    case direct
    case snowflake
    case obfs4
}
