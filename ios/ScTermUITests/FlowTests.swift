import XCTest

/// Drives the app as a user would: first-run setup, lock, unlock, wipe.
/// 利用者と同じ操作でアプリを動かす。初回設定、施錠、解錠、全消去。
final class FlowTests: XCTestCase {
    private let app = XCUIApplication()
    // `SC_PASSCODE` names another one, for a device a failed run left with it.
    // `SC_PASSCODE` で変えられる。失敗した実行が、別のパスコードを残した端末のため。
    private static let passcode = ProcessInfo.processInfo.environment["SC_PASSCODE"] ?? "12345678"
    private static let torWait: TimeInterval = 320
    // `SC_AWAY_SECS` sets how long the app stays in the background.
    // `SC_AWAY_SECS` で、裏に回しておく時間を変えられる。
    private static let awayTime = TimeInterval(ProcessInfo.processInfo.environment["SC_AWAY_SECS"] ?? "") ?? 30
    // `SC_LEARN_SECS`: how long the talk stays open for the contact to
    // learn this device's mailbox.
    // `SC_LEARN_SECS`: 連絡先がこの端末の預かり役を知るまで、トークを開いておく時間。
    private static let learnTime = TimeInterval(ProcessInfo.processInfo.environment["SC_LEARN_SECS"] ?? "") ?? 120
    private static let contactName = "名称未設定"
    private static let settleTime: TimeInterval = 5
    // `SC_INCOMING` and `SC_OUTGOING` name other texts, for a second round
    // on devices that hold the first.
    // `SC_INCOMING` と `SC_OUTGOING` で文字を変えられる。1 回目の文字が残っている端末で、
    // 2 回目を行うため。
    private static let incoming = ProcessInfo.processInfo.environment["SC_INCOMING"] ?? "from-android"
    private static let outgoing = ProcessInfo.processInfo.environment["SC_OUTGOING"] ?? "from-ios"
    // A new envelope waits up to 20 seconds, and the same device is met
    // again after 30 (spec 18.5).
    // 新しい封筒は最長 20 秒待ち、同じ端末とは 30 秒空けて会う。
    private static let meshWait: TimeInterval = 240
    // The help's pages after the legend. ヘルプの、凡例より後のページの数。
    private static let helpTextPages = 4

    override func setUp() {
        continueAfterFailure = false
        // Snowflake makes the system ask about the local network at any moment.
        // Snowflake を使うと、OS がローカルネットワークの確認を出す。いつ出るかは決まっていない。
        addUIInterruptionMonitor(withDescription: "system question") { alert in
            Self.answer(alert)
            return true
        }
        // The tests find the screens by their Japanese wording.
        // 試験は、日本語の文言で画面を探す。
        app.launchArguments += ["-AppleLanguages", "(ja)"]
        app.launch()
        // A run that failed may have left the system's question open.
        // 失敗した前回の実行が、OS の確認を開いたままにしていることがある。
        answerSystem()
    }

    func testSetupLockUnlockWipe() {
        // A run that stopped half-way may have left data behind.
        // 途中で止まった前回の実行が、データを残していることがある。
        if !app.buttons["> 直接接続"].waitForExistence(timeout: 10) {
            unlock()
            wipe()
        }

        app.buttons["> 直接接続"].tap()
        // A slip at the second entry starts the passcode over.
        // 2 回目の打ち間違いで、パスコードの入力からやり直しになる。
        type(Self.passcode)
        type(String(Self.passcode.reversed()))
        let mismatch = app.staticTexts.matching(identifier: "notice").matching(NSPredicate(format: "label == '再入力不一致'"))
        XCTAssertTrue(mismatch.firstMatch.waitForExistence(timeout: 5), "a slip was not noticed")
        setPasscodeTwice()
        let started = Date()
        waitForTitle("$ contacts", Self.torWait)
        print("sc-test: set up in \(Int(Date().timeIntervalSince(started))) s")

        XCUIDevice.shared.press(.home)
        app.activate()
        waitForTitle("$ unlock", 10)

        let unlocked = Date()
        unlock()
        print("sc-test: unlocked in \(Int(Date().timeIntervalSince(unlocked))) s")

        wipe()
        waitForTitle("$ setup", 10)
    }

    /// The first connection can be given up: back to the set-up, where
    /// another way can be chosen. A panic PIN equal to the passcode is
    /// refused before anything connects.
    /// 最初の接続は中止できる（初回設定に戻る）。パスコードと同じ PIN は、接続の前に断る。
    func testSetupCanBeGivenUp() {
        if !app.buttons["> 直接接続"].waitForExistence(timeout: 10) {
            unlock()
            wipe()
            waitForTitle("$ setup", 10)
        }

        app.buttons["> 直接接続"].tap()
        type(Self.passcode)
        type(Self.passcode)
        type(Self.passcode)
        expectNotice("PIN: パスコード同一不可")
        tapKey("確定")
        app.buttons["中止"].tap()

        waitForTitle("$ setup", 20)
        expectNotice("接続中止")
    }

    /// The iPhone shows the code; the other device types it. Then one
    /// message each way.
    /// iPhone が番号を表示し、相手の端末が入力する。その後、1 通ずつ送り合う。
    func testKxShowsCode() {
        openContacts()
        app.buttons["追加"].tap()
        app.buttons["> 対面 · 番号"].tap()
        app.buttons["> 番号表示"].tap()
        answerSystem()
        waitForTitle("$ kx --show", 20)
        report("show")

        finishExchange()
        app.buttons["contact \(Self.contactName)"].tap()
        XCTAssertTrue(app.staticTexts[Self.incoming].waitForExistence(timeout: Self.torWait), "no message")

        typeOnPad(Self.outgoing)
        app.buttons["送信"].tap()
        let arrived = app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH '到達' OR label BEGINSWITH '既読'"))
        XCTAssertTrue(arrived.firstMatch.waitForExistence(timeout: Self.torWait), "not delivered")
        print("sc-test: delivered")
    }

