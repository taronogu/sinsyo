package app.sc.term

// Screen text. Kept in one place so a later pass can localise it.
// 画面の文言。後で多言語にできるよう、1 か所にまとめる。
val R_CONNECTING get() = t("tor: 接続中 ...")
val R_WORKING get() = t("処理中")
val R_TOR_ANSWER_WAIT get() = t("中継応答待機")
val R_TOR_ANSWERED get() = t("中継応答")
val R_TOR_DETOUR get() = t("直接接続不可 · Snowflake 切替")
val R_CONNECTING_NOTE get() = t("Tor 経路構築中。通常 10-30 秒。超過時: 接続方法変更可")
val R_CONNECTING_PEER get() = t("ble: 相手端末接続中 ...")
val R_EXCHANGING get() = t("kx: 鍵交換中 ...")
val R_PAIRING get() = t("mailbox: 登録中 ...")
val R_NO_BLUETOOTH get() = t("Bluetooth 使用不可")
val R_BLUETOOTH_OFF get() = t("Bluetooth 無効。要端末 Bluetooth 有効化")
val R_NO_BLUETOOTH_PERMISSION get() = t("Bluetooth 権限ー未許可。交換不可。要端末設定「付近のデバイス」許可")
val R_NO_CAMERA_PERMISSION get() = t("カメラ権限ー未許可。QR 読取不可。要端末設定「カメラ」許可")
val R_NO_NETWORK get() = t("接続失敗")
val R_OFFLINE get() = t("回線断。送受信不可。復旧待機")
val R_WRONG_PASSCODE get() = t("パスコード不一致。残")
val R_VAULT_BROKEN get() = t("端末鍵・保存領域ー使用不可。再試行可。不可時: 全消去")
val R_PASSCODE_WAIT get() = t("試行不可。残")

private const val SECS_PER_MIN = 60L
private const val SECS_PER_HOUR = 3600L

/** A wait as `m:ss`, or `h:mm:ss` from an hour on. 待ち時間の表示。1 時間以上は `h:mm:ss`。 */
fun waitText(secs: Long): String {
    val minutes = secs % SECS_PER_HOUR / SECS_PER_MIN
    val seconds = secs % SECS_PER_MIN
    if (secs < SECS_PER_HOUR) {
        return "%d:%02d".format(minutes, seconds)
    }

    return "%d:%02d:%02d".format(secs / SECS_PER_HOUR, minutes, seconds)
}
val R_INVALID get() = t("入力不正")
val R_NO_SCREEN_LOCK get() = t("端末画面ロック未設定。押収時ー鍵保護低下")
val R_NO_SCREEN_LOCK_HINT get() = t("推奨: 画面ロック設定後ー初回設定")
val R_NOTHING_TYPED get() = t("未入力")
val R_NONE_CHOSEN get() = t("相手未選択")
val R_FAILED get() = t("失敗")
val R_SAVED get() = t("保存完了")
val R_SAVING get() = t("保存中")
val R_EXCHANGE_FAILED get() = t("交換中止。新番号ー再実行")
val R_EXCHANGE_REFUSED get() = t("絵記号不一致。登録中止")
val R_DEFAULT_NAME get() = t("名称未設定")
val R_MAILBOX_NAME get() = t("保管役")
val R_ROUTE_SAVED get() = t("保存完了。次回解錠時ー適用")
val R_CHANGE_ROUTE get() = t("接続方法変更")
val R_DETOURED get() = t("直接接続不可。Snowflake 経由接続")
val R_FALLBACK get() = t("直接接続不可時 Snowflake 切替")
val R_FALLBACK_OFF_NOTE get() = t("Tor 遮断環境: 接続不可")
val R_INBOX_CONNECTING get() = t("保管役ー接続中")
val R_INBOX_COLLECTING get() = t("保管役ー受信中")
val R_INBOX_WATCHING get() = t("受信完了。新着待機中")
val R_INBOX_DOWN get() = t("自分側保管役ー不通。再試行中")
val R_INBOX_LOST get() = t("自分側保管役ー登録失効。要再登録")
val R_INBOX_NONE get() = t("保管役ー未設定。双方起動中限定受信")
val R_OUT_CONNECTING get() = t("相手側保管役ー接続中")
val R_OUT_DEPOSITING get() = t("暗号化・預入中")
val R_OUT_NEEDS_LINK get() = t("相手側保管役ー未設定。直接接続後ー送信")
val R_LINK_DIALING get() = t("直接接続試行中。相手起動中: 数十秒")
val R_LINK_DIALING_NEEDED get() = t("直接接続試行中。相手起動後: 数十秒-数分")
val R_LINK_WAITING get() = t("相手接続ー待機中")
val R_SENDING get() = t("送信中")
val R_WAITING_LINK get() = t("接続待機")
val R_LINK_ONLY get() = t("直接接続限定")
val R_DETOURED_NOTE get() = t("現在 Snowflake 経由。設定変更（Snowflake）後、次回以降ー待機不要")
val R_DELAY_TITLE get() = t("送信前時間差（上限）")
val R_DELAY_NONE_NOTE get() = t("即時送信。最速。両端回線監視時: 送受信時刻照合、相手推定可能")
val R_DELAY_NOTE get() = t("0-上限間ランダム遅延後ー送信。送受信時刻照合ー困難化。アプリ終了時: 次回起動後送信")
val R_HELD get() = t("時間差待機中。送信残")
val R_SEND_NOW get() = t("即時送信")
val R_OUT_DOWN get() = t("相手側保管役ー不通。再試行待機中")
val R_WAITING_DOWN get() = t("再試行待機")
val R_WAITING_DELAY get() = t("時間差待機")

