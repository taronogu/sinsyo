import Foundation

/// Who a made-up message is from. 作ったメッセージの送り手。
enum Side {
    case mine
    case theirs
}

/// What a made-up mailbox-only device shows. 作った預かり専用の端末が見せるもの。
enum KeeperStage {
    case pairing
    case serving
}

/// The made-up data the mock app shows. モックのアプリが見せる、作ったデータ。
enum Fixture {
    static let sas = [3, 17, 42, 8]
    static let nearby = 3
    static let groupChat: Int64 = 101
    /// A read message is erased after 30 minutes (spec 8.4). 既読は 30 分後に消える。
    static let readKeep: UInt64 = 1800
    static let onion = "mockq3xw7k2n5d4hzr6tyvb8sample2mailbox3addr4only5fakeid.onion"
    static let publicOnion = "pubk7q2m9x4c6v8b3n5sample2public3mailbox4addr5fake6idzz.onion"

    // `SC_MOCK_BARE`: pictures shown to others leave out the rows that only
    // test the layout or a state of trouble.
    // `SC_MOCK_BARE`: 外に見せる写しでは、表示の確認だけが目的の行と、不調の状態の行を出さない。
    static let forOthers = ProcessInfo.processInfo.environment["SC_MOCK_BARE"] != nil
    private static let layoutOnly: Set<Int64> = [4, 5]

    static let contactName = either("ミナト", "Mina")
    static let groupName = either("山行 12 月", "Hike Dec")

    static let contacts = everyContact.filter { !forOthers || !layoutOnly.contains($0.id) }

    private static let everyContact = [
        row(1, contactName, "a3f9:07c2", [3, 17, 42, 8], unread: 2, .inPerson),
        row(2, either("研究室 佐伯", "Lab Saeki"), "5be1:9d40", [12, 55, 0, 31], unread: 0, .remote),
        row(3, "K", "0c77:e21a", [60, 7, 23, 44], unread: 0, .introduced),
        ContactRow(
            id: 4, label: R.defaultName, fingerprint: "71d2:44af", sas: Data(), unread: 0, canSend: false,
            verify: .introduced, sasReady: false, receiveBroken: false, peerNewer: false
        ),
        row(5, either("とても長い名前の連絡先・表示幅の確認用", "A very long contact name to test the width"), "e8a0:3b16", [5, 9, 33, 61], unread: 0, .inPerson),
        row(6, "aoi", "24c9:f05e", [19, 2, 48, 27], unread: 12, .inPerson),
    ]

    private static func row(_ id: Int64, _ label: String, _ print: String, _ sas: [UInt8], unread: UInt32, _ verify: VerifyLevel) -> ContactRow {
        ContactRow(id: id, label: label, fingerprint: print, sas: Data(sas), unread: unread, canSend: true, verify: verify, sasReady: true, receiveBroken: false, peerNewer: false)
    }

    static let groups = [
        GroupRow(chat: groupChat, name: groupName, invited: false, others: 4, reachable: 3, unread: 5, mine: true),
        GroupRow(chat: 102, name: either("読書会", "Book club"), invited: true, others: 6, reachable: 0, unread: 0, mine: false),
    ]

    static let members = [
        MemberRow(id: Data([1]), contact: nil, me: true),
        MemberRow(id: Data([2]), contact: 1, me: false),
        MemberRow(id: Data([3]), contact: 2, me: false),
        MemberRow(id: Data([4]), contact: 3, me: false),
        MemberRow(id: Data([5]), contact: nil, me: false),
    ]

    static let mailboxes = [
        OwnedMailbox(label: R.mailboxName, onion: onion, isPublic: false, isLost: false),
        OwnedMailbox(label: R.publicName, onion: publicOnion, isPublic: true, isLost: false),
    ]

    static let offers = [
        OfferRow(id: Data([1]), from: 1, note: either("山の会の人です", "From the hiking club")),
        OfferRow(id: Data([2]), from: 2, note: ""),
    ]

    static let peers = [
        KxPeer(id: UUID(), pseudoId: "K7Q2", rssi: -48),
        KxPeer(id: UUID(), pseudoId: "M3XD", rssi: -71),
    ]

    static let relay = LocalStatus(held: 137, ours: 4, sent: 9, capacity: 2000, given: 412, taken: 388)

    static func activity(
        inbox: InboxState = .watching, outbound: OutboundState = .idle, heldUntil: UInt64 = 0,
        link: LinkPhase = .closed, away: AwayPath = .mailbox, unsent: Bool = false
    ) -> ActivityRow {
        ActivityRow(
            inbox: inbox, outbound: outbound, heldUntil: heldUntil, link: link, away: away, unsent: unsent
        )
    }

    static func keeper(_ stage: KeeperStage, _ reach: KeeperReach) -> KeeperStatus {
        switch stage {
        case .pairing:
            return KeeperStatus(running: true, paired: false, qr: mailboxCode, reach: reach, onion: onion, storedBytes: 0)
        case .serving:
            return KeeperStatus(running: true, paired: true, qr: nil, reach: reach, onion: onion, storedBytes: 48 * 1024)
        }
    }

    // MARK: texts of QR codes, of the real lengths

    private static func filler(_ alphabet: String, _ count: Int, _ seed: Int) -> String {
        let letters = Array(alphabet)

        return String((0..<count).map { letters[($0 * 7 + seed * 13 + $0 / 5) % letters.count] })
    }

    /// One code of an exchange: 300 bytes and a head, in base32. 交換の QR 1 枚。300 バイトと頭の部分を base32 で。
    static func part(_ seed: Int) -> String {
        "SC1Q" + filler("ABCDEFGHIJKLMNOPQRSTUVWXYZ234567", 492, seed)
    }

