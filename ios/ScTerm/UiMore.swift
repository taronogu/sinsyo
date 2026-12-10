import PhotosUI
import SwiftUI
import UniformTypeIdentifiers

// How long each code of a set stays on screen. 組の QR 1 枚を表示しておく時間。
private let qrTurnSeconds = 0.7
// Light squares around a code, which readers need. QR のまわりの白いマス。読み取りに要る。
private let qrQuietSquares = 4
// A picture is decoded no larger than what is sent (spec 8.3). 画像は、送る大きさ以下で復号する。
private let pictureEdgeMax: CGFloat = 1600
// Larger than any file of envelopes the app writes. アプリが書き出す封筒のファイルは、これより小さい。
private let envelopeFileMax = 4 * 1024 * 1024

func verifyText(_ level: VerifyLevel) -> String {
    switch level {
    case .inPerson: return R.verifyInPerson
    case .remote: return R.verifyRemote
    case .introduced: return R.verifyIntroduced
    }
}

private func emoji(_ sas: Data) -> String {
    sasText(sas.map { Int($0) })
}

private func askCamera(_ model: Model, then action: @escaping () -> Void) {
    model.explained(.camera) {
        CameraAccess.ask { access in
            if access == .granted {
                action()
            } else {
                model.say(R.noCameraPermission)
            }
        }
    }
}

// MARK: ways to register

struct AddScreen: View {
    @EnvironmentObject private var model: Model

    var body: some View {
        let items = addItems

        Frame("add", notice: model.notice, keys: [FnKey(label: t("復帰")) { model.go(.contacts) }]) {
            VStack(alignment: .leading, spacing: 0) {
                Cmd("add")
                Spacer().frame(height: Term.length(8))
                Menu(items: items)
            }
        }
    }

    private var addItems: [MenuItem] {
        let inPerson = [
            MenuItem(label: t("対面 · 番号"), icon: .users, iconColor: Term.green) { model.go(.kxRole) },
            MenuItem(label: t("対面 · QR"), icon: .users, iconColor: Term.green) { model.go(.qrRole) },
        ]
        // Invitations travel over Tor (spec 18.7). 招待は、Tor で運ぶ。
        if model.mode != .internet {
            return inPerson
        }

        return inPerson + [
            MenuItem(label: t("遠隔 · 招待作成"), icon: .globe) { model.createInvite() },
            MenuItem(label: t("遠隔 · 招待読込"), icon: .globe) { model.go(.inviteOpen) },
            MenuItem(label: t("作成済招待"), icon: .hourglass) { model.showInvites() },
        ]
    }
}

struct QrRoleScreen: View {
    @EnvironmentObject private var model: Model

    var body: some View {
        let items = [
            MenuItem(label: t("QR 表示"), note: "+ BLE") { model.showQrWithBluetooth() },
            MenuItem(label: t("QR 読取")) { askCamera(model) { model.openScanner(.exchange) } },
            MenuItem(label: t("QR 単独表示"), note: t("相互読取 3 回")) { model.showQrAlone() },
        ]

        Frame("add", notice: model.notice, keys: [FnKey(label: t("前頁")) { model.go(.add) }]) {
            VStack(alignment: .leading, spacing: 0) {
                Cmd("kx --qr")
                Spacer().frame(height: Term.length(8))
                Menu(items: items)
                Log(.note, t("Bluetooth 使用 · 位置情報不使用"), Term.dim)
            }
        }
    }
}

/// Draws a QR code from the squares the core computed. 共通部品が計算したマスから、QR を描く。
struct QrCode: View {
    let text: String

    var body: some View {
        let squares = try? qrSquares(text: text)

        canvas(squares).preference(key: PlainTube.self, value: true)
    }

    private func canvas(_ squares: QrSquares?) -> some View {
        Canvas { context, size in
            guard let squares else {
                return
            }
            let side = Int(squares.side)
            let cell = min(size.width, size.height) / CGFloat(side + 2 * qrQuietSquares)
            context.fill(Path(CGRect(origin: .zero, size: size)), with: .color(Term.bright))
            for (index, dark) in squares.dark.enumerated() where dark != 0 {
                let x = CGFloat(index % side + qrQuietSquares) * cell
                let y = CGFloat(index / side + qrQuietSquares) * cell
                context.fill(Path(CGRect(x: x, y: y, width: cell, height: cell)), with: .color(.black))
            }
        }
        .aspectRatio(1, contentMode: .fit)
        .accessibilityIdentifier("qr")
    }
}

/// Shows the codes of a set in turn, for the peer's camera. 組の QR を、相手のカメラのために順に表示する。
private struct QrTurns: View {
    let codes: [String]

    var body: some View {
        TimelineView(.periodic(from: .now, by: qrTurnSeconds)) { moment in
            let turn = Int(moment.date.timeIntervalSinceReferenceDate / qrTurnSeconds) % max(codes.count, 1)

            if !codes.isEmpty {
                QrCode(text: codes[turn]).frame(maxWidth: Term.length(246)).frame(maxWidth: .infinity)
                if codes.count > 1 {
                    Text("\(turn + 1) / \(codes.count)").font(Term.small).foregroundColor(Term.dim).frame(maxWidth: .infinity)
                }
            }
        }
    }
}

struct QrShowScreen: View {
    @EnvironmentObject private var model: Model

    var body: some View {
        let alone = model.qrNext != .bluetooth

        Frame("", left: .text(t("鍵交換 QR"), Term.bright), right: .text(t("手順 1/2 表示"), Term.dim), notice: model.notice, keys: keys) {
            VStack(alignment: .leading, spacing: 0) {
                Cmd(alone ? "kx --qr" : "kx --qr --ble")
                Spacer().frame(height: Term.length(10))
                QrTurns(codes: model.qrCodes)
                TestCodes(codes: model.qrCodes)
                Spacer().frame(height: Term.length(10))
                if model.qrNext == .compare {
                    Log(.ok, R.qrNextNote)
                } else {
                    Working(text: t("相手読取待機"))
                    Log(.note, note, Term.dim)
                }
            }
        }
    }

    private var keys: [FnKey] {
        let cancel = FnKey(label: t("中止"), color: Term.red) { model.cancelExchange() }
        switch model.qrNext {
        case .bluetooth:
            return [cancel]
        case .readPeer:
            let read = FnKey(label: t("相手 QR 読取"), color: Term.green) {
                askCamera(model) { model.openScanner(.exchange) }
            }
            return [cancel, read]
        case .compare:
            return [cancel, FnKey(label: t("続行"), color: Term.green) { model.go(.kxVerify) }]
        }
    }

    private var note: String {
        switch model.qrNext {
        case .bluetooth: return t("以降 Bluetooth 自動進行")
        case .readPeer: return t("複数枚自動切替")
        case .compare: return ""
        }
    }
}

/// Test builds only: the texts of the codes on show, where an automated test
/// can read them. It cannot point a camera at the screen.
/// 試験版だけ。表示中の QR の文字列を、自動の試験が読める場所に置く。試験では、カメラを
/// 画面に向けられない。
private struct TestCodes: View {
    let codes: [String]

