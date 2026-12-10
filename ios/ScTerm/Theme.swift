import SwiftUI

/// Which sizes the screens use. 画面が使う大きさ。
enum Look: String {
    /// The sizes of the approved mock: the small option. 承認済みのモックの大きさ。小さめの選択肢。
    case mock
    /// Larger text and keys, for reading and touch: the default. 読みやすく押しやすい大きさ。既定。
    case roomy

    // Kept outside the vault: the lock screen is drawn before it opens.
    // 保管庫の外に置く。施錠の画面は、保管庫を開く前に描く。
    private static let key = "look"

    static var saved: Look {
        UserDefaults.standard.string(forKey: key).flatMap(Look.init(rawValue:)) ?? .roomy
    }

    func save() {
        UserDefaults.standard.set(rawValue, forKey: Look.key)
    }

    static func forget() {
        UserDefaults.standard.removeObject(forKey: key)
    }
}

/// Whether a chat draws its moving backdrop. トークに、動く背景を描くか。
enum TalkGround: String {
    case shown
    case hidden

    // Outside the vault, like the sizes: a taste, not a secret.
    // 大きさと同じく、保管庫の外に置く。好みであって、秘密ではない。
    private static let key = "talkGround"

    static var saved: TalkGround {
        UserDefaults.standard.string(forKey: key).flatMap(TalkGround.init(rawValue:)) ?? .shown
    }

    func save() {
        UserDefaults.standard.set(rawValue, forKey: TalkGround.key)
    }

    static func forget() {
        UserDefaults.standard.removeObject(forKey: key)
    }
}

/// Colours and sizes of the "D 端末" theme, taken from the approved mock
/// (mock-app/tools/screens). 承認済みのモック「D 端末」の配色と大きさ。
enum Term {
    static var look = Look.saved
    static var talkGround = TalkGround.saved

    /// How strongly the backdrop shows behind the lines of a chat: faint, so
    /// that it does not get in the way of reading.
    /// トークの行の後ろの、背景の濃さ。読む邪魔にならないよう、薄くする。
    static var chatFade: Double { talkGround == .shown ? 0.65 : 0 }

    static let back = Color.black
    static let text = Color(red: 0xAA / 255, green: 0xB7 / 255, blue: 0xAF / 255)
    static let bright = Color(red: 0xD6 / 255, green: 0xE2 / 255, blue: 0xDA / 255)
    static let green = Color(red: 0x4A / 255, green: 0xF2 / 255, blue: 0xA1 / 255)
    static let warn = Color(red: 0xE8 / 255, green: 0xC5 / 255, blue: 0x47 / 255)
    static let red = Color(red: 0xFF / 255, green: 0x5A / 255, blue: 0x4F / 255)
    /// Lines between the bars and the body. 帯と本文の間の線。
    static let line = Color(red: 0x1C / 255, green: 0x26 / 255, blue: 0x20 / 255)
    /// Lines between rows. 行の間の線。
    static let faint = Color(red: 0x11 / 255, green: 0x18 / 255, blue: 0x14 / 255)
    /// The border of boxes and fields. 枠と入力欄の線。
    static let box = Color(red: 0x2A / 255, green: 0x3A / 255, blue: 0x30 / 255)
    /// The ground of the chosen row. 選択中の行の地。
    static let chosen = Color(red: 0x06 / 255, green: 0x12 / 255, blue: 0x0C / 255)

    // The mock's grey is too dark to read at small sizes (contrast 3.1 on
    // black); the roomy look uses a lighter one (5.8).
    // モックの灰色は、小さい文字では暗くて読みにくい（黒地との対比 3.1）。案では明るい灰色（5.8）。
    static var dim: Color {
        look == .mock
            ? Color(red: 0x55 / 255, green: 0x62 / 255, blue: 0x5A / 255)
            : Color(red: 0x7A / 255, green: 0x8A / 255, blue: 0x80 / 255)
    }

    /// How much larger the roomy look draws. 案での拡大率。
    static var scale: CGFloat { look == .mock ? 1 : 1.2 }

