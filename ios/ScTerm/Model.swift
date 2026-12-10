import CoreBluetooth
import Foundation
import LocalAuthentication

// Hands the core's changes to the model without the core owning it.
// 共通部品の知らせをモデルに渡す。共通部品にモデルを持たせない。
private final class Forwarder: ChangeListener, @unchecked Sendable {
    weak var model: Model?

    // Return to the core at once and do the work on the main thread.
    // 共通部品にはすぐ戻り、処理はメインスレッドで行う。
    func onChange(change: Change, contact: Int64) {
        DispatchQueue.main.async { [weak model] in model?.applyChange(change, contact) }
    }
}

/// Screen state and the calls into the shared core. State lives on the main
/// thread; core calls that touch the network run on a background queue.
/// 画面の状態と、共通部品の呼び出し。状態はメインスレッドで持ち、ネットワークを使う
/// 呼び出しは裏のキューで行う。
final class Model: ObservableObject, KxEvents, MeshCore {
    private let core: ScTerm.App
    private var mesh: Mesh?
    private let watch = NetWatch()
    private var peripheral: KxPeripheral?
    private var central: KxCentral?
    private var firstMessage: Data?
    private var heldMessages: [Data] = []
    private var kxStarted = false
    private var kxWatch: DispatchWorkItem?
    /// What runs once the reason on show is read. 表示中の理由を読んだあとに実行すること。
    private var afterReason: (() -> Void)?

    // The passcode, kept only while Tor is connecting after an unlock, so the
    // way to Tor can be changed without typing it again.
    // 解錠後、Tor に接続している間だけ持つパスコード。打ち直さずに、つなぎ方を変えるため。
    private var typed: String?

    // Counts the locks: tells work that began before a lock from the present.
    // 施錠の回数。施錠の前に始めた処理を、今の処理と区別する。
    private var session = 0

    @Published private(set) var screen: Screen = .busy("")
    @Published private(set) var notice = ""
    /// The device has no passcode: the keys are then usable by whoever
    /// holds it (spec 7.1). Shown once, at first-run set-up.
    /// 端末にパスコードがない。鍵を、端末を手にした者が使える。初回設定で 1 回だけ知らせる。
    @Published private(set) var screenLockMissing = false
    /// The device's key store or storage failed at the last unlock. It fails the same way
    /// each time, so the lock screen offers the erase.
    /// 直前の解錠で、端末の鍵保管庫か保存が失敗した。毎回同じに失敗するので、施錠の画面に
    /// 全消去を出す。
    @Published private(set) var vaultBroken = false
    /// Tor or local mode. Tor か、ローカルモードか。
    @Published private(set) var mode = Mode.internet
    /// Devices of local mode in reach. 届く範囲にある、ローカルモードの端末の数。
    @Published private(set) var nearby = 0
    /// Why local mode's radio is down, if it is. ローカルモードの無線が動いていない理由。動いていれば `nil`。
    @Published private(set) var radioFault: BleFault?
    /// What local mode carries, for the relay screen. ローカルモードで運んでいるもの。中継の画面用。
    @Published private(set) var relay: LocalStatus?
    /// How far a registration at a public mailbox is, while one runs. 公開の預かり役への登録の進み具合。
    @Published private(set) var joinText = ""
    /// The mailbox this device keeps, in mailbox-only mode. 預かり専用のモードで、この端末が動かす預かり役。
    @Published private(set) var keeper: KeeperStatus?
    /// Bridge lines being typed on the set-up screen. 初回設定の画面で入力中のブリッジの行。
    @Published var bridgeDraft = ""
    @Published private(set) var contacts: [ContactRow] = []
    @Published private(set) var messages: [MessageRow] = []
    @Published private(set) var mailboxes: [OwnedMailbox] = []
    /// The operator's public mailboxes (spec 6.5.6). 運営者の公開の預かり役。
    @Published private(set) var officials: [OfficialEntry] = []
    @Published private(set) var officialsLoading = false
    @Published private(set) var kxDigits = ""
    @Published private(set) var kxPseudoId = ""
    @Published private(set) var kxPeers: [KxPeer] = []
    @Published private(set) var kxSas: [Int] = []
    /// Where the peer is: only side by side can the emoji be compared. 相手の居場所。絵記号を照合できるのは対面だけ。
    @Published private(set) var kxPeer = PeerPlace.inPerson
    @Published private(set) var wipeDays = Model.defaultWipeDays
    /// Longest random delay before a message leaves, in seconds; 0 sends at once. 送る前に置く時間差の上限（秒）。0 はすぐ送る。
    @Published private(set) var sendDelay = 0
    @Published private(set) var route = Route.direct
    /// True when the direct way got no answer and Snowflake is in use. 直接では応答がなく、Snowflake を使っているなら真。
    @Published private(set) var detoured = false
    /// How far the start of Tor has come; it does not wait. Tor の起動の進み具合。待たない。
    func torStatus() -> TorProgress {
        torProgress()
    }

