import Foundation

/// Stands in for the app's model in the mock app: the same state and calls
/// for the same screens, fed with made-up data. Nothing is stored, sent or
/// received; no Tor, no radio.
/// モックのアプリで、本物のモデルの代わりをする。同じ画面に、同じ状態と呼び出しを、作った
/// データで渡す。保存も送受信もしない。Tor も無線も使わない。
final class Model: ObservableObject {
    @Published var screen: Screen = .contacts
    @Published var notice = ""
    @Published var screenLockMissing = false
    @Published var mode = Mode.internet
    @Published var nearby = 0
    @Published var radioFault: BleFault?
    @Published var relay: LocalStatus?
    @Published var joinText = ""
    @Published var keeper: KeeperStatus?
    @Published var bridgeDraft = ""
    @Published var contacts: [ContactRow] = []
    @Published var messages: [MessageRow] = []
    @Published var mailboxes: [OwnedMailbox] = []
    @Published var officials: [OfficialEntry] = []
    @Published var officialsLoading = false
    @Published var kxDigits = ""
    @Published var kxPseudoId = ""
    @Published var kxPeers: [KxPeer] = []
    @Published var kxSas: [Int] = []
    @Published var kxPeer = PeerPlace.inPerson
    @Published var wipeDays = 7
    @Published var sendDelay = 0
    @Published var route = Route.direct
    @Published var detoured = false
    @Published var activity: ActivityRow?
    @Published var fallback = Fallback.snowflake
    @Published var connecting = false
    @Published var stoppable: Stoppable?
    @Published var vaultBroken = false
    @Published var setupRound = 0

    /// A start half way, for the connecting screen. 接続中の画面用の、途中の状態。
    func torStatus() -> TorProgress {
        TorProgress(percent: 42, answered: true, detour: false)
    }
    @Published var reach = Reach.online
    @Published var qrCodes: [String] = []
    @Published var qrNext = QrNext.readPeer
    @Published var scanProgress = ""
    @Published var invites: [InviteRow] = []
    @Published var inviteDraft = ""
    @Published var enrolText = ""
    @Published var offers: [OfferRow] = []
    @Published var groups: [GroupRow] = []
    @Published var members: [MemberRow] = []
    @Published var receipts = ReceiptMode.returned
    @Published var picture: PictureRow?
    @Published var dict: ImeDict?
    @Published var kanaKeys = KanaKeys.romaji
    @Published var look = Look.roomy
    @Published var talkGround = TalkGround.shown
    @Published var keySound = KeySound.on
    @Published var voicePreset: VoicePreset?
    @Published var recordFull = false

    /// The list of screens is on show, not a screen. 画面ではなく、画面の一覧を表示中。
    @Published var listing = true
    /// The entry of the list on show. 表示中の、一覧の項目。
    @Published var item = 0
    /// Seconds the lock screen counts down from. 施錠の画面が数える、待ちの秒数。
    var wait: UInt64 = 0

    // Counts the jumps: a wait that began before a jump must not move the screen after it.
    // 移動の回数。移動の前に始めた待ちが、後の画面を動かさないようにする。
    private var epoch = 0
    private var recordBegan = Date()
    private var afterReason: (() -> Void)?
    private var nextId: UInt8 = 100
    // The way to Tor is being changed from the wait after the passcode. パスコードの後の待ちから、つなぎ方を変えている。
    private var rerouting = false