    static var tiny: Font { sized(10) }
    static var small: Font { sized(11) }
    static var body: Font { sized(13) }
    static var name: Font { sized(14) }
    static var item: Font { sized(15) }
    static var big: Font { sized(34) }

    /// A size of the mock, scaled by the look. モックでの大きさ。見た目の設定で拡大する。
    static func sized(_ size: CGFloat, _ weight: Font.Weight = .regular) -> Font {
        Font.custom(fontName, fixedSize: (size * scale).rounded()).weight(weight)
    }

    /// A length of the mock, scaled by the look. モックでの長さ。見た目の設定で拡大する。
    static func length(_ points: CGFloat) -> CGFloat {
        (points * scale).rounded()
    }

    /// The least height of a row or key that is pressed: none in the mock, a
    /// finger's width in the roomy look.
    /// 押す行やキーの最小の高さ。モックでは指定なし。案では指の幅。
    static var touch: CGFloat? { look == .mock ? nil : 48 }
    /// How strongly the moving backdrops show behind text. 文字の後ろの、動く背景の濃さ。
    static var backdropFade: Double { look == .mock ? 1 : 0.55 }

    static let fontName = "M PLUS 1 Code"
    /// The side margin of every screen. どの画面でも同じ、左右の余白。
    static let side: CGFloat = 16
}

/// The line icons of the mock (Lucide, ISC). モックの線画アイコン（Lucide、ISC）。
enum IconName: String {
    case check
    case clock
    case enter = "corner_down_left"
    case delete
    case eye
    case flame
    case forward
    case globe
    case hourglass
    case image
    case mailbox
    case message = "message_square"
    case mic
    case radio
    case send
    case skull
    case users
}

struct Icon: View {
    let name: IconName
    var color = Term.text
    var size: CGFloat = 16

    init(_ name: IconName, _ color: Color = Term.text, size: CGFloat = 16) {
        self.name = name
        self.color = color
        self.size = size
    }

    var body: some View {
        Image(name.rawValue).renderingMode(.template).resizable().foregroundColor(color)
            .frame(width: Term.length(size), height: Term.length(size))
    }
}

/// A function key in the bottom bar. 下の帯のファンクションキー。
struct FnKey {
    let label: String
    var color = Term.text
    /// What the key types at the prompt; by its label when nil. プロンプトに打つ文字。nil ならラベルから決める。
    var command: String?
    let action: () -> Void
}

struct Line: View {
    let text: String
    var color = Term.text
    var font = Term.body

    init(_ text: String, _ color: Color = Term.text, _ font: Font = Term.body) {
        self.text = text
        self.color = color
        self.font = font
    }

    var body: some View {
        Text(text).font(font).foregroundColor(color).lineSpacing(Term.length(4))
            .padding(.vertical, Term.length(2.5))
            .frame(maxWidth: .infinity, alignment: .leading)
    }
}

/// The command a screen stands for, as a shell would show it. 画面を表すコマンド。シェル風に出す。
struct Cmd: View {
    let text: String

    init(_ text: String) {
        self.text = text
    }

    var body: some View {
        // Tests tell the screens apart by this line. 試験は、この行で画面を見分ける。
        Typed(text: "$ \(text)").accessibilityIdentifier("title")
    }
}

/// The mark at the head of a log line. ログの行の先頭の印。
enum Mark: String {
    case ok = "[ ok ]"
    case busy = "[ .. ]"
    case warn = "[warn]"
    case fail = "[fail]"
    case note = "[ -- ]"

    var color: Color {
        switch self {
        case .ok, .busy: return Term.green
        case .warn: return Term.warn
        case .fail: return Term.red
        case .note: return Term.dim
        }
    }
}

/// One log line: a mark, the text, and a dim remark. ログの 1 行。印、文、灰色の添え書き。
struct Log: View {
    let mark: Mark
    let text: String
    var color = Term.text
    var remark = ""

