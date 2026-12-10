import SwiftUI
import UIKit

// A press is a command typed at the prompt:
//
//   press [設定]  ->  $ config▮   the command is typed at the foot
//                 ->  the row stays in reverse video while it is typed
//                 ->  then the screen it names is printed
//
// 押すことは、プロンプトにコマンドを打つこと。下端の行にコマンドが打たれ、その間、押した行は
// 反転表示のまま。打ち終わると、その画面が出力される。

private enum Echo {
    /// Seconds between two letters of an echoed command. 打ち込まれるコマンドの 1 文字ごとの間隔（秒）。
    static let letter = 0.016
    /// The longest a command takes to type, however long. 長いコマンドでも、打ち終わるまでの上限（秒）。
    static let longest = 0.16
    /// Seconds the typed command stays before it runs. 打ち終えてから実行までの間（秒）。
    static let hold = 0.07
}

/// The prompt at the foot of a screen: what a press types before it runs.
/// 画面下端のプロンプト。押すと、実行の前にここへコマンドが打たれる。
final class Shell: ObservableObject {
    @Published private(set) var line = ""
    private var busy = false
    /// Prompts on screen that can show the echo. 打ち込みを表示できる、画面上のプロンプトの数。
    private var prompts = 0

    func promptShown() {
        prompts += 1
    }

    func promptGone() {
        prompts -= 1
    }

    /// Types `command` at the prompt, then runs `action`. A press while one
    /// is being typed is dropped: a terminal takes one command at a time.
    /// `command` をプロンプトに打ってから `action` を実行する。打っている間の押下は捨てる。
    func run(_ command: String, _ action: @escaping () -> Void) {
        if busy {
            return
        }
        // Nothing to type into, or less motion asked for: run at once.
        // 打つ先がない、または動きを減らす設定なら、すぐ実行する。
        if prompts <= 0 || UIAccessibility.isReduceMotionEnabled {
            action()
            return
        }

        busy = true
        Task { @MainActor in
            let step = min(Echo.letter, Echo.longest / Double(max(command.count, 1)))

            for letter in command {
                line.append(letter)
                try? await Task.sleep(nanoseconds: UInt64(step * 1_000_000_000))
            }
            try? await Task.sleep(nanoseconds: UInt64(Echo.hold * 1_000_000_000))
            line = ""
            busy = false
            action()
        }
    }
}

/// The prompt line: `$ `, what is being typed, and the cursor. プロンプトの行。`$ `、打たれている文字、カーソル。
struct ShellLine: View {
    @EnvironmentObject private var shell: Shell

    var body: some View {
        Blink { phase in
            (Text("$ ").foregroundColor(Term.dim) + Text(shell.line).foregroundColor(Term.bright)
                + Text("▮").foregroundColor(shell.line.isEmpty ? phase.color : Term.green))
                .font(Term.body).lineLimit(1)
                .padding(.horizontal, Term.side).padding(.vertical, Term.length(5))
                .frame(maxWidth: .infinity, alignment: .leading)
        }
        .accessibilityHidden(true)
        .onAppear { shell.promptShown() }
        .onDisappear { shell.promptGone() }
    }
}

/// Set by what is itself an input line (a keypad, a question): the frame
/// then leaves its own prompt out. 自分が入力行であるもの（数字キー、問い）が立てる。枠は自前の
/// プロンプトを出さない。
struct OwnPrompt: PreferenceKey {
    static let defaultValue = false

    static func reduce(value: inout Bool, nextValue: () -> Bool) {
        value = value || nextValue()
    }
}

/// Whether a key is waiting, or was chosen and is being typed. キーが待っているか、選ばれて打ち込み中か。
enum Chosen {
    case idle
    case typing
}

/// A key or row: pressing it types `command` at the prompt, then acts. It
/// stays in reverse video from the press until the command has run.
/// キーや行。押すと `command` がプロンプトに打たれ、それから動く。押してから実行まで反転表示。
struct Press<Label: View>: View {
    @EnvironmentObject private var shell: Shell
    let command: String
    let action: () -> Void
    @ViewBuilder let label: () -> Label
    @State private var chosen = Chosen.idle

    init(_ command: String, action: @escaping () -> Void, @ViewBuilder label: @escaping () -> Label) {
        self.command = command
        self.action = action
        self.label = label
    }

    var body: some View {
        Button {
            chosen = .typing
            shell.run(command) {
                chosen = .idle
                action()
            }
        } label: {
            label()
        }
        .buttonStyle(TermPress(chosen: chosen))
    }
}

/// What is pressed turns to reverse video, with a tick on the finger.
/// 押したものは反転表示になり、指に小さな振動を返す。
struct TermPress: ButtonStyle {
    var chosen = Chosen.idle
    var sound = PressSound.key

    func makeBody(configuration: Configuration) -> some View {
        let lit = configuration.isPressed || chosen == .typing

        configuration.label
            // Reverse video, only while lit: on a black ground, inverted and then
            // tinted green. Black turns green and every text turns dark. A blend
            // left on while idle paints the bare ground white.
            // 反転表示は、点いている間だけ。黒い地の上で反転してから緑をかける。黒は緑に、文字は
            // 暗くなる。消えている間も重ねたままだと、何もない地が白くなる。
            .background(lit ? Color.black : Color.clear)
            .overlay {
                if lit {
                    Color.white.blendMode(.difference).allowsHitTesting(false)
                }
            }
            .overlay {
                if lit {
                    Term.green.blendMode(.multiply).allowsHitTesting(false)
                }
            }
            .compositingGroup()
            .onChange(of: configuration.isPressed) { _, pressed in
                if pressed {
                    UIImpactFeedbackGenerator(style: .rigid).impactOccurred(intensity: Self.tick)
                }
                Sounds.press(sound, pressed ? .down : .up)
            }
    }