    var body: some View {
        #if SC_TEST
        Text(codes.joined(separator: " ")).font(.system(size: 1)).foregroundColor(.clear).frame(height: 1)
            .accessibilityIdentifier("test-codes")
        #endif
    }
}

struct ScanScreen: View {
    @EnvironmentObject private var model: Model
    @State private var fed = ""

    var body: some View {
        let keys = [FnKey(label: t("中止"), color: Term.red) { model.cancelExchange() }]

        Frame("", left: .text("QR", Term.bright), right: .text(t("読取"), Term.dim), notice: model.notice, keys: keys) {
            VStack(alignment: .leading, spacing: 0) {
                Cmd("scan")
                Spacer().frame(height: Term.length(10))
                QrScanner { model.scanned($0) }
                    .aspectRatio(1, contentMode: .fit)
                    .overlay { ScanMarks() }
                    .frame(maxWidth: Term.length(300)).frame(maxWidth: .infinity)
                Spacer().frame(height: Term.length(10))
                if model.scanProgress.isEmpty {
                    Working(text: t("QR 探索中"))
                } else {
                    Log(.ok, model.scanProgress)
                }
                #if SC_TEST
                // Test builds only: codes typed by an automated test.
                // 試験版だけ。自動の試験が入力する QR の文字列。
                HStack {
                    TextField("", text: $fed).font(Term.small).foregroundColor(Term.dim)
                        .autocorrectionDisabled().textInputAutocapitalization(.never)
                        .accessibilityIdentifier("test-scan")
                    Tap(text: "feed", color: Term.dim, font: Term.small) {
                        fed.split(separator: " ").forEach { model.scanned(String($0)) }
                        fed = ""
                    }
                }
                #endif
            }
        }
    }
}

/// The corners and the line across the camera picture, as in the mock. カメラの映像の上の、四隅と横線。モックと同じ。
private struct ScanMarks: View {
    var body: some View {
        GeometryReader { area in
            let (inset, arm) = (CGFloat(20), CGFloat(40))
            let box = CGRect(origin: .zero, size: area.size).insetBy(dx: inset, dy: inset)

            Path { path in
                for (corner, x, y) in [
                    (CGPoint(x: box.minX, y: box.minY), arm, arm), (CGPoint(x: box.maxX, y: box.minY), -arm, arm),
                    (CGPoint(x: box.maxX, y: box.maxY), -arm, -arm), (CGPoint(x: box.minX, y: box.maxY), arm, -arm),
                ] {
                    path.move(to: CGPoint(x: corner.x + x, y: corner.y))
                    path.addLine(to: corner)
                    path.addLine(to: CGPoint(x: corner.x, y: corner.y + y))
                }
            }
            .stroke(Term.green, lineWidth: 2)
            Term.green.opacity(0.6).frame(width: box.width, height: 1).position(x: box.midX, y: box.midY)
        }
        .allowsHitTesting(false)
    }
}

// MARK: invitations

private func inviteLeft(_ invite: InviteRow, _ now: UInt64) -> String {
    let hours = invite.expires > now ? (invite.expires - now) / 3600 : 0

    return "\(hours)h"
}

struct InvitesScreen: View {
    @EnvironmentObject private var model: Model

    var body: some View {
        let items = model.invites.map { invite in
            MenuItem(label: t("合言葉 {0}", grouped(invite.digits)), note: inviteLeft(invite, model.now()), icon: .hourglass, iconColor: Term.warn) {
                model.go(.inviteShow(invite))
            }
        }

        Frame("invite", notice: model.notice, keys: [FnKey(label: t("前頁")) { model.go(.add) }]) {
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    Cmd("invite list")
                    if items.isEmpty {
                        Log(.note, t("未使用招待ー0 件"), Term.dim)
                    }
                    Menu(items: items)
                }
            }
        }
    }
}

struct InviteShowScreen: View {
    @EnvironmentObject private var model: Model
    let invite: InviteRow
    @State private var drop = Confirm()
    @State private var sharing = false

    var body: some View {
        let keys = [
            FnKey(label: t("前頁")) { model.go(.add) },
            FnKey(label: drop.armed ? t("破棄実行") : t("破棄"), color: Term.red) {
                if drop.pressed() {
                    model.dropInvite(invite)
                }
            },
            FnKey(label: t("送付")) { sharing = true },
            FnKey(label: t("待受"), color: Term.green) { model.waitForInvited(invite) },
        ]

        Frame("invite", notice: model.notice, keys: keys) {
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    Cmd("invite new")
                    Log(.ok, t("招待作成"))
                    Spacer().frame(height: Term.length(10))
                    Box {
                        Text(t("合言葉 · 要別経路伝達")).font(Term.small).foregroundColor(Term.dim)
                        Text(grouped(invite.digits)).font(Term.sized(38)).tracking(Term.length(6)).foregroundColor(Term.bright)
                            .accessibilityIdentifier("invite-digits")
                    }
                    HStack {
                        Text(t("試行 1 回")).foregroundColor(Term.dim)
                        Spacer()
                        Text(t("期限 ")).foregroundColor(Term.dim) + Text(inviteLeft(invite, model.now())).foregroundColor(Term.warn)
                    }
                    .font(Term.small).padding(.top, Term.length(6))
                    Sec(t("招待送付"))
                    Ln(label: t("共有"), value: String(invite.text.prefix(12)) + "…", valueColor: Term.dim) { sharing = true }
                    Ln(label: "QR", valueColor: Term.dim)
                    Spacer().frame(height: Term.length(8))
                    QrCode(text: invite.text).frame(maxWidth: Term.length(246)).frame(maxWidth: .infinity)
                    TestCodes(codes: [invite.text])
                    Log(.note, t("双方実行: 「待受」「招待読込」"), Term.dim)
                }
            }
        }
        // The invitation leaves through an app the user picks. 招待は、利用者が選ぶアプリを通って外へ出る。
        .sheet(isPresented: $sharing) { ShareSheet(text: invite.text) }
    }
}

/// The OS share sheet for one text. 文字列 1 つのための、OS の共有の画面。
private struct ShareSheet: UIViewControllerRepresentable {
    let text: String

    func makeUIViewController(context: Context) -> UIActivityViewController {
        let sheet = UIActivityViewController(activityItems: [text], applicationActivities: nil)
        // The invitation stays off the clipboard (spec 7.7). 招待をクリップボードに置かない。
        sheet.excludedActivityTypes = [.copyToPasteboard]

        return sheet
    }

    func updateUIViewController(_ controller: UIActivityViewController, context: Context) {}
}

struct InviteOpenScreen: View {
    @EnvironmentObject private var model: Model

    var body: some View {
        let keys = [
            FnKey(label: t("前頁")) { model.go(.add) },
            FnKey(label: t("QR 読取")) { askCamera(model) { model.openScanner(.invite) } },
            FnKey(label: t("続行"), color: Term.green) {
                if !model.inviteDraft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                    model.go(.inviteDigits)
                } else {
                    model.say(R.nothingTyped)
                }
            },
        ]