    init(_ mark: Mark, _ text: String, _ color: Color = Term.text, remark: String = "") {
        self.mark = mark
        self.text = text
        self.color = color
        self.remark = remark
    }

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 0) {
            // The gap goes with the mark: a wrapped line starts under the text.
            // 空きは印の側に付ける。折り返した行は、文の下から始まる。
            Text("\(mark.rawValue) ").foregroundColor(mark.color)
            // The mark is not part of the name tests look a line up by.
            // 印は、試験が行を探すときの名前に含めない。
            (Text(text).foregroundColor(color) + Text(remark.isEmpty ? "" : " \(remark)").foregroundColor(Term.dim))
                .accessibilityIdentifier(text)
        }
        .font(Term.body).lineSpacing(Term.length(4))
        .padding(.vertical, Term.length(2.5))
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

/// A log line whose mark moves while work is going on, so a wait does not
/// look like a fault. 作業中に印が動くログの行。待ちが故障に見えないようにする。
struct Working: View {
    let text: String

    var body: some View {
        TimelineView(.periodic(from: .now, by: Self.step)) { moment in
            let index = Int(moment.date.timeIntervalSinceReferenceDate / Self.step) % Self.marks.count

            HStack(alignment: .firstTextBaseline, spacing: 0) {
                Text("\(Self.marks[index]) ").foregroundColor(Term.green)
                Text(text).foregroundColor(Term.text)
            }
            .font(Term.body)
            .padding(.vertical, Term.length(2.5))
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    // A star that runs to and fro, as a boot log's does. 起動ログのように、星が行き来する。
    private static let marks = ["[*   ]", "[ *  ]", "[  * ]", "[   *]", "[  * ]", "[ *  ]"]
    private static let step = 0.12
}

/// A piece of text that acts when tapped, tall enough for a finger. 押すと動く文字。指で押せる高さにする。
struct Tap: View {
    let text: String
    var color = Term.text
    var font = Term.body
    let action: () -> Void

    var body: some View {
        Press(Verb.of(text), action: action) {
            Text(text).font(font).foregroundColor(color).padding(.vertical, Self.pad)
                .frame(minHeight: Term.touch).contentShape(Rectangle())
        }
        .accessibilityIdentifier(text)
    }

    private static let pad: CGFloat = 8
}

struct Rule: View {
    var color = Term.line

    var body: some View {
        color.frame(height: 1)
    }
}

/// The name of a group of rows, as `[通信]`. 行のまとまりの名前。`[通信]` の形。
struct Sec: View {
    let title: String

    init(_ title: String) {
        self.title = title
    }

    var body: some View {
        Text("[\(title)]").font(Term.small).foregroundColor(Term.dim)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.top, Term.length(10)).padding(.bottom, Term.length(2))
            .accessibilityIdentifier("[\(title)]")
    }
}

/// A row with a name on the left and its value on the right; it opens
/// something when it has an action. 左に名前、右に値の行。動作があれば、押すと開く。
struct Ln: View {
    let label: String
    var value = ""
    var labelColor = Term.text
    var valueColor = Term.bright
    var icon: IconName?
    var action: (() -> Void)?

    var body: some View {
        if let action {
            Press("select \(label)", action: action) { row(arrow: " >") }.accessibilityIdentifier(label)
        } else {
            row(arrow: "")
        }
    }

    private func row(arrow: String) -> some View {
        VStack(spacing: 0) {
            HStack(alignment: .center, spacing: Term.length(4)) {
                Text(label).foregroundColor(labelColor)
                Spacer(minLength: Term.length(8))
                if let icon {
                    Icon(icon, valueColor)
                }
                Text(value + arrow).foregroundColor(valueColor).multilineTextAlignment(.trailing)
            }
            .font(Term.body)
            .padding(.vertical, Term.length(9))
            .frame(minHeight: action == nil ? nil : Term.touch)
            Rule(color: Term.faint)
        }
        .contentShape(Rectangle())
    }
}

/// One choice of a menu. メニューの選択肢 1 つ。
struct MenuItem {
    let label: String
    var note = ""
    var icon: IconName?
    var iconColor = Term.text
    let action: () -> Void
}

/// A numbered menu; a tap on a row takes it. 番号つきのメニュー。行を押すと、その行を選ぶ。
struct Menu: View {
    let items: [MenuItem]