    /// What the core is busy with, for the progress lines. 共通部品が今していること。進み具合の表示に使う。
    @Published private(set) var activity: ActivityRow?
    @Published private(set) var fallback = Fallback.snowflake
    /// True while an unlock waits for Tor: the way to Tor may be changed. 解錠が Tor を待っている間は真。
    @Published private(set) var connecting = false
    /// What "stop" ends on the wait on screen; `nil` when the wait has to run out.
    /// 待ちの画面の「中止」が打ち切るもの。打ち切れない待ちでは `nil`。
    @Published private(set) var stoppable: Stoppable?
    /// Counts the set-ups given up: each starts the set-up screen anew. 中止した初回設定の回数。中止のたびに、初回設定の画面を最初から作る。
    @Published private(set) var setupRound = 0
    @Published private(set) var reach = Reach.online
    /// Texts of the QR codes on show, in turn. 順に表示する QR の文字列。
    @Published private(set) var qrCodes: [String] = []
    @Published private(set) var qrNext = QrNext.readPeer
    /// Codes read of how many, while the camera collects a set. カメラが QR の組を集めている間の、読めた枚数。
    @Published private(set) var scanProgress = ""
    @Published private(set) var invites: [InviteRow] = []
    /// An invitation's text being typed or pasted. 入力中の招待の文字列。
    @Published var inviteDraft = ""
    @Published private(set) var enrolText = ""
    @Published private(set) var offers: [OfferRow] = []
    @Published private(set) var groups: [GroupRow] = []
    @Published private(set) var members: [MemberRow] = []
    @Published private(set) var receipts = ReceiptMode.returned
    /// The picture on show. 表示中の画像。
    @Published private(set) var picture: PictureRow?
    private var lastScanned = ""
    private var scanFor = ScanFor.exchange
    /// The wait the user ended, until its call returns. 利用者が打ち切った待ち。その呼び出しが戻るまで。
    private var gaveUp: Stoppable?
    /// The conversion dictionary; `nil` until it is loaded, or when it is missing. 変換の辞書。読み込むまで、または無いときは `nil`。
    @Published private(set) var dict: ImeDict?
    @Published private(set) var kanaKeys = KanaKeys.romaji
    @Published private(set) var look = Look.saved
    @Published private(set) var talkGround = TalkGround.saved
    @Published private(set) var keySound = KeySound.saved
    /// The voice messages are sent in; `nil` until the user has chosen. 音声を送る声。選ぶまでは `nil`。
    @Published private(set) var voicePreset: VoicePreset?
    /// True once the longest message is reached. 上限に達したら真。
    @Published private(set) var recordFull = false
    private var mic: Mic? {
        didSet { Sounds.recording = mic != nil }
    }
    private let speaker = Speaker()

    init() throws {
        var dir = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        // The sealed secrets open on this device only, but the store, the
        // envelopes and Tor's files would leave it in a backup.
        // 封じた秘密はこの端末でしか開けないが、保存、封筒、Tor のファイルは、バックアップで
        // 端末の外に出てしまう。
        var kept = URLResourceValues()
        kept.isExcludedFromBackup = true
        try dir.setResourceValues(kept)

        let forwarder = Forwarder()
        let helper = BridgeHelper.runner(runner: Bridges())
        core = try ScTerm.App(dir: dir.path, bridgeHelper: helper, keystore: IosKeystore(), listener: forwarder)
        forwarder.model = self
        watch.start { [weak self] reach in self?.reach = reach }
        loadDict()
    }

    private func loadDict() {
        guard let path = Bundle.main.path(forResource: "sc-ime", ofType: "bin") else {
            return
        }
        DispatchQueue.global().async {
            let loaded = try? ImeDict.open(path: path)
            DispatchQueue.main.async { self.dict = loaded }
        }
    }

    func start() {
        mode = core.mode()
        followMode()
        notice = ""
        vaultBroken = false
        screenLockMissing = !LAContext().canEvaluatePolicy(.deviceOwnerAuthentication, error: nil)
        #if SC_TEST
        // Test builds only: a test cannot drive the screen of a device that has a passcode.
        // 試験版だけ。パスコードのある端末では、試験から画面を操作できない。
        print("sc-test: screen lock missing \(screenLockMissing)")
        #endif
        switch core.phase() {
        case .fresh: screen = .setup
        case .locked: screen = .lock
        case .open:
            screen = .contacts
            refresh()
        case .keeper:
            screen = .keeper
            resumeKeeper()
        }
    }

    // MARK: mailbox-only mode (spec 6.1)

    /// Makes this device a mailbox and nothing else. この端末を、預かり専用にする。
    func startKeeper(_ route: Route) {
        let bridges = bridgesFor(route)
        busy(R.keeperStarting, back: .keeperSetup) {
            try self.core.keeperStart(bridges: bridges)
        } then: {
            self.bridgeDraft = ""
            self.keeperUp()
        }
        stoppable = .connection
    }

    // iOS stops the mailbox whenever the app leaves the screen: it starts
    // again when the app is back.
    // iOS では、アプリが画面を離れるたびに預かり役が止まる。アプリが戻ったら、動かし直す。
    private func resumeKeeper() {
        keeper = core.keeperStatus()
        if keeper?.running == true {
            return
        }
        busy(R.keeperStarting, back: .keeper) {
            try self.core.keeperStart(bridges: nil)
        } then: {
            self.keeperUp()
        }
        stoppable = .connection
    }

    private func keeperUp() {
        keeper = core.keeperStatus()
        screen = .keeper
    }

    func pollKeeper() {
        keeper = core.keeperStatus()
    }

    /// The app left the foreground: it runs only while open (spec 2). アプリは、開いている間だけ動く。
    func leave() {
        // A mailbox holds nothing to lock; it stops with the app (spec 6.1).
        // 預かり役には、施錠するものがない。アプリと一緒に止まる。
        if core.phase() == .keeper {
            core.keeperStop()
            return
        }
        cancelRecording(nil)
        speaker.stop()
        endExchange()
        typed = nil
        connecting = false
        core.stopConnecting()
        core.lock()
        session += 1
        forget()
        // The radio works only while the app is open (spec 18.3). 無線は、アプリを開いている間だけ動く。
        stopMesh()
    }

    /// Locks at once, as the 施錠 key asks. 施錠キーで、すぐに施錠する。
    func lockNow() {
        Sounds.chime(.lock)
        leave()
        start()
    }

    /// Drops what the screens showed. Nothing of the last session may show
    /// again without the passcode, whatever screen comes up.
    /// 画面に出していたものを捨てる。どの画面が出ても、前回の内容をパスコードなしで見せない。
    private func forget() {
        contacts = []
        groups = []
        members = []
        messages = []
        mailboxes = []
        officials = []
        invites = []
        offers = []
        picture = nil
        activity = nil
        inviteDraft = ""
        kxSas = []
    }

    // MARK: local mode (spec 18)

    /// Changes the mode. The app locks: the next unlock opens in the new
    /// mode. While Tor is being waited for, the passcode typed is used at
    /// once.
    /// モードを変える。アプリは施錠され、次の解錠から新しいモードで開く。Tor を待っている間
    /// なら、入力済みのパスコードで、すぐに開く。
    func changeMode(_ wanted: Mode) {
        let passcode = typed
        connecting = false
        // Ending the running Tor client takes a moment.
        // 動いている Tor のクライアントを終えるのに、少し時間がかかる。
        busy(R.working, work: { self.core.setMode(mode: wanted) }) {
            guard let passcode else {
                self.start()
                return
            }
            self.mode = wanted
            self.followMode()
            self.unlock(passcode)
        }
    }