    private static let mailboxCode = "SCMB1:" + filler("0123456789ABCDEF", 250, 1)

    static func invite(_ id: Data, _ now: UInt64) -> InviteRow {
        let text = "sc1:" + filler("abcdefghijklmnopqrstuvwxyz234567", 180, Int(id.first ?? 0))

        return InviteRow(id: id, text: text, digits: "482917", expires: now + 47 * 3600 + 60)
    }

    static func invites(_ now: UInt64) -> [InviteRow] {
        [invite(Data([1]), now), InviteRow(id: Data([2]), text: invite(Data([2]), now).text, digits: "059331", expires: now + 3 * 3600 + 60)]
    }

    // MARK: messages

    static func line(
        _ id: Data, _ side: Side, _ text: String, _ delivery: Delivery, _ now: UInt64,
        member: Data? = nil, reached: UInt8 = 0, targets: UInt8 = 0
    ) -> MessageRow {
        MessageRow(
            id: id, outgoing: side == .mine, text: text, at: now, delivery: delivery, eraseAt: now + readKeep - 95,
            kind: .text, mediaBytes: 0, seconds: 0, member: member, reached: reached, targets: targets, notice: nil
        )
    }

    static func media(_ id: Data, _ side: Side, _ kind: LineKind, _ delivery: Delivery, _ now: UInt64, member: Data? = nil) -> MessageRow {
        MessageRow(
            id: id, outgoing: side == .mine, text: "", at: now, delivery: delivery, eraseAt: now + readKeep - 400,
            kind: kind, mediaBytes: 214 * 1024, seconds: 12, member: member, reached: 0, targets: 0, notice: nil
        )
    }

    /// A chat with every kind of line and every state. 全ての種類の行と、全ての状態を含むトーク。
    static func talk(_ now: UInt64) -> [MessageRow] {
        [
            line(Data([1]), .theirs, either("着いた？", "Are you there yet?"), .seen, now),
            line(Data([2]), .mine, either("いま改札を出たところ", "Just through the ticket gate"), .read, now),
            line(Data([3]), .theirs, either("北口のロータリーにいる。白い車。見つからなかったら、もう一度ここに書いて", "At the north exit, in the white car. Write here again if you cannot find me"), .seen, now),
            media(Data([4]), .theirs, .image, .seen, now),
            media(Data([5]), .mine, .voice, .read, now),
            media(Data([6]), .theirs, .voice, .unread, now),
            line(Data([7]), .mine, either("了解。写真の場所は分かる。5 分ほどで着くので、そのまま待っていてほしい", "Got it. I know the place in the photo. There in about 5 minutes, please wait"), .delivered, now),
            media(Data([8]), .mine, .image, .delivered, now),
            line(Data([9]), .mine, either("着いたら声をかける", "I will call out when I arrive"), .sent, now),
            line(Data([10]), .mine, either("鍵は持った", "I have the key"), .waiting, now),
        ].filter(shown)
    }

    /// Local mode carries text and short voice only. ローカルモードで運ぶのは、文字と短い音声だけ。
    static func localTalk(_ now: UInt64) -> [MessageRow] {
        [
            line(Data([1]), .theirs, either("回線が止まった。こちらは無事", "The network is down. We are safe"), .seen, now),
            line(Data([2]), .mine, either("こちらも無事。集合は体育館", "Safe here too. Meet at the gym"), .read, now),
            media(Data([3]), .theirs, .voice, .seen, now),
            line(Data([4]), .mine, either("水は足りている", "We have enough water"), .sent, now),
            line(Data([5]), .mine, either("30 分後にもう一度書く", "I will write again in 30 minutes"), .waiting, now),
        ].filter(shown)
    }

    static func groupTalk(_ now: UInt64) -> [MessageRow] {
        [
            line(Data([1]), .theirs, either("集合は 6 時、駅前", "Meet at 6, in front of the station"), .seen, now, member: Data([2])),
            line(Data([2]), .theirs, either("雨なら中止？", "Cancelled if it rains?"), .seen, now, member: Data([3])),
            line(Data([3]), .mine, either("小雨なら決行。前日の 18 時に決める", "On if the rain is light. Decided at 18:00 the day before"), .sent, now, reached: 3, targets: 4),
            media(Data([4]), .theirs, .image, .seen, now, member: Data([4])),
            line(Data([5]), .theirs, either("了解", "OK"), .unread, now, member: Data([5])),
            line(Data([6]), .mine, either("持ち物の一覧を後で送る", "I will send the packing list later"), .waiting, now, reached: 0, targets: 4),
        ].filter(shown)
    }

    private static func shown(_ row: MessageRow) -> Bool {
        !forOthers || row.delivery != .waiting
    }

    /// A picture drawn here: the mock app holds no one's photo. ここで描いた画像。モックは、誰の写真も持たない。
    static let picture: PictureRow = {
        let (width, height) = (480, 640)
        var rgba = Data(capacity: width * height * 4)
        for y in 0..<height {
            for x in 0..<width {
                let band = UInt8((x / 40 + y / 40) % 2 == 0 ? 60 : 110)
                rgba.append(contentsOf: [band, UInt8(y * 255 / height), UInt8(x * 255 / width), 255])
            }
        }

        return PictureRow(width: UInt32(width), height: UInt32(height), rgba: rgba)
    }()
}

/// Made-up names and messages, in the language of the screens. 作った名前と文面。画面の言語に合わせる。
private func either(_ japanese: String, _ english: String) -> String {
    ScreenLanguage.current == .english ? english : japanese
}
