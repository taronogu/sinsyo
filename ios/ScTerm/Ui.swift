import SwiftUI

// The screens follow the approved mock (mock-app/tools/screens, "D 端末"):
//
//   top bar      link state on the left, the screen's name on the right
//   body         `$ command`, then log lines, rows and boxes
//   bottom bar   function keys in cells
//
// 画面は、承認済みのモック（mock-app/tools/screens の「D 端末」）に合わせる。上の帯は左に回線の
// 状態、右に画面の名前。本文は `$ コマンド`、ログの行、行と枠。下の帯はマスのファンクションキー。

/// What is going on with incoming messages. 受け取りの進み具合。
struct InboxLine: View {
    let activity: ActivityRow?
    // A chat shows the inbox only while something may still be missing.
    // トークでは、まだ届いていないものがありうる間だけ、受け取りの状態を出す。
    static let unsettled: [InboxState?] = [.lost, .down, .connecting, .collecting]

    var body: some View {
        switch activity?.inbox {
        case .lost: Log(.warn, R.inboxLost, Term.warn)
        case .down: Log(.warn, R.inboxDown, Term.warn)
        case .connecting: Working(text: R.inboxConnecting)
        case .collecting: Working(text: R.inboxCollecting)
        case .watching: Log(.ok, R.inboxWatching, Term.dim)
        case .noMailbox: Log(.note, R.inboxNone, Term.dim)
        case nil: EmptyView()
        }
    }
}

/// What is going on with the messages to the contact on screen. 表示中の相手への送出の進み具合。
struct OutboundLine: View {
    let activity: ActivityRow?
    let now: UInt64
    let sendNow: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            switch activity?.outbound {
            case .connecting: Working(text: R.outConnecting)
            case .depositing: Working(text: R.outDepositing)
            case .needsLink: Log(.warn, R.outNeedsLink, Term.warn)
            case .held: held
            case .down: waiting(R.outDown)
            case .idle, nil: EmptyView()
            }
            switch activity?.link {
            case .dialing: Working(text: activity?.outbound == .needsLink ? R.linkDialingNeeded : R.linkDialing)
            case .waiting: Log(.note, R.linkWaiting, Term.dim)
            case .up, .closed, nil: EmptyView()
            }
        }
    }

    // The delay the user chose is running: when the next message leaves, and a way to send it now.
    // 利用者が選んだ時間差の途中。次に出る時刻と、今すぐ送る手段。
    private var held: some View {
        let until = activity?.heldUntil ?? 0
        let left = until > now ? Int(until - now) : 0

        return waiting("\(R.held) \(countdown(left))")
    }

    private func waiting(_ text: String) -> some View {
        HStack(spacing: 0) {
            Log(.warn, text, Term.warn)
            Tap(text: "[\(R.sendNow)]", color: Term.green, action: sendNow)
        }
    }
}

// MARK: the keypad

/// Digit order of the on-screen keypad. 画面の数字キーの並び。
enum KeyOrder {
    /// New order every time, for passcodes (spec 7.7). 開くたびに変える。パスコード用。
    case shuffled
    /// 1 to 9 then 0, for exchange codes. 1〜9、0 の順。鍵交換の番号用。
    case fixed
}

/// How the keypad shows what was typed. 入力した数字の見せ方。
enum KeyEcho {
    /// One `*` a digit, after a name: `passcode: **`. 1 桁につき `*` を 1 つ。名前の後に出す。
    case masked(String)
    /// The digits themselves, large, in threes. 数字そのもの。大きく、3 桁ずつ。
    case digits
}

/// Digits are typed here, never through the OS keyboard. The keys sit at the
/// foot of the screen, edge to edge, as in the mock.
/// 数字はここで入力し、OS のキーボードを通さない。キーは、モックと同じく、画面の下端に端から
/// 端まで並ぶ。
struct Keypad: View {
    let echo: KeyEcho
    /// A key above the pad, on the left: the way out. キーの上、左側に置くキー。抜ける手段。
    var leave: FnKey?
    let onDone: (String) -> Void
    @State private var typed = ""
    @State private var digits: [Character]

    init(_ order: KeyOrder, _ echo: KeyEcho, leave: FnKey? = nil, onDone: @escaping (String) -> Void) {
        let base = Array("1234567890")
        self.echo = echo
        self.leave = leave
        self.onDone = onDone
        _digits = State(initialValue: order == .shuffled ? base.shuffled() : base)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            shown.accessibilityIdentifier("typed").preference(key: OwnPrompt.self, value: true)
            Spacer(minLength: Term.length(8))
            if let leave {
                Tap(text: leave.label, color: leave.color, action: leave.action)
            }
            VStack(spacing: 0) {
                ForEach(0..<3, id: \.self) { row in
                    Rule()
                    HStack(spacing: 0) {
                        ForEach(0..<3, id: \.self) { column in
                            divider(column)
                            digitKey(digits[row * 3 + column])
                        }
                    }
                    .frame(height: Self.keyHeight)
                }
                Rule()
                HStack(spacing: 0) {
                    PadKey(name: t("訂正"), icon: .delete, sound: sound) { typed = String(typed.dropLast()) }
                    Term.line.frame(width: 1)
                    digitKey(digits[9])
                    Term.line.frame(width: 1)
                    PadKey(name: t("確定"), icon: .enter, sound: sound) {
                        onDone(typed)
                        typed = ""
                    }
                }
                .frame(height: Self.keyHeight)
            }
            .padding(.horizontal, -Term.side)
        }
    }

    private static var keyHeight: CGFloat { Term.length(64) }

    @ViewBuilder private func divider(_ column: Int) -> some View {
        if column > 0 {
            Term.line.frame(width: 1)
        }
    }

    @ViewBuilder private var shown: some View {
        Blink { phase in
            switch echo {
            case let .masked(name):
                (Text("\(name): ").foregroundColor(Term.bright)
                    + Text(String(repeating: "*", count: typed.count)).foregroundColor(Term.bright).tracking(Term.length(5))
                    + Text("▮").foregroundColor(phase.color))
                    .font(Term.sized(22))
            case .digits:
                (Text(grouped(typed)).foregroundColor(Term.bright) + Text("▮").foregroundColor(phase.color))
                    .font(Term.sized(44)).tracking(Term.length(4))
            }
        }
    }

    private func digitKey(_ digit: Character) -> PadKey {
        PadKey(name: String(digit), icon: nil, sound: sound) { typed.append(digit) }
    }

    private var sound: PressSound {
        if case .masked = echo {
            return .silent
        }
        return .key
    }
}

/// Digits in threes: `482 913`. 数字を 3 桁ずつに区切る。
func grouped(_ digits: String) -> String {
    stride(from: 0, to: digits.count, by: 3)
        .map { String(digits.dropFirst($0).prefix(3)) }
        .joined(separator: " ")
}

private struct PadKey: View {
    let name: String
    let icon: IconName?
    let sound: PressSound
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Group {
                if let icon {
                    Icon(icon, Term.text, size: 24)
                } else {
                    Text(name).font(Term.sized(24, .medium)).foregroundColor(Term.bright)
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .contentShape(Rectangle())
        }
        .buttonStyle(TermPress(sound: sound))
        // The two keys drawn as icons have no text to read out. アイコンだけのキーには、読み上げる文字がない。
        .accessibilityLabel(name)
        .accessibilityIdentifier("key \(name)")
    }
}

// MARK: set-up, unlock, wait

// The version comes from the build: the bar and the store listing cannot drift apart.
// 版はビルドから取る。帯の表示と、ストアの表示がずれない。
private let appName = "sinsyo \(Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? "")"

/// The bar before the vault is open: the app's name, and no link. 解錠前の帯。アプリの名前と、未接続の回線。
private func closedBar<Content: View>(
    _ backdrop: Backdrop = .none, notice: String = "", keys: [FnKey] = [], @ViewBuilder content: @escaping () -> Content
) -> Frame<Content> {
    Frame("", left: .text(appName, Term.dim), right: .linkOff, backdrop: backdrop, notice: notice, keys: keys, content: content)
}

struct SetupScreen: View {
    @EnvironmentObject private var model: Model
    @State private var route: Route?
    @State private var bridgesEntered = false

    var body: some View {
        if let chosen = route {
            if chosen == .obfs4, !bridgesEntered {
                SetupBridges(back: { route = nil }, done: { bridgesEntered = true })
            } else {
                SetupPasscode(route: chosen)
            }
        } else {
            // A new device may become a mailbox only, instead (spec 6.1).
            // 新しい端末は、代わりに、預かり専用にもできる。
            SetupRoute(stage: .firstRun, keys: [FnKey(label: t("保管専用化")) { model.go(.keeperSetup) }]) { route = $0 }
        }
    }
}

/// The ways to Tor, as a menu. Tor へのつなぎ方のメニュー。
private func routeItems(_ choose: @escaping (Route) -> Void) -> [MenuItem] {
    [
        MenuItem(label: t("直接接続"), note: "Tor") { choose(.direct) },
        MenuItem(label: t("Snowflake 経由"), note: "bridge") { choose(.snowflake) },
        MenuItem(label: t("obfs4 ブリッジ経由"), note: "bridge") { choose(.obfs4) },
    ]
}