    /// The other device shows the code; the iPhone picks it and types it.
    /// 相手の端末が番号を表示し、iPhone が選んで入力する。
    func testKxTypesCode() {
        let environment = ProcessInfo.processInfo.environment
        guard let digits = environment["SC_DIGITS"], let peer = environment["SC_PEER"] else {
            XCTFail("SC_DIGITS and SC_PEER are not set")
            return
        }

        openContacts()
        app.buttons["追加"].tap()
        app.buttons["> 対面 · 番号"].tap()
        app.buttons["> 番号入力"].tap()
        answerSystem()
        XCTAssertTrue(app.buttons[peer].waitForExistence(timeout: 30), "peer \(peer) not found")
        app.buttons[peer].tap()
        waitForTitle("$ kx --join", 20)
        // A wait before typing lets a run type a number past its time.
        // 入力の前に待てるようにする。期限を過ぎた番号を入力する試験のため。
        if let wait = environment["SC_TYPE_DELAY"].flatMap(Double.init) {
            print("sc-test: joined")
            Thread.sleep(forTimeInterval: wait)
            type(digits)
            let typed = Date()
            waitForTitle("$ contacts", 60)
            print("sc-test: ended after \(Int(Date().timeIntervalSince(typed))) s")
            report("ended")
            return
        }
        type(digits)

        finishExchange()
    }

    /// Answers an invitation another device made, with its six digits; then
    /// a picture each way.
    /// 相手の端末が作った招待に、6 桁で応じる。その後、画像を 1 枚ずつ送り合う。
    func testInviteAnswer() {
        let environment = ProcessInfo.processInfo.environment
        guard let invite = environment["SC_INVITE"], let digits = environment["SC_DIGITS"] else {
            XCTFail("SC_INVITE and SC_DIGITS are not set")
            return
        }

        register(invite, digits)

        app.buttons["contact \(Self.contactName)"].tap()
        let picture = app.buttons.matching(NSPredicate(format: "label BEGINSWITH '[画像'")).firstMatch
        XCTAssertTrue(picture.waitForExistence(timeout: Self.torWait), "no picture")
        picture.tap()
        XCTAssertTrue(app.images["picture"].waitForExistence(timeout: 30), "picture not shown")
        print("sc-test: picture shown")
        app.buttons["終了"].tap()

        app.buttons["test-picture"].tap()
        let arrived = app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH '到達' OR label BEGINSWITH '既読'"))
        XCTAssertTrue(arrived.firstMatch.waitForExistence(timeout: Self.torWait), "picture not delivered")
        print("sc-test: picture delivered")

        // A voice message each way: the other device's is played here.
        // 音声を 1 件ずつ送り合う。相手の音声は、ここで再生する。
        let voice = app.buttons.matching(NSPredicate(format: "label BEGINSWITH '[音声'")).firstMatch
        XCTAssertTrue(voice.waitForExistence(timeout: Self.torWait), "no voice message")
        voice.tap()
        print("sc-test: voice played")
        app.buttons["test-voice"].tap()
        let voices = app.buttons.matching(NSPredicate(format: "label BEGINSWITH '[音声'"))
        XCTAssertTrue(voices.element(boundBy: 1).waitForExistence(timeout: 60), "voice not sent")
        print("sc-test: voice sent")
    }

    /// Answers an invitation and stops there, for a script that goes on by
    /// itself.
    /// 招待に応じて、そこで止まる。続きを自分で進めるスクリプト用。
    func testInviteRegister() {
        let environment = ProcessInfo.processInfo.environment
        guard let invite = environment["SC_INVITE"], let digits = environment["SC_DIGITS"] else {
            XCTFail("SC_INVITE and SC_DIGITS are not set")
            return
        }

        register(invite, digits)
    }

    private func register(_ invite: String, _ digits: String) {
        openContacts()
        app.buttons["追加"].tap()
        app.buttons["> 遠隔 · 招待読込"].tap()
        // On a device the test cannot fill the clipboard, and typing 200
        // characters key by key takes minutes: the invitation goes in as a
        // scanned code would, through the test build's own field.
        // 実機では、試験からクリップボードに書けない。200 文字を 1 キーずつ打つと数分かかる。
        // 招待は、読み取った QR と同じ形で、試験版の入力口から渡す。
        app.buttons["QR 読取"].tap()
        passReason()
        answerSystem()
        waitForTitle("$ scan", 20)
        let field = app.textFields["test-scan"]
        field.tap()
        field.typeText(invite)
        app.buttons["feed"].tap()
        waitForTitle("$ join", 10)
        type(digits)
        finishExchange()
    }