    private static let tick = 0.6
}

/// The command a key types, by its label; a label without one is typed as it is.
/// キーが打つコマンド。ラベルで引く。ないラベルは、そのまま打つ。
enum Verb {
    static func of(_ label: String) -> String {
        table[label] ?? label
    }

    // Looked up by the label as shown; two labels may share one English word.
    // 表示どおりのラベルで引く。英語では、2 つのラベルが同じ語になることがある。
    private static let table = Dictionary(typed.map { (t($0.key), $0.value) }, uniquingKeysWith: { first, _ in first })

    private static let typed: [String: String] = [
        "復帰": "cd ..", "中止": "^C", "取消": "^C", "終了": "exit", "省略": "skip", "保留": "hold",
        "続行": "next", "次頁": "next", "退室": "cd ..", "訂正": "bs", "前頁": "prev", "help": "help", "全文": "licenses",
        "追加": "add", "設定": "config", "施錠": "lock", "一斉": "send --all", "紹介": "intro",
        "照合": "verify", "一致": "verify --match", "不一致": "verify --differ", "削除実行": "rm --force",
        "QR 読取": "scan", "相手 QR 読取": "scan", "待受": "listen", "参加": "join", "作成": "new",
        "送信": "send", "送付": "share", "承諾": "accept", "拒否": "deny", "保存": "save", "登録": "register",
        "読込": "load", "書出": "export", "同期": "sync", "全選択": "select --all", "改名": "rename",
        "解除": "unset", "切替": "mode --switch", "全消去": "wipe --all",
        "公開追加": "mailbox add --public", "保管専用化": "mailbox serve",
        "退出": "leave", "退出実行": "leave --force", "破棄": "drop", "破棄実行": "drop --force",
        "モード": "mode", "LOCAL 起動": "mode local", "接続方法変更": "setup bridges", "グループ": "group",
    ]
}

// MARK: the tube

/// Set by a screen that shows a code a camera must read: the lines of the
/// tube are not drawn over it. カメラに読ませるコードを出す画面が立てる。走査線を重ねない。
struct PlainTube: PreferenceKey {
    static let defaultValue = false

    static func reduce(value: inout Bool, nextValue: () -> Bool) {
        value = value || nextValue()
    }
}

private enum Tube {
    /// Points from one scan line to the next. 走査線の間隔（ポイント）。
    static let pitch: CGFloat = 3
    static let lineShade = 0.22
    static let cornerShade = 0.45
    /// Seconds the bright band takes to roll down the screen. 明るい帯が画面を下りきる秒数。
    static let roll = 7.0
    static let bandHeight: CGFloat = 90
    static let bandLight = 0.035
    /// How much the picture dims at its darkest flicker. ちらつきで最も暗くなる量。
    static let flicker = 0.035
    static let flickerStep = 0.09
    static let glowRadius: CGFloat = 2.5
    static let glow = 0.5
}

/// The glow of lit phosphor around everything drawn. 描いたものの周りの、蛍光体のにじみ。
struct Glow: ViewModifier {
    func body(content: Content) -> some View {
        content.shadow(color: Term.green.opacity(Tube.glow), radius: Tube.glowRadius)
    }
}

/// The face of a cathode-ray tube over the screens: scan lines, dark corners,
/// a band that rolls down, and a faint flicker. Nothing moves when less
/// motion is asked for.
/// 画面に重ねるブラウン管の面。走査線、暗い四隅、下りていく帯、わずかなちらつき。動きを減らす
/// 設定では動かさない。
struct Crt: ViewModifier {
    @Environment(\.accessibilityReduceMotion) private var still
    @State private var plain = false

    func body(content: Content) -> some View {
        content
            .onPreferenceChange(PlainTube.self) { plain = $0 }
            .overlay {
                ZStack {
                    if !plain {
                        lines
                    }
                    corners
                    if !still, !plain {
                        moving
                    }
                }
                .ignoresSafeArea()
                .allowsHitTesting(false)
            }
    }

    private var lines: some View {
        Canvas { context, size in
            var path = Path()

            for y in stride(from: 0, to: size.height, by: Tube.pitch) {
                path.addRect(CGRect(x: 0, y: y, width: size.width, height: 1))
            }
            context.fill(path, with: .color(.black.opacity(Tube.lineShade)))
        }
    }

    private var corners: some View {
        GeometryReader { box in
            RadialGradient(
                colors: [.clear, .black.opacity(Tube.cornerShade)], center: .center,
                startRadius: min(box.size.width, box.size.height) * 0.45,
                endRadius: max(box.size.width, box.size.height) * 0.75
            )
        }
    }

    private var moving: some View {
        TimelineView(.periodic(from: .now, by: Tube.flickerStep)) { moment in
            let time = moment.date.timeIntervalSinceReferenceDate
            let turn = time.truncatingRemainder(dividingBy: Tube.roll) / Tube.roll

            GeometryReader { box in
                ZStack(alignment: .top) {
                    Color.black.opacity(Double.random(in: 0...Tube.flicker))
                    LinearGradient(colors: [.clear, .white.opacity(Tube.bandLight), .clear], startPoint: .top, endPoint: .bottom)
                        .frame(height: Tube.bandHeight)
                        .offset(y: (box.size.height + Tube.bandHeight) * turn - Tube.bandHeight)
                }
            }
        }
    }
}