private struct RouteNotes: View {
    var body: some View {
        Log(.warn, t("直接: Tor 利用、通信事業者判明"))
        Log(.note, t("Snowflake: ビデオ通話偽装。設定不要"), Term.dim)
        Log(.note, t("obfs4: 入手済ブリッジ行貼付"), Term.dim)
    }
}

/// A mailbox-only device needs only a way to Tor. 預かり専用の端末に要るのは、Tor へのつなぎ方だけ。
struct KeeperSetupScreen: View {
    @EnvironmentObject private var model: Model
    @State private var bridges = false

    var body: some View {
        if bridges {
            SetupBridges(back: { bridges = false }, done: { model.startKeeper(.obfs4) })
        } else {
            let items = routeItems { chosen in
                if chosen == .obfs4 {
                    bridges = true
                } else {
                    model.startKeeper(chosen)
                }
            }

            closedBar(notice: model.notice, keys: [FnKey(label: t("前頁")) { model.go(.setup) }]) {
                ScrollView {
                    VStack(alignment: .leading, spacing: 0) {
                        Cmd("setup mailbox")
                        Line(t("本端末ー保管専用化"), Term.bright)
                        Log(.note, t("別端末不在中着信ー7 日間保管"), Term.dim)
                        Log(.warn, R.keeperOpenOnly)
                        Log(.warn, t("通常利用復帰: 要全データ消去"))
                        Spacer().frame(height: Term.length(12))
                        Menu(items: items)
                    }
                }
            }
        }
    }
}

/// The mailbox this device keeps: its pairing code, then what it holds.
/// While it is on screen the device does not lock itself, and the lines
/// move a little now and then so the screen does not burn in (spec 6.1).
/// この端末の預かり役。組み合わせの QR、その後は保管の状況。表示中は端末を自動でロック
/// させず、画面の焼き付きを避けるため、行を時々少し動かす。
struct KeeperScreen: View {
    @EnvironmentObject private var model: Model

    var body: some View {
        // Shown stopped only after a start failed or was given up: starting has its own screen.
        // 停止中と出るのは、起動に失敗したか、やめた後だけ。起動中は別の画面。
        let stopped = model.keeper?.running != true
        let retry = FnKey(label: t("再試行"), color: Term.green) { model.start() }
        let keys = (stopped ? [retry] : []) + [FnKey(label: t("全消去"), color: Term.red) { model.go(.keeperLeave) }]

        Frame("mailbox", left: .text(appName, Term.dim), backdrop: .rounds, notice: model.notice, keys: keys) {
            TimelineView(.periodic(from: .now, by: driftSeconds)) { moment in
                lines.offset(y: drift(at: moment.date))
            }
        }
        .onReceive(Timer.publish(every: 1, on: .main, in: .common).autoconnect()) { _ in model.pollKeeper() }
    }

    @ViewBuilder private var lines: some View {
        let status = model.keeper

        ScrollView {
            VStack(alignment: .leading, spacing: 0) {
                Cmd("mailbox serve")
                if status?.running == true {
                    Log(.ok, t("保管役 動作中"))
                } else {
                    Log(.warn, t("保管役 停止中"))
                }
                Log(.warn, R.keeperOpenOnly)
                Log(.note, t("推奨: 「アクセスガイド」"), Term.dim)
                if let status, status.paired {
                    Log(.ok, t("所有者端末ーペアリング済"))
                    ReachLine(reach: status.reach, texts: .serving)
                    Sec(t("保管"))
                    Ln(label: t("保管量"), value: "\(status.storedBytes / bytesPerKib) KiB")
                    Ln(label: t("保管期間"), value: "7d", valueColor: Term.dim)
                    Ln(label: "onion", value: String(status.onion.prefix(16)) + "…", valueColor: Term.dim)
                }
                if let status, let code = status.qr {
                    ReachLine(reach: status.reach, texts: .pairing)
                    Spacer().frame(height: Term.length(8))
                    QrCode(text: code).frame(maxWidth: 260).frame(maxWidth: .infinity)
                    Log(.note, t("10 分毎更新 · 1 回限定 · 第三者提示禁止"), Term.dim)
                    #if SC_TEST
                    // A test cannot point a camera at the code. 試験では、QR にカメラを向けられない。
                    Text(status.reach == .reachable ? code : "").font(.system(size: 1)).foregroundColor(.clear).frame(height: 1)
                        .accessibilityIdentifier("test-keeper-code")
                    #endif
                }
            }
        }
    }

    // A few points up or down, changing every half minute. 30 秒ごとに、数ポイント上下に動かす。
    private func drift(at date: Date) -> CGFloat {
        let step = Int(date.timeIntervalSince1970 / driftSeconds) % driftSteps

        return CGFloat(step) * driftPoints
    }
}

/// Whether the mailbox reached itself through Tor. 預かり役が、Tor を通して自分自身に接続できたか。
private struct ReachLine: View {
    let reach: KeeperReach
    let texts: ReachTexts

    var body: some View {
        switch reach {
        case .publishing: Working(text: texts.publishing)
        case .reachable: Log(.ok, texts.reachable)
        case .lost: Log(.warn, texts.lost, Term.warn)
        }
    }
}

private struct ReachTexts {
    let publishing: String
    let reachable: String
    let lost: String

    static let pairing = ReachTexts(
        publishing: t("公開準備中（約 1 分）。読取不可"),
        reachable: t("読取可。所有者端末: 「保管役 > QR 読取」"),
        lost: t("接続確認不可。再確認中。読取不可")
    )
    static let serving = ReachTexts(
        publishing: t("オニオンサービス公開処理中（通常 1 分以内）"),
        reachable: t("オニオンサービス接続確認済"),
        lost: t("オニオンサービス接続確認不可（再確認中）")
    )
}

struct KeeperLeaveScreen: View {
    @EnvironmentObject private var model: Model
    // The key that opened this screen was in the same place.
    // この画面を開いたキーが、同じ場所にあった。
    @State private var wipe: Confirm = {
        var armed = Confirm()
        armed.arm()
        return armed
    }()

    var body: some View {
        let keys = [
            FnKey(label: t("取消"), command: "n") { model.go(.keeper) },
            FnKey(label: t("全消去"), color: Term.red, command: "y") {
                if wipe.pressed() {
                    model.wipeNow()
                }
            },
        ]

        Frame("mailbox", left: .text(appName, Term.dim), notice: model.notice, keys: keys) {
            VStack(alignment: .leading, spacing: 0) {
                Cmd("mailbox wipe")
                Log(.warn, t("保管役停止。保管中着信ー同時全消去"))
                Log(.warn, t("所有者端末側: 要本保管役解除"))
                Log(.fail, t("復元不可"), Term.red)
                Spacer().frame(height: Term.length(14))
                Prompt("wipe all? [y/N]")
            }
        }
    }
}

private let bytesPerKib: UInt64 = 1024
private let driftSeconds = 30.0
private let driftSteps = 4
private let driftPoints: CGFloat = 6

/// When the way to Tor is chosen; its command names the screen.
/// Tor へのつなぎ方を選ぶ場面。コマンドは画面の名前。
private enum RouteStage: String {
    case firstRun = "setup"
    case later = "tor route"
}

private struct SetupRoute: View {
    @EnvironmentObject private var model: Model
    let stage: RouteStage
    var keys: [FnKey] = []
    let choose: (Route) -> Void

    var body: some View {
        let items = routeItems(choose)

        closedBar(notice: model.notice, keys: keys) {
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    Cmd(stage.rawValue)
                    // Said at first run only: once set up, the keys are made and stay as they are.
                    // 知らせるのは、初回設定だけ。設定が済むと鍵ができ、その後は変わらない。
                    if stage == .firstRun && model.screenLockMissing {
                        Log(.warn, R.noScreenLock, Term.warn)
                        Log(.warn, R.noScreenLockHint, Term.warn)
                    }
                    Spacer().frame(height: Term.length(10))
                    Line(t("Tor 接続方法"), Term.bright)
                    Menu(items: items)
                    Spacer().frame(height: Term.length(10))
                    RouteNotes()
                }
            }
        }
    }
}

private struct SetupBridges: View {
    @EnvironmentObject private var model: Model
    let back: () -> Void
    let done: () -> Void

    var body: some View {
        let keys = [
            FnKey(label: t("前頁"), action: back),
            FnKey(label: t("次頁"), color: Term.green) {
                if let refusal = model.bridgeDraftRefusal {
                    model.say(refusal)
                } else {
                    done()
                }
            },
        ]

        closedBar(notice: model.notice, keys: keys) {
            VStack(alignment: .leading, spacing: 0) {
                Cmd("setup bridges")
                Line(t("obfs4 ブリッジ · 1 行 1 件"), Term.bright)
                Entry(value: $model.bridgeDraft, hint: "obfs4 192.0.2.1:443 ...", pasting: .allowed)
                Log(.note, t("本欄限定: 外部アプリ貼付可"), Term.dim)
            }
        }
    }
}

/// The steps of the first passcode. 最初のパスコードの手順。
private enum SetupStep {
    case new
    case again
    case panic

