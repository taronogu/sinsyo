import SwiftUI

// The screens move as a terminal does:
//
//   $ contacts▮        the command is typed, a letter at a time
//   [ ok ] ...         then the lines below are printed, top to bottom
//   passcode: **▮      a field that waits for input blinks its cursor
//   > [1] 対面 · 番号   what is pressed turns to reverse video
//
// All of it takes well under half a second and stops when the user asked
// the system for less motion.
// 画面は、端末のように動く。コマンドは 1 文字ずつ入力され、その下の行は上から順に出力される。
// 入力を待つ欄はカーソルが点滅し、押したものは光る。全体で 0.5 秒未満。OS の「視差効果を
// 減らす」では止める。

private enum Pace {
    /// Seconds between two typed letters. 1 文字ごとの間隔（秒）。
    static let letter = 0.022
    /// Seconds between two printed rows. 1 行ごとの間隔（秒）。
    static let row = 0.012
    /// Height printed at each step. 1 回で出力する高さ。
    static let rowHeight: CGFloat = 26
    /// Seconds the printing waits for the command to be typed. コマンドの入力を待つ時間（秒）。
    static let lead = 0.2
    /// What shows before the printing starts: the command line. 出力の前から見えている高さ。コマンドの行。
    static let head: CGFloat = 44
    /// Seconds the cursor stays on, and off. カーソルが点いている時間と、消えている時間（秒）。
    static let blink = 0.5
}

/// Text typed a letter at a time when it appears. 表示のときに、1 文字ずつ入力される文字。
struct Typed: View {
    @Environment(\.accessibilityReduceMotion) private var still
    let text: String
    var color = Term.dim
    @State private var shown = 0

    var body: some View {
        let done = still || shown >= text.count

        // The whole text is laid out unseen and read from the start: tests and
        // screen readers do not wait for the typing, and the line keeps its size.
        // 全体を見えない形で置き、最初から読ませる。試験と読み上げは入力の演出を待たず、
        // 行の大きさも変わらない。
        Text(text).foregroundColor(.clear)
            .overlay(alignment: .topLeading) {
                (Text(done ? text : String(text.prefix(shown))).foregroundColor(color)
                    + Text(done ? "" : "▮").foregroundColor(Term.green))
                    .accessibilityHidden(true)
            }
            .font(Term.body).lineSpacing(Term.length(4))
            .padding(.vertical, Term.length(2.5))
            .frame(maxWidth: .infinity, alignment: .leading)
            .task(id: text) {
                shown = 0
                while shown < text.count, !Task.isCancelled {
                    try? await Task.sleep(nanoseconds: UInt64(Pace.letter * 1_000_000_000))
                    shown += 1
                }
            }
    }
}

/// Prints what it wraps from the top down, a row at a time, once. Only the
/// mask moves: the content keeps its identity, and with it what was typed.
/// 包んだものを、上から 1 行ずつ、1 回だけ出力する。動くのはマスクだけ。中身は同じものの
/// ままで、入力途中の内容も残る。
struct PrintDown: ViewModifier {
    @Environment(\.accessibilityReduceMotion) private var still

    func body(content: Content) -> some View {
        content.mask(alignment: .top) {
            if still {
                Rectangle()
            } else {
                PrintMask()
            }
        }
    }
}

private struct PrintMask: View {
    @State private var started = Date()
    @State private var done = false

    var body: some View {
        if done {
            Rectangle()
        } else {
            TimelineView(.animation) { moment in
                Rectangle().frame(height: height(at: moment.date)).frame(maxHeight: .infinity, alignment: .top)
            }
            .task {
                try? await Task.sleep(nanoseconds: UInt64(Self.whole * 1_000_000_000))
                done = true
            }
        }
    }

    private func height(at date: Date) -> CGFloat {
        let passed = date.timeIntervalSince(started) - Pace.lead
        if passed < 0 {
            return Pace.head
        }

        return Pace.head + CGFloat((passed / Pace.row).rounded(.down)) * Pace.rowHeight
    }

    // Long enough for the tallest screen. いちばん高い画面でも足りる長さ。
    private static let whole = Pace.lead + Pace.row * 45
}

/// Draws its content with a phase that flips twice a second: a blinking
/// cursor. 1 秒に 2 回切り替わる状態で描く。点滅するカーソル用。
struct Blink<Content: View>: View {
    @Environment(\.accessibilityReduceMotion) private var still
    @ViewBuilder let content: (CursorPhase) -> Content

    var body: some View {
        if still {
            content(.lit)
        } else {
            TimelineView(.periodic(from: .now, by: Pace.blink)) { moment in
                let even = Int(moment.date.timeIntervalSinceReferenceDate / Pace.blink) % 2 == 0

                content(even ? .lit : .dark)
            }
        }
    }
}

enum CursorPhase {
    case lit
    case dark

    /// The cursor's colour in this phase. この状態でのカーソルの色。
    var color: Color {
        self == .lit ? Term.green : .clear
    }
}

/// A question that waits for a key: the answer is typed after it, as at a
/// prompt. キーを待つ問い。答えは、プロンプトと同じように、その後ろに打たれる。
struct Prompt: View {
    @EnvironmentObject private var shell: Shell
    let text: String

    init(_ text: String) {
        self.text = text
    }

    var body: some View {
        Blink { phase in
            (Text(text + " ").foregroundColor(Term.bright) + Text(shell.line).foregroundColor(Term.bright)
                + Text("▮").foregroundColor(shell.line.isEmpty ? phase.color : Term.green))
                .font(Term.body)
                .padding(.vertical, Term.length(2.5))
                .frame(maxWidth: .infinity, alignment: .leading)
        }
        .preference(key: OwnPrompt.self, value: true)
        .onAppear { shell.promptShown() }
        .onDisappear { shell.promptGone() }
    }
}