    /// A new device becomes a mailbox only (spec 6.1): its code comes up
    /// once it can be scanned, and a wipe ends the mode. With `SC_OWNER`,
    /// it waits in between for an owner to pair.
    /// 新しい端末を、預かり専用にする。QR は、読めるようになってから出る。全消去で、モードを
    /// やめる。`SC_OWNER` があるときは、その間に、持ち主が組になるのを待つ。
    func testKeeperMode() {
        // A run that stopped half-way may have left the mailbox behind: it
        // starts again by itself.
        // 途中で止まった前回の実行が、預かり役を残していることがある。その場合は、自動で動き出す。
        if app.buttons["保管専用化"].waitForExistence(timeout: 10) {
            app.buttons["保管専用化"].tap()
            app.buttons["> 直接接続"].tap()
        }
        waitForTitle("$ mailbox serve", Self.torWait)
        let code = app.staticTexts["test-keeper-code"]
        let ready = NSPredicate(format: "label BEGINSWITH 'SCMB1:'")
        expectation(for: ready, evaluatedWith: code)
        waitForExpectations(timeout: Self.torWait)
        print("sc-test: keeper \(code.label)")

        // With `SC_OWNER` set, another device scans the code.
        // `SC_OWNER` があるときは、別の端末が QR を読む。
        if ProcessInfo.processInfo.environment["SC_OWNER"] != nil {
            XCTAssertTrue(app.staticTexts["所有者端末ーペアリング済"].waitForExistence(timeout: Self.torWait), "no owner")
            XCTAssertTrue(app.staticTexts["オニオンサービス接続確認済"].waitForExistence(timeout: Self.torWait), "not reached")
            report("kept")
        }

        app.buttons["全消去"].tap()
        waitForTitle("$ mailbox wipe", 5)
        app.buttons["全消去"].tap()
        XCTAssertTrue(app.buttons["保管専用化"].waitForExistence(timeout: 20))
    }

    /// Registers at the public mailbox `SC_ONION` (spec 6.5.2), then gives it
    /// up again.
    /// 公開の預かり役 `SC_ONION` に登録し、その後、解除する。
    func testPublicMailbox() {
        guard let onion = ProcessInfo.processInfo.environment["SC_ONION"] else {
            XCTFail("SC_ONION is not set")
            return
        }

        openContacts()
        app.buttons["保管役"].tap()
        app.buttons["公開追加"].tap()
        // A mistyped address is caught before anything connects. 打ち間違えたアドレスは、接続の前に断る。
        app.buttons["登録"].tap()
        XCTAssertEqual(app.staticTexts["notice"].label, ".onion アドレス形式不正")

        UIPasteboard.general.string = onion
        app.buttons["entry"].tap()
        app.buttons["kb paste"].tap()
        app.buttons["kb close"].tap()
        let started = Date()
        app.buttons["登録"].tap()
        report("joining")
        waitForTitle("$ mailbox", Self.torWait)
        print("sc-test: registered at the public mailbox after \(Int(Date().timeIntervalSince(started))) s")
        XCTAssertTrue(app.buttons["公開保管役"].exists)

        app.buttons["公開保管役"].tap()
        app.buttons["解除"].tap()
        waitForTitle("$ mailbox", Self.torWait)
        XCTAssertFalse(app.buttons["公開保管役"].exists)
        print("sc-test: gave the public mailbox up")
    }

    /// The whole path through one of the operator's public mailboxes (spec
    /// 6.5.6), on a device that holds one contact: registers at the listed
    /// mailbox `SC_ONION`, lets the contact learn it, closes the app, and
    /// after `SC_AWAY_SECS` collects what was left. Then answers; the script
    /// keeps the contact's device closed by then.
    /// 運営者の公開の預かり役 1 台を通す経路の全体。連絡先を 1 件持つ端末で行う。一覧にある
    /// `SC_ONION` に登録し、連絡先に知らせ、アプリを終了する。`SC_AWAY_SECS` の後に、預かって
    /// あったものを受け取る。その後、返事を送る。その時、相手の端末はスクリプトが閉じている。
    func testPublicCollect() {
        guard let onion = ProcessInfo.processInfo.environment["SC_ONION"] else {
            XCTFail("SC_ONION is not set")
            return
        }

        unlock()
        app.buttons["保管役"].tap()
        app.buttons["公開追加"].tap()
        let listed = app.buttons["> " + String(onion.prefix(16)) + "…"]
        XCTAssertTrue(listed.waitForExistence(timeout: Self.torWait), "not in the operator's list")
        listed.tap()
        let started = Date()
        app.buttons["登録"].tap()
        // The screen of the wait has the list's title: the row tells them apart.
        // 待ちの画面は、一覧と同じ題を持つ。行の有無で見分ける。
        XCTAssertTrue(app.buttons["公開保管役"].waitForExistence(timeout: Self.torWait), "not registered")
        print("sc-test: public registered after \(Int(Date().timeIntervalSince(started))) s")
        app.buttons["復帰"].tap()

        // The contact learns the mailbox over the direct link.
        // 連絡先は、直接の接続で預かり役を知る。
        app.buttons["contact \(Self.contactName)"].tap()
        Thread.sleep(forTimeInterval: Self.learnTime)
        print("sc-test: public ready")
        app.terminate()
        Thread.sleep(forTimeInterval: Self.awayTime)

        app.launch()
        unlock()
        let back = Date()
        app.buttons["contact \(Self.contactName)"].tap()
        XCTAssertTrue(app.staticTexts[Self.incoming].waitForExistence(timeout: Self.torWait), "nothing collected")
        print("sc-test: public collected \(Int(Date().timeIntervalSince(back))) s after unlocking")

        typeOnPad(Self.outgoing)
        app.buttons["送信"].tap()
        let handed = app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH '送出済'"))
        XCTAssertTrue(handed.firstMatch.waitForExistence(timeout: Self.torWait), "answer not deposited")
        print("sc-test: public answered")
    }