        Frame("invite", notice: model.notice, keys: keys) {
            VStack(alignment: .leading, spacing: 0) {
                Cmd("invite open")
                Line(t("受領招待"), Term.bright)
                Entry(value: $model.inviteDraft, hint: "sc1:...", pasting: .allowed)
                Log(.note, t("本欄: 外部アプリ貼付可"), Term.dim)
            }
        }
    }
}

struct InviteDigitsScreen: View {
    @EnvironmentObject private var model: Model

    var body: some View {
        let stop = FnKey(label: t("中止"), color: Term.red) { model.cancelExchange() }

        Frame("invite", notice: model.notice, keys: []) {
            VStack(alignment: .leading, spacing: 0) {
                Cmd("invite open")
                Log(.ok, t("招待読込"))
                Log(.note, t("試行 1 回"), Term.dim)
                Spacer().frame(height: Term.length(24))
                Cmd("join")
                Keypad(.fixed, .masked(t("合言葉")), leave: stop) { model.answerInvite($0) }
            }
        }
    }
}

struct EnrolWaitScreen: View {
    @EnvironmentObject private var model: Model

    var body: some View {
        Frame("invite", keys: [FnKey(label: t("中止"), color: Term.red) { model.cancelExchange() }]) {
            VStack(alignment: .leading, spacing: 0) {
                Cmd("invite wait")
                Working(text: model.enrolText.replacingOccurrences(of: "invite: ", with: "").replacingOccurrences(of: " ...", with: ""))
                Log(.note, t("要相手側同時間帯画面表示"), Term.dim)
            }
        }
    }
}

// MARK: one contact

struct ContactScreen: View {
    @EnvironmentObject private var model: Model
    let id: Int64
    @State private var name = ""
    @State private var delete = Confirm()

    var body: some View {
        if let contact = model.contact(id) {
            let mark = verifyIcon(contact.verify)
            let comparable = contact.sasReady && contact.verify != .inPerson
            let compare = comparable ? [FnKey(label: t("照合"), color: Term.green) { model.go(.compare(id)) }] : []
            let keys = [
                FnKey(label: t("前頁")) { model.openChat(contact) },
                FnKey(label: t("改名")) { model.rename(id, name) },
                FnKey(label: t("紹介")) { model.go(.introduce(id)) },
            ] + compare

            Frame("contact", notice: model.notice, keys: keys) {
                ScrollView {
                    VStack(alignment: .leading, spacing: 0) {
                        Cmd("contact \(contact.fingerprint)")
                        Entry(value: $name, hint: t("名前"), prompt: t("呼称:"))
                        Ln(label: t("識別子"), value: contact.fingerprint, valueColor: Term.dim)
                        Ln(
                            label: t("確認"), value: verifyText(contact.verify),
                            valueColor: contact.verify == .inPerson ? Term.green : Term.warn, icon: mark.name
                        )
                        Ln(label: t("絵記号"), value: contact.sasReady ? emoji(contact.sas) : t("準備中"), valueColor: Term.dim)
                        Sec(t("操作"))
                        if comparable {
                            Ln(label: t("照合"), labelColor: Term.green, valueColor: Term.dim) { model.go(.compare(id)) }
                        }
                        Ln(label: t("紹介"), valueColor: Term.dim) { model.go(.introduce(id)) }
                        Ln(label: delete.armed ? t("削除実行") : t("削除"), labelColor: Term.red, valueColor: Term.red) {
                            if delete.pressed() {
                                model.deleteContact(id)
                            }
                        }
                    }
                }
            }
            .onAppear { name = contact.label }
        }
    }
}

struct CompareScreen: View {
    @EnvironmentObject private var model: Model
    let id: Int64
    @State private var differ = Confirm()

    var body: some View {
        let contact = model.contact(id)
        let keys = [
            FnKey(label: t("前頁")) { model.go(.contact(id)) },
            FnKey(label: differ.armed ? t("削除実行") : t("不一致"), color: Term.red) {
                if differ.pressed() {
                    model.deleteContact(id)
                }
            },
            FnKey(label: t("一致"), color: Term.green) { model.emojiCompared(id) },
        ]

        Frame(
            "", left: .text(t("照合"), Term.bright), right: .text("\(contact?.label ?? "") \(contact?.fingerprint ?? "")", Term.dim),
            notice: differ.armed ? R.compareDiffer : model.notice, keys: keys
        ) {
            VStack(alignment: .leading, spacing: 0) {
                Cmd(t("verify {0} --対面", contact?.fingerprint ?? ""))
                Spacer().frame(height: Term.length(8))
                Line(t("相手画面照合（順序同一）"), Term.bright)
                Spacer().frame(height: Term.length(8))
                SasGrid(sas: (contact?.sas ?? Data()).map { Int($0) })
                Spacer().frame(height: Term.length(10))
                Log(.warn, t("不一致 → 本連絡先削除"))
                Log(.note, t("通話経由照合不可"), Term.dim)
            }
        }
    }
}

/// A list of contacts to tick, as the mock: `[x] name` and the way each was verified.
/// 選択用の連絡先の一覧。モックと同じ。`[x] 名前` と、確認の段階。
private struct ContactPicks: View {
    let contacts: [ContactRow]
    let chosen: [Int64]
    let toggle: (Int64) -> Void

    var body: some View {
        ScrollView {
            LazyVStack(spacing: 0) {
                Rule(color: Term.faint)
                ForEach(contacts, id: \.id) { contact in
                    let picked = chosen.contains(contact.id)
                    let mark = verifyIcon(contact.verify)

                    Button { toggle(contact.id) } label: {
                        VStack(spacing: 0) {
                            HStack(spacing: 0) {
                                Text(picked ? "[x]" : "[ ]").foregroundColor(picked ? Term.green : Term.dim)
                                    .frame(width: Term.length(40), alignment: .leading)
                                Text(contact.label).font(Term.item).foregroundColor(picked ? Term.bright : Term.text).lineLimit(1)
                                Spacer()
                                Icon(mark.name, mark.color)
                            }
                            .font(Term.body).padding(.vertical, Term.length(11))
                            Rule(color: Term.faint)
                        }
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(TermPress())
                    .accessibilityIdentifier("pick \(contact.label)")
                }
            }
        }
    }
}

/// `label    n / of`, above a list to tick. 選択用の一覧の上に出す、`名前  n / 全体`。
private struct Count: View {
    let label: String
    let chosen: Int
    let of: String

    var body: some View {
        HStack {
            Text(label)
            Spacer()
            Text("\(chosen)").foregroundColor(Term.green) + Text(" \(of)")
        }
        .font(Term.body).foregroundColor(Term.dim).padding(.vertical, Term.length(4))
    }
}

struct IntroduceScreen: View {
    @EnvironmentObject private var model: Model
    let id: Int64
    @State private var note = ""
    @State private var other: Int64?

