// Screen text, the same wording as the Android app. Kept in one place so a
// later pass can localise it.
// 画面の文言。Android 版と同じ。後で多言語にできるよう、1 か所にまとめる。
enum R {
    static let connecting = t("tor: 接続中 ...")
    static let working = t("処理中")
    static let torAnswerWait = t("中継応答待機")
    static let torAnswered = t("中継応答")
    static let torDetour = t("直接接続不可 · Snowflake 切替")
    static let connectingNote = t("Tor 経路構築中。通常 10-30 秒。超過時: 接続方法変更可")
    static let connectingPeer = t("ble: 相手端末接続中 ...")
    static let exchanging = t("kx: 鍵交換中 ...")
    static let pairing = t("mailbox: 登録中 ...")
    static let noBluetooth = t("Bluetooth 無効。要端末 Bluetooth 有効化")
    static let noBluetoothPermission = t("Bluetooth 権限ー未許可。交換不可。要端末設定「Bluetooth」許可")
    static let bluetoothNeeded = t("Bluetooth 権限ー未許可。LOCAL 動作不可")
    static let noCameraPermission = t("カメラ権限ー未許可。QR 読取不可。要端末設定「カメラ」許可")
    static let noNetwork = t("接続失敗")
    static let offline = t("回線断。送受信不可。復旧待機")
    static let wrongPasscode = t("パスコード不一致。残")
    static let vaultBroken = t("端末鍵・保存領域ー使用不可。再試行可。不可時: 全消去")
    static let passcodeWait = t("試行不可。残")
    static let invalid = t("入力不正")
    static let noScreenLock = t("端末画面ロック未設定。押収時ー鍵保護低下")
    static let noScreenLockHint = t("推奨: 画面ロック設定後ー初回設定")
    static let nothingTyped = t("未入力")
    static let noneChosen = t("相手未選択")
    static let failed = t("失敗")
    static let saved = t("保存完了")
    static let saving = t("保存中")
    static let exchangeFailed = t("交換中止。新番号ー再実行")
    static let exchangeRefused = t("絵記号不一致。登録中止")
    static let defaultName = t("名称未設定")
    static let mailboxName = t("保管役")
    static let routeSaved = t("保存完了。次回解錠時ー適用")
    static let changeRoute = t("接続方法変更")
    static let detoured = t("直接接続不可。Snowflake 経由接続")
    static let fallback = t("直接接続不可時 Snowflake 切替")
    static let fallbackOn = t("有効")
    static let fallbackOff = t("無効")
    static let fallbackOffNote = t("Tor 遮断環境: 接続不可")
    static let inboxConnecting = t("保管役ー接続中")
    static let inboxCollecting = t("保管役ー受信中")
    static let inboxWatching = t("受信完了。新着待機中")
    static let inboxDown = t("自分側保管役ー不通。再試行中")
    static let inboxLost = t("自分側保管役ー登録失効。要再登録")
    static let inboxNone = t("保管役ー未設定。双方起動中限定受信")
    static let outConnecting = t("相手側保管役ー接続中")
    static let outDepositing = t("暗号化・預入中")
    static let outNeedsLink = t("相手側保管役ー未設定。直接接続後ー送信")
    static let linkDialing = t("直接接続試行中。相手起動中: 数十秒")
    static let linkDialingNeeded = t("直接接続試行中。相手起動後: 数十秒-数分")
    static let linkWaiting = t("相手接続ー待機中")
    static let sending = t("送信中")
    static let waitingLink = t("接続待機")
    static let linkOnly = t("直接接続限定")
    static let detouredNote = t("現在 Snowflake 経由。設定変更（Snowflake）後、次回以降ー待機不要")
    static let delayTitle = t("送信前時間差（上限）")
    static let delayNoneNote = t("即時送信。最速。両端回線監視時: 送受信時刻照合、相手推定可能")
    static let delayNote = t("0-上限間ランダム遅延後ー送信。送受信時刻照合ー困難化。アプリ終了時: 次回起動後送信")
    static let held = t("時間差待機中。送信残")
    static let sendNow = t("即時送信")
    static let outDown = t("相手側保管役ー不通。再試行待機中")
    static let waitingDown = t("再試行待機")
    static let waitingDelay = t("時間差待機")
    static let verifyInPerson = t("対面確認済")
    static let verifyRemote = t("遠隔・合言葉")
    static let verifyIntroduced = t("紹介・未照合")
    static let qrProgress = t("読取")
    static let qrBleNote = t("相手端末ー本 QR 読取。以降 Bluetooth 自動進行")
    static let qrOnlyNote = t("相手端末ー本 QR 読取（複数枚自動切替）")
    static let qrNextNote = t("相手読取完了後「続行」")
    static let qrUnknown = t("本アプリ用 QR 以外。読取不可")
    static let kxRemoteNote = t("遠隔登録: 段階「遠隔・合言葉」。対面照合後ー「対面確認済」")
    static let kxRemoteWarn = t("不一致 → 中止。対面確認済変更: 後日対面照合")
    static let unsentKeepOpen = t("未送出ー残存。要アプリ継続起動")
    static let takeBack = t("取消")
    static let receiveBroken = t("受信不能。要再登録")
    static let receiveBrokenMark = t("受信不能")
    static let peerNewer = t("相手側新版。要アプリ更新")
    static let peerNewerMark = t("要更新")
    static let newerMade = t("新版作成。要アプリ更新")
    static let noticeAdded = t("追加")
    static let noticeRemoved = t("除外")
    static let noticeLeft = t("退出")
    static let noticeConflict = t("紹介先不一致。席維持")
    static let setupWipeNote = t("未起動 7 日: 次回解錠時ー全データ消去。設定変更可")
    static let pinSame = t("PIN: パスコード同一不可")
    static let codeLifeSecs = 60
    static let codeLife = t("有効 残")
    static let codeOver = t("番号失効")
    static let syncStarted = t("同期開始")
    static let recordedCover = t("画面収録中。表示停止")
    static let setupGivenUp = t("接続中止")
    static let joinGivenUp = t("登録中止")
    static let joinStoppedLate = t("中止不可。登録完了")
    static let qrOtherKind = t("QR 種別不一致。読取不可")
    static let inviteNote = t("招待: 任意経路送付可。6 桁: 別経路必須")
    static let inviteRisk = t("招待送付経路: 2 者間関係記録残存")
    static let inviteWaiting = t("invite: 相手接続ー待機中 ...")
    static let inviteConnected = t("invite: 鍵交換中 ...")
    static let inviteExpired = t("失効")
    static let pairingUsed = t("ペアリング使用済。要保管役初期化")
    static let introSent = t("紹介送信完了。双方承諾後成立")
    static let introNote = t("紹介者ー鍵差替可能。対面照合前: 「未照合」")
    static let sasPending = t("絵記号準備中。相手接続後確定")
    static let compareNote = t("対面照合必須。通話経由照合不可")
    static let compareDiffer = t("不一致: 連絡先削除")
    static let groupInvited = t("招待")
    static let groupName = t("グループ")
    static let notReady = t("相手初回着信待機。送信不可")
    static let picture = t("画像")
    static let voice = t("音声")
    static let pictureFailed = t("画像表示不可")
    static let pictureNote = t("写真一覧内元画像: 端末残存")
    static let receipts = t("受領・既読返送")
    static let receiptsOffNote = t("無効時: 相手側表示上限「送出済」")
    static let passcodeChanged = t("パスコード変更完了")
    static let passcodeMismatch = t("再入力不一致")
    static let memberUnlinked = t("未接続")
    static let me = t("自分")
    static let keeperStarting = t("mailbox: 起動中 ...")
    static let keeperOpenOnly = t("要端末ロック解除、アプリ継続起動、電源接続")
    static let publicJoining = t("mailbox: 公開保管役登録中 ...")
    static let mailboxClosing = t("運営終了予定: 解除後、別保管役登録")
    static let mailboxLost = t("登録失効: 解除後、再登録")
    static let publicConnecting = t("接続中")
    static let publicSolving = t("登録用計算中")
    static let publicRegistering = t("登録情報送信中")
    static let publicName = t("公開保管役")
    static let publicContactsMax = t("受取対象: 連絡先上限 100 人")
    static let mailboxRemoving = t("mailbox: 解除中 ...")
    static let notOnion = t(".onion アドレス形式不正")
    static let clockError = t("clock error: 端末現在時刻・記録時刻不一致。要時刻確認")
    static let openLocal = t("LOCAL 起動")
    static let mode = t("モード")
    static let relay = t("中継")
    static let fileSaved = t("書出完了")
    static let fileDelete = t("読込済ファイル: 要削除")
    static let kanaKeys = t("仮名入力方式")
    static let policy = t("プライバシーポリシー")
    static let policyOpen = t("外部ブラウザ起動（Tor 非経由）")
    /// The policy page, in the app's language. アプリの言語の、ポリシーのページ。
    static let policyUrl = "https://taronogu.com/apps/sinsyo/privacy.html?lang=" + (ScreenLanguage.current == .japanese ? "ja" : "en")
    static let voiceEncoding = t("voice: 変換中 ...")
    static let voicePreset = t("送信音声")
    static let voiceFull = t("上限到達。送信/取消")
    static let noMicPermission = t("マイク権限ー未許可。録音不可。要端末設定「マイク」許可")
    static let cameraUse = t("カメラ用途: QR 読取限定（鍵交換、招待、保管役）")
    static let cameraKept = t("映像: 保存・送信なし")
    static let micUse = t("マイク用途: 音声メッセージ録音限定")
    static let micKept = t("録音: 端末内変換。ファイル保存なし")
    static let reasonNext = t("続行後: 端末側許可確認")
    static let textTooLong = t("文字数超過。要分割送信")
    static let record = t("録音")
    static let recordingCut = t("録音中断。破棄済")
}