    init() {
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

    // MARK: the list of screens

    /// Shows one entry of the list, from a clean state. 一覧の項目を 1 つ、まっさらな状態から表示する。
    func show(_ index: Int) {
        item = (index + mockItems.count) % mockItems.count
        reset()
        mockItems[item].apply(self)
        listing = false
    }

    /// Back to what a set-up device with a few contacts shows. 連絡先が数件ある、設定済みの端末の表示に戻す。
    private func reset() {
        epoch += 1
        screen = .contacts
        notice = ""
        screenLockMissing = false
        mode = .internet
        nearby = 0
        relay = Fixture.relay
        joinText = ""
        keeper = nil
        bridgeDraft = ""
        contacts = Fixture.contacts
        messages = []
        mailboxes = Fixture.mailboxes
        kxDigits = "482917"
        kxPseudoId = "K7Q2"
        kxPeers = []
        kxSas = Fixture.sas
        wipeDays = 7
        sendDelay = 0
        route = .direct
        detoured = false
        activity = Fixture.activity()
        fallback = .snowflake
        connecting = false
        reach = .online
        qrCodes = []
        qrNext = .readPeer
        scanProgress = ""
        invites = Fixture.invites(now())
        inviteDraft = ""
        enrolText = R.inviteWaiting
        offers = Fixture.offers
        groups = Fixture.groups
        members = Fixture.members
        receipts = .returned
        picture = nil
        kanaKeys = .romaji
        voicePreset = .original
        recordFull = false
        wait = 0
        rerouting = false
        recordBegan = Date()
    }

    private func later(_ seconds: Double, _ work: @escaping () -> Void) {
        let began = epoch
        DispatchQueue.main.asyncAfter(deadline: .now() + seconds) { [weak self] in
            if self?.epoch == began {
                work()
            }
        }
    }

    func slowly<T>(_ text: String, work: @escaping () -> T, then: @escaping (T) -> Void) {
        let origin = screen
        busy(text) {
            self.screen = origin
            then(work())
        }
    }

    // The progress screen, for long enough to be seen. 進行の画面を、見える長さだけ出す。
    private func busy(_ text: String, then: @escaping () -> Void) {
        notice = ""
        screen = .busy(text)
        later(Self.busySeconds, then)
    }

    private func newId() -> Data {
        nextId &+= 1
        return Data([nextId])
    }

    // MARK: the calls of the screens

    func start() {
        go(.contacts)
    }

    func leave() {}

    func changeLook(_ chosen: Look) {
        Term.look = chosen
        look = chosen
    }

    func changeTalkGround(_ chosen: TalkGround) {
        Term.talkGround = chosen
        talkGround = chosen
    }

    func changeKeySound(_ chosen: KeySound) {
        Sounds.setting = chosen
        keySound = chosen
    }

    func lockNow() {
        Sounds.chime(.lock)
        go(.lock)
    }

    func startKeeper(_ route: Route) {
        busy(R.keeperStarting) {
            self.keeper = Fixture.keeper(.pairing, .publishing)
            self.screen = .keeper
        }
    }

    func pollKeeper() {}

    func changeMode(_ wanted: Mode) {
        busy(R.working) {
            self.mode = wanted
            self.nearby = wanted == .local ? Fixture.nearby : 0
            self.screen = .lock
        }
    }

    func showRelay() {
        go(.relay)
    }

    func exportEnvelopes() -> Data? {
        Data("mock".utf8)
    }

    func importEnvelopes(_ bytes: Data) {
        notice = t("読込 {0} 通 · 重複 {1} · 新規 {2} · 自分宛 {3}。{4}", 12, 3, 9, 1, R.fileDelete)
    }

    func voiceLimit() -> Int {
        mode == .local ? Self.voiceLocal : Self.voiceMax
    }

    func addPublicMailbox(_ onion: String) {
        let address = onion.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !address.isEmpty else {
            notice = R.notOnion
            return
        }
        joinText = t("{0} {1} / 平均 {2}", R.publicSolving, 5210, 8192)
        busy(R.publicJoining) {
            self.joinText = ""
            self.mailboxes.append(OwnedMailbox(label: R.publicName, onion: address, isPublic: true, isLost: false))
            self.screen = .mailboxes
        }
    }

    func removeMailbox(_ index: Int) {
        busy(R.mailboxRemoving) {
            self.mailboxes.remove(at: index)
            self.screen = .mailboxes
        }
    }

    func now() -> UInt64 {
        UInt64(Date().timeIntervalSince1970)
    }

    func say(_ text: String) {
        notice = text
    }

    func isClosing(_ mailbox: OwnedMailbox) -> Bool {
        officials.contains { $0.isClosing && $0.onion == mailbox.onion }
    }

    func go(_ target: Screen) {
        notice = ""
        screen = target
    }

    func setUp(passcode: String, panicPin: String, route: Route) {
        self.route = route
        busy(R.connecting) { self.screen = .contacts }
    }

    func unlock(_ passcode: String) {
        connecting = true
        busy(R.connecting) {
            self.connecting = false
            Sounds.chime(.unlock)
            self.screen = .contacts
        }
    }

    var bridgeDraftRefusal: String? {
        bridgeDraft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? R.nothingTyped : nil
    }

    func stopWait() {
        switch stoppable {
        case .exchange: go(.contacts)
        case .join:
            go(.publicAdd)
            notice = R.joinGivenUp
        case .connection, nil: go(.setup)
        }
    }

    func chooseRoute() {
        epoch += 1
        connecting = false
        rerouting = true
        go(.reroute)
    }

    func keepRoute() {
        guard rerouting else {
            go(.settings)
            return
        }
        rerouting = false
        unlock("")
    }

    func reroute(_ chosen: Route) {
        route = chosen
        bridgeDraft = ""
        if rerouting {
            rerouting = false
            unlock("")
            return
        }
        busy(R.saving) {
            self.screen = .lock
            self.notice = R.routeSaved
        }
    }

    func wipeNow() {
        busy(R.working) { self.screen = .setup }
    }

    func changeWipeDays(_ days: Int) {
        wipeDays = days
    }

    func changeSendDelay(_ seconds: Int) {
        sendDelay = seconds
    }

    func changeFallback(_ chosen: Fallback) {
        fallback = chosen
    }

    func changeKanaKeys(_ keys: KanaKeys) {
        kanaKeys = keys
    }

    func changeReceipts(_ mode: ReceiptMode) {
        receipts = mode
    }

    // MARK: key exchange

    func exchangeAsA() {
        go(.kxShow)
    }

    func exchangeAsB() {
        kxPeers = []
        go(.kxPick)
        later(Self.busySeconds) { self.kxPeers = Fixture.peers }
    }

    func pick(_ peer: KxPeer) {
        kxPseudoId = peer.pseudoId
        busy(R.connectingPeer) { self.screen = .kxInput }
    }

    func enterDigits(_ digits: String) {
        busy(R.exchanging) { self.screen = .kxVerify }
    }

    func emojiMatch() {
        go(.kxName)
    }

    func emojiDiffer() {
        go(.contacts)
        notice = R.exchangeRefused
    }

    func nameContact(_ label: String) {
        add(label, .inPerson)
        go(.contacts)
    }

    private func add(_ label: String, _ verify: VerifyLevel) {
        let name = label.trimmingCharacters(in: .whitespaces)
        let id = (contacts.map(\.id).max() ?? 0) + 1
        contacts.append(ContactRow(
            id: id, label: name.isEmpty ? R.defaultName : name, fingerprint: "9e04:b7d3", sas: Data(Fixture.sas.map { UInt8($0) }),
            unread: 0, canSend: true, verify: verify, sasReady: true, receiveBroken: false, peerNewer: false
        ))
    }

    func cancelExchange() {
        go(.contacts)
    }

    func showQrWithBluetooth() {
        qrCodes = [Fixture.part(1)]
        qrNext = .bluetooth
        go(.qrShow)
    }

    func showQrAlone() {
        qrCodes = [Fixture.part(1), Fixture.part(2)]
        qrNext = .readPeer
        go(.qrShow)
    }

    func openScanner(_ purpose: ScanFor) {
        scanProgress = ""
        go(.scan)
    }

    func scanned(_ text: String) {
        notice = R.qrUnknown
    }

    // MARK: invitations

    func createInvite() {
        let made = Fixture.invite(newId(), now())
        invites.append(made)
        go(.inviteShow(made))
    }

    func showInvites() {
        go(.invites)
    }

    func dropInvite(_ invite: InviteRow) {
        invites.removeAll { $0.id == invite.id }
        go(.invites)
    }

    func waitForInvited(_ invite: InviteRow) {
        enrolText = R.inviteWaiting
        go(.enrolWait)
    }

    func answerInvite(_ digits: String) {
        inviteDraft = ""
        enrolText = R.inviteWaiting
        go(.enrolWait)
    }

    // MARK: one contact

    func contact(_ id: Int64) -> ContactRow? {
        contacts.first { $0.id == id }
    }

    private func change(_ id: Int64, _ edit: (inout ContactRow) -> Void) {
        if let index = contacts.firstIndex(where: { $0.id == id }) {
            edit(&contacts[index])
        }
    }

    func rename(_ contact: Int64, _ label: String) {
        let name = label.trimmingCharacters(in: .whitespaces)
        change(contact) { $0.label = name.isEmpty ? R.defaultName : name }
        notice = R.saved
    }

    func emojiCompared(_ contact: Int64) {
        change(contact) { $0.verify = .inPerson }
        go(.contact(contact))
    }

    func introduce(_ first: Int64, _ second: Int64, _ note: String) {
        go(.contact(first))
        notice = R.introSent
    }

    func acceptOffer(_ offer: OfferRow, _ label: String) {
        offers.removeAll { $0.id == offer.id }
        add(label, .introduced)
        go(.contacts)
    }

    func declineOffer(_ offer: OfferRow) {
        offers.removeAll { $0.id == offer.id }
        go(offers.isEmpty ? .contacts : .offers)
    }

    // MARK: groups and sending to many

    func createGroup(_ name: String, _ chosen: [Int64]) {
        let label = name.trimmingCharacters(in: .whitespaces)
        let chat = (groups.map(\.chat).max() ?? Fixture.groupChat) + 1
        groups.append(GroupRow(
            chat: chat, name: label.isEmpty ? R.groupName : label, invited: false, others: UInt8(chosen.count),
            reachable: UInt8(chosen.count), unread: 0, mine: true
        ))
        go(.contacts)
    }

    func acceptGroup(_ group: GroupRow) {
        if let index = groups.firstIndex(where: { $0.chat == group.chat }) {
            groups[index].invited = false
        }
        openGroup(group.chat, group.name)
    }

    func leaveGroup(_ chat: Int64) {
        groups.removeAll { $0.chat == chat }
        go(.contacts)
    }

    func openGroup(_ chat: Int64, _ name: String) {
        messages = Fixture.groupTalk(now())
        activity = Fixture.activity()
        go(.group(chat: chat, name: name))
    }

    func showGroupInfo(_ chat: Int64, _ name: String) {
        go(.groupInfo(chat: chat, name: name))
    }

    func addMember(_ chat: Int64, _ name: String, _ contact: Int64) {
        members.append(MemberRow(id: newId(), contact: contact, me: false))
        showGroupInfo(chat, name)
    }

    func removeMember(_ chat: Int64, _ name: String, _ contact: Int64) {
        members.removeAll { $0.contact == contact }
        showGroupInfo(chat, name)
    }

    @discardableResult
    func sendToGroup(_ chat: Int64, _ text: String) -> Bool {
        let others = UInt8(max(members.count - 1, 0))
        let linked = UInt8(members.filter { $0.contact != nil }.count)
        post(Fixture.line(newId(), .mine, text, .sent, now(), reached: linked, targets: others))

        return true
    }

    func broadcast(_ chosen: [Int64], _ text: String) {
        go(.contacts)
        notice = R.saved
    }

    func memberName(_ id: Data?) -> String {
        guard let member = members.first(where: { $0.id == id }) else {
            return R.memberUnlinked
        }
        if member.me {
            return R.me
        }

        return member.contact.flatMap { contact($0)?.label } ?? R.memberUnlinked
    }

    // MARK: pictures and voice

    func sendPicture(_ rgba: Data, _ width: Int, _ height: Int) {
        let origin = screen
        busy(R.sending) {
            self.screen = origin
            self.post(Fixture.media(self.newId(), .mine, .image, .sent, self.now()))
        }
    }

    func showPicture(_ message: MessageRow) {
        picture = Fixture.picture
        screen = .picture(back: screen)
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

    func record() {
        let origin = screen
        guard voicePreset != nil else {
            go(.voiceSetup(back: origin))
            return
        }
        startRecording(origin)
    }

    /// The recording screen; the made-up recording fills up as a real one does. 録音の画面。作った録音は、本物と同じように上限に達する。
    func startRecording(_ origin: Screen) {
        recordBegan = Date()
        recordFull = false
        notice = ""
        screen = .record(back: origin)
        later(Double(voiceLimit())) { self.recordFull = true }
    }

    func chooseVoice(_ preset: VoicePreset, _ back: Screen) {
        voicePreset = preset
        go(back)
        switch back {
        case .chat, .group: record()
        default: break
        }
    }

    func recordedSeconds() -> Float {
        min(Float(Date().timeIntervalSince(recordBegan)), Float(voiceLimit()))
    }

    func recordedLevel() -> Float {
        recordFull ? 0 : Float(abs(sin(Date().timeIntervalSince(recordBegan) * 3))) * 0.8
    }

    func sendRecording(_ back: Screen) {
        let seconds = UInt16(recordedSeconds())
        busy(R.voiceEncoding) {
            self.screen = back
            var line = Fixture.media(self.newId(), .mine, .voice, .sent, self.now())
            line.seconds = seconds
            self.post(line)
        }
    }

    func cancelRecording(_ back: Screen?) {
        epoch += 1
        if let back {
            screen = back
        }
    }

    func play(_ message: MessageRow) {}

    func takeBack(_ message: MessageRow) {
        messages.removeAll { $0.id == message.id }
    }

    // MARK: passcode

    func passcodeWait() -> UInt64 {
        wait
    }

    func changePasscode(current: String, new: String, panicPin: String) {
        busy(R.saving) {
            self.screen = .settings
            self.notice = R.passcodeChanged
        }
    }

    // MARK: chat

    func openChat(_ contact: ContactRow) {
        change(contact.id) { $0.unread = 0 }
        messages = mode == .local ? Fixture.localTalk(now()) : Fixture.talk(now())
        activity = Fixture.activity()
        go(.chat(contact: contact.id, label: contact.label))
    }

    func closeChat() {
        go(.contacts)
    }

    @discardableResult
    func send(_ contact: Int64, _ text: String) -> Bool {
        post(Fixture.line(newId(), .mine, text, .sent, now()))

        return true
    }

    // A message of the user's own goes the way a real one does: left, arrived, read.
    // 利用者が送ったメッセージは、本物と同じに進む。送出、到達、既読。
    private func post(_ line: MessageRow) {
        messages.append(line)
        guard line.targets == 0 else {
            return
        }
        later(Self.busySeconds) { self.mark(line.id, .delivered) }
        later(Self.busySeconds * 2) { self.mark(line.id, .read) }
    }

    private func mark(_ id: Data, _ delivery: Delivery) {
        if let index = messages.firstIndex(where: { $0.id == id }) {
            messages[index].delivery = delivery
            messages[index].eraseAt = now() + Fixture.readKeep
        }
    }

    func deleteContact(_ contact: Int64) {
        contacts.removeAll { $0.id == contact }
        go(.contacts)
    }

    func syncNow() {}

    private static let busySeconds = 2.0
    // The longest voice message (spec 8.3.1, 18.4). 音声の上限。
    private static let voiceMax = 80
    private static let voiceLocal = 10
}