val R_VERIFY_IN_PERSON get() = t("対面確認済")
val R_VERIFY_REMOTE get() = t("遠隔・合言葉")
val R_VERIFY_INTRODUCED get() = t("紹介・未照合")
val R_QR_PROGRESS get() = t("読取")
val R_QR_NEXT_NOTE get() = t("相手読取完了後「続行」")
val R_QR_UNKNOWN get() = t("本アプリ用 QR 以外。読取不可")
val R_KX_REMOTE_NOTE get() = t("遠隔登録: 段階「遠隔・合言葉」。対面照合後ー「対面確認済」")
val R_KX_REMOTE_WARN get() = t("不一致 → 中止。対面確認済変更: 後日対面照合")
val R_UNSENT_KEEP_OPEN get() = t("未送出ー残存。要アプリ継続起動")
val R_TAKE_BACK get() = t("取消")
val R_RECEIVE_BROKEN get() = t("受信不能。要再登録")
val R_RECEIVE_BROKEN_MARK get() = t("受信不能")
val R_PEER_NEWER get() = t("相手側新版。要アプリ更新")
val R_PEER_NEWER_MARK get() = t("要更新")
val R_NEWER_MADE get() = t("新版作成。要アプリ更新")
val R_NOTICE_ADDED get() = t("追加")
val R_NOTICE_REMOVED get() = t("除外")
val R_NOTICE_LEFT get() = t("退出")
val R_NOTICE_CONFLICT get() = t("紹介先不一致。席維持")
val R_SETUP_WIPE_NOTE get() = t("未起動 7 日: 次回解錠時ー全データ消去。設定変更可")
val R_PIN_SAME get() = t("PIN: パスコード同一不可")
const val CODE_LIFE_SECS = 60
val R_CODE_LIFE get() = t("有効 残")
val R_CODE_OVER get() = t("番号失効")
val R_SYNC_STARTED get() = t("同期開始")
val R_SETUP_GIVEN_UP get() = t("接続中止")
val R_JOIN_GIVEN_UP get() = t("登録中止")
val R_JOIN_STOPPED_LATE get() = t("中止不可。登録完了")
val R_QR_OTHER_KIND get() = t("QR 種別不一致。読取不可")
val R_INVITE_WAITING get() = t("invite: 相手接続ー待機中 ...")
val R_INVITE_CONNECTED get() = t("invite: 鍵交換中 ...")
val R_INVITE_EXPIRED get() = t("失効")
val R_PAIRING_USED get() = t("ペアリング使用済。要保管役初期化")
val R_INVITE_SHARE get() = t("招待送付")
val R_INTRO_SENT get() = t("紹介送信完了。双方承諾後成立")
val R_COMPARE_DIFFER get() = t("不一致: 連絡先削除")
val R_GROUP_INVITED get() = t("招待")
val R_GROUP_NONE_REACHABLE get() = t("送信可能メンバー: 不在")
val R_GROUP_NAME get() = t("グループ")
val R_NOT_READY get() = t("相手初回着信待機。送信不可")
val R_PICTURE get() = t("画像")
val R_VOICE get() = t("音声")
val R_PICTURE_FAILED get() = t("画像表示不可")
val R_PICTURE_NOTE get() = t("写真一覧内元画像: 端末残存")
val R_RECEIPTS get() = t("受領・既読返送")
val R_RECEIPTS_OFF_NOTE get() = t("無効時: 相手側表示上限「送出済」")
val R_PASSCODE_CHANGED get() = t("パスコード変更完了")
val R_PASSCODE_MISMATCH get() = t("再入力不一致")
val R_TEXT_TOO_LONG get() = t("文字数超過。要分割送信")
val R_MEMBER_UNLINKED get() = t("未接続")
val R_ME get() = t("自分")
val R_KANA_KEYS get() = t("仮名入力方式")
val R_VOICE_ENCODING get() = t("voice: 変換中 ...")
val R_VOICE_PRESET get() = t("送信音声")
val R_VOICE_FULL get() = t("上限到達。送信/取消")
val R_NO_MIC_PERMISSION get() = t("マイク権限ー未許可。録音不可。要端末設定「マイク」許可")
val R_CAMERA_USE get() = t("カメラ用途: QR 読取限定（鍵交換、招待、保管役）")
val R_CAMERA_KEPT get() = t("映像: 保存・送信なし")
val R_MIC_USE get() = t("マイク用途: 音声メッセージ録音限定")
val R_MIC_KEPT get() = t("録音: 端末内変換。ファイル保存なし")
val R_REASON_NEXT get() = t("続行後: 端末側許可確認")
val R_RECORD get() = t("録音")
val R_MIC_BUSY get() = t("マイク使用不可。他アプリ使用中")