    var body: some View {
        let keys = [
            FnKey(label: t("中止"), color: Term.red) { model.go(.contact(id)) },
            FnKey(label: t("送信"), color: Term.green) {
                if let other {
                    model.introduce(id, other, note)
                } else {
                    model.say(R.noneChosen)
                }
            },
        ]
        let first = model.contact(id)?.label ?? ""

        Frame("intro", notice: model.notice, keys: keys) {
            VStack(alignment: .leading, spacing: 0) {
                Cmd("intro \(first) --to")
                Line(t("一言（任意）"), Term.dim)
                Entry(value: $note, hint: t("双方表示"))
                Spacer().frame(height: Term.length(8))
                if let other, let second = model.contact(other) {
                    Log(.note, "\(first) ⇄ \(second.label)")
                }
                ContactPicks(contacts: model.contacts.filter { $0.id != id }, chosen: other.map { [$0] } ?? []) {
                    other = $0
                }
            }
        }
    }
}

struct OffersScreen: View {
    @EnvironmentObject private var model: Model

    var body: some View {
        let items = model.offers.map { offer in
            MenuItem(label: t("{0} 発", model.contact(offer.from)?.label ?? R.defaultName), note: offer.note, icon: .forward) {
                model.go(.offerName(offer))
            }
        }

        Frame("intro", notice: model.notice, keys: [FnKey(label: t("復帰")) { model.go(.contacts) }]) {
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    Cmd(t("intro --受信"))
                    Spacer().frame(height: Term.length(8))
                    Menu(items: items)
                }
            }
        }
    }
}

struct OfferNameScreen: View {
    @EnvironmentObject private var model: Model
    let offer: OfferRow
    @State private var name = ""

    var body: some View {
        let keys = [
            FnKey(label: t("保留")) { model.go(.offers) },
            FnKey(label: t("拒否"), color: Term.red) { model.declineOffer(offer) },
            FnKey(label: t("承諾"), color: Term.green) { model.acceptOffer(offer, name) },
        ]
        let from = model.contact(offer.from)

        Frame("intro", notice: model.notice, keys: keys) {
            VStack(alignment: .leading, spacing: 0) {
                Cmd(t("intro --受信"))
                Spacer().frame(height: Term.length(8))
                Box {
                    Text(t("紹介者")).font(Term.small).foregroundColor(Term.dim)
                    HStack(alignment: .firstTextBaseline, spacing: Term.length(6)) {
                        Text(from?.label ?? R.defaultName).font(Term.sized(18)).foregroundColor(Term.bright)
                        Text(from?.fingerprint ?? "").font(Term.body).foregroundColor(Term.dim)
                        if let from {
                            Icon(verifyIcon(from.verify).name, verifyIcon(from.verify).color)
                        }
                    }
                    if !offer.note.isEmpty {
                        Text(t("一言")).font(Term.small).foregroundColor(Term.dim).padding(.top, Term.length(10))
                        Text(t("「{0}」", offer.note)).font(Term.body).foregroundColor(Term.bright)
                    }
                }
                Spacer().frame(height: Term.length(10))
                HStack(spacing: Term.length(6)) {
                    Text("[ -- ]").foregroundColor(Term.dim)
                    Text(t("確認")).foregroundColor(Term.text)
                    Icon(.forward)
                    Text(t("紹介 · 対面照合前未照合")).foregroundColor(Term.dim)
                }
                .font(Term.body)
                Spacer().frame(height: Term.length(14))
                Line(t("呼称"), Term.dim)
                Entry(value: $name, hint: t("名前"))
            }
        }
    }
}

// MARK: groups and sending to many

private func toggled(_ list: [Int64], _ id: Int64) -> [Int64] {
    list.contains(id) ? list.filter { $0 != id } : list + [id]
}

struct GroupNewScreen: View {
    @EnvironmentObject private var model: Model
    @State private var name = ""
    @State private var chosen: [Int64] = []

    var body: some View {
        let keys = [
            FnKey(label: t("中止"), color: Term.red) { model.go(.contacts) },
            FnKey(label: t("作成"), color: Term.green) {
                if !chosen.isEmpty {
                    model.createGroup(name, chosen)
                } else {
                    model.say(R.noneChosen)
                }
            },
        ]

        Frame("group", notice: model.notice, keys: keys) {
            VStack(alignment: .leading, spacing: 0) {
                Cmd("group new")
                Entry(value: $name, hint: t("グループ名"), prompt: t("名前:"))
                Spacer().frame(height: Term.length(8))
                Count(label: t("メンバー"), chosen: chosen.count, of: t("+ 自分 / {0}", groupMax))
                ContactPicks(contacts: model.contacts, chosen: chosen) { chosen = toggled(chosen, $0) }
                Log(.note, t("未登録者間: 自動紹介"), Term.dim)
            }
        }
    }
}

// The most members a group holds (spec 15). グループの人数の上限。
private let groupMax = 12

struct GroupInviteScreen: View {
    @EnvironmentObject private var model: Model
    let group: GroupRow

    var body: some View {
        let keys = [
            FnKey(label: t("復帰")) { model.go(.contacts) },
            FnKey(label: t("拒否"), color: Term.red) { model.leaveGroup(group.chat) },
            FnKey(label: t("参加"), color: Term.green) { model.acceptGroup(group) },
        ]

        Frame("group", notice: model.notice, keys: keys) {
            VStack(alignment: .leading, spacing: 0) {
                Cmd("group join")
                Spacer().frame(height: Term.length(8))
                Box {
                    Text(R.groupName).font(Term.small).foregroundColor(Term.dim)
                    Text(group.name).font(Term.sized(18)).foregroundColor(Term.bright)
                    Text(t("{0}人", Int(group.others) + 1)).font(Term.body).foregroundColor(Term.dim)
                }
                Spacer().frame(height: Term.length(10))
                Log(.warn, t("他メンバー: 連絡先追加（未照合）"))
                Log(.note, t("送信内容: 全メンバー到達"), Term.dim)
            }
        }
    }
}

struct GroupInfoScreen: View {
    @EnvironmentObject private var model: Model
    let chat: Int64
    let name: String
    @State private var leaving = Confirm()
    @State private var removing: [Int64: Confirm] = [:]

    var body: some View {
        let mine = model.groups.first { $0.chat == chat }?.mine ?? false

        Frame("group", notice: model.notice, keys: keys(mine)) {
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    Cmd("group \(name)")
                    Count(label: t("メンバー"), chosen: model.members.count, of: "/ \(groupMax)")
                    Rule(color: Term.faint)
                    ForEach(model.members, id: \.id) { member in
                        let linked = member.me || member.contact != nil
                        if mine, let contact = member.contact {
                            let armed = removing[contact]?.armed == true
                            Ln(
                                label: model.memberName(member.id), value: armed ? t("除外実行") : t("除外"),
                                labelColor: Term.bright, valueColor: armed ? Term.red : Term.dim
                            ) {
                                if removing[contact, default: Confirm()].pressed() {
                                    model.removeMember(chat, name, contact)
                                }
                            }
                        } else {
                            // A member who is no contact has no name here: the dim label says so.
                            // 連絡先でないメンバーには名前がない。薄い文字の表示がそれを示す。
                            Ln(label: model.memberName(member.id), labelColor: linked ? Term.bright : Term.dim)
                        }
                    }
                    Log(.note, t("未接続: 紹介成立待機。成立前ー送信不可"), Term.dim)
                }
            }
        }
    }

    private func keys(_ mine: Bool) -> [FnKey] {
        let back = FnKey(label: t("前頁")) { model.openGroup(chat, name) }
        let leave = FnKey(label: leaving.armed ? t("退出実行") : t("退出"), color: Term.red) {
            if leaving.pressed() {
                model.leaveGroup(chat)
            }
        }
        if !mine {
            return [back, leave]
        }

        return [back, leave, FnKey(label: t("追加"), color: Term.green) { model.go(.groupAdd(chat: chat, name: name)) }]
    }
}