    /// Sends `SC_OUTGOING` to the only contact and waits until it is handed
    /// on: to a mailbox when the script keeps the contact's device closed.
    /// `SC_OUTGOING` を唯一の連絡先へ送り、引き渡されるまで待つ。相手の端末をスクリプトが
    /// 閉じていれば、渡る先は預かり役。
    func testSendText() {
        unlock()
        app.buttons["contact \(Self.contactName)"].tap()
        // The earlier lines come a moment after the screen: counted once they are there.
        // 前の行は、画面より少し遅れて出る。出そろってから数える。
        Thread.sleep(forTimeInterval: Self.settleTime)
        let handed = app.staticTexts.matching(
            NSPredicate(format: "label BEGINSWITH '送出済' OR label BEGINSWITH '到達' OR label BEGINSWITH '既読'"))
        let before = handed.count
        typeOnPad(Self.outgoing)
        let started = Date()
        app.buttons["送信"].tap()
        let deadline = Date().addingTimeInterval(Self.torWait)
        while handed.count <= before, Date() < deadline {
            Thread.sleep(forTimeInterval: 1)
        }
        XCTAssertGreaterThan(handed.count, before, "not handed on")
        print("sc-test: text handed on after \(Int(Date().timeIntervalSince(started))) s")

        // With `SC_STAY_SECS` the chat stays open, so the other device's
        // messages can be timed as they come.
        // `SC_STAY_SECS` があるときは、トークを開いたままにする。相手のメッセージが届く時刻を測るため。
        if let stay = ProcessInfo.processInfo.environment["SC_STAY_SECS"].flatMap(Double.init) {
            Thread.sleep(forTimeInterval: stay)
        }
    }

    /// Gives up every public mailbox, so that a test leaves nothing on the
    /// operator's servers.
    /// 公開の預かり役を全て解除する。試験が、運営者のサーバーに何も残さないようにする。
    func testDropPublic() {
        unlock()
        app.buttons["保管役"].tap()
        let rows = app.buttons.matching(identifier: "公開保管役")
        var dropped = 0
        while rows.firstMatch.waitForExistence(timeout: 5) {
            let before = rows.count
            rows.firstMatch.tap()
            app.buttons["解除"].tap()
            // The screen of the wait holds no row: counted when the list is back.
            // 待ちの画面には行がない。一覧に戻ってから数える。
            waitForTitle("$ mailbox", Self.torWait)
            let deadline = Date().addingTimeInterval(Self.torWait)
            while !app.buttons["公開追加"].exists, Date() < deadline {
                Thread.sleep(forTimeInterval: 1)
            }
            XCTAssertLessThan(rows.count, before, "not given up")
            dropped += 1
        }
        print("sc-test: gave up \(dropped) public mailbox(es)")
    }

    /// The switch to local mode and back: each locks the app, and local
    /// mode shows on every screen (spec 18.1).
    /// ローカルモードへの切り替えと、戻す操作。どちらもアプリを施錠する。ローカルモードは、
    /// どの画面にも表示される。
    func testModeSwitch() {
        openContacts()
        goLocal()
        app.buttons["中継"].tap()
        waitForTitle("$ relay status", 5)
        XCTAssertTrue(app.staticTexts["[保管]"].exists)
        app.buttons["復帰"].tap()
        // What needs Tor is not offered. Tor が要るものは、出さない。
        app.buttons["追加"].tap()
        XCTAssertFalse(app.buttons["> 遠隔 · 招待作成"].exists)
        app.buttons["復帰"].tap()

        app.buttons["モード"].tap()
        app.buttons["切替"].tap()
        unlock()
        XCTAssertFalse(localShown())
        XCTAssertTrue(app.buttons["保管役"].exists)
    }

    /// Local mode with a device nearby (spec 18): waits for its text over
    /// Bluetooth and answers it. The contact is registered already.
    /// 近くの端末とのローカルモード。Bluetooth で相手の文字を待ち、返事を送る。連絡先は登録済み。
    func testLocalTalk() {
        unlock()
        goLocal()
        print("sc-test: local ready")

        app.buttons["contact \(Self.contactName)"].tap()
        XCTAssertTrue(app.staticTexts[Self.incoming].waitForExistence(timeout: Self.meshWait), "nothing came")
        print("sc-test: local received at \(Int(Date().timeIntervalSince1970))")

        // Counted, not just found: a text of an earlier round shows the same mark.
        // 数で確かめる。前の回の文字にも、同じ印が出ている。
        let taken = app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH '到達' OR label BEGINSWITH '既読'"))
        let before = taken.count
        typeOnPad(Self.outgoing)
        app.buttons["送信"].tap()
        let deadline = Date().addingTimeInterval(Self.meshWait)
        while taken.count <= before, Date() < deadline {
            Thread.sleep(forTimeInterval: 1)
        }
        XCTAssertGreaterThan(taken.count, before, "not delivered")
        print("sc-test: local delivered at \(Int(Date().timeIntervalSince1970))")
    }

    private func goLocal() {
        app.buttons["モード"].tap()
        app.buttons["切替"].tap()
        waitForTitle("$ unlock", 10)
        // The radio starts with the mode: the system asks about Bluetooth
        // now, over the keypad.
        // 無線はモードと同時に始まる。OS は、数字キーの上に重ねて、Bluetooth について尋ねる。
        answerSystem()
        answerSystem()
        type(Self.passcode)
        waitForTitle("$ contacts", 30)
        XCTAssertTrue(localShown(), "local mode is not shown")
    }