/** The voices a message can be sent in, in the order the screens list them. 送れる声。画面に並べる順。 */
val VOICE_PRESETS get() = listOf(
    uniffi.sc_ffi.VoicePreset.ORIGINAL to t("原音"),
    uniffi.sc_ffi.VoicePreset.MALE to t("男性"),
    uniffi.sc_ffi.VoicePreset.FEMALE to t("女性"),
    uniffi.sc_ffi.VoicePreset.MACHINE to t("機械"),
)

/** The delays a user can choose from, in seconds. 利用者が選べる時間差（秒）。 */
val SEND_DELAYS get() = listOf(0 to t("無効"), 120 to t("2 分"), 600 to t("10 分"), 3600 to t("1 時間"), 21600 to t("6 時間"))

/** One block of the help: a heading and its lines. ヘルプの 1 区画。見出しと、その行。 */
data class HelpBlock(val heading: String, val lines: List<String>)

/** The help, page by page (the mock's help 1 to 3, as built). ヘルプ。ページごと。 */
val HELP_PAGES get() = listOf(
    listOf(
        HelpBlock(t("確認段階"), listOf(
            t("対面確認済: 対面絵記号照合済"),
            t("遠隔・合言葉: 招待 + 合言葉登録"),
            t("紹介・未照合: 紹介登録。紹介者ー鍵差替可能"),
            t("遠隔・紹介: 対面絵記号照合後ー「対面確認済」変更"),
        )),
        HelpBlock(t("状態"), listOf(
            t("待機: 端末内。未送出"),
            t("送出済: 保管役/相手回線引渡済。到達不明"),
            t("到達: 相手端末受信済"),
            t("既読: 相手表示済（音声: 再生済）"),
            t("消去 MM:SS: 消去残時間"),
        )),
        HelpBlock(t("識別子"), listOf(t("a3f9:07c2 形式: 連絡先識別用。照合不可（照合: 絵記号）"))),
    ),
    listOf(
        HelpBlock(t("消去"), listOf(
            t("既読: 30 分後消去。送信側控: 既読通知到達 30 分後（不達時 7 日後）"),
            t("未読: 7 日後消去"),
            t("消去実行: アプリ起動中。終了中経過分ー次回解錠時"),
            t("未起動: 設定日数経過後、次回解錠時ー全データ消去（初期値 7 日）"),
            t("パスコード 10 回不一致: 全データ消去"),
        )),
        HelpBlock(t("施錠"), listOf(
            t("数字キー配列: 毎回変更。生体認証: 不使用"),
            t("回線: 解錠後開始。アプリ終了: 施錠"),
        )),
        HelpBlock(t("音声・画像"), listOf(
            t("送信音声: 初回録音時選択。変更: 設定"),
            t("音声変換: 端末内処理"),
            t("画像・音声: アプリ内表示・再生限定。保存・共有不可"),
            t("最安全: 文字。音声変換後: 声紋鑑定ー特定可能性残存"),
        )),
        HelpBlock(t("入力"), listOf(
            t("文字入力: アプリ内キーボード。変換学習・履歴ー不使用"),
            t("外部キーボード使用不可"),
        )),
    ),
    listOf(
        HelpBlock(t("鍵交換"), listOf(
            t("番号: 相手画面疑似 ID ー同一行選択。疑似 ID: 毎回ランダム、認証機能ー非搭載"),
            t("QR 単独: 相互読取 3 回"),
            t("呼称: 本端末内保存。相手ー非送信"),
        )),
        HelpBlock(t("招待"), listOf(
            t("合言葉: 要別経路伝達。試行 1 回"),
            t("招待送付経路: 2 者間関係記録残存"),
        )),
        HelpBlock(t("グループ・一斉"), listOf(
            t("最大 12 人。各人宛ー個別暗号化送信。共有鍵ー不使用"),
            t("未登録者間: 作成者自動紹介（未照合登録）"),
            t("一斉送信: 個別メッセージ形式ー到達"),
        )),
        HelpBlock(t("保管役"), listOf(
            t("不在中着信ー7 日間保管。内容解読不可"),
            t("保管役ー未設定: 双方アプリ起動中限定到達"),
        )),
    ),
    listOf(
        HelpBlock("LOCAL", listOf(
            t("インターネット不使用。近傍端末間ー封筒蓄積転送。切替: 「モード」"),
            t("文字・音声（10 秒以内）。画像・招待・保管役不可"),
            t("全端末: 第三者封筒中継（内容解読不可）。24 時間保持"),
            t("電波検出: 利用者判明。遠距離不達"),
            t("時刻源: 端末時計。自動全消去: 端末時計依存"),
        )),
        HelpBlock(t("保管専用・公開保管役"), listOf(
            t("保管専用: 初回設定時選択。連絡先ー不使用。別端末着信ー保管"),
            t("公開保管役: 第三者運営。接続・預入時刻: 運営者可視"),
            t("公開保管役受取対象: 連絡先上限 100 人。超過分: 直接接続/自分用保管役"),
        )),
        HelpBlock(t("運営"), listOf(
            t("プライバシーポリシー: taronogu.com/apps/sinsyo/privacy.html"),
            t("問合先: taronogu.com/apps/sinsyo/support.html"),
        )),
        HelpBlock(t("ライセンス"), listOf(
            t("本アプリ: GPL-3.0-or-later。ソースコード: github.com/taronogu/sinsyo"),
            t("Tor 実装 Arti: MIT / Apache-2.0"),
            t("仮名漢字変換辞書 Mozc: BSD 3-Clause。語彙: IPAdic 由来（NAIST、ICOT 表示条件）"),
            t("音声 libopus: BSD 3-Clause。音声変換 WORLD: 修正 BSD"),
            t("ブリッジ lyrebird: BSD、一部 GPL-3.0。Snowflake: BSD 3-Clause"),
            t("登録用計算 equix / hashx: LGPL-3.0"),
            t("QR 読取 ZXing: Apache-2.0"),
            t("書体 M PLUS 1 Code: SIL OFL 1.1。アイコン Lucide: ISC"),
            t("各ライセンス全文: 「全文」キー"),
        )),
    ),
)