    var body: some View {
        VStack(spacing: 0) {
            Rule(color: Term.faint)
            ForEach(items.indices, id: \.self) { index in
                Press("\(index + 1)", action: items[index].action) { row(index) }
                    .accessibilityIdentifier("> \(items[index].label)")
            }
        }
    }

    private func row(_ index: Int) -> some View {
        let item = items[index]

        return VStack(spacing: 0) {
            HStack(alignment: .center, spacing: 0) {
                Text(">").foregroundColor(Term.green).frame(width: Term.length(18), alignment: .leading)
                Text("[\(index + 1)]").foregroundColor(Term.dim).frame(width: Term.length(30), alignment: .leading)
                Text(item.label).font(Term.item).foregroundColor(Term.bright)
                Spacer(minLength: Term.length(8))
                if let icon = item.icon {
                    Icon(icon, item.iconColor)
                }
                Text(item.note).font(Term.small).foregroundColor(Term.dim).multilineTextAlignment(.trailing)
            }
            .font(Term.body)
            .padding(.vertical, Term.length(13)).padding(.horizontal, Term.length(8))
            Rule(color: Term.faint)
        }
        .contentShape(Rectangle())
    }
}

/// A bordered box, for what a screen is about. 枠。その画面の主題を入れる。
struct Box<Content: View>: View {
    var color = Term.box
    @ViewBuilder let content: () -> Content

    var body: some View {
        VStack(alignment: .leading, spacing: 0, content: content)
            .padding(.vertical, Term.length(12)).padding(.horizontal, Term.length(14))
            .frame(maxWidth: .infinity, alignment: .leading)
            .border(color, width: 1)
    }
}

/// A bar of blocks, as `████░░░░ 72%`. ブロックの棒。
struct Meter: View {
    let filled: Int
    let cells: Int
    var label = ""
    var color = Term.green

    var body: some View {
        let done = min(max(filled, 0), cells)

        HStack(alignment: .firstTextBaseline, spacing: Term.length(6)) {
            (Text(String(repeating: "█", count: done)).foregroundColor(color)
                + Text(String(repeating: "░", count: cells - done)).foregroundColor(Term.dim))
                .font(Term.sized(18)).lineLimit(1)
            Text(label).font(Term.name).foregroundColor(Term.bright)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.vertical, Term.length(4))
    }
}

/// The icon and colour of a way of verifying. 確認の段階のアイコンと色。
func verifyIcon(_ level: VerifyLevel) -> (name: IconName, color: Color) {
    switch level {
    case .inPerson: return (.users, Term.green)
    case .remote: return (.globe, Term.text)
    case .introduced: return (.forward, Term.text)
    }
}

/// A key that destroys something asks twice. The second press counts only
/// after a pause: the confirming label appears where the first press landed,
/// and a double tap must not confirm.
/// 何かを消すキーは、2 回押させる。2 回目は、少し間を置いてからだけ数える。確認の表示は
/// 1 回目に押した場所に出るので、2 度押しで確定させない。
struct Confirm {
    private(set) var armed = false
    private var armedAt = Date.distantPast

    mutating func arm() {
        armed = true
        armedAt = Date()
    }

    /// Arms at the first press; true when a later press confirms. 1 回目で確認待ちにする。後の押下が確定なら真。
    mutating func pressed() -> Bool {
        if !armed {
            arm()
            return false
        }

        return Date().timeIntervalSince(armedAt) >= Self.pause
    }