    private func localShown() -> Bool {
        app.descendants(matching: .any).matching(identifier: "local").firstMatch.exists
    }

    /// Kana typed on the app's own keys becomes kanji; Latin letters and
    /// signs go in as they are.
    /// アプリ内のキーで打ったかなが、漢字になる。英字と記号は、そのまま入る。
    func testKeyboardConverts() {
        openContacts()
        app.buttons["一斉"].tap()
        let entry = app.buttons["entry"]
        entry.tap()
        "kyouhaiitenkidesune".forEach { app.buttons["kb \($0)"].tap() }
        XCTAssertEqual(entry.value as? String, "きょうはいいてんきですね")
        XCTAssertEqual(app.buttons["candidate 0"].label, "今日はいい天気ですね")

        app.buttons["candidate 0"].tap()
        typeOnPad("ok-1")
        XCTAssertEqual(entry.value as? String, "今日はいい天気ですねok-1")
        app.buttons["kb delete"].tap()
        XCTAssertEqual(entry.value as? String, "今日はいい天気ですねok-")
        // No OS keyboard is on screen. OS のキーボードは出ていない。
        XCTAssertEqual(app.keyboards.count, 0)

        app.buttons["中止"].tap()
    }

    /// Types on the app's own keyboard: letters on the Latin keys, the rest
    /// on the sign keys.
    /// アプリ内のキーボードで入力する。英字は英字のキー、それ以外は記号のキーで入れる。
    private func typeOnPad(_ text: String) {
        if !app.buttons["kb commit"].exists {
            app.buttons["entry"].tap()
        }
        for character in text {
            let key = app.buttons["kb \(character)"]
            if character.isLetter, app.buttons["kb to-latin"].exists {
                app.buttons["kb to-latin"].tap()
            }
            if !key.exists {
                app.buttons[character.isLetter ? "kb to-letters" : "kb to-signs"].tap()
            }
            key.tap()
        }
    }

    /// Makes an invitation and waits for the other device to answer it.
    /// 招待を作り、相手の端末が応じるのを待つ。
    func testInviteWait() {
        openContacts()
        inviteAndWait()
    }

    private func inviteAndWait() {
        app.buttons["追加"].tap()
        app.buttons["> 遠隔 · 招待作成"].tap()
        waitForTitle("$ invite new", 10)
        report("invite")
        app.buttons["待受"].tap()
        finishExchange()
    }

    /// Shows a QR code; the other device reads it and Bluetooth does the rest.
    /// QR を見せる。相手の端末が読み、続きは Bluetooth が運ぶ。
    func testQrShow() {
        openContacts()
        app.buttons["追加"].tap()
        app.buttons["> 対面 · QR"].tap()
        app.buttons["> QR 表示"].tap()
        answerSystem()
        waitForTitle("$ kx --qr --ble", 20)
        report("qr")
        finishExchange()
    }

    /// Reads the QR code another device shows; Bluetooth does the rest.
    /// 相手の端末が見せる QR を読む。続きは Bluetooth が運ぶ。
    func testQrRead() {
        guard let codes = ProcessInfo.processInfo.environment["SC_CODES"] else {
            XCTFail("SC_CODES is not set")
            return
        }

        openContacts()
        app.buttons["追加"].tap()
        app.buttons["> 対面 · QR"].tap()
        app.buttons["> QR 読取"].tap()
        passReason()
        answerSystem()
        waitForTitle("$ scan", 20)
        let field = app.textFields["test-scan"]
        field.tap()
        field.typeText(codes)
        app.buttons["feed"].tap()
        answerSystem()
        finishExchange()
    }

    /// A mailbox code shown to the reader for a contact is refused: a swapped
    /// code must not pair a stranger's mailbox.
    /// 連絡先用の読み取りに預かり役の QR を見せても、組にしない（すり替え対策）。
    func testScanRefusesOtherKind() {
        openContacts()
        app.buttons["追加"].tap()
        app.buttons["> 対面 · QR"].tap()
        app.buttons["> QR 読取"].tap()
        passReason()
        answerSystem()
        waitForTitle("$ scan", 20)
        let field = app.textFields["test-scan"]
        field.tap()
        field.typeText("SCMB1:AAAA")
        app.buttons["feed"].tap()

        expectNotice("QR 種別不一致")
        waitForTitle("$ scan", 5)
    }

    /// The exchange by QR codes alone, as far as one device goes: the first
    /// codes are on show and the reader opens.
    /// QR だけの交換を、1 台でできるところまで進める。最初の QR が表示され、読み取りの画面が開く。
    func testQrAloneStarts() {
        openContacts()
        app.buttons["追加"].tap()
        app.buttons["> 対面 · QR"].tap()
        app.buttons["> QR 単独表示"].tap()
        waitForTitle("$ kx --qr", 10)
        let codes = app.staticTexts["test-codes"].label.split(separator: " ")
        XCTAssertEqual(codes.count, 5)
        XCTAssertTrue(codes.allSatisfy { $0.hasPrefix("SC1Q") })

        app.buttons["相手 QR 読取"].tap()
        passReason()
        answerSystem()
        waitForTitle("$ scan", 20)
        app.buttons["中止"].tap()
        waitForTitle("$ contacts", 10)
    }