    /// Starts or stops the radio to match the mode. モードに合わせて、無線を始める、または止める。
    private func followMode() {
        guard mode == .local else {
            stopMesh()
            return
        }
        if mesh == nil {
            let radio = Mesh(
                core: self, onNearby: { [weak self] count in self?.nearby = count },
                onFault: { [weak self] fault in self?.radioFault = fault }
            )
            radio.start()
            mesh = radio
        }
    }

    private func stopMesh() {
        mesh?.stop()
        mesh = nil
        nearby = 0
        radioFault = nil
    }

    func open(_ peer: String) -> LocalMeet? {
        core.localMeetOpen(peer: peer)
    }

    func packet(_ id: UInt64, _ packet: Data) -> LocalStep? {
        try? core.localMeetPacket(id: id, packet: packet)
    }

    func close(_ id: UInt64) {
        core.localMeetClose(id: id)
    }

    func showRelay() {
        relay = core.localStatus()
        go(.relay)
    }

    /// Every envelope held, for a file (spec 19). 持っている封筒の全て。ファイル用。
    func exportEnvelopes() -> Data? {
        try? core.localExport()
    }

    func importEnvelopes(_ bytes: Data) {
        quiet {
            let read = try core.localImport(bytes: bytes)
            relay = core.localStatus()
            notice = t("読込 {0} 通 · 重複 {1} · 新規 {2} · 自分宛 {3}。{4}", read.read, read.known, read.stored, read.ours, R.fileDelete)
        }
    }

    /// The longest voice message now, in seconds. 今送れる音声の上限（秒）。
    func voiceLimit() -> Int {
        Int(core.voiceLimit())
    }

    // MARK: public mailboxes (spec 6.5)

    /// Registers at a public mailbox. The mailbox asks for a calculation
    /// first, which takes tens of seconds.
    /// 公開の預かり役に登録する。預かり役は先に計算を求める。数十秒かかる。
    func addPublicMailbox(_ onion: String) {
        let address = onion.trimmingCharacters(in: .whitespacesAndNewlines)
        guard isOnionAddress(text: address) else {
            notice = R.notOnion
            return
        }
        joinText = R.publicConnecting
        busy(R.publicJoining, back: .publicAdd) {
            try self.core.addPublicMailbox(label: R.publicName, onion: address)
        } then: {
            // The stop key came after the solution had left: the core finished the registration.
            // 中止は、解を送った後だった。共通部品は、登録を最後まで行った。
            let stoppedLate = self.gaveUp == .join
            self.gaveUp = nil
            self.joinText = ""
            self.screen = .mailboxes
            self.refresh()
            if stoppedLate {
                self.notice = R.joinStoppedLate
            }
        }
        stoppable = .join
    }

    func removeMailbox(_ index: Int) {
        busy(R.mailboxRemoving, back: .mailboxes) {
            try self.core.removeMailbox(index: UInt32(index))
        } then: {
            self.screen = .mailboxes
            self.refresh()
        }
    }

    private func loadJoin() {
        guard let progress = (try? core.publicMailboxProgress()) ?? nil else {
            return
        }
        switch progress {
        case .connecting: joinText = R.publicConnecting
        case let .solving(tried, expected): joinText = t("{0} {1} / 平均 {2}", R.publicSolving, tried, expected)
        case .registering: joinText = R.publicRegistering
        }
    }

    func now() -> UInt64 {
        core.now()
    }

    /// Shows one line of feedback on the current screen. 今の画面に、1 行の知らせを出す。
    func say(_ text: String) {
        notice = text
    }

    func go(_ target: Screen) {
        notice = ""
        screen = target
        if target == .mailboxes || target == .settings || target == .contacts {
            refresh()
        }
        if target == .publicAdd {
            loadOfficials()
        }
    }

    /// True when the operator is closing this mailbox. 運営者が終了を予定している預かり役なら真。
    func isClosing(_ mailbox: OwnedMailbox) -> Bool {
        officials.contains { $0.isClosing && $0.onion == mailbox.onion }
    }

    /// Shows the list held, then asks the operator's mailboxes for a newer one.
    /// 持っている一覧を出してから、運営者の預かり役に新しい一覧を求める。
    private func loadOfficials() {
        officials = (try? core.officialMailboxes()) ?? []
        officialsLoading = true
        DispatchQueue.global().async {
            try? self.core.refreshOfficialMailboxes()
            let fresh = (try? self.core.officialMailboxes()) ?? []
            DispatchQueue.main.async {
                self.officials = fresh
                self.officialsLoading = false
            }
        }
    }

    // MARK: set-up and unlock

    func setUp(passcode: String, panicPin: String, route: Route) {
        let bridges = bridgesFor(route)
        let pin = panicPin.isEmpty ? nil : panicPin

        busy(R.connecting) {
            try self.core.create(passcode: passcode, panicPin: pin, wipeDays: UInt8(Self.defaultWipeDays), bridges: bridges)
        } then: {
            self.bridgeDraft = ""
            self.opened()
        }
        stoppable = .connection
    }

    /// Ends the wait on screen. A connection given up goes back to where it was asked for,
    /// and another way can be chosen; an exchange is dropped; a registration leaves nothing.
    /// 画面の待ちを打ち切る。接続をやめると、求めた画面に戻り、別のつなぎ方を選べる。交換は捨てる。
    /// 登録は、何も残さない。
    func stopWait() {
        let ended = stoppable
        stoppable = nil
        switch ended {
        case .connection:
            gaveUp = .connection
            core.stopConnecting()
        case .exchange: cancelExchange()
        case .join:
            gaveUp = .join
            core.stopPublicJoin()
        case nil: break
        }
    }

    func unlock(_ passcode: String) {
        typed = passcode
        connecting = true
        vaultBroken = false
        busy(R.connecting, back: .lock) {
            try self.core.unlock(passcode: passcode)
        } then: {
            self.typed = nil
            self.connecting = false
            Sounds.chime(.unlock)
            self.opened()
        }
    }

    // MARK: the way to Tor

    /// Stops waiting for Tor and offers another way. Tor を待つのをやめ、別のつなぎ方を選ばせる。
    func chooseRoute() {
        connecting = false
        notice = ""
        screen = .reroute
        core.stopConnecting()
    }