    private static let pause = 1.0
}

func countdown(_ seconds: Int) -> String {
    String(format: "%d:%02d", seconds / 60, seconds % 60)
}

// MARK: the frame

/// One end of the top bar. 上の帯の片側。
enum BarItem {
    /// The link: `■ TOR`, or `LOCAL · n` in local mode. 回線。`■ TOR`、ローカルモードでは `LOCAL · n`。
    case link
    /// The link before the vault is open: nothing is connected. 解錠前の回線。何もつながっていない。
    case linkOff
    case text(String, Color)
    case key(String, Color, () -> Void)
    /// A name with its identifier; it opens the details when tapped. 名前と識別子。押すと詳細を開く。
    case title(String, String, () -> Void)
    /// A countdown beside the flame: time until erased. 炎と残り時間。消去まで。
    case erase(String)
    /// Days until everything is erased when the app is not opened. 開かないと全消去されるまでの日数。
    case wipe(Int)
    case none
}

/// The square that tells the state of the Tor link. Tor の回線の状態を表す四角。
enum LinkState {
    case up
    case connecting
    case down
    case off

    var color: Color {
        switch self {
        case .up: return Term.green
        case .connecting: return Term.warn
        case .down: return Term.red
        case .off: return Term.dim
        }
    }
}

struct LinkMark: View {
    let state: LinkState
    var label = "TOR"

    var body: some View {
        HStack(spacing: Term.length(5)) {
            Group {
                if state == .off {
                    Rectangle().stroke(Term.dim, lineWidth: 1)
                } else {
                    state.color
                }
            }
            .frame(width: Term.length(7), height: Term.length(7))
            if !label.isEmpty {
                Text(label).foregroundColor(state == .up ? Term.text : state.color)
            }
        }
    }
}

private struct BarPart: View {
    @EnvironmentObject private var model: Model
    let item: BarItem
    let name: String

    var body: some View {
        switch item {
        case .link: link
        case .linkOff: LinkMark(state: .off)
        case let .text(text, color): Text(text).foregroundColor(color).lineLimit(1).accessibilityIdentifier(name)
        case let .key(label, color, action):
            Press(Verb.of(label), action: action) {
                Text(label).foregroundColor(color).padding(.vertical, 8).padding(.trailing, 8)
                    .frame(minWidth: Term.touch, minHeight: Term.touch, alignment: .leading).contentShape(Rectangle())
            }
            .accessibilityIdentifier(label)
        case let .title(label, mark, action):
            Press("info", action: action) {
                HStack(alignment: .firstTextBaseline, spacing: Term.length(6)) {
                    Text(label).font(Term.name).foregroundColor(Term.bright).lineLimit(1)
                    Text(mark).foregroundColor(Term.dim)
                }
                .padding(.vertical, 8).frame(minHeight: Term.touch).contentShape(Rectangle())
            }
            .accessibilityIdentifier(name)
        case let .erase(left):
            HStack(spacing: Term.length(3)) {
                Icon(.flame, Term.warn, size: 14)
                Text(left).foregroundColor(Term.warn)
            }
        case let .wipe(days):
            HStack(spacing: Term.length(3)) {
                Icon(.skull, Term.warn, size: 14)
                Text("\(days)d").foregroundColor(Term.warn)
            }
        case .none: EmptyView()
        }
    }

    // Local mode shows on every screen, with the devices in reach.
    // ローカルモードであることを、届く範囲の端末の数と一緒に、どの画面にも出す。
    @ViewBuilder private var link: some View {
        if model.mode == .local {
            HStack(spacing: Term.length(4)) {
                Icon(.radio, Term.warn, size: 14)
                Text("LOCAL · \(model.nearby)").foregroundColor(Term.warn)
            }
            .accessibilityElement(children: .combine)
            .accessibilityIdentifier("local")
        } else {
            LinkMark(state: model.linkState)
        }
    }
}

extension Model {
    /// The Tor link as the bar shows it. 帯に出す Tor の回線の状態。
    var linkState: LinkState {
        if reach == .offline {
            return .down
        }

        return connecting ? .connecting : .up
    }
}

/// The frame every screen shares: top bar, body, notice line, function keys,
/// and the keyboard of the open field at the foot.
/// どの画面にも共通の枠。上の帯、本文、知らせの 1 行、ファンクションキー、下端に開いた入力欄の
/// キーボード。
struct Frame<Content: View>: View {
    @EnvironmentObject private var model: Model
    @EnvironmentObject private var pads: PadHost
    var left = BarItem.link
    var center = BarItem.none
    let right: BarItem
    var backdrop = Backdrop.none
    var notice = ""
    /// Keys per row of the bottom bar; more keys wrap. 下の帯の 1 行のキーの数。超えた分は次の行。
    var keysPerRow = 4
    let keys: [FnKey]
    @ViewBuilder let content: () -> Content
    @State private var ownPrompt = false