    /// Changes the passcode, locks, and unlocks with the new one; then back.
    /// パスコードを変え、施錠し、新しいパスコードで解錠する。その後、元に戻す。
    func testPasscodeChange() {
        let other = "24682468"
        openContacts()
        change(from: Self.passcode, to: other)

        XCUIDevice.shared.press(.home)
        app.activate()
        waitForTitle("$ unlock", 10)
        type(Self.passcode)
        XCTAssertTrue(app.staticTexts["notice"].waitForExistence(timeout: 30), "old passcode was not refused")
        type(other)
        waitForTitle("$ contacts", Self.torWait)

        change(from: other, to: Self.passcode)
    }

    /// A wrong current passcode in the open app counts as at the lock
    /// screen; after five, the next attempt has to wait a minute.
    /// 開いているアプリでの現在のパスコードの誤りは、施錠の画面と同じに数える。5 回の後は、
    /// 次の試行が 1 分待たされる。
    func testWrongPasscodeWaits() {
        openContacts()
        app.buttons["設定"].tap()
        for left in [9, 8, 7, 6, 5] {
            tryChange(from: "00000000")
            expectNotice("パスコード不一致。残 \(left)")
        }

        tryChange(from: Self.passcode)
        expectNotice("試行不可。残 0:")
        app.buttons["パスコード変更"].tap()
        waitForTitle("$ passcode", 10)
        let waiting = app.staticTexts.matching(NSPredicate(format: "identifier BEGINSWITH '試行不可。残 0:'"))
        XCTAssertTrue(waiting.firstMatch.waitForExistence(timeout: 5), "the wait is not shown")
        app.buttons["前頁"].tap()

        // The wait over, the right passcode opens and clears the count.
        // 待ち時間の後は、正しいパスコードで開き、回数が消える。
        Thread.sleep(forTimeInterval: 61)
        XCUIDevice.shared.press(.home)
        app.activate()
        unlock()
        app.buttons["設定"].tap()
        tryChange(from: "00000000")
        expectNotice("パスコード不一致。残 9")
    }

    private func tryChange(from current: String) {
        let other = "24682468"
        app.buttons["パスコード変更"].tap()
        waitForTitle("$ passcode", 10)
        type(current)
        type(other)
        type(other)
        tapKey("確定")
        waitForTitle("$ config", 60)
    }

    private func expectNotice(_ start: String) {
        let found = app.staticTexts.matching(identifier: "notice").matching(NSPredicate(format: "label BEGINSWITH %@", start))

        XCTAssertTrue(found.firstMatch.waitForExistence(timeout: 10), "no notice \(start)")
    }

    private func change(from current: String, to new: String) {
        app.buttons["設定"].tap()
        // On a small screen the row is at the fold, under the prompt line.
        // 小さい画面では、この行は画面の下端にあり、プロンプトの行に隠れる。
        let centre = CGVector(dx: 0.5, dy: 0.5)
        let lower = app.buttons["bridge"].coordinate(withNormalizedOffset: centre)
        lower.press(forDuration: 0.1, thenDragTo: app.buttons["モード"].coordinate(withNormalizedOffset: centre))
        app.buttons["パスコード変更"].tap()
        waitForTitle("$ passcode", 10)
        type(current)
        type(new)
        type(new)
        tapKey("確定")
        waitForTitle("$ config", 60)
        app.buttons["復帰"].tap()
        waitForTitle("$ contacts", 10)
    }

    /// Keeps a picture of every help page, to look at after the wording changed.
    /// ヘルプの全ページの写しを残す。文言を変えた後に、目で確かめるため。
    func testHelpPages() {
        openContacts()
        app.buttons["help"].tap()
        (0...Self.helpTextPages).forEach { _ in
            let shot = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
            shot.lifetime = .keepAlways
            add(shot)
            app.buttons["次頁"].tap()
        }
    }

    /// The licence texts are shipped, and open from the last help page.
    /// ライセンス文は同梱されていて、ヘルプの最後のページから開ける。
    func testLicenses() {
        openContacts()
        app.buttons["help"].tap()
        (1...Self.helpTextPages).forEach { _ in app.buttons["次頁"].tap() }
        app.buttons["全文"].tap()
        waitForTitle("$ licenses", 10)

        app.buttons["SINSYO"].tap()
        waitForTitle("$ license 1", 10)
        let heading = app.staticTexts.matching(NSPredicate(format: "label CONTAINS %@", "GNU GENERAL PUBLIC LICENSE"))
        XCTAssertTrue(heading.firstMatch.waitForExistence(timeout: 10), "no licence text")

        app.buttons["前頁"].tap()
        waitForTitle("$ licenses", 10)
    }

    func testWipe() {
        openContacts()
        wipe()
        waitForTitle("$ setup", 10)
    }

    /// A device without a passcode is told so on the first set-up screen
    /// (spec 7.1); one with a passcode is not. `SC_LOCKLESS=1` says the
    /// device under test has none.
    /// パスコードのない端末は、初回設定の最初の画面で知らされる。ある端末には出ない。
    /// 試験する端末にパスコードがないときは、`SC_LOCKLESS=1` を付ける。
    func testScreenLockNotice() {
        waitForTitle("$ setup", 10)
        let lockless = ProcessInfo.processInfo.environment["SC_LOCKLESS"] == "1"
        let notice = app.staticTexts["端末画面ロック未設定。押収時ー鍵保護低下"]

        XCTAssertEqual(notice.exists, lockless)
    }

    /// Once set up, the keys are made: the route screen opened from the
    /// settings says nothing about the screen lock (decision D301).
    /// 設定後は鍵ができている。設定から開く接続方法の画面は、画面ロックに触れない。
    func testNoScreenLockNoticeLater() {
        openContacts()
        app.buttons["設定"].tap()
        app.buttons["bridge"].tap()
        waitForTitle("$ tor route", 10)

        XCTAssertFalse(app.staticTexts["端末画面ロック未設定。押収時ー鍵保護低下"].exists)
    }