struct GroupAddScreen: View {
    @EnvironmentObject private var model: Model
    let chat: Int64
    let name: String

    var body: some View {
        let inGroup = model.members.compactMap(\.contact)

        Frame("group", notice: model.notice, keys: [FnKey(label: t("前頁")) { model.showGroupInfo(chat, name) }]) {
            VStack(alignment: .leading, spacing: 0) {
                Cmd("group add")
                Line(t("追加対象連絡先"), Term.bright)
                ContactPicks(contacts: model.contacts.filter { !inGroup.contains($0.id) }, chosen: []) {
                    model.addMember(chat, name, $0)
                }
            }
        }
    }
}

struct BroadcastScreen: View {
    @EnvironmentObject private var model: Model
    @State private var text = ""
    @State private var chosen: [Int64] = []

    var body: some View {
        let keys = [
            FnKey(label: t("中止"), color: Term.red) { model.go(.contacts) },
            FnKey(label: t("全選択")) { chosen = model.contacts.map(\.id) },
            FnKey(label: t("送信"), color: Term.green) {
                if chosen.isEmpty {
                    model.say(R.noneChosen)
                } else if text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                    model.say(R.nothingTyped)
                } else {
                    model.broadcast(chosen, text)
                }
            },
        ]

        Frame("send", notice: model.notice, keys: keys) {
            VStack(alignment: .leading, spacing: 0) {
                Cmd(t("send --一斉"))
                Entry(value: $text, hint: t("メッセージ"))
                Log(.note, t("{0} 通ー個別送信", chosen.count), Term.dim)
                Count(label: t("宛先"), chosen: chosen.count, of: "/ \(model.contacts.count)")
                ContactPicks(contacts: model.contacts, chosen: chosen) { chosen = toggled(chosen, $0) }
            }
        }
    }
}

// MARK: pictures

/// The picture in a file, decoded no larger than what is sent: a 48 MP photo
/// decoded whole takes about 190 MB.
/// ファイルの画像を、送る大きさ以下で展開する。48 MP の写真をそのまま展開すると、約 190 MB を使う。
private func shrunk(_ file: Data) -> UIImage? {
    let options: [CFString: Any] = [
        kCGImageSourceCreateThumbnailFromImageAlways: true,
        kCGImageSourceCreateThumbnailWithTransform: true,
        kCGImageSourceThumbnailMaxPixelSize: pictureEdgeMax,
    ]
    guard let source = CGImageSourceCreateWithData(file as CFData, nil),
          let made = CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary)
    else {
        return nil
    }

    return UIImage(cgImage: made)
}

/// The file behind a picked item; blocks until the OS hands it over.
/// 選んだ項目のファイル。OS が渡すまで戻らない。
private func file(of item: PhotosPickerItem) -> Data? {
    let done = DispatchSemaphore(value: 0)
    var file: Data?
    item.loadTransferable(type: Data.self) { loaded in
        file = (try? loaded.get()).flatMap { $0 }
        done.signal()
    }
    done.wait()

    return file
}

/// The pixels of the user's own picture, scaled to what is sent. 利用者自身の画像の画素。送る大きさに縮めたもの。
func pixels(of image: UIImage) -> (rgba: Data, width: Int, height: Int)? {
    let longest = max(image.size.width, image.size.height)
    let scale = min(1, pictureEdgeMax / max(longest, 1))
    let width = max(Int(image.size.width * scale), 1)
    let height = max(Int(image.size.height * scale), 1)
    var rgba = Data(count: width * height * 4)

    let drawn: Bool = rgba.withUnsafeMutableBytes { buffer in
        guard let context = CGContext(
            data: buffer.baseAddress, width: width, height: height, bitsPerComponent: 8, bytesPerRow: width * 4,
            space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
        ) else {
            return false
        }
        // Drawing through UIKit applies the picture's orientation.
        // UIKit を通して描くと、画像の向きが反映される。
        UIGraphicsPushContext(context)
        context.translateBy(x: 0, y: CGFloat(height))
        context.scaleBy(x: 1, y: -1)
        image.draw(in: CGRect(x: 0, y: 0, width: width, height: height))
        UIGraphicsPopContext()

        return true
    }

    return drawn ? (rgba, width, height) : nil
}

private func image(of picture: PictureRow) -> UIImage? {
    let (width, height) = (Int(picture.width), Int(picture.height))
    guard let provider = CGDataProvider(data: picture.rgba as CFData) else {
        return nil
    }
    let made = CGImage(
        width: width, height: height, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: width * 4,
        space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.last.rawValue),
        provider: provider, decode: nil, shouldInterpolate: true, intent: .defaultIntent
    )

    return made.map { UIImage(cgImage: $0) }
}

struct PictureScreen: View {
    @EnvironmentObject private var model: Model
    let back: Screen

    var body: some View {
        let close = { model.closePicture(back) }

        Frame("", left: .key(t("終了"), Term.dim, close), center: .text(R.picture, Term.bright), right: .none, keys: [FnKey(label: t("終了"), action: close)]) {
            VStack {
                Spacer()
                if let shown = model.picture.flatMap(image(of:)) {
                    Image(uiImage: shown).resizable().scaledToFit().border(Term.box, width: 1).accessibilityIdentifier("picture")
                } else {
                    Log(.warn, R.pictureFailed, Term.warn)
                }
                Spacer()
            }
        }
    }
}

/// The key that opens the OS picker. The picker hands over the one picture
/// the user chose; the app asks for no access to the photos.
/// OS の選択画面を開くキー。選択画面は、利用者が選んだ 1 枚だけを渡す。アプリは、写真への
/// 権限を求めない。
struct PicturePick: ViewModifier {
    @EnvironmentObject private var model: Model
    @Binding var picking: Bool
    @State private var picked: PhotosPickerItem?

    func body(content: Content) -> some View {
        content
            .photosPicker(isPresented: $picking, selection: $picked, matching: .images)
            .onChange(of: picked) { item in
                guard let item else {
                    return
                }
                picked = nil
                send(item)
            }
    }