    /// Leaves the choice: connect as before, or return to the settings. 選ばずに戻る。
    func keepRoute() {
        guard let passcode = typed else {
            go(.settings)
            return
        }

        unlock(passcode)
    }

    /// Stores the chosen way. From the settings the app then locks, and the
    /// next unlock connects the new way.
    /// 選んだつなぎ方を保存する。設定から変えたときは施錠し、次の解錠から新しい方法でつなぐ。
    func reroute(_ chosen: Route) {
        let bridges = bridgesFor(chosen)
        if let passcode = typed {
            busy(R.connecting, back: .reroute) {
                try self.core.setRoute(passcode: passcode, bridges: bridges)
            } then: {
                self.bridgeDraft = ""
                self.unlock(passcode)
            }
            return
        }

        // Ending the running Tor client takes a moment.
        // 動いている Tor のクライアントを終えるのに、少し時間がかかる。
        busy(R.saving, back: .reroute) {
            try self.core.setRoute(passcode: nil, bridges: bridges)
        } then: {
            self.bridgeDraft = ""
            self.start()
            self.notice = R.routeSaved
        }
    }

    /// Why the bridge lines typed at the first set-up cannot be taken; `nil` when they can.
    /// Asked before the passcode steps, not after them.
    /// 初回設定で入力したブリッジの行を、受け付けられない理由。受け付けられるなら `nil`。
    /// パスコードの手順の後ではなく、前に確かめる。
    var bridgeDraftRefusal: String? {
        if bridgeDraft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            return R.nothingTyped
        }