    // MARK: bridges (spec 9)

    /// First-run setup through Snowflake, which runs inside the app.
    /// アプリの中で動く Snowflake を通して、初回設定を行う。
    func testSnowflakeSetup() {
        startFresh()
        app.buttons["> Snowflake 経由"].tap()
        setPasscode("snowflake")
        expectRoute("Snowflake")
    }

    /// First-run setup through an obfs4 bridge; `SC_BRIDGE` holds its line.
    /// obfs4 のブリッジを通して、初回設定を行う。`SC_BRIDGE` にブリッジの行を渡す。
    func testObfs4Setup() {
        guard let bridge = ProcessInfo.processInfo.environment["SC_BRIDGE"] else {
            XCTFail("SC_BRIDGE is not set")
            return
        }

        startFresh()
        app.buttons["> obfs4 ブリッジ経由"].tap()
        waitForTitle("$ setup bridges", 10)
        // The field takes no OS keyboard: the line is pasted. 入力欄は OS のキーボードを使わない。行は貼り付ける。
        UIPasteboard.general.string = bridge
        app.buttons["entry"].tap()
        app.buttons["kb paste"].tap()
        app.buttons["kb close"].tap()
        app.buttons["次頁"].tap()
        setPasscode("obfs4")
        expectRoute("obfs4")
    }

    /// A line that is no bridge is refused where it is typed.
    /// ブリッジではない行は、入力した画面で断る。
    func testBadBridgeIsRefused() {
        startFresh()
        app.buttons["> obfs4 ブリッジ経由"].tap()
        waitForTitle("$ setup bridges", 10)
        // The field takes no OS keyboard: the line is pasted. 入力欄は OS のキーボードを使わない。行は貼り付ける。
        UIPasteboard.general.string = "meek_lite 192.0.2.20:80"
        app.buttons["entry"].tap()
        app.buttons["kb paste"].tap()
        app.buttons["kb close"].tap()
        app.buttons["次頁"].tap()

        let refused = app.staticTexts.matching(identifier: "notice").matching(NSPredicate(format: "label == '入力不正'"))
        XCTAssertTrue(refused.firstMatch.waitForExistence(timeout: 10), "bad line was not refused")
        waitForTitle("$ setup bridges", 2)
    }

    /// From the settings: direct, then Snowflake, then lock and unlock.
    /// 設定から、直接を Snowflake に変える。その後、施錠して解錠する。
    func testRerouteToSnowflake() {
        openContacts()
        expectRoute("直接")

        app.buttons["設定"].tap()
        app.buttons["bridge"].tap()
        app.buttons["> Snowflake 経由"].tap()
        timedUnlock("rerouted to snowflake")
        expectRoute("Snowflake")

        XCUIDevice.shared.press(.home)
        app.activate()
        timedUnlock("relocked with snowflake")
    }

    /// With Snowflake in use: half a minute in the background, then unlock.
    /// Snowflake を使っている状態で、30 秒裏に回してから解錠する。
    func testSnowflakeSurvivesBackground() {
        openAnyRoute()
        expectRoute("Snowflake")

        XCUIDevice.shared.press(.home)
        Thread.sleep(forTimeInterval: Self.awayTime)
        app.activate()
        timedUnlock("back after \(Int(Self.awayTime)) s")
        expectRoute("Snowflake")
    }

    /// After half a minute in the background, Snowflake still carries an
    /// exchange: makes an invitation and waits for the other device.
    /// 30 秒裏に回した後も、Snowflake で交換が通る。招待を作り、相手の端末が応じるのを待つ。
    func testSnowflakeInviteAfterAway() {
        openAnyRoute()
        expectRoute("Snowflake")

        XCUIDevice.shared.press(.home)
        Thread.sleep(forTimeInterval: Self.awayTime)
        app.activate()
        timedUnlock("back after \(Int(Self.awayTime)) s")
        inviteAndWait()
    }

    /// The switch for the detour shows only with the direct way, and holds.
    /// 切り替えの設定は、直接のときだけ出る。選んだ値が残る。
    func testFallbackSetting() {
        openContacts()
        app.buttons["設定"].tap()
        XCTAssertTrue(app.buttons["直接接続不可時 Snowflake 切替"].waitForExistence(timeout: 10), "no fallback setting")
        let offNote = app.staticTexts["Tor 遮断環境: 接続不可"]
        XCTAssertFalse(offNote.exists)

        // The row opens its choices. 行を押すと、選択肢が開く。
        app.buttons["直接接続不可時 Snowflake 切替"].tap()
        app.buttons[" [off] "].tap()
        XCTAssertTrue(offNote.waitForExistence(timeout: 10), "fallback was not turned off")
        app.buttons[" [on] "].tap()
        XCTAssertTrue(offNote.waitForNonExistence(timeout: 10), "fallback was not turned on")
        app.buttons["復帰"].tap()
    }

    /// Brings the app to the first-run screen. 初回の画面まで戻す。
    private func startFresh() {
        if app.buttons["> 直接接続"].waitForExistence(timeout: 10) {
            return
        }

        unlock()
        wipe()
        waitForTitle("$ setup", 10)
    }

    /// Types the passcode twice (no panic PIN) and waits for Tor.
    /// パスコードを入力し（パニック削除 PIN なし）、Tor を待つ。
    private func setPasscode(_ name: String) {
        setPasscodeTwice()
        let started = Date()
        waitForTitle("$ contacts", Self.torWait)
        print("sc-test: set up through \(name) in \(Int(Date().timeIntervalSince(started))) s")
    }