    var title: String {
        switch self {
        case .new: return t("パスコード設定")
        case .again: return t("パスコード（再入力）")
        case .panic: return t("パニック削除 PIN（任意）")
        }
    }

    var hint: String {
        switch self {
        case .new: return t("数字 6-32 桁。8 桁以上推奨")
        case .again: return t("同一数字再入力")
        case .panic: return t("空欄確定: 省略")
        }
    }

    var prompt: String {
        self == .panic ? "pin" : "passcode"
    }
}

private struct SetupPasscode: View {
    @EnvironmentObject private var model: Model
    let route: Route
    @State private var step = SetupStep.new
    @State private var passcode = ""

    var body: some View {
        closedBar(notice: model.notice) {
            VStack(alignment: .leading, spacing: 0) {
                Cmd("setup passcode")
                Log(.note, t("起動毎必須 · 10 回不一致: 全データ消去"), Term.dim)
                Log(.note, R.setupWipeNote, Term.dim)
                Spacer().frame(height: Term.length(24))
                Line(step.title, Term.bright)
                Log(.note, step.hint, Term.dim)
                // The digits are hidden and the keys move: typed twice, or a
                // slip locks the user out at the next start.
                // 数字は見えず、キーの並びも変わる。2 回入力させないと、打ち間違いで次回から
                // 開けなくなる。
                Keypad(.shuffled, .masked(step.prompt)) { typed in
                    model.say("")
                    typedAtStep(typed)
                }
                // A new pad for each step: the keys move again. 手順ごとに新しいキー。並びも変わる。
                .id(step)
            }
        }
    }

    private func typedAtStep(_ typed: String) {
        switch step {
        case .new:
            passcode = typed
            if Self.digits.contains(typed.count) {
                step = .again
            } else {
                model.say(R.invalid)
            }
        case .again:
            if typed == passcode {
                step = .panic
            } else {
                step = .new
                model.say(R.passcodeMismatch)
            }
        case .panic:
            // Checked before Tor connects, not minutes later. Tor の接続の前に検査する。
            if let refusal = Self.pinRefusal(typed, passcode) {
                model.say(refusal)
                return
            }
            model.setUp(passcode: passcode, panicPin: typed, route: route)
        }
    }

    /// Why the core would refuse this PIN; nothing typed means no PIN.
    /// 共通部品がこの PIN を断る理由。空は「PIN なし」。
    private static func pinRefusal(_ pin: String, _ passcode: String) -> String? {
        if pin.isEmpty {
            return nil
        }
        if !digits.contains(pin.count) {
            return R.invalid
        }

        return pin == passcode ? R.pinSame : nil
    }

    // The same bounds as the prompt and the core. 案内の文と共通部品と同じ範囲。
    private static let digits = 6...32
}

struct LockScreen: View {
    @EnvironmentObject private var model: Model

    var body: some View {
        let erase = FnKey(label: t("全消去"), color: Term.red) { model.go(.lockErase) }

        closedBar(.mapStill, keys: model.vaultBroken ? [erase] : []) {
            VStack(alignment: .leading, spacing: 0) {
                Cmd("boot")
                Log(.ok, "device key")
                // The wait is shown counting down, below. 待ち時間は、下で、減っていく表示にする。
                if !model.notice.isEmpty, !model.notice.hasPrefix(R.passcodeWait) {
                    HStack(alignment: .firstTextBaseline, spacing: 0) {
                        Text("[warn] ").foregroundColor(Term.warn)
                        Text(model.notice).foregroundColor(Term.text).accessibilityIdentifier("notice")
                    }
                    .font(Term.body).padding(.vertical, Term.length(2.5))
                }
                PasscodeWait()
                Spacer().frame(height: Term.length(30))
                Typed(text: "$ unlock").accessibilityIdentifier("title")
                Keypad(.shuffled, .masked("passcode")) { model.unlock($0) }
            }
        }
    }
}

/// Asks before a vault that cannot be opened is erased: without it the only
/// way on would be to delete the app.
/// 開けなくなった保存領域を消す前に確かめる。これがないと、先へ進むにはアプリを消すしかない。
struct LockEraseScreen: View {
    @EnvironmentObject private var model: Model
    // The key that opened this screen was in the same place.
    // この画面を開いたキーが、同じ場所にあった。
    @State private var wipe: Confirm = {
        var armed = Confirm()
        armed.arm()
        return armed
    }()

    var body: some View {
        let keys = [
            FnKey(label: t("取消"), command: "n") { model.go(.lock) },
            FnKey(label: t("全消去"), color: Term.red, command: "y") {
                if wipe.pressed() {
                    model.wipeNow()
                }
            },
        ]

        closedBar(keys: keys) {
            VStack(alignment: .leading, spacing: 0) {
                Cmd("wipe")
                Log(.warn, t("全連絡先・全履歴ー消去。初回設定開始"))
                Log(.fail, t("復元不可"), Term.red)
                Spacer().frame(height: Term.length(14))
                Prompt("wipe all? [y/N]")
            }
        }
    }
}

/// The wait after wrong passcodes, counting down. Asked once per notice and
/// counted here: the answer comes from a file.
/// 誤りの後の待ち時間。減っていく表示。知らせが変わるたびに 1 回だけ尋ね、ここで数える。
/// 答えは、ファイルから読むため。
struct PasscodeWait: View {
    @EnvironmentObject private var model: Model
    @State private var left: UInt64 = 0

    var body: some View {
        // A stack exists even when empty; a task on an empty group never runs.
        // スタックは、空でも存在する。空のグループに付けた処理は、動かない。
        VStack(alignment: .leading, spacing: 0) {
            if left > 0 {
                Log(.warn, "\(R.passcodeWait) \(waitText(left))", Term.warn)
            }
        }
        .task(id: model.notice) {
            left = model.passcodeWait()
            while left > 0 {
                try? await Task.sleep(nanoseconds: 1_000_000_000)
                if Task.isCancelled {
                    return
                }
                left -= 1
            }
        }
    }
}

/// A wait with nothing to choose: what is being done, and for how long.
/// 選ぶもののない待ち。何をしているかと、経過時間。
struct BusyScreen: View {
    @EnvironmentObject private var model: Model
    let text: String
    @State private var started = Date()

    private var busyKeys: [FnKey] {
        if model.connecting {
            return [FnKey(label: R.changeRoute) { model.chooseRoute() }]
        }
        if model.stoppable != nil {
            return [FnKey(label: t("中止"), color: Term.red) { model.stopWait() }]
        }

        return []
    }

    var body: some View {
        // A way to Tor that stopped working must not lock the user out.
        // Tor へのつなぎ方が通じなくなっても、利用者を締め出さない。
        let keys = busyKeys
        let (command, work) = Self.split(text)

        Frame(
            "", left: .text(appName, Term.dim), right: model.connecting ? .link : .text(command, Term.dim),
            backdrop: model.connecting ? .mapLive : .none, keys: keys
        ) {
            VStack(alignment: .leading, spacing: 0) {
                if model.connecting {
                    Cmd("unlock")
                    Log(.ok, "passcode")
                    Spacer().frame(height: Term.length(10))
                    Cmd("tor bootstrap")
                } else {
                    Cmd(command)
                }
                Working(text: work)
                if text == R.publicJoining {
                    Working(text: model.joinText)
                }
                TimelineView(.periodic(from: started, by: 0.5)) { moment in
                    let passed = moment.date.timeIntervalSince(started)

                    // Tor starts at the first setup too, not only after an unlock.
                    // Tor は、解錠の後だけでなく、初回設定でも起動する。
                    if text == R.connecting {
                        TorLines(progress: model.torStatus())
                    } else {
                        Sweep(step: Int(passed * 2))
                    }
                    Log(.note, t("経過 {0} 秒", Int(passed)), Term.dim)
                }
                if model.connecting {
                    Log(.note, R.connectingNote, Term.dim)
                }
            }
        }
    }

    /// `tor: 接続中 ...` gives the command `tor` and the work `接続中`. 文言を、コマンドと作業に分ける。
    private static func split(_ text: String) -> (String, String) {
        let parts = text.components(separatedBy: ": ")
        let work = (parts.last ?? text).replacingOccurrences(of: " ...", with: "")

        return (parts.count > 1 ? parts[0] : "wait", work.isEmpty ? R.working : work)
    }
}

/// The start of Tor as the core reports it: whether a relay answered, the
/// switch to Snowflake, and Arti's estimate as a bar.
/// 共通部品が伝える Tor の起動の様子。中継の応答、Snowflake への切り替え、Arti の見積もりの棒。
private struct TorLines: View {
    let progress: TorProgress

    var body: some View {
        if progress.detour {
            Log(.warn, R.torDetour)
        }
        if progress.answered {
            Log(.ok, R.torAnswered)
        } else {
            Working(text: R.torAnswerWait)
        }
        Meter(filled: Int(progress.percent) * Self.cells / Self.full, cells: Self.cells, label: "\(progress.percent)%")
    }

    private static let cells = 22
    private static let full = 100
}

/// A bar whose lit part moves along: work without a known end. 光る部分が動く棒。終わりの分からない作業。
private struct Sweep: View {
    let step: Int