        return core.bridgesOk(bridges: bridgeDraft) ? nil : R.invalid
    }

    private func bridgesFor(_ chosen: Route) -> String {
        switch chosen {
        case .direct: return ""
        case .snowflake: return snowflakeBridges()
        case .obfs4: return bridgeDraft
        }
    }

    func wipeNow() {
        // Stopping Tor and the engine takes a moment. Tor と窓口を止めるのに、少し時間がかかる。
        busy(R.working, work: { self.core.wipe() }) { self.erased() }
    }

    /// Everything is erased: the display settings go too, so the first-run
    /// screen looks as on a new install (spec 7.4).
    /// 全て消えた。表示の設定も消す。初回の画面は、入れたばかりのときと同じに見える。
    private func erased() {
        Look.forget()
        Term.look = .roomy
        look = .roomy
        TalkGround.forget()
        Term.talkGround = .shown
        talkGround = .shown
        KeySound.forget()
        Sounds.setting = .on
        keySound = .on
        start()
    }

    func changeWipeDays(_ days: Int) {
        quiet { try core.setWipeDays(days: UInt8(days)) }
    }

    func changeSendDelay(_ seconds: Int) {
        quiet { try core.setSendDelay(secs: UInt32(seconds)) }
    }

    func changeFallback(_ chosen: Fallback) {
        quiet { try core.setFallback(fallback: chosen) }
    }

    // MARK: key exchange

    /// Side A: show the passcode and wait to be found. A: パスコードを表示し、見つけられるのを待つ。
    func exchangeAsA() {
        quiet {
            let first = try core.kxStartA()
            let link = KxPeripheral(events: self)
            link.start()

            peripheral = link
            firstMessage = first.message
            kxStarted = true
            kxDigits = first.digits
            kxPseudoId = KxBle.pseudoId(link.advUuid)
            screen = .kxShow
        }
    }

    /// Side B: list nearby exchanges. B: 近くの交換を一覧にする。
    func exchangeAsB() {
        let link = KxCentral(events: self) { [weak self] peers in self?.kxPeers = peers }
        link.startScan()

        central = link
        kxPeers = []
        screen = .kxPick
    }

    func pick(_ peer: KxPeer) {
        kxPseudoId = peer.pseudoId
        central?.connect(peer)
        awaitPeer(R.connectingPeer)
    }

    // The other device may never answer: this wait can be ended.
    // 相手の端末は、応答しないこともある。この待ちは打ち切れる。
    private func awaitPeer(_ text: String) {
        stoppable = .exchange
        screen = .busy(text)
    }

    /// Side B typed the passcode: handle what arrived in the meantime. B がパスコードを入力した。
    func enterDigits(_ digits: String) {
        quiet {
            try core.kxStartB(digits: digits)
            kxStarted = true
            awaitPeer(R.exchanging)
            watchExchange()
            while !heldMessages.isEmpty {
                try step(heldMessages.removeFirst())
            }
        }
    }

    func emojiMatch() {
        go(.kxName)
    }

    func emojiDiffer() {
        endExchange()
        go(.contacts)
        notice = R.exchangeRefused
    }

    func nameContact(_ label: String) {
        quiet {
            let name = label.trimmingCharacters(in: .whitespaces)
            _ = try core.kxConfirm(label: name.isEmpty ? R.defaultName : label)
            endExchange()
            screen = .contacts
            refresh()
        }
    }

    func cancelExchange() {
        endExchange()
        go(.contacts)
    }

    func onReady() {
        if let first = firstMessage {
            peripheral?.send(first)
            firstMessage = nil
            return
        }

        // After a QR code the exchange has begun: there are no digits to type.
        // QR を読んだ後は、交換が始まっている。入力する番号はない。
        if kxStarted {
            awaitPeer(R.exchanging)
            watchExchange()
        } else {
            screen = .kxInput
        }
    }

    func onMessage(_ message: Data) {
        guard kxStarted else {
            heldMessages.append(message)
            return
        }

        quiet { try step(message) }
    }

    func onClosed() {
        // After the emoji are on screen the link is no longer needed.
        // 絵記号が出た後は、接続は要らない。
        if screen == .kxVerify || screen == .kxName || screen == .contacts {
            return
        }
        // QR codes alone use no link. QR だけの交換は、接続を使わない。
        if screen == .qrShow, qrNext != .bluetooth {
            return
        }

        endExchange()
        screen = .contacts
        notice = R.exchangeFailed
    }

    func onUnavailable(_ fault: BleFault) {
        endExchange()
        screen = .contacts
        notice = fault == .denied ? R.noBluetoothPermission : R.noBluetooth
    }

    private func step(_ message: Data) throws {
        let result = try core.kxReceive(message: message)
        for reply in result.send {
            peripheral?.send(reply)
            central?.send(reply)
        }

        guard let sas = result.sas else {
            watchExchange()
            return
        }

        kxWatch?.cancel()
        kxSas = sas.map { Int($0) }
        screen = .kxVerify
    }

    // The peer's next message must come in time (spec 11, KX_BLE_STEP): the
    // OS does not always say that a link is dead.
    // 相手の次のメッセージは、時間内に届かなければならない。OS は、切れた接続を知らせないことがある。
    private func watchExchange() {
        kxWatch?.cancel()
        let limit = DispatchWorkItem { [weak self] in self?.onClosed() }
        kxWatch = limit
        DispatchQueue.main.asyncAfter(deadline: .now() + Self.kxStepMax, execute: limit)
    }

    private func endExchange() {
        kxWatch?.cancel()
        peripheral?.stop()
        central?.stop()
        peripheral = nil
        central = nil
        firstMessage = nil
        heldMessages.removeAll()
        if kxStarted {
            core.kxCancel()
        }
        kxStarted = false
        kxPeer = .inPerson
        qrCodes = []
        scanProgress = ""
        lastScanned = ""
    }

    // MARK: QR codes (spec 14.2)

    /// Shows a QR code in place of the digits; Bluetooth carries the rest. 番号の代わりに QR を見せる。続きは Bluetooth で運ぶ。
    func showQrWithBluetooth() {
        quiet {
            let shown = try core.kxShowQr()
            let link = KxPeripheral(events: self, advUuid: CBUUID(data: shown.svc))
            link.start()

            peripheral = link
            firstMessage = shown.message
            kxStarted = true
            showCodes(shown.codes, .bluetooth)
        }
    }

    /// Starts the exchange by QR codes alone. QR だけの交換を始める。
    func showQrAlone() {
        quiet {
            let codes = try core.scanShow()
            kxStarted = true
            showCodes(codes, .readPeer)
        }
    }

    private func showCodes(_ codes: [String], _ next: QrNext) {
        qrCodes = codes
        qrNext = next
        screen = .qrShow
    }

    func openScanner(_ purpose: ScanFor) {
        scanFor = purpose
        core.scanReset()
        scanProgress = ""
        lastScanned = ""
        go(.scan)
    }

    /// The camera read a text; it reads the same code many times a second. カメラが文字列を読んだ。同じ QR を 1 秒に何度も読む。
    func scanned(_ text: String) {
        if text == lastScanned {
            return
        }
        lastScanned = text

        switch (scannedKind(text: text), scanFor) {
        case (.exchangePart, .exchange):
            quiet { try onPart(core.scanAdd(text: text)) }
        case (.invite, .invite):
            inviteDraft = text
            go(.inviteDigits)
        case (.mailbox, .mailbox):
            pairMailbox(text)
        case (.unknown, _):
            notice = R.qrUnknown
        default:
            notice = R.qrOtherKind
        }
    }

    private func onPart(_ row: ScanRow) {
        if !row.whole {
            scanProgress = "\(R.qrProgress) \(row.have)/\(row.total)"
            return
        }
        kxStarted = true
        scanProgress = ""
        if let sas = row.sas {
            kxSas = sas.map { Int($0) }
        }

        if let svc = row.svc {
            seekPeer(CBUUID(data: svc))
        } else if !row.show.isEmpty {
            showCodes(row.show, row.sas == nil ? .readPeer : .compare)
        } else {
            screen = .kxVerify
        }
    }

    private func seekPeer(_ uuid: CBUUID) {
        let link = KxCentral(events: self) { _ in }
        link.seek(uuid)

        central = link
        awaitPeer(R.connectingPeer)
    }

    // MARK: invitations (spec 14.3)

    func createInvite() {
        quiet { screen = .inviteShow(try core.inviteCreate()) }
    }

    func showInvites() {
        quiet {
            invites = try core.invites()
            screen = .invites
        }
    }

    func dropInvite(_ invite: InviteRow) {
        quiet {
            try core.inviteDrop(id: invite.id)
            showInvites()
        }
    }

    func waitForInvited(_ invite: InviteRow) {
        quiet {
            try core.inviteWait(id: invite.id)
            kxStarted = true
            enrolText = R.inviteWaiting
            screen = .enrolWait
        }
    }

    func answerInvite(_ digits: String) {
        quiet {
            try core.inviteOpen(text: inviteDraft.trimmingCharacters(in: .whitespacesAndNewlines), digits: digits)
            inviteDraft = ""
            kxStarted = true
            enrolText = R.inviteWaiting
            screen = .enrolWait
        }
    }

    private func onEnrol() {
        guard screen == .enrolWait else {
            return
        }
        let row = core.enrol()
        switch row.phase {
        case .waiting, .idle:
            enrolText = R.inviteWaiting
        case .connected:
            enrolText = R.inviteConnected
        case .done:
            kxSas = (row.sas ?? Data()).map { Int($0) }
            kxPeer = .remote
            screen = .kxVerify
        case .failed:
            endExchange()
            screen = .contacts
            notice = R.exchangeFailed
        }
    }

    // MARK: one contact: name, comparing, introducing (spec 14.1, 14.4)

    func contact(_ id: Int64) -> ContactRow? {
        contacts.first { $0.id == id }
    }

    func rename(_ contact: Int64, _ label: String) {
        quiet {
            let name = label.trimmingCharacters(in: .whitespaces)
            try core.renameContact(contact: contact, label: name.isEmpty ? R.defaultName : name)
            refresh()
            notice = R.saved
        }
    }

    func emojiCompared(_ contact: Int64) {
        quiet {
            try core.verifyContact(contact: contact)
            refresh()
            screen = .contact(contact)
        }
    }

    func introduce(_ first: Int64, _ second: Int64, _ note: String) {
        quiet {
            try core.introduce(first: first, second: second, note: note)
            screen = .contact(first)
            notice = R.introSent
        }
    }

    func acceptOffer(_ offer: OfferRow, _ label: String) {
        quiet {
            let name = label.trimmingCharacters(in: .whitespaces)
            try core.introAccept(id: offer.id, label: name.isEmpty ? R.defaultName : name)
            go(.contacts)
        }
    }

    func declineOffer(_ offer: OfferRow) {
        quiet {
            try core.introDecline(id: offer.id)
            refresh()
            screen = offers.isEmpty ? .contacts : .offers
        }
    }

    // MARK: groups and sending to many (spec 15, 16)

    func createGroup(_ name: String, _ chosen: [Int64]) {
        quiet {
            let label = name.trimmingCharacters(in: .whitespaces)
            _ = try core.groupCreate(name: label.isEmpty ? R.groupName : label, contacts: chosen)
            go(.contacts)
        }
    }

    func acceptGroup(_ group: GroupRow) {
        quiet {
            try core.groupAccept(chat: group.chat)
            refresh()
            openGroup(group.chat, group.name)
        }
    }

    func leaveGroup(_ chat: Int64) {
        quiet {
            core.closeChat()
            try core.groupLeave(chat: chat)
            go(.contacts)
        }
    }

    func openGroup(_ chat: Int64, _ name: String) {
        quiet {
            try core.openGroup(chat: chat)
            members = try core.groupMembers(chat: chat)
            screen = .group(chat: chat, name: name)
            loadChat(chat)
        }
    }

    func showGroupInfo(_ chat: Int64, _ name: String) {
        quiet {
            members = try core.groupMembers(chat: chat)
            screen = .groupInfo(chat: chat, name: name)
        }
    }

    func addMember(_ chat: Int64, _ name: String, _ contact: Int64) {
        quiet {
            try core.groupAdd(chat: chat, contact: contact)
            showGroupInfo(chat, name)
        }
    }

    func removeMember(_ chat: Int64, _ name: String, _ contact: Int64) {
        quiet {
            try core.groupRemove(chat: chat, contact: contact)
            showGroupInfo(chat, name)
        }
    }

    @discardableResult
    func sendToGroup(_ chat: Int64, _ text: String) -> Bool {
        fits(text) && quiet {
            try core.groupSendText(chat: chat, text: text)
            loadChat(chat)
        }
    }

    func broadcast(_ chosen: [Int64], _ text: String) {
        guard fits(text) else {
            return
        }
        quiet {
            try core.broadcast(contacts: chosen, text: text)
            go(.contacts)
            notice = R.saved
        }
    }

    // Said with its reason here: the core would only call the text invalid.
    // 理由をつけて、ここで断る。共通部品は「入力不正」としか言わない。
    private func fits(_ text: String) -> Bool {
        let fits = text.utf8.count <= Int(textMaxBytes())
        if !fits {
            say(R.textTooLong)
        }

        return fits
    }

    /// The name shown for a group member. グループのメンバーの表示名。
    func memberName(_ id: Data?) -> String {
        guard let member = members.first(where: { $0.id == id }) else {
            return R.memberUnlinked
        }
        if member.me {
            return R.me
        }

        return member.contact.flatMap { contact($0)?.label } ?? R.memberUnlinked
    }

    // MARK: pictures (spec 8.3)

    /// Sends a picture given as RGBA pixels to the chat on screen. 表示中のトークに、RGBA の画素で渡した画像を送る。
    func sendPicture(_ rgba: Data, _ width: Int, _ height: Int) {
        let origin = screen
        busy(R.sending, back: origin) {
            switch origin {
            case let .chat(contact, _):
                try self.core.sendPicture(contact: contact, rgba: rgba, width: UInt32(width), height: UInt32(height))
            case let .group(chat, _):
                try self.core.groupSendPicture(chat: chat, rgba: rgba, width: UInt32(width), height: UInt32(height))
            default:
                break
            }
        } then: {
            self.screen = origin
            if let chat = self.openChatId {
                self.loadChat(chat)
            }
        }
    }

    func showPicture(_ message: MessageRow) {
        let origin = screen
        guard let chat = openChatId else {
            return
        }
        var loaded: PictureRow?
        busy(R.working, back: origin) {
            loaded = try self.core.picture(chat: chat, msgId: message.id)
        } then: {
            self.picture = loaded
            self.screen = .picture(back: origin)
        }
    }

    func closePicture(_ back: Screen) {
        picture = nil
        screen = back
    }

    // MARK: before the OS asks

    /// Runs `ask`; where the OS would put its question for the first time, the
    /// reason comes first.
    /// `ask` を実行する。OS が初めて尋ねる場面では、先に理由を出す。
    func explained(_ purpose: Purpose, then ask: @escaping () -> Void) {
        guard purpose.undecided else {
            ask()
            return
        }
        afterReason = ask
        go(.reason(purpose, back: screen))
    }

    /// The reason was read: the screen behind returns and the OS asks. 理由を読んだ。元の画面に戻り、OS が尋ねる。
    func reasonRead(_ back: Screen) {
        let ask = afterReason
        afterReason = nil
        go(back)
        ask?()
    }

    // MARK: voice (spec 8.3.1)

    /// Opens the recording screen; the first time, the voice is chosen before. 録音の画面を開く。初回は、先に声を選ぶ。
    func record() {
        let origin = screen
        guard voicePreset != nil else {
            go(.voiceSetup(back: origin))
            return
        }
        explained(.microphone) {
            MicAccess.ask { access in
                if access == .granted {
                    self.startRecording(origin)
                } else {
                    self.say(R.noMicPermission)
                }
            }
        }
    }

    func chooseVoice(_ preset: VoicePreset, _ back: Screen) {
        quiet {
            try core.setVoicePreset(preset: preset)
            voicePreset = preset
            go(back)
            if isChat(back) {
                record()
            }
        }
    }

    private func isChat(_ screen: Screen) -> Bool {
        switch screen {
        case .chat, .group: return true
        default: return false
        }
    }

    private func startRecording(_ origin: Screen) {
        let full: () -> Void = { [weak self] in self?.recordFull = true }
        // A call took the microphone: the recording is dropped, and the screen says so.
        // 通話がマイクを取った。録音を捨て、そのことを知らせる。
        let cut: () -> Void = { [weak self] in
            self?.cancelRecording(origin)
            self?.notice = R.recordingCut
        }
        guard let preset = voicePreset,
              let started = Mic(preset: preset, seconds: core.voiceLimit(), onFull: full, onCut: cut)
        else {
            say(R.failed)
            return
        }
        mic = started
        recordFull = false
        notice = ""
        screen = .record(back: origin)
    }

    func recordedSeconds() -> Float {
        mic?.seconds ?? 0
    }

    func recordedLevel() -> Float {
        mic?.level ?? 0
    }

    func sendRecording(_ back: Screen) {
        guard let recording = mic else {
            return
        }
        recording.stop()
        mic = nil
        // Changing the voice takes a moment. 声の加工には、少し時間がかかる。
        busy(R.voiceEncoding, back: back) {
            let packed = try recording.finish()
            switch back {
            case let .chat(contact, _): try self.core.sendVoice(contact: contact, packed: packed)
            case let .group(chat, _): try self.core.groupSendVoice(chat: chat, packed: packed)
            default: break
            }
        } then: {
            self.screen = back
            if let chat = self.openChatId {
                self.loadChat(chat)
            }
        }
    }

    /// Throws the recording away; also when the screen is left (spec 8.3.1). 録音を捨てる。画面を離れたときも同じ。
    func cancelRecording(_ back: Screen?) {
        mic?.stop()
        mic?.cancel()
        mic = nil
        if let back {
            screen = back
        }
    }

    /// Plays a voice message; from the first time it counts as read (spec 8.4). 音声を再生する。最初の再生から、既読として扱う。
    /// Takes back a message that has not left the device. まだ端末を出ていないメッセージを取り消す。
    func takeBack(_ message: MessageRow) {
        guard let chat = openChatId else {
            return
        }
        quiet {
            _ = try core.takeBack(contact: chat, id: message.id)
            loadChat(chat)
        }
    }

    func play(_ message: MessageRow) {
        guard let chat = openChatId else {
            return
        }
        quiet {
            speaker.play(try core.voice(chat: chat, msgId: message.id))
            try core.markPlayed(chat: chat, msgId: message.id)
            loadChat(chat)
        }
    }

    #if SC_TEST
    /// Test builds only: sends two seconds of a tone, since a test cannot speak. 試験版だけ。試験では声を出せないので、2 秒の音を送る。
    func sendTestVoice() {
        quiet {
            let rate = 16_000
            let recorder = try VoiceRecorder(preset: .original, sampleRate: UInt32(rate), seconds: core.voiceLimit())
            let tone = (0..<rate * 2).map { Int16(sin(Double($0) * 2 * .pi * 440 / Double(rate)) * Double(Int16.max) / 4) }
            _ = try recorder.push(pcm: tone)
            let packed = try recorder.finish()
            switch screen {
            case let .chat(contact, _): try core.sendVoice(contact: contact, packed: packed)
            case let .group(chat, _): try core.groupSendVoice(chat: chat, packed: packed)
            default: break
            }
            if let chat = openChatId {
                loadChat(chat)
            }
        }
    }
    #endif

    /// The sizes of the screens; the app draws everything again. 画面の大きさ。アプリは、全てを描き直す。
    func changeLook(_ chosen: Look) {
        chosen.save()
        Term.look = chosen
        look = chosen
    }

    func changeTalkGround(_ chosen: TalkGround) {
        chosen.save()
        Term.talkGround = chosen
        talkGround = chosen
    }

    func changeKeySound(_ chosen: KeySound) {
        chosen.save()
        Sounds.setting = chosen
        keySound = chosen
    }

    func changeKanaKeys(_ keys: KanaKeys) {
        quiet {
            try core.setKanaKeys(keys: keys)
            kanaKeys = keys
        }
    }

    // MARK: settings

    func changeReceipts(_ mode: ReceiptMode) {
        quiet { try core.setReceipts(mode: mode) }
    }

    /// Seconds until a passcode may be tried again. 次にパスコードを試せるまでの秒数。
    func passcodeWait() -> UInt64 {
        core.passcodeWait()
    }

    /// Changes the passcode and, when one was typed, the panic PIN. パスコードを変える。入力があれば、パニック削除 PIN も変える。
    func changePasscode(current: String, new: String, panicPin: String) {
        let pin = panicPin.isEmpty ? nil : panicPin
        busy(R.saving, back: .settings) {
            // One call when the passcode changes: a PIN that is refused must not leave
            // the new passcode behind.
            // パスコードを変えるときは、1 回の呼び出しで行う。PIN が断られたのに、新しい
            // パスコードだけが残ってはならない。
            if !new.isEmpty {
                try self.core.changePasscode(current: current, new: new, panicPin: pin)
            } else if let pin {
                try self.core.setPanicPin(pin: pin, passcode: current)
            }
        } then: {
            self.screen = .settings
            self.refresh()
            self.notice = R.passcodeChanged
        }
    }

    // MARK: chat

    func openChat(_ contact: ContactRow) {
        quiet {
            try core.openChat(contact: contact.id)
            screen = .chat(contact: contact.id, label: contact.label)
            loadChat(contact.id)
        }
    }

    func closeChat() {
        core.closeChat()
        go(.contacts)
    }

    @discardableResult
    func send(_ contact: Int64, _ text: String) -> Bool {
        fits(text) && quiet {
            try core.sendText(contact: contact, text: text)
            loadChat(contact)
        }
    }

    func deleteContact(_ contact: Int64) {
        quiet {
            core.closeChat()
            try core.deleteContact(contact: contact)
            screen = .contacts
            refresh()
        }
    }

    // MARK: mailbox

    func pairMailbox(_ qrText: String) {
        busy(R.pairing, back: .mailboxes) {
            try self.core.pairMailbox(label: R.mailboxName, qrText: qrText)
        } then: {
            self.screen = .mailboxes
            self.refresh()
        }
    }

    func syncNow() {
        DispatchQueue.global().async { try? self.core.syncNow() }
    }

    // MARK: changes from the core

    fileprivate func applyChange(_ change: Change, _ contact: Int64) {
        switch change {
        case .contacts:
            refresh()
        case .chat:
            if openChatId == contact {
                loadChat(contact)
            } else {
                refresh()
            }
        case .enrol:
            onEnrol()
        case .activity:
            loadJoin()
        case .linkUp, .linkDown:
            break
        }
        loadActivity()
    }

    /// The chat on screen: a contact's or a group's. 表示中のトーク。連絡先またはグループ。
    private var openChatId: Int64? {
        switch screen {
        case let .chat(contact, _): return contact
        case let .group(chat, _): return chat
        default: return nil
        }
    }

    private var groupOnScreen: Int64? {
        switch screen {
        case let .group(chat, _), let .groupInfo(chat, _): return chat
        default: return nil
        }
    }

    private var chatContact: Int64? {
        if case let .chat(contact, _) = screen {
            return contact
        }

        return nil
    }

    private func loadActivity() {
        activity = try? core.activity(contact: chatContact)
        // Which mailbox lost its registration comes with the list, not with the activity.
        // 登録を失った預かり役がどれかは、活動ではなく、一覧に入っている。
        let lostShown = mailboxes.contains { $0.isLost }
        if (activity?.inbox == .lost) != lostShown, let owned = try? core.ownedMailboxes() {
            mailboxes = owned
        }
    }

    private func loadChat(_ chat: Int64) {
        // Showing the chat is what marks it read (spec 8.4). A group gets
        // no read reports.
        // トークを表示したことが、既読になる。グループでは既読を送らない。
        if case .group = screen {
            try? core.groupMarkRead(chat: chat)
        } else {
            try? core.markRead(contact: chat)
        }
        if let loaded = try? core.messages(contact: chat) {
            messages = loaded
        }
        loadActivity()
    }

    private func refresh() {
        try? load()
        loadActivity()
    }

    private func load() throws {
        contacts = try core.contacts()
        groups = try core.groups()
        offers = try core.introOffers()
        receipts = try core.receipts()
        kanaKeys = try core.kanaKeys()
        voicePreset = try core.voicePreset()
        if let chat = groupOnScreen {
            members = try core.groupMembers(chat: chat)
        }
        mailboxes = try core.ownedMailboxes()
        officials = try core.officialMailboxes()
        wipeDays = Int(try core.wipeDays())
        sendDelay = Int(try core.sendDelay())
        route = Self.route(of: try core.route())
        detoured = core.detoured()
        fallback = try core.fallback()
    }

    private static func route(of bridges: String) -> Route {
        if bridges.isEmpty {
            return .direct
        }

        return bridges == snowflakeBridges() ? .snowflake : .obfs4
    }

    private func opened() {
        screen = .contacts
        refresh()
        if detoured {
            notice = R.detoured
        }
        syncNow()
    }

    // MARK: helpers

    /// Runs a blocking core call off the main thread behind a progress line,
    /// then `then` on the main thread.
    /// 待ちのある呼び出しを、進行表示の裏で、メインスレッドの外で行う。済んだら `then` をメインで行う。
    /// Runs slow work of the screens' own (a picked picture) the same way, and
    /// returns to the screen it began on.
    /// 画面の側の遅い処理（選んだ画像）を、同じ形で行う。始めた画面に戻る。
    func slowly<T>(_ text: String, work: @escaping () -> T, then: @escaping (T) -> Void) {
        let origin = screen
        var made: T?
        busy(text, back: origin) {
            made = work()
        } then: {
            self.screen = origin
            made.map(then)
        }
    }

    private func busy(_ text: String, back: Screen? = nil, work: @escaping () throws -> Void, then: @escaping () -> Void) {
        let origin = back ?? screen
        let began = session
        stoppable = nil
        gaveUp = nil
        notice = ""
        screen = .busy(text)
        DispatchQueue.global().async {
            do {
                try work()
                DispatchQueue.main.async {
                    if began == self.session {
                        then()
                    }
                }
            } catch {
                // Work that fails after the app locked must not bring back
                // the screen it started from: the lock screen is up by then.
                // 施錠の後に失敗した処理が、始めた画面に戻してはならない。その時点では、
                // 施錠の画面が出ている。
                DispatchQueue.main.async {
                    if began == self.session {
                        self.fail(error, origin)
                    }
                }
            }
        }
    }

    /// True when the work went through. 処理が通ったら真。
    @discardableResult
    private func quiet(_ work: () throws -> Void) -> Bool {
        do {
            try work()
            return true
        } catch {
            fail(error, screen)
            return false
        }
    }

    private func fail(_ error: Error, _ origin: Screen) {
        // The user stopped the wait to choose another way to Tor.
        // 利用者が、別のつなぎ方を選ぶために待ちを止めた。
        if screen == .reroute, error as? AppError == .Network {
            return
        }
        // The user gave the first connection up: back to the first step, where
        // another way can be chosen. A registration given up only says so.
        // 利用者が最初の接続を中止した。最初の手順に戻り、別のつなぎ方を選べる。登録の中止は、
        // そう表示するだけ。
        if let ended = gaveUp, error as? AppError == .Network {
            gaveUp = nil
            if ended == .connection {
                setupRound += 1
            }
            back(origin, ended == .join ? R.joinGivenUp : R.setupGivenUp)
            return
        }
        connecting = false
        if origin == .lock {
            typed = nil
        }

        switch error as? AppError {
        // Erased: show the first-run screen and say nothing (spec 7.4).
        // 全削除: 初回の画面を出し、何も表示しない。
        case .Wiped: erased()
        case let .WrongPasscode(left): back(askedAt(origin), "\(R.wrongPasscode) \(left)")
        case let .Wait(secs): back(askedAt(origin), "\(R.passcodeWait) \(waitText(secs))")
        case .Network: back(origin, R.noNetwork)
        case .Exchange: onClosed()
        case .Invalid: back(origin, R.invalid)
        // A number past its time ends the exchange (spec 5.6); an invitation only says so.
        // 期限を過ぎた番号は、交換を終わらせる。招待は、そう表示するだけ。
        case .Expired where peripheral != nil: onClosed()
        case .Expired: back(origin, R.inviteExpired)
        case .Newer: back(origin, R.newerMade)
        case .NotReady: back(origin, R.notReady)
        case .NoPairing: back(origin, R.pairingUsed)
        case .Clock: back(.lock, R.clockError)
        case .Device where origin == .lock:
            vaultBroken = true
            back(.lock, R.vaultBroken)
        default: back(origin, R.failed)
        }
    }

    // A refused passcode: the open app stays where it asked; otherwise the lock.
    // パスコードが通らなかったとき。開いているアプリは、求めた画面に残る。それ以外は施錠の画面。
    private func askedAt(_ origin: Screen) -> Screen {
        core.phase() == .open ? origin : .lock
    }

    private func back(_ target: Screen, _ text: String) {
        if case .busy = target {
            screen = .contacts
        } else {
            screen = target
        }
        notice = text
    }

    private static let defaultWipeDays = 7
    private static let kxStepMax = 30.0
}