val R_SHARE_APP get() = t("アプリ配布")
val R_POLICY get() = t("プライバシーポリシー")
val R_POLICY_OPEN get() = t("外部ブラウザ起動（Tor 非経由）")
val R_NO_BROWSER get() = t("ブラウザ未検出")

/** The policy page, in the app's language. アプリの言語の、ポリシーのページ。 */
fun policyUrl(): String {
    val language = if (ScreenLanguage.current == ScreenLanguage.JAPANESE) "ja" else "en"

    return "https://taronogu.com/apps/sinsyo/privacy.html?lang=$language"
}
val R_SHARE_APP_NOTE get() = t("受領側: 署名指紋照合")

val R_PUBLIC_JOINING get() = t("mailbox: 公開保管役登録中 ...")
val R_MAILBOX_CLOSING get() = t("運営終了予定: 解除後、別保管役登録")
val R_MAILBOX_LOST get() = t("登録失効: 解除後、再登録")
val R_PUBLIC_CONNECTING get() = t("接続中")
val R_PUBLIC_SOLVING get() = t("登録用計算中")
val R_PUBLIC_REGISTERING get() = t("登録情報送信中")
val R_PUBLIC_NAME get() = t("公開保管役")
val R_PUBLIC_CONTACTS_MAX get() = t("受取対象: 連絡先上限 100 人")
val R_MAILBOX_REMOVING get() = t("mailbox: 解除中 ...")
val R_NOT_ONION get() = t(".onion アドレス形式不正")
const val R_KEEPER_NOTICE_TITLE = "MAILBOX"
val R_KEEPER_NOTICE_TEXT get() = t("保管役動作中")
val R_KEEPER_RUNS get() = t("通知表示中、アプリ終了後動作継続。要電源接続。端末再起動後: 要アプリ起動")
val R_KEEPER_STARTING get() = t("mailbox: 起動中 ...")
const val R_LOCAL_NOTICE_TITLE = "LOCAL"
val R_LOCAL_NOTICE_TEXT get() = t("近傍端末間封筒中継中")
val R_CLOCK_ERROR get() = t("clock error: 端末現在時刻・記録時刻不一致。要時刻確認")
val R_OPEN_LOCAL get() = t("LOCAL 起動")
val R_MODE get() = t("モード")
val R_RELAY get() = t("中継")
val R_FILE_SAVED get() = t("書出完了")
val R_FILE_DELETE get() = t("読込済ファイル: 要削除")
val R_BLUETOOTH_NEEDED get() = t("Bluetooth 権限ー未許可。LOCAL 動作不可")