    var body: some View {
        let at = step % (Self.cells + Self.lit)
        let cells = (0..<Self.cells).map { $0 < at && $0 >= at - Self.lit }

        cells.reduce(Text("")) { $0 + Text($1 ? "█" : "░").foregroundColor($1 ? Term.green : Term.dim) }
            .font(Term.sized(18)).lineLimit(1)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.vertical, Term.length(4))
    }

    private static let cells = 22
    private static let lit = 6
}

/// Another way to Tor, after the passcode: while connecting, or from the settings.
/// パスコードの後で、Tor へのつなぎ方を変える。接続中、または設定から。
struct RerouteScreen: View {
    @EnvironmentObject private var model: Model
    @State private var route: Route?

    var body: some View {
        if route == nil {
            // Without any way to Tor, the app can still open in local mode (spec 18.2).
            // Tor へのつなぎ方がなくても、ローカルモードでは開ける。
            let keys = [
                FnKey(label: t("前頁")) { model.keepRoute() },
                FnKey(label: R.openLocal, color: Term.warn) { model.go(.modeChoice) },
            ]
            SetupRoute(stage: .later, keys: keys) { chosen in
                if chosen == .obfs4 {
                    route = chosen
                } else {
                    model.reroute(chosen)
                }
            }
        } else {
            SetupBridges(back: { route = nil }, done: { model.reroute(.obfs4) })
        }
    }
}

// MARK: contacts and key exchange

struct ContactsScreen: View {
    @EnvironmentObject private var model: Model

    // A radio that is down is said for as long as it lasts; any other notice comes first.
    // 無線が動いていない間は、理由を出し続ける。ほかの知らせがあれば、そちらを先に出す。
    private var notice: String {
        guard model.notice.isEmpty, let fault = model.radioFault else {
            return model.notice
        }

        return fault == .denied ? R.bluetoothNeeded : R.noBluetooth
    }

    var body: some View {
        let local = model.mode == .local
        let keys = [
            FnKey(label: t("追加"), color: Term.green) { model.go(.add) },
            FnKey(label: R.groupName) { model.go(.groupNew) },
            FnKey(label: t("一斉")) { model.go(.broadcast) },
            FnKey(label: R.mode, color: local ? Term.warn : Term.text) { model.go(.modeChoice) },
            FnKey(label: t("設定")) { model.go(.settings) },
            FnKey(label: "help") { model.go(.help(page: 0)) },
            FnKey(label: t("施錠"), color: Term.red) { model.lockNow() },
        ]

        Frame("", right: .wipe(model.wipeDays), backdrop: local ? .radar : .rain, notice: notice, keys: keys) {
            VStack(alignment: .leading, spacing: 0) {
                Cmd("contacts")
                ScrollView {
                    LazyVStack(spacing: 0) {
                        ForEach(model.contacts, id: \.id) { contact in
                            ContactLine(contact: contact) { model.openChat(contact) }
                        }
                        ForEach(model.groups, id: \.chat) { group in
                            GroupLine(group: group) { open(group) }
                        }
                        if !model.offers.isEmpty {
                            offers
                        }
                        if model.contacts.isEmpty, model.groups.isEmpty {
                            Log(.note, t("連絡先ー未登録。「追加」ー登録"), Term.dim).padding(.horizontal, Term.side)
                        }
                        foot(local)
                    }
                }
                .padding(.horizontal, -Term.side)
                // A text for many is sent from here; nothing leaves once the app is closed (decision D310).
                // 一斉送信はここから送る。閉じると送出が止まる。
                if model.activity?.unsent == true {
                    Log(.warn, R.unsentKeepOpen, Term.warn)
                }
            }
        }
    }

    private var offers: some View {
        Press("intro --list", action: { model.go(.offers) }) {
            VStack(spacing: 0) {
                HStack(spacing: Term.length(6)) {
                    Icon(.forward)
                    Text(t("紹介")).foregroundColor(Term.text)
                    Text("·").foregroundColor(Term.dim)
                    Text(t("{0} 件", model.offers.count)).foregroundColor(Term.text)
                    Spacer()
                    Icon(.hourglass, Term.warn, size: 14)
                }
                .font(Term.body)
                .padding(.vertical, Term.length(10)).padding(.horizontal, Term.side)
                Rule(color: Term.faint)
            }
            .contentShape(Rectangle())
        }
        .accessibilityIdentifier("offers")
    }

    // Local mode has no mailboxes; it shows what this device carries instead.
    // ローカルモードには預かり役がない。代わりに、この端末が運んでいるものを出す。
    @ViewBuilder private func foot(_ local: Bool) -> some View {
        if local {
            Press("relay status", action: { model.showRelay() }) {
                HStack(spacing: Term.length(6)) {
                    Text(R.relay).foregroundColor(Term.dim)
                    // Verbatim: a localized text would group the digits ("2,000").
                    // そのまま出す。翻訳用の文字列にすると、桁区切りが付く。
                    Text(verbatim: "\(model.relay?.held ?? 0)").foregroundColor(Term.bright)
                    Text(verbatim: "/ \(model.relay?.capacity ?? 0)").foregroundColor(Term.dim)
                    Text(">").foregroundColor(Term.green)
                    Spacer()
                }
                .font(Term.small).padding(.vertical, Term.length(10)).padding(.horizontal, Term.side)
                .contentShape(Rectangle())
            }
            .accessibilityIdentifier(R.relay)
        } else {
            Press("mailbox", action: { model.go(.mailboxes) }) {
                HStack(alignment: .center, spacing: Term.length(6)) {
                    Icon(.mailbox, Term.dim, size: 14)
                    MailboxState(activity: model.activity)
                    Spacer()
                    Text(">").foregroundColor(Term.dim)
                }
                .font(Term.small).padding(.vertical, Term.length(10)).padding(.horizontal, Term.side)
                .contentShape(Rectangle())
            }
            .accessibilityIdentifier(R.mailboxName)
        }
    }

    private func open(_ group: GroupRow) {
        if group.invited {
            model.go(.groupInvite(group))
        } else {
            model.openGroup(group.chat, group.name)
        }
    }
}

/// The own mailbox in one line: a square for its state, and what is going on.
/// 自分の預かり役を 1 行で。状態の四角と、今していること。
private struct MailboxState: View {
    let activity: ActivityRow?

    var body: some View {
        switch activity?.inbox {
        case .lost: LinkMark(state: .down, label: R.inboxLost)
        case .down: LinkMark(state: .down, label: R.inboxDown)
        case .connecting: LinkMark(state: .connecting, label: R.inboxConnecting)
        case .collecting: LinkMark(state: .connecting, label: R.inboxCollecting)
        case .watching: LinkMark(state: .up, label: R.inboxWatching)
        case .noMailbox, nil: LinkMark(state: .off, label: R.inboxNone)
        }
    }
}

/// The columns of a row in the list of contacts, as in the mock. 連絡先の一覧の行の列。モックと同じ。
private struct ListRow<Name: View>: View {
    let mark: String
    let unread: UInt32
    let verify: VerifyLevel?
    let chosen: Bool
    @ViewBuilder let name: () -> Name

