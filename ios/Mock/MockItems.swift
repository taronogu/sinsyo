import Foundation

/// One entry of the list: a screen in one state. 一覧の項目。ある状態の、1 つの画面。
struct MockItem {
    let group: String
    let name: String
    let apply: (Model) -> Void

    init(_ group: String, _ name: String, _ apply: @escaping (Model) -> Void) {
        self.group = group
        self.name = name
        self.apply = apply
    }
}

private let chatOf: Screen = .chat(contact: 1, label: Fixture.contactName)
private let groupOf: Screen = .group(chat: Fixture.groupChat, name: Fixture.groupName)

// A chat with the contact's messages and the given progress. 連絡先とのトーク。進み具合を指定する。
private func chat(_ model: Model, _ activity: ActivityRow) {
    model.messages = Fixture.talk(model.now())
    model.activity = activity
    model.screen = chatOf
}

private func contactsWith(_ model: Model, _ inbox: InboxState) {
    model.activity = Fixture.activity(inbox: inbox)
}

private func local(_ model: Model) {
    model.mode = .local
    model.nearby = Fixture.nearby
}

private func keeper(_ model: Model, _ stage: KeeperStage, _ reach: KeeperReach) {
    model.keeper = Fixture.keeper(stage, reach)
    model.screen = .keeper
}

private func qr(_ model: Model, _ next: QrNext, _ count: Int) {
    model.qrCodes = (1...count).map { Fixture.part($0) }
    model.qrNext = next
    model.screen = .qrShow
}