    init(
        _ name: String, left: BarItem = .link, center: BarItem = .none, right: BarItem? = nil,
        backdrop: Backdrop = .none, notice: String = "", keysPerRow: Int = 4, keys: [FnKey],
        @ViewBuilder content: @escaping () -> Content
    ) {
        self.left = left
        self.center = center
        self.right = right ?? .text(name, Term.dim)
        self.backdrop = backdrop
        self.notice = notice
        self.keysPerRow = keysPerRow
        self.keys = keys
        self.content = content
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            TopBar(left: left, center: center, right: right)
            if model.mode != .local, model.reach == .offline {
                Log(.fail, R.offline, Term.red).padding(.horizontal, Term.side)
            }

            content()
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
                .padding(.horizontal, Term.side)
                .padding(.top, Term.length(12))
                .modifier(PrintDown())
                .onPreferenceChange(OwnPrompt.self) { ownPrompt = $0 }

            if !notice.isEmpty {
                HStack(alignment: .firstTextBaseline, spacing: 0) {
                    Text("[warn] ").foregroundColor(Term.warn)
                    Text(notice).foregroundColor(Term.bright).accessibilityIdentifier("notice")
                }
                .font(Term.body)
                .padding(.horizontal, Term.side).padding(.vertical, Term.length(6))
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            // The field being typed into is the prompt while its keyboard is open.
            // キーボードが開いている間は、入力中の欄がプロンプトの役をする。
            if pads.pad == nil, !ownPrompt {
                ShellLine()
            }
            FnBar(keys: keys, perRow: keysPerRow, height: pads.pad == nil ? Term.length(52) : Term.length(40))
            OpenPadKeys()
        }
        .modifier(Glow())
        .background(BackdropView(kind: backdrop).opacity(Term.backdropFade))
        .background(Term.back.ignoresSafeArea())
    }
}

struct TopBar: View {
    let left: BarItem
    let center: BarItem
    let right: BarItem

    var body: some View {
        VStack(spacing: 0) {
            ZStack {
                HStack {
                    BarPart(item: left, name: "bar")
                    Spacer()
                    BarPart(item: right, name: "status")
                }
                BarPart(item: center, name: "name")
            }
            .font(Term.small)
            .padding(.horizontal, Term.side)
            .frame(minHeight: Term.length(34))
            Rule()
        }
    }
}

/// The function keys: cells divided by lines, as in the mock. ファンクションキー。モックと同じ、線で区切ったマス。
struct FnBar: View {
    let keys: [FnKey]
    var perRow = 4
    var height = Term.length(52)

    var body: some View {
        let rows = stride(from: 0, to: keys.count, by: perRow).map { Array(keys[$0..<min($0 + perRow, keys.count)]) }

        VStack(spacing: 0) {
            ForEach(rows.indices, id: \.self) { index in
                Rule()
                HStack(spacing: 0) {
                    ForEach(rows[index].indices, id: \.self) { column in
                        if column > 0 {
                            Term.line.frame(width: 1)
                        }
                        cell(rows[index][column])
                    }
                }
                .frame(height: height)
            }
        }
    }

    private func cell(_ key: FnKey) -> some View {
        Press(key.command ?? Verb.of(key.label), action: key.action) {
            // Brackets, as a text screen draws a button. 括弧つき。文字だけの画面でのボタンの描き方。
            Text("[\(key.label)]").font(Term.body).foregroundColor(key.color).lineLimit(1).minimumScaleFactor(0.7)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .contentShape(Rectangle())
        }
        .accessibilityIdentifier(key.label)
    }
}