    // A picture kept in iCloud takes a while to arrive: the wait is shown.
    // iCloud 上の画像は、届くまで時間がかかる。待ちを表示する。
    private func send(_ item: PhotosPickerItem) {
        model.slowly(R.working, work: { file(of: item).flatMap(shrunk).flatMap(pixels(of:)) }) { made in
            guard let made else {
                model.say(R.pictureFailed)
                return
            }
            model.sendPicture(made.rgba, made.width, made.height)
        }
    }
}

// MARK: passcode

/// The steps of a passcode change. パスコードの変更の手順。
private enum PasscodeStep {
    case current
    case new
    case again
    case panic

    var title: String {
        switch self {
        case .current: return t("現行パスコード")
        case .new: return t("新パスコード")
        case .again: return t("新パスコード（再入力）")
        case .panic: return t("パニック削除 PIN")
        }
    }

    var hint: String {
        switch self {
        case .current, .again: return t("数字 6-32 桁")
        case .new, .panic: return t("空欄確定: 現状維持")
        }
    }
}

struct PasscodeScreen: View {
    @EnvironmentObject private var model: Model
    @State private var step = PasscodeStep.current
    @State private var current = ""
    @State private var new = ""
    @State private var mismatch = false

    var body: some View {
        Frame("config", notice: mismatch ? R.passcodeMismatch : model.notice, keys: []) {
            VStack(alignment: .leading, spacing: 0) {
                Cmd("passcode")
                Spacer().frame(height: Term.length(18))
                Line(step.title, Term.bright)
                // Shown the same whether one is set or not (spec 12.1, item 18).
                // 設定済みかどうかにかかわらず、同じ表示にする。
                Log(.note, step.hint, Term.dim)
                PasscodeWait()
                Keypad(.shuffled, .masked(step == .panic ? "pin" : "passcode"), leave: FnKey(label: t("前頁")) { model.go(.settings) }, onDone: typed)
                    .id(step)
            }
        }
    }

    private func typed(_ digits: String) {
        mismatch = false
        switch step {
        case .current:
            current = digits
            step = .new
        case .new:
            new = digits
            step = digits.isEmpty ? .panic : .again
        case .again:
            mismatch = digits != new
            step = mismatch ? .new : .panic
        case .panic:
            model.changePasscode(current: current, new: new, panicPin: digits)
        }
    }
}

// MARK: voice

/// The voices a message can be sent in, in the order the screens list them. 送れる声。画面に並べる順。
let voicePresets: [(preset: VoicePreset, label: String)] = [
    (.original, t("原音")), (.male, t("男性")), (.female, t("女性")), (.machine, t("機械")),
]

func voiceLabel(_ preset: VoicePreset?) -> String {
    voicePresets.first { $0.preset == preset }?.label ?? t("未選択")
}

struct VoiceSetupScreen: View {
    @EnvironmentObject private var model: Model
    let back: Screen

    var body: some View {
        let cancel = { model.go(back) }
        let items = voicePresets.map { voice in
            MenuItem(label: voice.label, note: voice.preset == model.voicePreset ? t("現在") : "") {
                model.chooseVoice(voice.preset, back)
            }
        }

        Frame(
            "", left: .key(t("取消"), Term.dim, cancel), center: .text(R.voicePreset, Term.bright),
            right: .text(model.voicePreset == nil ? t("初回") : "", Term.dim), notice: model.notice,
            keys: [FnKey(label: t("取消"), color: Term.red, action: cancel)]
        ) {
            VStack(alignment: .leading, spacing: 0) {
                Cmd("voice --init")
                Spacer().frame(height: Term.length(6))
                Line(t("送信音声選択"), Term.bright)
                Spacer().frame(height: Term.length(8))
                Menu(items: items)
            }
        }
    }
}

struct RecordScreen: View {
    @EnvironmentObject private var model: Model
    let back: Screen

    var body: some View {
        let keys = [
            FnKey(label: t("送信"), color: Term.green) { model.sendRecording(back) },
            FnKey(label: t("取消"), color: Term.red) { model.cancelRecording(back) },
        ]

        Frame("", left: .text("● REC", Term.red), right: .text("voice", Term.dim), backdrop: .scope, notice: model.recordFull ? R.voiceFull : model.notice, keys: keys) {
            VStack(alignment: .leading, spacing: 0) {
                // The chat behind, dimmed, as in the mock. 後ろのトークを、薄く出す。モックと同じ。
                MessageList(messages: model.messages, now: model.now(), activity: nil, kind: .direct)
                    .opacity(0.35).allowsHitTesting(false)
                Rule(color: Term.red).padding(.horizontal, -Term.side)
                TimelineView(.periodic(from: .now, by: 0.2)) { _ in
                    let seconds = Int(model.recordedSeconds())
                    let limit = model.voiceLimit()
                    let level = min(max(Int(model.recordedLevel() * Float(meterCells)), 0), meterCells)

                    VStack(alignment: .leading, spacing: 0) {
                        HStack(alignment: .firstTextBaseline) {
                            Text(model.recordFull ? "■ STOP" : "● REC").font(Term.item).foregroundColor(Term.red)
                            Spacer()
                            Text(countdown(seconds)).font(Term.big).foregroundColor(Term.bright)
                                + Text(" / \(countdown(limit))").font(Term.name).foregroundColor(Term.dim)
                        }
                        .padding(.top, Term.length(14))
                        Meter(filled: level, cells: meterCells)
                        Meter(filled: seconds * meterCells / max(limit, 1), cells: meterCells, color: Term.red)
                        (Text("voice=").foregroundColor(Term.dim) + Text(voiceLabel(model.voicePreset)).foregroundColor(Term.green))
                            .font(Term.sized(12))
                            .padding(.vertical, Term.length(8)).padding(.horizontal, Term.length(10))
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .border(Term.line, width: 1)
                            .padding(.vertical, Term.length(10))
                    }
                }
            }
        }
    }
}

private let meterCells = 24

// MARK: before the OS asks

/// Why the app wants a device function. The only way on is "continue": the
/// OS asks next (App Review 5.1.1).
/// 端末の機能を使う理由。先へ進む道は「続行」だけで、次に OS が尋ねる。
struct ReasonScreen: View {
    @EnvironmentObject private var model: Model
    let purpose: Purpose
    let back: Screen

    var body: some View {
        let words = reasonWords(purpose)
        let next = FnKey(label: t("続行"), color: Term.green) { model.reasonRead(back) }

        Frame("", center: .text(words.title, Term.bright), right: .text("", Term.dim), notice: model.notice, keys: [next]) {
            VStack(alignment: .leading, spacing: 0) {
                Cmd(words.command)
                Log(.note, words.use, Term.text)
                Log(.note, words.kept, Term.dim)
                Log(.note, R.reasonNext, Term.dim)
            }
        }
    }
}

private func reasonWords(_ purpose: Purpose) -> (title: String, command: String, use: String, kept: String) {
    switch purpose {
    case .camera: return (t("カメラ"), "camera", R.cameraUse, R.cameraKept)
    case .microphone: return (t("マイク"), "mic", R.micUse, R.micKept)
    }
}

// MARK: help