/// Every screen, in the order a user meets them. 全ての画面。利用者が出会う順。
let mockItems: [MockItem] = [
    MockItem("初回設定", "接続方法の選択") { $0.screen = .setup },
    MockItem("初回設定", "接続方法の選択 · 画面ロック未設定の警告") {
        $0.screenLockMissing = true
        $0.screen = .setup
    },
    MockItem("初回設定", "接続中") { $0.screen = .busy(R.connecting) },
    MockItem("初回設定", "接続中 · 中止可") {
        $0.screen = .busy(R.connecting)
        $0.stoppable = .connection
    },
    MockItem("初回設定", "保管専用化") { $0.screen = .keeperSetup },

    MockItem("保管専用", "起動中") {
        $0.screen = .busy(R.keeperStarting)
        $0.stoppable = .connection
    },
    MockItem("保管専用", "停止中") {
        $0.keeper = nil
        $0.screen = .keeper
        $0.notice = R.noNetwork
    },
    MockItem("保管専用", "QR · 公開準備中") { keeper($0, .pairing, .publishing) },
    MockItem("保管専用", "QR · 読取可") { keeper($0, .pairing, .reachable) },
    MockItem("保管専用", "QR · 接続確認不可") { keeper($0, .pairing, .lost) },
    MockItem("保管専用", "保管中 · 公開処理中") { keeper($0, .serving, .publishing) },
    MockItem("保管専用", "保管中 · 接続確認済み") { keeper($0, .serving, .reachable) },
    MockItem("保管専用", "保管中 · 接続確認不可") { keeper($0, .serving, .lost) },
    MockItem("保管専用", "全消去の確認") { $0.screen = .keeperLeave },

    MockItem("解錠", "パスコード入力") { $0.screen = .lock },
    MockItem("解錠", "パスコード不一致") {
        $0.screen = .lock
        $0.notice = "\(R.wrongPasscode) 7"
    },
    MockItem("解錠", "試行不可の待ち") {
        $0.wait = 95
        $0.screen = .lock
        $0.notice = "\(R.passcodeWait) \(waitText(95))"
    },
    MockItem("解錠", "端末鍵・保存の失敗") {
        $0.screen = .lock
        $0.vaultBroken = true
        $0.notice = R.vaultBroken
    },
    MockItem("解錠", "全消去の確認") { $0.screen = .lockErase },
    MockItem("解錠", "時計の誤り") {
        $0.screen = .lock
        $0.notice = R.clockError
    },
    MockItem("解錠", "Tor 接続中（接続方法を変えられる）") {
        $0.connecting = true
        $0.screen = .busy(R.connecting)
    },
    MockItem("解錠", "接続方法の変更") { $0.screen = .reroute },
    MockItem("解錠", "接続失敗") {
        $0.screen = .lock
        $0.notice = R.noNetwork
    },

    MockItem("連絡先", "一覧 · 受信完了") { _ in },
    MockItem("連絡先", "一覧 · 保管役機器接続中") { contactsWith($0, .connecting) },
    MockItem("連絡先", "一覧 · 保管役機器受信中") { contactsWith($0, .collecting) },
    MockItem("連絡先", "一覧 · 自分側保管役機器不通") { contactsWith($0, .down) },
    MockItem("連絡先", "一覧 · 未送出残存") { $0.activity = Fixture.activity(unsent: true) },
    MockItem("連絡先", "一覧 · 保管役機器なし") {
        $0.mailboxes = []
        contactsWith($0, .noMailbox)
    },
    MockItem("連絡先", "連絡先なし") {
        $0.contacts = []
        $0.groups = []
        $0.offers = []
        $0.mailboxes = []
        contactsWith($0, .noMailbox)
    },
    MockItem("連絡先", "ネットワークなし") { $0.reach = .offline },
    MockItem("連絡先", "受信不能 · 相手側新版") {
        $0.contacts[0].receiveBroken = true
        $0.contacts[1].peerNewer = true
    },
    MockItem("連絡先", "Snowflake に切り替わった知らせ") {
        $0.detoured = true
        $0.notice = R.detoured
    },

    MockItem("登録", "登録方法の一覧") { $0.screen = .add },
    MockItem("登録 · 番号", "役割の選択") { $0.screen = .kxRole },
    MockItem("登録 · 番号", "番号表示") { $0.screen = .kxShow },
    MockItem("登録 · 番号", "相手の探索中") { $0.screen = .kxPick },
    MockItem("登録 · 番号", "相手の選択") {
        $0.kxPeers = Fixture.peers
        $0.screen = .kxPick
    },
    MockItem("登録 · 番号", "相手端末接続中") {
        $0.screen = .busy(R.connectingPeer)
        $0.stoppable = .exchange
    },
    MockItem("登録 · 番号", "番号入力") { $0.screen = .kxInput },
    MockItem("登録 · 番号", "番号入力 · 入力不正") {
        $0.screen = .kxInput
        $0.notice = R.invalid
    },
    MockItem("登録 · 番号", "鍵交換中") {
        $0.screen = .busy(R.exchanging)
        $0.stoppable = .exchange
    },
    MockItem("登録 · 番号", "絵記号の照合") { $0.screen = .kxVerify },
    MockItem("登録 · 番号", "名前の入力") { $0.screen = .kxName },
    MockItem("登録 · 番号", "絵記号不一致で中止") { $0.notice = R.exchangeRefused },
    MockItem("登録 · 番号", "交換中止") { $0.notice = R.exchangeFailed },
    MockItem("登録 · 番号", "Bluetooth 使用不可") { $0.notice = R.noBluetooth },
    MockItem("登録 · 番号", "Bluetooth 権限無") { $0.notice = R.noBluetoothPermission },

    MockItem("登録 · QR", "方法の選択") { $0.screen = .qrRole },
    MockItem("登録 · QR", "QR 表示 · Bluetooth 併用") { qr($0, .bluetooth, 1) },
    MockItem("登録 · QR", "QR 表示 · QR のみ") { qr($0, .readPeer, 2) },
    MockItem("登録 · QR", "QR 表示 · 相手の読取待ち") { qr($0, .compare, 2) },
    MockItem("登録 · QR", "QR 読取（カメラ）") { model in
        CameraAccess.ask { _ in model.screen = .scan }
    },
    MockItem("登録 · QR", "QR 読取 · 途中") { model in
        CameraAccess.ask { _ in
            model.scanProgress = "\(R.qrProgress) 1/2"
            model.screen = .scan
        }
    },
    MockItem("登録 · QR", "カメラ権限無") {
        $0.screen = .qrRole
        $0.notice = R.noCameraPermission
    },

    MockItem("登録 · 招待", "招待の表示") { $0.screen = .inviteShow($0.invites[0]) },
    MockItem("登録 · 招待", "作成済招待") { $0.screen = .invites },
    MockItem("登録 · 招待", "作成済招待 · なし") {
        $0.invites = []
        $0.screen = .invites
    },
    MockItem("登録 · 招待", "招待を読む") { $0.screen = .inviteOpen },
    MockItem("登録 · 招待", "合言葉の入力") { $0.screen = .inviteDigits },
    MockItem("登録 · 招待", "相手接続待機中") { $0.screen = .enrolWait },
    MockItem("登録 · 招待", "遠隔登録の確認") {
        $0.kxPeer = .remote
        $0.screen = .kxVerify
    },
    MockItem("登録 · 招待", "鍵交換中") {
        $0.enrolText = R.inviteConnected
        $0.screen = .enrolWait
    },
    MockItem("登録 · 招待", "失効") {
        $0.screen = .inviteDigits
        $0.notice = R.inviteExpired
    },

    MockItem("トーク", "全種類の行 · 保管役経由") { chat($0, Fixture.activity()) },
    MockItem("トーク", "直接接続中") { chat($0, Fixture.activity(link: .up)) },
    MockItem("トーク", "相手側保管役機器接続中") { chat($0, Fixture.activity(outbound: .connecting)) },
    MockItem("トーク", "暗号化・預入中") { chat($0, Fixture.activity(outbound: .depositing, link: .dialing)) },
    MockItem("トーク", "相手側保管役機器不通") { chat($0, Fixture.activity(outbound: .down)) },
    MockItem("トーク", "時間差待機中") { chat($0, Fixture.activity(outbound: .held, heldUntil: $0.now() + 431)) },
    MockItem("トーク", "相手側保管役なし · 直接接続試行中") {
        chat($0, Fixture.activity(outbound: .needsLink, link: .dialing, away: .linkOnly))
    },
    MockItem("トーク", "相手側保管役なし · 相手接続待機中") {
        chat($0, Fixture.activity(outbound: .needsLink, link: .waiting, away: .linkOnly))
    },
    MockItem("トーク", "自分側保管役機器不通") { chat($0, Fixture.activity(inbox: .down)) },
    MockItem("トーク", "自分側保管役機器受信中") { chat($0, Fixture.activity(inbox: .collecting)) },
    MockItem("トーク", "メッセージなし") {
        $0.activity = Fixture.activity()
        $0.screen = chatOf
    },
    MockItem("トーク", "相手の初回着信待ち") {
        chat($0, Fixture.activity())
        $0.notice = R.notReady
    },
    MockItem("トーク", "ネットワークなし") {
        chat($0, Fixture.activity())
        $0.reach = .offline
    },
    MockItem("トーク", "受信不能 · 取消キー") {
        chat($0, Fixture.activity(outbound: .down))
        $0.contacts[0].receiveBroken = true
    },
    MockItem("トーク", "相手側新版") {
        chat($0, Fixture.activity())
        $0.contacts[0].peerNewer = true
    },

    MockItem("画像・音声", "画像の表示") {
        $0.picture = Fixture.picture
        $0.screen = .picture(back: chatOf)
    },
    MockItem("画像・音声", "画像表示不可") { $0.screen = .picture(back: chatOf) },
    MockItem("画像・音声", "画像の送信中") { $0.screen = .busy(R.sending) },
    MockItem("画像・音声", "カメラの理由") { $0.screen = .reason(.camera, back: .add) },
    MockItem("画像・音声", "マイクの理由") { $0.screen = .reason(.microphone, back: chatOf) },
    MockItem("画像・音声", "送信音声の選択") { $0.screen = .voiceSetup(back: chatOf) },
    MockItem("画像・音声", "録音中") {
        chat($0, Fixture.activity())
        $0.startRecording(chatOf)
    },
    MockItem("画像・音声", "録音 · 上限到達") {
        $0.recordFull = true
        $0.screen = .record(back: chatOf)
    },
    MockItem("画像・音声", "音声の変換中") { $0.screen = .busy(R.voiceEncoding) },
    MockItem("画像・音声", "マイク権限無") {
        chat($0, Fixture.activity())
        $0.notice = R.noMicPermission
    },

    MockItem("相手", "対面確認済") { $0.screen = .contact(1) },
    MockItem("相手", "遠隔・合言葉") { $0.screen = .contact(2) },
    MockItem("相手", "紹介・未照合") { $0.screen = .contact(3) },
    MockItem("相手", "紹介 · 絵記号準備中") { $0.screen = .contact(4) },
    MockItem("相手", "絵記号の照合") { $0.screen = .compare(2) },
    MockItem("相手", "紹介") { $0.screen = .introduce(1) },
    MockItem("相手", "紹介を送信") {
        $0.screen = .contact(1)
        $0.notice = R.introSent
    },
    MockItem("紹介", "届いた紹介") { $0.screen = .offers },
    MockItem("紹介", "紹介の承諾") { $0.screen = .offerName($0.offers[0]) },

    MockItem("グループ", "作成") { $0.screen = .groupNew },
    MockItem("グループ", "招待") { $0.screen = .groupInvite($0.groups[1]) },
    MockItem("グループ", "トーク") {
        $0.messages = Fixture.groupTalk($0.now())
        $0.screen = groupOf
    },
    MockItem("グループ", "トーク · 変更の行") {
        var added = Fixture.line(Data([0xE1]), .theirs, "", .seen, $0.now(), member: Data([4]))
        added.notice = .added
        var left = Fixture.line(Data([0xE2]), .theirs, "", .seen, $0.now(), member: Data([3]))
        left.notice = .left
        $0.messages = Fixture.groupTalk($0.now()) + [added, left]
        $0.screen = groupOf
    },
    MockItem("グループ", "情報 · 自分が作成") { $0.screen = .groupInfo(chat: Fixture.groupChat, name: Fixture.groupName) },
    MockItem("グループ", "情報 · 参加者") {
        $0.groups[0].mine = false
        $0.screen = .groupInfo(chat: Fixture.groupChat, name: Fixture.groupName)
    },
    MockItem("グループ", "メンバーの追加") { $0.screen = .groupAdd(chat: Fixture.groupChat, name: Fixture.groupName) },
    MockItem("一斉送信", "相手の選択と本文") { $0.screen = .broadcast },

    MockItem("保管役", "一覧") { $0.screen = .mailboxes },
    MockItem("保管役", "一覧 · なし") {
        $0.mailboxes = []
        $0.screen = .mailboxes
    },
    MockItem("保管役", "一覧 · 登録失効") {
        $0.mailboxes = [
            Fixture.mailboxes[0],
            OwnedMailbox(label: R.publicName, onion: Fixture.publicOnion, isPublic: true, isLost: true),
        ]
        $0.activity = Fixture.activity(inbox: .lost)
        $0.screen = .mailboxes
    },
    MockItem("連絡先", "保管役 · 登録失効") {
        $0.activity = Fixture.activity(inbox: .lost)
        $0.screen = .contacts
    },
    MockItem("保管役", "登録中") { $0.screen = .busy(R.pairing) },
    MockItem("保管役", "公開の保管役を追加") { $0.screen = .publicAdd },
    MockItem("保管役", "公開の保管役へ登録中") {
        $0.joinText = t("{0} {1} / 平均 {2}", R.publicSolving, 5210, 8192)
        $0.screen = .busy(R.publicJoining)
        $0.stoppable = .join
    },
    MockItem("保管役", "登録中止") {
        $0.screen = .publicAdd
        $0.notice = R.joinGivenUp
    },
    MockItem("保管役", "中止不可 · 登録完了") {
        $0.screen = .mailboxes
        $0.notice = R.joinStoppedLate
    },
    MockItem("保管役", "アドレスの形式不正") {
        $0.screen = .publicAdd
        $0.notice = R.notOnion
    },
    MockItem("保管役", "解除の確認") { $0.screen = .mailboxDrop(index: 0, mailbox: $0.mailboxes[0]) },
    MockItem("保管役", "解除中") { $0.screen = .busy(R.mailboxRemoving) },

    MockItem("設定", "初期値") { $0.screen = .settings },
    MockItem("設定", "注記が出る選択") {
        $0.detoured = true
        $0.fallback = .never
        $0.sendDelay = 600
        $0.receipts = .withheld
        $0.voicePreset = nil
        $0.kanaKeys = .flick
        $0.screen = .settings
    },
    MockItem("設定", "Snowflake 経由") {
        $0.route = .snowflake
        $0.screen = .settings
    },
    MockItem("設定", "パスコード変更") { $0.screen = .passcode },
    MockItem("設定", "パスコード変更完了") {
        $0.screen = .settings
        $0.notice = R.passcodeChanged
    },
    // No warning here: the keys were made at first run (decision D301).
    // ここには警告を出さない。鍵は初回設定で作り終えている。
    MockItem("設定", "接続方法 · 画面ロック未設定") {
        $0.screenLockMissing = true
        $0.screen = .reroute
    },
    MockItem("設定", "接続方法を保存") {
        $0.screen = .lock
        $0.notice = R.routeSaved
    },
    MockItem("設定", "ヘルプ 1") { $0.screen = .help(page: 0) },
    MockItem("設定", "ヘルプ 2") { $0.screen = .help(page: 1) },
    MockItem("設定", "ヘルプ 3") { $0.screen = .help(page: 2) },
    MockItem("設定", "ヘルプ 5（ライセンス）") { $0.screen = .help(page: helpPages.count) },
    MockItem("設定", "ライセンス一覧") { $0.screen = .licenses(at: nil) },
    MockItem("設定", "ライセンス全文") { $0.screen = .licenseText(0) },

    MockItem("モード", "切替 · INTERNET で使用中") { $0.screen = .modeChoice },
    MockItem("モード", "切替 · LOCAL で使用中") {
        local($0)
        $0.screen = .modeChoice
    },
    MockItem("LOCAL", "連絡先") { local($0) },
    MockItem("LOCAL", "連絡先 · 近くに端末なし") {
        local($0)
        $0.nearby = 0
    },
    MockItem("LOCAL", "連絡先 · Bluetooth 無効") {
        local($0)
        $0.nearby = 0
        $0.radioFault = .off
    },
    MockItem("LOCAL", "登録方法の一覧") {
        local($0)
        $0.screen = .add
    },
    MockItem("LOCAL", "トーク") {
        local($0)
        $0.messages = Fixture.localTalk($0.now())
        $0.screen = chatOf
    },
    MockItem("LOCAL", "中継の状況") {
        local($0)
        $0.screen = .relay
    },
    MockItem("LOCAL", "中継 · ファイルの読み込み後") {
        local($0)
        $0.screen = .relay
        $0.importEnvelopes(Data())
    },
    MockItem("LOCAL", "中継 · 書出完了") {
        local($0)
        $0.screen = .relay
        $0.notice = R.fileSaved
    },
]