    private func timedUnlock(_ name: String) {
        waitForTitle("$ unlock", 60)
        let started = Date()
        type(Self.passcode)
        waitForTitle("$ contacts", Self.torWait)
        print("sc-test: \(name), unlocked in \(Int(Date().timeIntervalSince(started))) s")
    }

    /// Checks the stored way to Tor on the settings screen. 設定の画面で、保存したつなぎ方を確かめる。
    private func expectRoute(_ name: String) {
        app.buttons["設定"].tap()
        let row = app.buttons["bridge"]
        XCTAssertTrue(row.waitForExistence(timeout: 10) && row.label.contains(name), "route is not \(name)")
        app.buttons["復帰"].tap()
        waitForTitle("$ contacts", 10)
    }

    /// Brings the app to the contact list; sets up through Snowflake if new.
    /// 連絡先の一覧まで進める。初回なら、Snowflake で設定する。
    private func openAnyRoute() {
        if app.buttons["> Snowflake 経由"].waitForExistence(timeout: 10) {
            app.buttons["> Snowflake 経由"].tap()
            setPasscode("snowflake")
            return
        }

        unlock()
    }

    private func finishExchange() {
        waitForTitle("$ kx --verify", 120)
        report("verify")
        // A remote exchange has no "same" key. 遠隔の登録には「一致」のキーがない。
        let same = app.buttons["一致"]
        (same.exists ? same : app.buttons["続行"]).tap()
        // No name: the contact is stored under the default one.
        // 名前は付けない。既定の名前で登録される。
        app.buttons["省略"].tap()
        waitForTitle("$ contacts", 20)
        print("sc-test: registered")
    }

    /// Brings the app to the contact list, setting it up if it is new.
    /// 連絡先の一覧まで進める。初回なら設定する。
    private func openContacts() {
        if app.buttons["> 直接接続"].waitForExistence(timeout: 10) {
            app.buttons["> 直接接続"].tap()
            setPasscodeTwice()
            waitForTitle("$ contacts", Self.torWait)
            return
        }

        unlock()
    }

    // The app says why before the system asks, once per permission.
    // OS が尋ねる前に、アプリが用途を示す。権限ごとに 1 回。
    private func passReason() {
        let next = app.buttons["続行"]
        if !next.waitForExistence(timeout: 2) {
            return
        }

        next.tap()
    }

    // The system asks once, in the system's language.
    // OS が 1 回だけ、OS の言語で尋ねる。
    private func answerSystem() {
        let alert = XCUIApplication(bundleIdentifier: "com.apple.springboard").alerts.firstMatch
        if !alert.waitForExistence(timeout: 3) {
            return
        }

        Self.answer(alert)
    }

    // Bluetooth is needed for the exchange. The local network is not: Snowflake
    // must work for a user who refuses it.
    // Bluetooth は鍵交換に要る。ローカルネットワークは要らない。断った利用者でも、
    // Snowflake が使えなければならない。
    private static func answer(_ alert: XCUIElement) {
        let aboutLocalNetwork = NSPredicate(format: "label CONTAINS[c] 'local network' OR label CONTAINS 'ローカルネットワーク'")
        let refused = alert.staticTexts.matching(aboutLocalNetwork).firstMatch.exists
        let labels = refused ? ["Don’t Allow", "許可しない"] : ["許可", "Allow", "OK"]

        for label in labels where alert.buttons[label].firstMatch.exists {
            alert.buttons[label].firstMatch.tap()
            return
        }
    }

    /// Prints what the screen shows, for the script driving the other device.
    /// 画面の表示を出力する。相手の端末を動かすスクリプトが読む。
    private func report(_ name: String) {
        let lines = app.staticTexts.allElementsBoundByIndex.map(\.label).filter { !$0.isEmpty }

        print("sc-test: \(name) \(lines.joined(separator: "|"))")
    }

    private func unlock() {
        waitForTitle("$ unlock", 10)
        type(Self.passcode)
        waitForTitle("$ contacts", Self.torWait)
    }

    /// The passcode, typed twice, and no panic PIN. パスコードを 2 回入力し、パニック削除 PIN は付けない。
    private func setPasscodeTwice() {
        type(Self.passcode)
        type(Self.passcode)
        tapKey("確定")
    }

    private func wipe() {
        app.buttons["設定"].tap()
        app.buttons["全データ消去"].tap()
        // The confirming press counts only after a pause. 確定の押下は、間を置いてからだけ数える。
        Thread.sleep(forTimeInterval: 1.5)
        app.buttons["全消去実行（復元不可）"].tap()
    }

    private func type(_ digits: String) {
        digits.forEach { tapKey(String($0)) }
        tapKey("確定")
    }

    private func tapKey(_ label: String) {
        app.buttons["key \(label)"].tap()
    }

    private func waitForTitle(_ title: String, _ timeout: TimeInterval) {
        let found = app.staticTexts.matching(identifier: "title").matching(NSPredicate(format: "label == %@", title))

        if found.firstMatch.waitForExistence(timeout: timeout) {
            return
        }
        // What is there instead tells why: its lines here, a picture in the result bundle.
        // 代わりに出ている画面が、理由を示す。行はここに、写しは結果のバンドルに残す。
        report("stuck")
        let shot = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
        shot.lifetime = .keepAlways
        add(shot)
        XCTFail("no screen \(title)")
    }
}