/// One line of the legend: the mark, then what it means. 凡例の 1 行。印と、その意味。
private struct Legend<Mark: View>: View {
    let meaning: String
    @ViewBuilder let mark: () -> Mark

    var body: some View {
        HStack(alignment: .center, spacing: 0) {
            HStack(spacing: Term.length(3), content: mark)
                .font(Term.body).foregroundColor(Term.green)
                .frame(width: Term.length(104), alignment: .leading)
            Text(meaning).font(Term.body).foregroundColor(Term.text)
            Spacer(minLength: 0)
        }
        .padding(.leading, Term.length(16)).padding(.vertical, Term.length(2.5))
    }
}

private struct Heading: View {
    let text: String

    var body: some View {
        Line(text, Term.bright).padding(.top, Term.length(10))
    }
}

/// The first page of the help: what the icons mean, as in the mock. ヘルプの 1 ページ目。アイコンの意味。モックと同じ。
private struct HelpLegend: View {
    var body: some View {
        Heading(text: t("確認段階"))
        Legend(meaning: t("対面記号照合済")) { Icon(.users, Term.green) }
        Legend(meaning: t("遠隔。招待 + 合言葉登録")) { Icon(.globe) }
        Legend(meaning: t("紹介登録")) { Icon(.forward) }
        Heading(text: t("状態"))
        Legend(meaning: t("未読数")) {
            Icon(.message, Term.green)
            Text("2").font(Term.sized(11, .bold)).foregroundColor(.black).padding(.horizontal, Term.length(5)).background(Term.green)
        }
        Legend(meaning: t("画像")) { Icon(.image) }
        Legend(meaning: t("保管役")) { Icon(.mailbox) }
        Legend(meaning: t("未配達・待機")) { Icon(.clock) }
        Legend(meaning: t("送出済。到達不明")) { Icon(.send) }
        Legend(meaning: t("到達")) { Icon(.check, Term.green) }
        Legend(meaning: t("既読")) { Icon(.eye, Term.green) }
        Legend(meaning: t("音声。▶ 再生")) {
            Icon(.mic)
            Text("▶")
        }
        Heading(text: t("時間"))
        Legend(meaning: t("消去残時間")) {
            Icon(.flame, Term.warn)
            Text("24:00").foregroundColor(Term.warn)
        }
        Legend(meaning: t("期限残時間")) {
            Icon(.hourglass, Term.warn)
            Text("47h").foregroundColor(Term.warn)
        }
        Legend(meaning: t("未起動時全消去残日数")) {
            Icon(.skull, Term.warn)
            Text("7d").foregroundColor(Term.warn)
        }
        Heading(text: t("回線"))
        Legend(meaning: t("接続済")) { LinkMark(state: .up).foregroundColor(Term.text) }
        Legend(meaning: t("未接続")) { LinkMark(state: .off) }
        Legend(meaning: t("接続中 · 失敗")) {
            LinkMark(state: .connecting, label: "")
            LinkMark(state: .down, label: "")
        }
        Legend(meaning: t("ローカル。近傍台数")) {
            Icon(.radio, Term.warn)
            Text("LOCAL · 7").foregroundColor(Term.warn)
        }
        Heading(text: t("識別子"))
        Legend(meaning: t("連絡先識別用。照合不可（照合: 絵記号）")) { Text("a3f9:07c2") }
    }
}

struct HelpScreen: View {
    @EnvironmentObject private var model: Model
    let page: Int

    var body: some View {
        let last = helpPages.count
        // The last page names the licences; the texts are one key away.
        // 最後のページがライセンスを挙げる。全文は、そこからキー 1 つ。
        let texts = page == last ? [FnKey(label: t("全文")) { model.go(.licenses(at: nil)) }] : []
        let keys = [
            FnKey(label: t("復帰")) { model.go(.contacts) },
            FnKey(label: t("前頁"), color: page > 0 ? Term.text : Term.line) {
                if page > 0 {
                    model.go(.help(page: page - 1))
                }
            },
            FnKey(label: t("次頁"), color: page < last ? Term.text : Term.line) {
                if page < last {
                    model.go(.help(page: page + 1))
                }
            },
        ] + texts

        Frame("help(\(page + 1))", keys: keys) {
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    Cmd("help")
                    if page == 0 {
                        HelpLegend()
                    } else {
                        ForEach(helpPages[page - 1].indices, id: \.self) { index in
                            Heading(text: helpPages[page - 1][index].heading)
                            ForEach(helpPages[page - 1][index].lines, id: \.self) {
                                Line($0).padding(.leading, Term.length(16))
                            }
                        }
                    }
                    Line(page < last ? t("({0}/{1}) ↓ 次頁", page + 1, last + 1) : "(END)", Term.dim).padding(.top, Term.length(10))
                }
            }
        }
    }
}

// MARK: public mailboxes (spec 6.5)

/// A public mailbox is chosen from the operator's list, or typed (spec 6.5.1). 公開の預かり役を、運営者の一覧から選ぶか、入力する。
struct PublicAddScreen: View {
    @EnvironmentObject private var model: Model
    @State private var address = ""

    var body: some View {
        let keys = [
            FnKey(label: t("前頁")) { model.go(.mailboxes) },
            FnKey(label: t("登録"), color: Term.green) { model.addPublicMailbox(address) },
        ]
        let items = model.officials.filter { !$0.isClosing }.map { entry in
            MenuItem(label: String(entry.onion.prefix(16)) + "…", note: t("公式")) { address = entry.onion }
        }

        Frame("mailbox", backdrop: .rounds, notice: model.notice, keys: keys) {
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    Cmd("mailbox add --public")
                    Line(t(".onion アドレス"), Term.bright)
                    Entry(value: $address, hint: "xxxxxxxx....onion", pasting: .allowed)
                    if !items.isEmpty {
                        Spacer().frame(height: Term.length(8))
                        Menu(items: items)
                    }
                    if model.officialsLoading {
                        Log(.note, t("公式一覧: 更新中"), Term.dim)
                    }
                    Spacer().frame(height: Term.length(10))
                    Log(.warn, t("運営者可視: 接続時刻、箱数、預入時刻"))
                    Log(.note, t("不可視: 内容、連絡先、IP アドレス"), Term.dim)
                    Log(.note, t("登録時ー計算（数十秒）。未接続 37 日ー消滅"), Term.dim)
                    Log(.note, R.publicContactsMax, Term.dim)
                }
            }
        }
    }
}

struct MailboxDropScreen: View {
    @EnvironmentObject private var model: Model
    let index: Int
    let mailbox: OwnedMailbox