    var body: some View {
        VStack(spacing: 0) {
            HStack(alignment: .center, spacing: 0) {
                // Larger text leaves no room for a column of fingerprints: it goes under the name.
                // 文字を大きくすると、指紋の列の幅が足りない。名前の下に置く。
                if Term.look == .mock {
                    Text(mark).font(Term.small).foregroundColor(Term.dim).frame(width: Term.length(86), alignment: .leading)
                    name().frame(maxWidth: .infinity, alignment: .leading)
                } else {
                    VStack(alignment: .leading, spacing: 2) {
                        name()
                        Text(mark).font(Term.small).foregroundColor(Term.dim)
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
                HStack(spacing: Term.length(4)) {
                    if unread > 0 {
                        Icon(.message, Term.green)
                        Text(verbatim: "\(unread)").font(Term.sized(11, .bold)).foregroundColor(.black)
                            .padding(.horizontal, Term.length(5)).background(Term.green)
                    }
                }
                .frame(width: Term.length(64), alignment: .leading)
                Group {
                    if let verify {
                        Icon(verifyIcon(verify).name, verifyIcon(verify).color)
                    }
                }
                .frame(width: Term.length(40), alignment: .trailing)
            }
            .padding(.vertical, Term.look == .mock ? 11 : 8).padding(.horizontal, Term.side)
            Rule(color: Term.faint)
        }
        .background(chosen ? Term.chosen : Color.clear)
        .contentShape(Rectangle())
    }
}

private struct GroupLine: View {
    let group: GroupRow
    let open: () -> Void

    var body: some View {
        Press("group \(group.name)", action: open) {
            ListRow(mark: "grp", unread: group.unread, verify: nil, chosen: false) {
                HStack(alignment: .firstTextBaseline, spacing: Term.length(6)) {
                    Text(group.name).font(Term.name).foregroundColor(Term.bright).lineLimit(1)
                    if group.invited {
                        Text(R.groupInvited).font(Term.small).foregroundColor(Term.warn)
                    } else {
                        Text(t("{0}人", Int(group.others) + 1)).font(Term.small).foregroundColor(Term.dim)
                    }
                }
            }
        }
        .accessibilityIdentifier("group \(group.name)")
    }
}

private struct ContactLine: View {
    let contact: ContactRow
    let open: () -> Void

    var body: some View {
        Press("talk \(contact.fingerprint)", action: open) {
            ListRow(mark: contact.fingerprint, unread: contact.unread, verify: contact.verify, chosen: contact.unread > 0) {
                HStack(alignment: .firstTextBaseline, spacing: Term.length(6)) {
                    Text(contact.label).font(Term.name).foregroundColor(Term.bright).lineLimit(1)
                    if contact.receiveBroken {
                        Text(R.receiveBrokenMark).font(Term.small).foregroundColor(Term.warn)
                    }
                    if contact.peerNewer {
                        Text(R.peerNewerMark).font(Term.small).foregroundColor(Term.warn)
                    }
                }
            }
        }
        .accessibilityIdentifier("contact \(contact.label)")
    }
}

func sasText(_ sas: [Int]) -> String {
    let table = sasEmoji()

    return sas.map { table[$0 % table.count] }.joined(separator: " ")
}

/// The four pictures to compare, numbered, in boxes, as in the mock.
/// 照合する 4 つの絵。番号つきの枠に入れる。モックと同じ。
struct SasGrid: View {
    let sas: [Int]

    var body: some View {
        let table = sasEmoji()
        let gap = Term.length(6)

        VStack(spacing: gap) {
            ForEach(0..<2, id: \.self) { row in
                HStack(spacing: gap) {
                    ForEach(0..<2, id: \.self) { column in
                        let index = row * 2 + column
                        cell(index, index < sas.count ? table[sas[index] % table.count] : "")
                    }
                }
            }
        }
        .accessibilityElement(children: .ignore)
        .accessibilityIdentifier("sas")
        .accessibilityLabel(sasText(sas))
    }

    private func cell(_ index: Int, _ picture: String) -> some View {
        ZStack(alignment: .topLeading) {
            Text(picture).font(.system(size: Term.length(50))).frame(maxWidth: .infinity, maxHeight: .infinity)
            Text("[\(index + 1)]").font(Term.small).foregroundColor(Term.dim).padding(.leading, 8).padding(.top, 4)
        }
        .frame(height: Term.length(118))
        .border(Term.box, width: 1)
    }
}

/// The bar of the screens of an exchange in person: its name and the step. 対面の鍵交換の画面の帯。名前と手順。
private func kxFrame<Content: View>(
    _ step: String, notice: String = "", keys: [FnKey], @ViewBuilder content: @escaping () -> Content
) -> Frame<Content> {
    Frame("", left: .text(t("鍵交換"), Term.bright), right: .text(step, Term.dim), notice: notice, keys: keys, content: content)
}

struct KxRoleScreen: View {
    @EnvironmentObject private var model: Model

    var body: some View {
        let items = [
            MenuItem(label: t("番号表示"), note: t("表示側")) { model.exchangeAsA() },
            MenuItem(label: t("番号入力"), note: t("入力側")) { model.exchangeAsB() },
        ]

        Frame("add", notice: model.notice, keys: [FnKey(label: t("前頁")) { model.go(.add) }]) {
            VStack(alignment: .leading, spacing: 0) {
                Cmd("kx")
                Spacer().frame(height: Term.length(8))
                Menu(items: items)
                Spacer().frame(height: Term.length(10))
                Log(.note, t("Bluetooth 使用 · 位置情報不使用"), Term.dim)
            }
        }
    }
}

private func stopKey(_ model: Model) -> [FnKey] {
    [FnKey(label: t("中止"), color: Term.red) { model.cancelExchange() }]
}

/// The made-up IDs of the two devices of an exchange, side by side. 交換する 2 台の疑似 ID を並べる。
private struct IdPair: View {
    let mine: String
    let theirs: String

    var body: some View {
        Box {
            HStack(alignment: .center) {
                side(R.me, mine, Term.bright, .leading)
                Text("⇄").font(Term.body).foregroundColor(Term.dim)
                side(t("相手"), theirs, Term.green, .trailing)
            }
        }
    }

    private func side(_ title: String, _ id: String, _ color: Color, _ edge: HorizontalAlignment) -> some View {
        VStack(alignment: edge, spacing: 0) {
            Text(title).font(Term.small).foregroundColor(Term.dim)
            Text(id.isEmpty ? "----" : id).font(Term.sized(30)).tracking(Term.length(3)).foregroundColor(id.isEmpty ? Term.dim : color)
        }
        .frame(maxWidth: .infinity, alignment: edge == .leading ? .leading : .trailing)
    }
}

struct KxShowScreen: View {
    @EnvironmentObject private var model: Model
    @State private var shown = Date()

    var body: some View {
        kxFrame(t("手順 1/3 番号"), keys: stopKey(model)) {
            VStack(alignment: .leading, spacing: 0) {
                Cmd("kx --show")
                Log(.ok, t("番号生成"))
                Spacer().frame(height: Term.length(8))
                IdPair(mine: model.kxPseudoId, theirs: "")
                Spacer().frame(height: Term.length(22))
                Line(t("相手入力用番号"), Term.dim)
                Text(grouped(model.kxDigits)).font(Term.sized(56)).tracking(Term.length(3)).foregroundColor(Term.bright)
                    .minimumScaleFactor(0.6).lineLimit(1)
                TimelineView(.periodic(from: shown, by: 1)) { moment in
                    Line(codeLife(shown, moment.date), Term.warn)
                }
                Spacer().frame(height: Term.length(22))
                Working(text: t("相手入力待機"))
            }
        }
    }
}

struct KxPickScreen: View {
    @EnvironmentObject private var model: Model

    var body: some View {
        kxFrame(t("手順 1/3 近接検出"), keys: stopKey(model)) {
            VStack(alignment: .leading, spacing: 0) {
                Cmd("ble scan --sort rssi")
                ForEach(model.kxPeers) { peer in
                    Press("kx --pick", action: { model.pick(peer) }) {
                        HStack(spacing: 0) {
                            Text(">").foregroundColor(Term.green).frame(width: Term.length(28), alignment: .leading)
                            Text(peer.pseudoId).font(Term.sized(20)).tracking(Term.length(2)).foregroundColor(Term.green)
                                .frame(width: Term.length(96), alignment: .leading)
                            Text("\(peer.rssi) dBm").foregroundColor(Term.dim)
                            Spacer()
                        }
                        .font(Term.body).padding(.vertical, Term.length(11))
                        .contentShape(Rectangle())
                    }
                    .accessibilityIdentifier(peer.pseudoId)
                }
                Spacer().frame(height: Term.length(10))
                Working(text: model.kxPeers.isEmpty ? t("探索中。要端末近接") : t("探索中"))
                Log(.note, t("相手画面同一 ID ー選択"), Term.dim)
            }
        }
    }
}

struct KxInputScreen: View {
    @EnvironmentObject private var model: Model

    var body: some View {
        kxFrame(t("手順 2/3 番号"), notice: model.notice, keys: []) {
            VStack(alignment: .leading, spacing: 0) {
                Cmd("kx --join")
                Log(.ok, t("{0} 接続済", model.kxPseudoId))
                Spacer().frame(height: Term.length(22))
                Line(t("相手画面番号"), Term.dim)
                Keypad(.fixed, .digits, leave: stopKey(model)[0]) { model.enterDigits($0) }
            }
        }
    }
}

struct KxVerifyScreen: View {
    @EnvironmentObject private var model: Model

    var body: some View {
        // Far apart, the two cannot hold the screens side by side: the
        // contact is registered unverified, and nothing asks for "same".
        // 遠隔では画面を並べられない。「一致」を求めず、未確認で登録する。
        let remote = model.kxPeer == .remote
        let keys = [
            FnKey(label: remote ? t("中止") : t("不一致"), color: Term.red) { model.emojiDiffer() },
            FnKey(label: remote ? t("続行") : t("一致"), color: Term.green) { model.emojiMatch() },
        ]

        kxFrame(remote ? t("手順 3/3 登録") : t("手順 3/3 照合"), keys: keys) {
            VStack(alignment: .leading, spacing: 0) {
                Cmd("kx --verify")
                Log(.ok, t("鍵確立"))
                Spacer().frame(height: Term.length(10))
                Line(remote ? R.kxRemoteNote : t("相手画面照合（順序同一）"), Term.bright)
                Spacer().frame(height: Term.length(8))
                SasGrid(sas: model.kxSas)
                Spacer().frame(height: Term.length(10))
                Log(.warn, remote ? R.kxRemoteWarn : t("不一致 → 中間者介入。登録中止"))
            }
        }
    }
}

struct KxNameScreen: View {
    @EnvironmentObject private var model: Model
    @State private var name = ""

    var body: some View {
        let keys = [
            FnKey(label: t("省略")) { model.nameContact("") },
            FnKey(label: t("保存"), color: Term.green) { model.nameContact(name) },
        ]

        Frame("", left: .text(t("鍵交換"), Term.bright), right: .text(t("完了"), Term.green), notice: model.notice, keys: keys) {
            VStack(alignment: .leading, spacing: 0) {
                Cmd("name")
                Log(.ok, t("照合一致 · 登録"))
                Spacer().frame(height: Term.length(18))
                Line(t("呼称"), Term.dim)
                Entry(value: $name, hint: t("名前"))
            }
        }
    }
}

// MARK: chat

/// How messages reach the contact now. 今、メッセージが相手に届く経路。
private func wayText(_ activity: ActivityRow?) -> String {
    if activity?.link == .up {
        return t("直接")
    }
    if activity?.away == .mailbox {
        return t("保管役経由")
    }

    // No mailbox on the other side: nothing leaves before a link is up.
    // 相手側に預かり役がない。接続ができるまで、何も出ていかない。
    return R.linkOnly
}

struct ChatScreen: View {
    @EnvironmentObject private var model: Model
    let contact: Int64
    let label: String

    var body: some View {
        let mark = model.contact(contact)?.fingerprint ?? ""
        let via = model.mode == .local ? "" : wayText(model.activity)

        Talk(
            title: .title(label, mark) { model.go(.contact(contact)) }, way: via, heading: "", kind: .direct
        ) { model.send(contact, $0) }
    }
}

struct GroupScreen: View {
    @EnvironmentObject private var model: Model
    let chat: Int64
    let name: String

    var body: some View {
        let linked = model.members.filter { $0.contact != nil }.count
        let heading = t("{0}人 · 接続 {1}/{2}", model.members.count, linked, max(model.members.count - 1, 0))

        Talk(
            title: .title(name, "grp") { model.showGroupInfo(chat, name) }, way: "", heading: heading, kind: .group
        ) { model.sendToGroup(chat, $0) }
    }
}

extension Model {
    /// A message of one's own is still on this device. 自分のメッセージが、まだ端末にある。
    var hasUnsent: Bool {
        messages.contains { $0.outgoing && $0.delivery == .waiting }
    }

    /// Nothing from the contact on screen can be read any more (spec 8.1).
    /// 表示中の相手からのものは、もう読めない。
    var receiveBroken: Bool {
        guard case let .chat(contact, _) = screen else {
            return false
        }

        return self.contact(contact)?.receiveBroken ?? false
    }

    /// The contact on screen sent what only a newer version reads (spec 10).
    /// 表示中の相手が、新しい版でしか読めないものを送ってきた。
    var peerNewer: Bool {
        guard case let .chat(contact, _) = screen else {
            return false
        }

        return self.contact(contact)?.peerNewer ?? false
    }

    /// A talk shows a time that runs down: until erasure, or until a held message leaves.
    /// トークに、減っていく時間が出ている（消去まで、または時間差送信まで）。
    var countsDown: Bool {
        activity?.outbound == .held || messages.contains { $0.delivery == .read || $0.delivery == .seen }
    }

    /// Work that stops when the display goes dark is running: the display
    /// stays on meanwhile.
    /// 画面が消えると止まる作業の最中。その間は、画面を消さない。
    var staysAwake: Bool {
        switch screen {
        case .busy, .enrolWait, .keeper, .qrShow, .scan, .inviteShow, .kxShow, .kxPick, .kxInput, .kxVerify:
            return true
        case .chat, .group:
            return hasUnsent
        default:
            return false
        }
    }
}

/// How long the code on show still holds (spec 11, 60 s). 表示中の番号の残り時間。
private func codeLife(_ shown: Date, _ now: Date) -> String {
    let left = max(0, R.codeLifeSecs - Int(now.timeIntervalSince(shown)))

    return left > 0 ? t("{0} {1} 秒 · 発声禁止", R.codeLife, left) : R.codeOver
}

/// Whose messages a chat holds. トークの種類。
enum TalkKind {
    case direct
    case group
}

/// The chat itself, laid out as the mock: bar, lines, progress, the entry
/// with its send key, then the picture and record keys.
/// トークの本体。モックの配置。帯、行、進み具合、送信キーつきの入力欄、画像と録音のキー。
private struct Talk: View {
    @EnvironmentObject private var model: Model
    @EnvironmentObject private var pads: PadHost
    let title: BarItem
    let way: String
    let heading: String
    let kind: TalkKind
    let send: (String) -> Bool
    @State private var draft = ""
    @State private var picking = false

    var body: some View {
        let local = model.mode == .local

        VStack(alignment: .leading, spacing: 0) {
            TopBar(left: .key(t("退室"), Term.dim) { model.closeChat() }, center: title, right: local ? .link : .text(way, Term.dim))
            if !local, model.reach == .offline {
                Log(.fail, R.offline, Term.red).padding(.horizontal, Term.side)
            }
            if !heading.isEmpty {
                Text(heading).font(Term.tiny).foregroundColor(Term.dim)
                    .padding(.horizontal, Term.side).padding(.vertical, Term.length(6))
                    .accessibilityIdentifier("status")
                Rule()
            }
            // The trusted time, refreshed every second while a countdown is
            // on show; otherwise the whole list would be drawn again for nothing.
            // 信頼できる時刻。残り時間を出している間だけ毎秒更新する（一覧全体の描き直しを避ける）。
            TimelineView(.periodic(from: .now, by: model.countsDown ? 1 : Self.idleTick)) { _ in
                let now = model.now()

                VStack(alignment: .leading, spacing: 0) {
                    MessageList(messages: model.messages, now: now, activity: model.activity, kind: kind)
                        .padding(.top, Term.length(6))
                    if InboxLine.unsettled.contains(model.activity?.inbox) {
                        InboxLine(activity: model.activity)
                    }
                    OutboundLine(activity: model.activity, now: now) { model.syncNow() }
                    // Nothing leaves once the app is closed (decision D310). 閉じると送出が止まる。
                    if model.hasUnsent {
                        Log(.warn, R.unsentKeepOpen, Term.warn)
                    }
                    if model.receiveBroken {
                        Log(.warn, R.receiveBroken, Term.warn)
                    }
                    if model.peerNewer {
                        Log(.warn, R.peerNewer, Term.warn)
                    }
                }
                .padding(.horizontal, Term.side)
            }
            .modifier(PrintDown())
            if !model.notice.isEmpty {
                HStack(alignment: .firstTextBaseline, spacing: 0) {
                    Text("[warn] ").foregroundColor(Term.warn)
                    Text(model.notice).foregroundColor(Term.bright).accessibilityIdentifier("notice")
                }
                .font(Term.body).padding(.horizontal, Term.side).padding(.vertical, Term.length(4))
            }
            Rule()
            foot(local)
            OpenPadKeys()
        }
        .modifier(Glow())
        .background(BackdropView(kind: local ? .radar : .globe).opacity(Term.chatFade))
        .background(Term.back.ignoresSafeArea())
        .modifier(PicturePick(picking: $picking))
    }

    private static let idleTick = 30.0

    private func foot(_ local: Bool) -> some View {
        VStack(spacing: Term.length(8)) {
            Entry(value: $draft, hint: t("メッセージ")) {
                Button(action: sendDraft) {
                    Text(t("送信")).font(Term.small).foregroundColor(draft.isEmpty ? Term.dim : Term.green)
                        .padding(.vertical, Term.length(8)).padding(.leading, Term.length(8)).contentShape(Rectangle())
                }
                .buttonStyle(TermPress()).accessibilityIdentifier("送信")
            }
            if pads.pad == nil {
                media(local)
            }
        }
        .padding(.horizontal, Term.side).padding(.top, Term.length(10)).padding(.bottom, Term.length(8))
    }

    // Local mode carries no pictures (spec 18.4). ローカルモードでは、画像を運ばない。
    private func media(_ local: Bool) -> some View {
        HStack(spacing: Term.length(8)) {
            Button {
                if !local {
                    model.say(R.pictureNote)
                    picking = true
                }
            } label: {
                Text(R.picture).strikethrough(local).foregroundColor(local ? Term.dim : Term.text)
                    .padding(.horizontal, Term.length(12)).frame(height: Term.length(44)).border(Term.box, width: 1)
                    .contentShape(Rectangle())
            }
            .buttonStyle(TermPress()).accessibilityIdentifier(R.picture)
            Button { model.record() } label: {
                (Text("● \(R.record)").foregroundColor(Term.red) + Text(local ? "  10s" : "").foregroundColor(Term.dim))
                    .frame(maxWidth: .infinity).frame(height: Term.length(44)).border(Term.red, width: 1)
                    .contentShape(Rectangle())
            }
            .buttonStyle(TermPress()).accessibilityIdentifier(R.record)
            #if SC_TEST
            // Test builds only: a picture and a voice message without the
            // picker and the microphone, which an automated test cannot drive.
            // 試験版だけ。選択画面とマイクを使わずに、画像と音声を送る。自動の試験では操作できない。
            Tap(text: "test-picture", color: Term.line, font: Term.tiny) {
                let (rgba, edge) = testPicture()
                model.sendPicture(rgba, edge, edge)
            }
            Tap(text: "test-voice", color: Term.line, font: Term.tiny) { model.sendTestVoice() }
            #endif
        }
        .font(Term.sized(12, .medium))
    }

    // A text that could not be queued stays in the entry. 受け付けられなかった文は、入力欄に残す。
    private func sendDraft() {
        if !draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty, send(draft) {
            draft = ""
        }
    }
}

#if SC_TEST
private func testPicture() -> (Data, Int) {
    let edge = 320
    var rgba = Data(capacity: edge * edge * 4)
    for y in 0..<edge {
        for x in 0..<edge {
            rgba.append(contentsOf: [UInt8(x % 256), UInt8(y % 256), UInt8((x + y) % 256), 255])
        }
    }

    return (rgba, edge)
}
#endif

struct MessageList: View {
    @EnvironmentObject private var model: Model
    let messages: [MessageRow]
    let now: UInt64
    let activity: ActivityRow?
    let kind: TalkKind

    var body: some View {
        ScrollViewReader { proxy in
            ScrollView {
                LazyVStack(spacing: 0) {
                    ForEach(messages.indices, id: \.self) { index in
                        line(index).id(messages[index].id)
                    }
                }
            }
            .onAppear { toLast(proxy) }
            .onChange(of: messages.count) { _ in toLast(proxy) }
        }
    }

    @ViewBuilder private func line(_ index: Int) -> some View {
        let message = messages[index]
        let named = kind == .group && !message.outgoing
        let lastOwn = message.outgoing && index == messages.lastIndex { $0.outgoing }

        if let notice = message.notice {
            NoticeLine(text: "\(model.memberName(message.member)): \(noticeWord(notice))")
        } else {
            MessageLine(
                message: message, now: now, activity: activity,
                sender: named ? model.memberName(message.member) : "", closing: closes(index),
                state: lastOwn ? .worded : .icon, takeBack: canTakeBack(message) ? { model.takeBack(message) } : nil
            ) {
                if message.kind == .voice {
                    model.play(message)
                } else {
                    model.showPicture(message)
                }
            }
        }
    }

    // Only what is still on this device, and only between two people.
    // まだ端末にあるものだけ。1 対 1 のトークだけ。
    private func canTakeBack(_ message: MessageRow) -> Bool {
        kind == .direct && message.outgoing && message.delivery == .waiting
    }

    private func toLast(_ proxy: ScrollViewProxy) {
        if let last = messages.last {
            proxy.scrollTo(last.id, anchor: .bottom)
        }
    }

    /// True for the last of the messages one sender wrote in a row: the time
    /// is shown under that one only.
    /// 同じ送り手が続けて書いたうちの、最後の 1 通なら真。時刻は、その 1 通の下にだけ出す。
    private func closes(_ index: Int) -> Bool {
        guard index + 1 < messages.count else {
            return true
        }
        let (this, next) = (messages[index], messages[index + 1])

        return this.outgoing != next.outgoing || this.member != next.member
    }
}

/// How a message tells how far it got. メッセージが、どこまで届いたかを示す方法。
enum StateShown {
    case icon
    /// With the word: on the last own message, so the icons need not be learnt first.
    /// 言葉つき。自分の最後の 1 通に付け、アイコンを覚えていなくても分かるようにする。
    case worded
}

/// Peer on the left with a green bar, own on the right with a grey bar (the mock's "左右" layout).
/// 相手は左に緑の線、自分は右に灰色の線（モックの「左右」の配置）。
/// What changed about a member of a group, between the messages (spec 15).
/// グループのメンバーについて変わったこと。メッセージの間に出す。
private struct NoticeLine: View {
    let text: String

    var body: some View {
        Text(text).font(Term.tiny).foregroundColor(Term.dim)
            .frame(maxWidth: .infinity).padding(.vertical, Term.length(6))
    }
}

private func noticeWord(_ notice: GroupNotice) -> String {
    switch notice {
    case .added: return R.noticeAdded
    case .removed: return R.noticeRemoved
    case .left: return R.noticeLeft
    case .conflict: return R.noticeConflict
    }
}

private struct MessageLine: View {
    let message: MessageRow
    let now: UInt64
    let activity: ActivityRow?
    let sender: String
    let closing: Bool
    let state: StateShown
    let takeBack: (() -> Void)?
    let open: () -> Void

    var body: some View {
        let mine = message.outgoing

        VStack(alignment: mine ? .trailing : .leading, spacing: 0) {
            if !sender.isEmpty {
                Text(sender).font(Term.tiny).foregroundColor(Term.green).padding(.horizontal, Term.length(12))
            }
            HStack(spacing: 0) {
                if mine {
                    Spacer(minLength: Term.length(60))
                }
                content
                    .padding(.vertical, Term.length(5)).padding(.horizontal, Term.length(10))
                    .overlay(alignment: mine ? .trailing : .leading) {
                        (mine ? Term.dim : Term.green).frame(width: 2)
                    }
                if !mine {
                    Spacer(minLength: Term.length(60))
                }
            }
            // A message of one's own always tells how far it got. 自分のメッセージには、どこまで届いたかを必ず出す。
            if closing || mine {
                meta.padding(.horizontal, Term.length(12)).padding(.bottom, Term.length(10))
            } else {
                Spacer().frame(height: Term.length(4))
            }
        }
        .frame(maxWidth: .infinity, alignment: mine ? .trailing : .leading)
    }

    @ViewBuilder private var content: some View {
        let color = message.outgoing ? Term.text : Term.bright
        switch message.kind {
        case .text:
            Text(message.text).font(Term.name).foregroundColor(color).lineSpacing(Term.length(3))
        case .image:
            Press("open --image", action: open) {
                HStack(spacing: Term.length(6)) {
                    Icon(.image, color)
                    Text(t("1枚 {0}KB", message.mediaBytes / 1024)).underline().foregroundColor(color)
                }
                .font(Term.name).contentShape(Rectangle())
            }
            .accessibilityIdentifier("[\(R.picture) \(message.mediaBytes / 1024) KB]")
            .accessibilityLabel("[\(R.picture) \(message.mediaBytes / 1024) KB]")
        case .voice:
            Press("play", action: open) {
                HStack(spacing: Term.length(6)) {
                    Icon(.mic, color)
                    Text(countdown(Int(message.seconds))).foregroundColor(color)
                    Text("▶").font(Term.sized(12)).foregroundColor(Term.green)
                        .padding(.horizontal, Term.length(8)).padding(.vertical, 1).border(Term.green, width: 1)
                }
                .font(Term.name).contentShape(Rectangle())
            }
            .accessibilityIdentifier("[\(R.voice) \(countdown(Int(message.seconds))) ▶]")
            .accessibilityLabel("[\(R.voice) \(countdown(Int(message.seconds))) ▶]")
        }
    }

    /// Time, how far the message got, and the time left until it is erased.
    /// 時刻、どこまで届いたか、消去までの残り時間。
    private var meta: some View {
        let state = delivery(message.delivery, activity)
        let left = eraseLeft(message, now)

        return HStack(spacing: Term.length(4)) {
            Text(clock(message.at))
            if let state {
                // Read as text: the icon alone has no words. 文字として読ませる。アイコンだけでは言葉がない。
                Icon(state.icon, state.color, size: 12)
                    .accessibilityElement().accessibilityLabel(state.word).accessibilityAddTraits(.isStaticText)
                if !state.text.isEmpty {
                    Text(state.text).accessibilityIdentifier("delivery")
                } else if self.state == .worded {
                    Text(state.word).foregroundColor(state.color)
                }
            }
            if message.targets > 0 {
                Text("\(message.reached)/\(message.targets)")
            }
            if !left.isEmpty {
                Icon(.flame, Term.warn, size: 12)
                Text(left).foregroundColor(Term.warn)
            }
            if let takeBack {
                Press("take-back", action: takeBack) {
                    Text(R.takeBack).foregroundColor(Term.warn)
                        .padding(.horizontal, Term.length(6)).border(Term.warn, width: 1)
                }
                .accessibilityIdentifier(R.takeBack)
            }
        }
        .font(Term.tiny).foregroundColor(Term.dim)
    }
}

private let clockFormat: DateFormatter = {
    let format = DateFormatter()
    format.dateFormat = "HH:mm"

    return format
}()

private func clock(_ at: UInt64) -> String {
    clockFormat.string(from: Date(timeIntervalSince1970: TimeInterval(at)))
}

/// The icon for how far an own message got, with a word where the icon
/// alone would not say why it waits.
/// 自分のメッセージがどこまで届いたかのアイコン。待っている理由がアイコンだけで分からない
/// ときは、言葉を添える。
private func delivery(
    _ delivery: Delivery, _ activity: ActivityRow?
) -> (icon: IconName, color: Color, text: String, word: String)? {
    switch delivery {
    case .waiting: return (.clock, Term.dim, waitingText(activity), t("未配達"))
    case .sent: return (.send, Term.dim, "", t("送出済"))
    case .delivered: return (.check, Term.green, "", t("到達"))
    case .read: return (.eye, Term.green, "", t("既読"))
    case .unread, .seen: return nil
    }
}

/// Why a message is still on this device. メッセージがまだ端末にある理由。
private func waitingText(_ activity: ActivityRow?) -> String {
    switch activity?.outbound {
    case .connecting, .depositing: return R.sending
    case .needsLink: return R.waitingLink
    case .held: return R.waitingDelay
    case .down: return R.waitingDown
    case .idle, nil: return ""
    }
}

/// Time left until the message is erased, shown once it has been read. 既読の後、消えるまでの残り時間。
private func eraseLeft(_ message: MessageRow, _ now: UInt64) -> String {
    let started = message.delivery == .read || message.delivery == .seen
    if !started || message.eraseAt <= now {
        return ""
    }

    return countdown(Int(message.eraseAt - now))
}

// MARK: mailbox and settings

struct MailboxScreen: View {
    @EnvironmentObject private var model: Model

    var body: some View {
        let keys = [
            FnKey(label: t("復帰")) { model.go(.contacts) },
            FnKey(label: t("同期")) {
                model.syncNow()
                model.say(R.syncStarted)
            },
            FnKey(label: t("公開追加")) { model.go(.publicAdd) },
            FnKey(label: t("QR 読取"), color: Term.green, action: scan),
        ]

        Frame("mailbox", backdrop: .rounds, notice: model.notice, keys: keys) {
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    Cmd("mailbox")
                    InboxLine(activity: model.activity)
                    Sec(t("登録済"))
                    if model.mailboxes.isEmpty {
                        Log(.note, t("未登録"), Term.dim)
                    }
                    ForEach(model.mailboxes.indices, id: \.self) { index in
                        let mailbox = model.mailboxes[index]
                        Ln(label: mailbox.label, value: t("{0} · 解除", mailbox.isPublic ? t("公開") : t("自分用"))) {
                            model.go(.mailboxDrop(index: index, mailbox: mailbox))
                        }
                        if model.isClosing(mailbox) {
                            Log(.warn, R.mailboxClosing)
                        }
                        if mailbox.isLost {
                            Log(.warn, R.mailboxLost)
                        }
                    }
                    Sec(t("追加"))
                    Ln(label: t("自分用"), value: t("PC 側 QR 読取"), valueColor: Term.dim)
                    Ln(label: t("公開"), value: t("アドレス登録"), valueColor: Term.dim)
                    Ln(label: t("保管期間"), value: "7d", valueColor: Term.dim)
                }
            }
        }
    }