/// The delays a user can choose from, in seconds. 利用者が選べる時間差（秒）。
let sendDelays: [(seconds: Int, label: String)] = [
    (0, t("無効")), (120, t("2 分")), (600, t("10 分")), (3600, t("1 時間")), (21600, t("6 時間")),
]

/// One block of the help: a heading and its lines. ヘルプの 1 区画。見出しと、その行。
struct HelpBlock {
    let heading: String
    let lines: [String]
}

/// The help, page by page, the same wording as the Android app. ヘルプ。ページごと。Android 版と同じ文言。
let helpPages: [[HelpBlock]] = [
    [
        HelpBlock(heading: t("確認段階"), lines: [
            t("対面確認済: 対面絵記号照合済"),
            t("遠隔・合言葉: 招待 + 合言葉登録"),
            t("紹介・未照合: 紹介登録。紹介者ー鍵差替可能"),
            t("遠隔・紹介: 対面絵記号照合後ー「対面確認済」変更"),
        ]),
        HelpBlock(heading: t("状態"), lines: [
            t("待機: 端末内。未送出"),
            t("送出済: 保管役/相手回線引渡済。到達不明"),
            t("到達: 相手端末受信済"),
            t("既読: 相手表示済（音声: 再生済）"),
            t("消去 MM:SS: 消去残時間"),
        ]),
        HelpBlock(heading: t("識別子"), lines: [t("a3f9:07c2 形式: 連絡先識別用。照合不可（照合: 絵記号）")]),
    ],
    [
        HelpBlock(heading: t("消去"), lines: [
            t("既読: 30 分後消去。送信側控: 既読通知到達 30 分後（不達時 7 日後）"),
            t("未読: 7 日後消去"),
            t("消去実行: アプリ起動中。終了中経過分ー次回解錠時"),
            t("未起動: 設定日数経過後、次回解錠時ー全データ消去（初期値 7 日）"),
            t("パスコード 10 回不一致: 全データ消去"),
        ]),
        HelpBlock(heading: t("施錠"), lines: [
            t("数字キー配列: 毎回変更。生体認証: 不使用"),
            t("回線: 解錠後開始。アプリ終了: 施錠"),
            // The system does not tell the app that its window was pushed aside (D436).
            // ウインドウが脇に寄ったことを、OS はアプリに知らせない。
            t("iPad ウインドウ表示: ホーム移動時ー施錠不発。離席前「施錠」"),
        ]),
        HelpBlock(heading: t("音声・画像"), lines: [
            t("送信音声: 初回録音時選択。変更: 設定"),
            t("音声変換: 端末内処理"),
            t("画像・音声: アプリ内表示・再生限定。保存・共有不可"),
            t("本 OS: 画面撮影・録画阻止不可"),
            t("最安全: 文字。音声変換後: 声紋鑑定ー特定可能性残存"),
        ]),
        HelpBlock(heading: t("入力"), lines: [
            t("文字入力: アプリ内キーボード。変換学習・履歴ー不使用"),
        ]),
    ],
    [
        HelpBlock(heading: t("鍵交換"), lines: [
            t("番号: 相手画面疑似 ID ー同一行選択。疑似 ID: 毎回ランダム、認証機能ー非搭載"),
            t("QR 単独: 相互読取 3 回"),
            t("呼称: 本端末内保存。相手ー非送信"),
        ]),
        HelpBlock(heading: t("招待"), lines: [
            t("合言葉: 要別経路伝達。試行 1 回"),
            t("招待送付経路: 2 者間関係記録残存"),
        ]),
        HelpBlock(heading: t("グループ・一斉"), lines: [
            t("最大 12 人。各人宛ー個別暗号化送信。共有鍵ー不使用"),
            t("未登録者間: 作成者自動紹介（未照合登録）"),
            t("一斉送信: 個別メッセージ形式ー到達"),
        ]),
        HelpBlock(heading: t("保管役"), lines: [
            t("不在中着信ー7 日間保管。内容解読不可"),
            t("保管役ー未設定: 双方アプリ起動中限定到達"),
        ]),
    ],
    [
        HelpBlock(heading: "LOCAL", lines: [
            t("インターネット不使用。近傍端末間ー封筒蓄積転送。切替: 「モード」"),
            t("文字・音声（10 秒以内）。画像・招待・保管役不可"),
            t("全端末: 第三者封筒中継（内容解読不可）。24 時間保持"),
            t("電波検出: 利用者判明。遠距離不達。中継: アプリ起動中限定"),
            t("時刻源: 端末時計。自動全消去: 端末時計依存"),
        ]),
        HelpBlock(heading: t("保管専用・公開保管役"), lines: [
            t("保管専用: 初回設定時選択。連絡先ー不使用。別端末着信ー保管"),
            t("公開保管役: 第三者運営。接続・預入時刻: 運営者可視"),
            t("公開保管役受取対象: 連絡先上限 100 人。超過分: 直接接続/自分用保管役"),
        ]),
        HelpBlock(heading: t("運営"), lines: [
            t("プライバシーポリシー: taronogu.com/apps/sinsyo/privacy.html"),
            t("問合先: taronogu.com/apps/sinsyo/support.html"),
        ]),
        HelpBlock(heading: t("ライセンス"), lines: [
            t("本アプリ: GPL-3.0-or-later。ソースコード: github.com/taronogu/sinsyo"),
            t("Tor 実装 Arti: MIT / Apache-2.0"),
            t("仮名漢字変換辞書 Mozc: BSD 3-Clause。語彙: IPAdic 由来（NAIST、ICOT 表示条件）"),
            t("音声 libopus: BSD 3-Clause。音声変換 WORLD: 修正 BSD"),
            t("ブリッジ lyrebird: BSD、一部 GPL-3.0。Snowflake: BSD 3-Clause"),
            t("登録用計算 equix / hashx: LGPL-3.0"),
            t("各ライセンス全文: 「全文」キー"),
        ]),
    ],
]

private let secsPerMin: UInt64 = 60
private let secsPerHour: UInt64 = 3600

/// A wait as `m:ss`, or `h:mm:ss` from an hour on. 待ち時間の表示。1 時間以上は `h:mm:ss`。
func waitText(_ secs: UInt64) -> String {
    let minutes = secs % secsPerHour / secsPerMin
    let seconds = secs % secsPerMin
    if secs < secsPerHour {
        return String(format: "%d:%02d", Int(minutes), Int(seconds))
    }

    return String(format: "%d:%02d:%02d", Int(secs / secsPerHour), Int(minutes), Int(seconds))
}