    var body: some View {
        let keys = [
            FnKey(label: t("取消"), command: "n") { model.go(.mailboxes) },
            FnKey(label: t("解除"), color: Term.red, command: "y") { model.removeMailbox(index) },
        ]

        Frame("mailbox", notice: model.notice, keys: keys) {
            VStack(alignment: .leading, spacing: 0) {
                Cmd("mailbox remove")
                Spacer().frame(height: Term.length(8))
                Box {
                    Text(mailbox.isPublic ? t("公開") : t("自分用")).font(Term.small).foregroundColor(Term.dim)
                    Text(mailbox.label).font(Term.sized(18)).foregroundColor(Term.bright)
                    Text(String(mailbox.onion.prefix(16)) + "…").font(Term.body).foregroundColor(Term.dim)
                }
                Spacer().frame(height: Term.length(10))
                Log(.warn, t("保管中未受信分: 破棄"))
                Log(.note, t("連絡先通知"), Term.dim)
                Spacer().frame(height: Term.length(14))
                Prompt("remove? [y/N]")
            }
        }
    }
}

// MARK: local mode (spec 18, 19)

/// Tor or local mode; the switch is the user's alone (spec 18.1). Tor か、ローカルモードか。切り替えは、利用者だけが行う。
struct ModeScreen: View {
    @EnvironmentObject private var model: Model

    var body: some View {
        let local = model.mode == .local
        let change = local
            ? FnKey(label: t("切替"), color: Term.green, command: "y") { model.changeMode(.internet) }
            : FnKey(label: t("切替"), color: Term.warn, command: "y") { model.changeMode(.local) }

        Frame("mode", notice: model.notice, keys: [FnKey(label: t("取消"), command: "n") { model.start() }, change]) {
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    Cmd("mode")
                    Spacer().frame(height: Term.length(8))
                    choice(1, "INTERNET", t("Tor · 文字 / 音声 / 画像 · 保管役"), Term.bright, current: !local)
                    Spacer().frame(height: Term.length(8))
                    choice(2, "LOCAL", t("BLE · 文字 / 音声 10s · 蓄積転送"), Term.warn, current: local)
                    Spacer().frame(height: Term.length(16))
                    Cmd(local ? "mode internet --confirm" : "mode local --confirm")
                    if !local {
                        Log(.warn, t("BLE 送信開始"), remark: t("· 近傍検出可能"))
                        Log(.warn, t("第三者封筒中継・一時保管"))
                        Log(.warn, t("時刻源: 端末時計"), remark: t("· Tor 検証ー不使用"))
                        Log(.note, t("Tor · 保管役 · 画像 · 招待: 停止"))
                    }
                    Log(.note, t("切替後ー施錠"))
                    Spacer().frame(height: Term.length(12))
                    Prompt(local ? "switch to INTERNET? [y/N]" : "switch to LOCAL? [y/N]")
                }
            }
        }
    }

    // The mode in use says so; the other is the one the key switches to.
    // 使用中のモードには「現在」と出す。もう一方が、キーで切り替わる先。
    private func choice(_ number: Int, _ name: String, _ detail: String, _ color: Color, current: Bool) -> some View {
        Box(color: current ? Term.line : Term.warn) {
            HStack(alignment: .firstTextBaseline, spacing: Term.length(4)) {
                Text(current ? "" : ">").foregroundColor(Term.green)
                Text("[\(number)]").foregroundColor(Term.dim)
                Text(name).font(Term.sized(16)).foregroundColor(color)
                Spacer()
                Text(current ? t("現在") : t("選択中")).foregroundColor(current ? Term.green : Term.dim)
            }
            .font(Term.body)
            Text(detail).font(Term.small).foregroundColor(Term.dim)
        }
    }
}

/// The envelopes as a file the system's own screens save and open. OS の画面で保存し、開く、封筒のファイル。
private struct EnvelopeFile: FileDocument {
    static let readableContentTypes = [UTType.data]
    let bytes: Data

    init(bytes: Data) {
        self.bytes = bytes
    }

    init(configuration: ReadConfiguration) throws {
        bytes = configuration.file.regularFileContents ?? Data()
    }

    func fileWrapper(configuration: WriteConfiguration) throws -> FileWrapper {
        FileWrapper(regularFileWithContents: bytes)
    }
}

/// What this device carries, and the way by file (spec 18.5, 19). この端末が運んでいるものと、ファイルでの受け渡し。
struct RelayScreen: View {
    @EnvironmentObject private var model: Model
    @State private var saving: EnvelopeFile?
    @State private var exporting = false
    @State private var importing = false

    var body: some View {
        let keys = [
            FnKey(label: t("復帰")) { model.go(.contacts) },
            FnKey(label: t("書出")) { export() },
            FnKey(label: t("読込")) { importing = true },
        ]

        Frame("relay", notice: model.notice, keys: keys) {
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    Cmd("relay status")
                    if let status = model.relay {
                        let filled = min(Int(status.held) * relayCells / max(Int(status.capacity), 1), relayCells)
                        Sec(t("保管"))
                        Meter(filled: filled, cells: relayCells, label: "\(status.held) / \(status.capacity)")
                        Ln(label: t("自分宛"), value: "\(status.ours)", valueColor: Term.green)
                        Ln(label: t("自分送出"), value: "\(status.sent)")
                        Ln(label: t("保持"), value: "24h", valueColor: Term.dim)
                        Sec(t("受渡"))
                        Ln(label: t("送出 / 受領"), value: "\(status.given) / \(status.taken)")
                        Sec(t("近傍"))
                        Ln(label: t("端末"), value: t("{0} 台", model.nearby))
                    }
                    Sec(t("ファイル"))
                    Ln(label: t("書出"), value: t("保管分全件"), valueColor: Term.dim) { export() }
                    Ln(label: t("読込"), valueColor: Term.dim) { importing = true }
                    Log(.warn, R.fileDelete)
                }
            }
        }
        .fileExporter(isPresented: $exporting, document: saving, contentType: .data, defaultFilename: "envelopes.scx") {
            switch $0 {
            case .success: model.say(R.fileSaved)
            case .failure: model.say(R.failed)
            }
        }
        .fileImporter(isPresented: $importing, allowedContentTypes: [.data]) { picked in
            guard case let .success(url) = picked else {
                return
            }
            read(url)
        }
    }

    private func export() {
        guard let bytes = model.exportEnvelopes() else {
            model.say(R.failed)
            return
        }
        saving = EnvelopeFile(bytes: bytes)
        exporting = true
    }

    // A file outside the app is read under the access the picker granted.
    // アプリの外のファイルは、選択の画面が与えた許可の下で読む。
    private func read(_ url: URL) {
        let granted = url.startAccessingSecurityScopedResource()
        defer {
            if granted {
                url.stopAccessingSecurityScopedResource()
            }
        }
        guard let bytes = envelopes(in: url) else {
            model.say(R.failed)
            return
        }
        model.importEnvelopes(bytes)
    }

    // One byte past the limit is read, to tell a larger file: that is no file of envelopes.
    // 上限より 1 バイト多く読み、大きすぎるファイルを見分ける。それは封筒のファイルではない。
    private func envelopes(in url: URL) -> Data? {
        guard let file = try? FileHandle(forReadingFrom: url) else {
            return nil
        }
        defer { try? file.close() }
        let read = (try? file.read(upToCount: envelopeFileMax + 1)) ?? nil

        return read.flatMap { $0.count > envelopeFileMax ? nil : $0 }
    }
}

private let relayCells = 20