    private func scan() {
        model.explained(.camera) {
            CameraAccess.ask { access in
                if access == .granted {
                    model.openScanner(.mailbox)
                } else {
                    model.say(R.noCameraPermission)
                }
            }
        }
    }
}

func routeText(_ route: Route) -> String {
    switch route {
    case .direct: return t("直接")
    case .snowflake: return "Snowflake"
    case .obfs4: return "obfs4"
    }
}

/// The rows of the settings that open a line of choices. 選択肢の行を開く、設定の行。
private enum Setting {
    case wipe
    case delay
    case receipts
    case fallback
    case kana
    case look
    case talkGround
    case keySound
}

struct SettingsScreen: View {
    @EnvironmentObject private var model: Model
    @Environment(\.openURL) private var openURL
    @State private var wipe = Confirm()
    @State private var policy = Confirm()
    @State private var open: Setting?

    var body: some View {
        Frame("config", notice: model.notice, keys: [FnKey(label: t("復帰")) { model.go(.contacts) }]) {
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    Cmd("config")
                    link
                    mailboxes
                    Sec(t("消去"))
                    row(.wipe, t("未起動時全消去"), "\(model.wipeDays)d")
                    if open == .wipe {
                        Picks(options: [1, 7, 14, 30].map { ($0, "\($0)d") }, chosen: model.wipeDays) {
                            model.changeWipeDays($0)
                            model.go(.settings)
                        }
                    }
                    Sec(t("認証"))
                    Ln(label: t("パスコード変更")) { model.go(.passcode) }
                    Sec(t("音声"))
                    Ln(label: R.voicePreset, value: voiceLabel(model.voicePreset), valueColor: Term.green) {
                        model.go(.voiceSetup(back: .settings))
                    }
                    Sec(t("表示"))
                    row(.look, t("文字サイズ"), model.look == .roomy ? t("標準") : t("小"))
                    if open == .look {
                        Picks(options: [(0, t("標準")), (1, t("小"))], chosen: model.look == .roomy ? 0 : 1) {
                            model.changeLook($0 == 0 ? .roomy : .mock)
                        }
                    }
                    row(.talkGround, t("トーク背景"), model.talkGround == .shown ? t("表示") : t("非表示"))
                    if open == .talkGround {
                        Picks(options: [(0, t("表示")), (1, t("非表示"))], chosen: model.talkGround == .shown ? 0 : 1) {
                            model.changeTalkGround($0 == 0 ? .shown : .hidden)
                        }
                    }
                    Sec(t("入力"))
                    row(.keySound, t("操作音"), model.keySound == .on ? t("有効") : t("無効"))
                    if open == .keySound {
                        Picks(options: [(0, t("有効")), (1, t("無効"))], chosen: model.keySound == .on ? 0 : 1) {
                            model.changeKeySound($0 == 0 ? .on : .off)
                        }
                    }
                    row(.kana, R.kanaKeys, model.kanaKeys == .romaji ? t("ローマ字") : t("フリック"))
                    if open == .kana {
                        Picks(options: [(0, t("ローマ字")), (1, t("フリック"))], chosen: model.kanaKeys == .romaji ? 0 : 1) {
                            model.changeKanaKeys($0 == 0 ? .romaji : .flick)
                            model.go(.settings)
                        }
                    }
                    Sec(t("情報"))
                    Ln(label: "version", value: version, valueColor: Term.dim)
                    // The browser does not go over Tor: the second press opens it.
                    // ブラウザは Tor を通らない。2 回目の押下で開く。
                    Ln(label: policy.armed ? R.policyOpen : R.policy, valueColor: Term.dim) {
                        if policy.pressed(), let url = URL(string: R.policyUrl) {
                            openURL(url)
                        }
                    }
                    Ln(label: wipe.armed ? t("全消去実行（復元不可）") : t("全データ消去"), labelColor: Term.red, valueColor: Term.red) {
                        if wipe.pressed() {
                            model.wipeNow()
                        }
                    }
                }
            }
        }
    }

    @ViewBuilder private var link: some View {
        Sec(t("通信"))
        Ln(label: R.mode, value: model.mode == .local ? "LOCAL" : "INTERNET", valueColor: Term.green) { model.go(.modeChoice) }
        row(.receipts, R.receipts, model.receipts == .returned ? "on" : "off")
        if open == .receipts {
            Picks(options: [(0, "on"), (1, "off")], chosen: model.receipts == .returned ? 0 : 1) {
                model.changeReceipts($0 == 0 ? .returned : .withheld)
                model.go(.settings)
            }
            if model.receipts == .withheld {
                Log(.note, R.receiptsOffNote, Term.dim)
            }
        }
        row(.delay, R.delayTitle, sendDelays.first { $0.seconds == model.sendDelay }?.label ?? "")
        if open == .delay {
            Picks(options: sendDelays.map { ($0.seconds, $0.label) }, chosen: model.sendDelay) {
                model.changeSendDelay($0)
                model.go(.settings)
            }
            Log(.note, model.sendDelay == 0 ? R.delayNoneNote : R.delayNote, Term.dim)
        }
        Ln(label: "bridge", value: routeText(model.route), valueColor: Term.green) { model.go(.reroute) }
        if model.detoured {
            Log(.note, R.detouredNote, Term.dim)
        }
        if model.route == .direct {
            row(.fallback, R.fallback, model.fallback == .snowflake ? "on" : "off")
            if open == .fallback {
                Picks(options: [(0, "on"), (1, "off")], chosen: model.fallback == .snowflake ? 0 : 1) {
                    model.changeFallback($0 == 0 ? .snowflake : .never)
                    model.go(.settings)
                }
                if model.fallback == .never {
                    Log(.note, R.fallbackOffNote, Term.dim)
                }
            }
        }
    }

    @ViewBuilder private var mailboxes: some View {
        Sec(R.mailboxName)
        ForEach(model.mailboxes.indices, id: \.self) { index in
            Ln(label: model.mailboxes[index].label, value: model.mailboxes[index].isPublic ? t("公開") : t("自分用")) {
                model.go(.mailboxes)
            }
        }
        Ln(label: t("+ 追加"), labelColor: Term.green, valueColor: Term.dim) { model.go(.mailboxes) }
    }

    private func row(_ setting: Setting, _ label: String, _ value: String) -> some View {
        Ln(label: label, value: value) { open = open == setting ? nil : setting }
    }

    private var version: String {
        let info = Bundle.main.infoDictionary
        let short = info?["CFBundleShortVersionString"] as? String ?? ""
        let build = info?["CFBundleVersion"] as? String ?? ""

        return "\(short) (\(build))"
    }
}

/// One row of bracketed options; the chosen one is green. 角括弧の選択肢の 1 行。選んだものは緑。
private struct Picks: View {
    let options: [(value: Int, label: String)]
    let chosen: Int
    let pick: (Int) -> Void

    var body: some View {
        HStack(spacing: 0) {
            ForEach(options, id: \.value) { option in
                Tap(text: " [\(option.label)] ", color: option.value == chosen ? Term.green : Term.text) {
                    pick(option.value)
                }
            }
            Spacer()
        }
    }
}
