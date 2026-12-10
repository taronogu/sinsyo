import SwiftUI

/// Which keys the keyboard shows. キーボードが表示するキーの種類。
enum KeyLayout {
    /// Kana, by romaji or by flick as the user set. かな。利用者の設定で、ローマ字かフリック。
    case kana
    /// Latin letters, typed as they are. 英字。そのまま入力する。
    case latin
    /// Digits and signs. 数字と記号。
    case signs
}

/// Letter case on the Latin keys. 英字キーの大文字・小文字。
enum LetterCase {
    case lower
    case upper
}

/// Whether a field takes text from other apps (spec 12.1, item 19). 入力欄が、他のアプリからの文字を受け取るか。
enum Pasting {
    case refused
    case allowed
}

/// One text field and its keyboard: the text, what is being composed, and
/// which keys are on show. Text never passes through the OS keyboard (spec 7.7).
/// 入力欄 1 つと、そのキーボード。文字、変換中の文字、表示中のキー。文字は OS のキーボードを通らない。
final class Pad: ObservableObject {
    private let ime: Ime?
    private let style: KanaKeys
    @Published private(set) var text = ""
    @Published private(set) var view: ImeView?
    @Published var layout: KeyLayout
    @Published var letterCase = LetterCase.lower
    @Published var open = false

    init(dict: ImeDict?, kana: KanaKeys) {
        ime = dict.map { Ime(dict: $0) }
        style = kana
        layout = Pad.firstLayout(dict: dict)
    }

    /// Kana needs the dictionary, and English screens start on letters. かなには辞書が要る。英語の画面は英字から始める。
    private static func firstLayout(dict: ImeDict?) -> KeyLayout {
        if dict == nil || ScreenLanguage.current == .english {
            return .latin
        }

        return .kana
    }

    var flick: Bool { style == .flick }
    var composing: String { view?.composing ?? "" }
    /// The text with what is being composed: what the screen would send now. 変換中の文字を含む全体。
    var whole: String { text + composing }

    /// Replaces the text from outside: after sending, or when a screen opens with a value. 外から文字を置き換える。
    func set(_ value: String) {
        ime?.clear()
        view = nil
        text = value
    }

    func letter(_ letter: String) {
        apply(layout == .kana ? ime?.typeRomaji(letter: letter) : plain(letter))
    }

    func kana(_ kana: String) {
        apply(ime?.typeKana(kana: kana))
    }

    func cycle() {
        apply(ime?.cycleLast())
    }

    func sign(_ sign: String) {
        apply(plain(sign))
    }

    func backspace() {
        apply(ime?.backspace() ?? ImeView(commit: "", erase: .oneBefore, composing: "", candidates: [], selected: nil))
    }

    func convert() {
        apply(ime?.advance())
    }

    func pick(_ index: Int) {
        apply(ime?.pick(index: UInt32(index)))
    }

    func commit() {
        apply(ime?.commit())
    }

    func resize(_ change: SegmentChange) {
        apply(ime?.resize(change: change))
    }

    /// Space converts while something is composed, and is a space otherwise. 変換中は変換、それ以外は空白。
    func space() {
        if composing.isEmpty {
            sign(" ")
        } else {
            convert()
        }
    }

    /// Text from another app, where a field allows it (bridge lines, invitations). 他のアプリからの文字。許した欄だけ。
    func paste(_ pasted: String) {
        apply(plain(pasted))
    }

    private func plain(_ typed: String) -> ImeView {
        ime?.typePlain(text: typed) ?? ImeView(commit: typed, erase: .nothing, composing: "", candidates: [], selected: nil)
    }

    private func apply(_ answer: ImeView?) {
        guard let answer else {
            return
        }
        if answer.erase == .oneBefore, !text.isEmpty {
            text.removeLast()
        }
        text += answer.commit
        view = answer
    }
}

/// The keyboard on show. The frame draws it at the foot of the screen, so the
/// keys stay where they are while the field above grows by a line.
/// 表示中のキーボード。画面の枠が、画面の下端に描く。上の入力欄が 1 行増えても、キーの
/// 位置は動かない。
final class PadHost: ObservableObject {
    @Published private(set) var pad: Pad?
    private(set) var pasting = Pasting.refused

    /// Shows `pad`'s keys; the field that had them before closes. `pad` のキーを出す。前に出していた入力欄は閉じる。
    func show(_ pad: Pad, _ pasting: Pasting) {
        if let previous = self.pad, previous !== pad {
            previous.open = false
        }
        self.pasting = pasting
        self.pad = pad
    }

    func hide(_ pad: Pad) {
        if self.pad === pad {
            self.pad = nil
        }
    }
}

/// The keys of the field that is open, for the frame. 開いている入力欄のキー。画面の枠が使う。
struct OpenPadKeys: View {
    @EnvironmentObject private var host: PadHost

    var body: some View {
        if let pad = host.pad {
            PadKeys(pad: pad, pasting: host.pasting)
        }
    }
}

/// A text field typed on the app's own keyboard. `value` is the text
/// with what is being composed; setting it from outside replaces both.
/// アプリ内キーボードつきの入力欄。`value` は、変換中の文字を含む全体。外から設定すると、
/// 両方を置き換える。
struct Entry<Trailing: View>: View {
    @EnvironmentObject private var model: Model
    @Binding var value: String
    let hint: String
    var pasting = Pasting.refused
    /// What stands before the text: `>`, or the field's name. 文字の前に置くもの。`>`、または欄の名前。
    var prompt = ">"
    /// A key inside the field, at its right end. 欄の中、右端に置くキー。
    @ViewBuilder var trailing: () -> Trailing

    init(
        value: Binding<String>, hint: String, pasting: Pasting = .refused, prompt: String = ">",
        @ViewBuilder trailing: @escaping () -> Trailing
    ) {
        _value = value
        self.hint = hint
        self.pasting = pasting
        self.prompt = prompt
        self.trailing = trailing
    }

    var body: some View {
        PadEntry(
            pad: Pad(dict: model.dict, kana: model.kanaKeys), value: $value, hint: hint, pasting: pasting,
            prompt: prompt, trailing: trailing
        )
    }
}

extension Entry where Trailing == EmptyView {
    init(value: Binding<String>, hint: String, pasting: Pasting = .refused, prompt: String = ">") {
        self.init(value: value, hint: hint, pasting: pasting, prompt: prompt) { EmptyView() }
    }
}

private struct PadEntry<Trailing: View>: View {
    @StateObject var pad: Pad
    @Binding var value: String
    let hint: String
    let pasting: Pasting
    let prompt: String
    let trailing: () -> Trailing

    init(
        pad: @autoclosure @escaping () -> Pad, value: Binding<String>, hint: String, pasting: Pasting,
        prompt: String, trailing: @escaping () -> Trailing
    ) {
        _pad = StateObject(wrappedValue: pad())
        _value = value
        self.hint = hint
        self.pasting = pasting
        self.prompt = prompt
        self.trailing = trailing
    }

    @EnvironmentObject private var host: PadHost

    // The frame draws the keys of the open field (see `PadHost`). 開いた入力欄のキーは、画面の枠が描く。
    var body: some View {
        HStack(spacing: 0) {
            PadField(pad: pad, hint: hint, prompt: prompt)
            trailing()
        }
        .padding(.horizontal, Term.length(10))
        .frame(minHeight: Term.length(44))
        .border(Term.box, width: 1)
        .padding(.vertical, Term.length(4))
        .onAppear { sync(value) }
        .onChange(of: value) { sync($0) }
        .onChange(of: pad.whole) { value = $0 }
        .onChange(of: pad.open) { open in
            if open {
                host.show(pad, pasting)
            } else {
                host.hide(pad)
            }
        }
        .onDisappear { host.hide(pad) }
    }

    private func sync(_ outside: String) {
        if outside != pad.whole {
            pad.set(outside)
        }
    }
}

/// The field: its prompt, its text, what is being composed (underlined), and
/// a block cursor while its keyboard is open. Tapping it opens the keyboard.
/// 入力欄。前置き、文字、下線つきの変換中の文字、キーボードを開いている間の四角いカーソル。
/// 押すとキーボードが開く。
private struct PadField: View {
    @ObservedObject var pad: Pad
    let hint: String
    let prompt: String

    var body: some View {
        Button { pad.open = true } label: {
            HStack(alignment: .firstTextBaseline, spacing: Term.length(6)) {
                Text(prompt).foregroundColor(prompt == ">" ? Term.green : Term.dim)
                shown.frame(maxWidth: .infinity, alignment: .leading)
            }
            .font(Term.name)
            .padding(.vertical, Term.length(8))
            .contentShape(Rectangle())
        }
        .buttonStyle(TermPress(sound: .type))
        .accessibilityIdentifier("entry")
        .accessibilityValue(pad.whole)
    }

    // The open field waits for keys: its cursor blinks. 開いた入力欄は、キーを待つ。カーソルが点滅する。
    private var shown: some View {
        Blink { phase in
            if pad.whole.isEmpty, !pad.open {
                Text(hint).foregroundColor(Term.dim)
            } else {
                Text(pad.text).foregroundColor(Term.bright)
                    + Text(pad.composing).foregroundColor(Term.bright).underline()
                    + Text(pad.open ? "▮" : "").foregroundColor(phase.color)
            }
        }
    }
}

private let letterRows = ["qwertyuiop", "asdfghjkl", "zxcvbnm"].map { $0.map(String.init) }
private let signRows: [[String]] = [
    "1234567890".map(String.init),
    ["-", "/", ":", ";", "(", ")", "@", "&", "\"", "'"],
    [".", ",", "?", "!", "、", "。", "「", "」", "ー", "〜"],
    ["#", "%", "*", "+", "=", "_", "¥", "…"],
]
private let flickColumns = 3
private var keyHeight: CGFloat { Term.length(42) }
private var flickKeyHeight: CGFloat { Term.length(54) }
private var candidateHeight: CGFloat { Term.length(40) }
// The ground of the keyboard, a shade off the screen's black. キーボードの地。画面の黒より少し明るい。
private let keysBack = Color(red: 0x05 / 255, green: 0x08 / 255, blue: 0x06 / 255)
private let keyGap: CGFloat = 4
// A drag shorter than this counts as a tap. これより短いドラッグは、タップとして扱う。
private let flickMin: CGFloat = 16

/// The keyboard for an open field. 開いた入力欄のキーボード。
private struct PadKeys: View {
    @ObservedObject var pad: Pad
    let pasting: Pasting

    var body: some View {
        VStack(spacing: 0) {
            Rule()
            candidates
            Rule()
            VStack(spacing: keyGap + 2) {
                switch pad.layout {
                case .kana where pad.flick: flickRows
                case .kana, .latin: letterRowsView
                case .signs: signRowsView
                }
                bottomRow
            }
            .padding(.horizontal, 3).padding(.top, 6).padding(.bottom, 4)
        }
        .background(keysBack.ignoresSafeArea())
    }

    /// Candidates, the keys that move the first segment's end, and the key that closes the keyboard.
    /// 候補、先頭の文節の末尾を動かすキー、キーボードを閉じるキー。
    private var candidates: some View {
        let list = pad.view?.candidates ?? []

        return HStack(spacing: 0) {
            if !list.isEmpty {
                cap("‹", "kb shrink") { pad.resize(.shrink) }
                cap("›", "kb grow") { pad.resize(.grow) }
            }
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 0) {
                    ForEach(list.indices, id: \.self) { index in
                        let chosen = pad.view?.selected.map(Int.init) == index
                        Button { pad.pick(index) } label: {
                            Text(list[index]).font(Term.name)
                                .foregroundColor(chosen || (pad.view?.selected == nil && index == 0) ? Term.green : Term.bright)
                                .padding(.horizontal, 12).frame(maxHeight: .infinity)
                                .overlay(alignment: .trailing) { Term.faint.frame(width: 1) }
                        }
                        .buttonStyle(TermPress(sound: .type))
                        .accessibilityIdentifier("candidate \(index)")
                    }
                }
            }
            if pasting == .allowed {
                // The system's own paste control: the app reads the
                // clipboard only when the user presses it.
                // OS の貼り付け用の部品。利用者が押したときだけ、クリップボードを読む。
                PasteButton(payloadType: String.self) { strings in
                    DispatchQueue.main.async { strings.first.map(pad.paste) }
                }
                .labelStyle(.titleOnly).tint(Term.line).accessibilityIdentifier("kb paste")
            }
            cap("▼", "kb close") { pad.open = false }
        }
        .frame(height: candidateHeight)
    }

    private func cap(_ label: String, _ name: String, _ action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Text(label).font(Term.body).foregroundColor(Term.dim).padding(.horizontal, 10).padding(.vertical, 6)
        }
        .buttonStyle(TermPress(sound: .type))
        .accessibilityIdentifier(name)
    }

    /// The QWERTY rows: romaji in the kana layout, plain letters in the Latin one.
    /// QWERTY の行。かなの配列ではローマ字、英字の配列ではそのままの文字。
    private var letterRowsView: some View {
        let upper = pad.layout == .latin && pad.letterCase == .upper

        return VStack(spacing: keyGap + 2) {
            ForEach(letterRows.indices, id: \.self) { index in
                HStack(spacing: keyGap) {
                    if index == letterRows.count - 1 {
                        key(pad.layout == .latin ? "⇧" : "ー", "kb shift", upper ? Term.green : Term.dim) {
                            shiftOrBar()
                        }
                    }
                    ForEach(letterRows[index], id: \.self) { letter in
                        let shown = upper ? letter.uppercased() : letter
                        key(shown, "kb \(letter)", Term.bright) { pad.letter(shown) }
                    }
                    if index == letterRows.count - 1 {
                        key("⌫", "kb delete", Term.dim) { pad.backspace() }
                    }
                }
            }
        }
    }

    // On the kana keys this place holds the long-vowel mark, which romaji has no letter for.
    // かなの配列では、この場所に長音記号を置く。ローマ字には、長音記号に当たる文字がない。
    private func shiftOrBar() {
        if pad.layout == .kana {
            pad.letter("-")
            return
        }
        pad.letterCase = pad.letterCase == .lower ? .upper : .lower
    }

    /// The 12 kana keys: tap for the middle character, flick for the others.
    /// 12 個のかなのキー。タップで中央の文字、フリックで周りの文字。
    private var flickRows: some View {
        let keys = flickKeys()
        let rows = stride(from: 0, to: keys.count, by: flickColumns).map { Array(keys[$0..<min($0 + flickColumns, keys.count)]) }

        return VStack(spacing: keyGap + 2) {
            ForEach(rows.indices, id: \.self) { index in
                HStack(spacing: keyGap) {
                    ForEach(rows[index], id: \.tap) { FlickKey(key: $0, pad: pad) }
                    // A fourth column keeps the kana keys the same width in every row.
                    // 4 列目を置き、どの行でも、かなのキーの幅をそろえる。
                    Group {
                        if index == 0 {
                            key("⌫", "kb delete", Term.dim) { pad.backspace() }
                        } else {
                            Color.clear
                        }
                    }
                    .frame(width: 56, height: flickKeyHeight)
                }
            }
        }
    }

    private var signRowsView: some View {
        VStack(spacing: keyGap + 2) {
            ForEach(signRows.indices, id: \.self) { index in
                HStack(spacing: keyGap) {
                    ForEach(signRows[index], id: \.self) { sign in
                        key(sign, "kb \(sign)", Term.bright) { pad.sign(sign) }
                    }
                    if index == signRows.count - 1 {
                        key("⌫", "kb delete", Term.dim) { pad.backspace() }
                    }
                }
            }
        }
    }

    private var bottomRow: some View {
        let kana = pad.layout == .kana
        let signs = pad.layout == .signs

        return HStack(spacing: keyGap) {
            key(kana ? "EN" : "JA", kana ? "kb to-latin" : "kb to-kana", Term.dim) {
                pad.commit()
                pad.layout = kana ? .latin : .kana
            }
            key(signs ? "abc" : "123", signs ? "kb to-letters" : "kb to-signs", Term.dim) {
                pad.commit()
                pad.layout = signs ? .latin : .signs
            }
            key(t("空白"), "kb space", Term.text) { pad.space() }
            key(t("変換"), "kb convert", kana ? Term.text : Term.line) { pad.convert() }
            key(t("確定"), "kb commit", Term.green) { pad.commit() }
        }
    }

    private func key(_ label: String, _ name: String, _ color: Color, _ action: @escaping () -> Void) -> some View {
        Button(action: action) {
            // Letters at the mock's size; the keys with a word on them, smaller.
            // 文字のキーはモックの大きさ。言葉のキーは小さくする。
            Text(label).font(Term.sized(label.count > 1 ? 11 : 15)).foregroundColor(color)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .background(Term.back)
                .border(Term.line, width: 1)
                .contentShape(Rectangle())
        }
        .buttonStyle(TermPress(sound: .type))
        .frame(maxWidth: .infinity)
        .frame(height: keyHeight)
        .accessibilityIdentifier(name)
    }
}

private struct FlickKey: View {
    let key: FlickKeyRow
    @ObservedObject var pad: Pad
    @State private var stroke = Stroke.up

    var body: some View {
        VStack(spacing: 0) {
            Text(key.tap).font(Term.sized(20)).foregroundColor(Term.bright)
            Text([key.left, key.up, key.right, key.down].joined()).font(Term.small).foregroundColor(Term.dim)
        }
        .frame(maxWidth: .infinity, minHeight: flickKeyHeight)
        .background(Term.back)
        .border(Term.line, width: 1)
        .contentShape(Rectangle())
        .gesture(DragGesture(minimumDistance: 0).onChanged { _ in touched() }.onEnded {
            stroke = .up
            Sounds.press(.type, .up)
            typed($0.translation)
        })
        .accessibilityElement(children: .ignore)
        .accessibilityAddTraits(.isButton)
        .accessibilityIdentifier("kb \(key.tap)")
    }

    /// A drag reports many moves: the sound goes with the first.
    /// ドラッグは何度も動きを知らせる。音は最初の 1 回だけ。
    private func touched() {
        if stroke == .down {
            return
        }
        stroke = .down
        Sounds.press(.type, .down)
    }

    /// A tap gives the middle character; a drag, the one in the direction
    /// the finger moved furthest in.
    /// タップなら中央の文字。ドラッグなら、指がいちばん大きく動いた向きの文字。
    private func typed(_ move: CGSize) {
        if max(abs(move.width), abs(move.height)) < flickMin {
            if key.modifies {
                pad.cycle()
            } else {
                pad.kana(key.tap)
            }
            return
        }
        if key.modifies {
            return
        }

        let picked = character(towards: move)
        if !picked.isEmpty {
            pad.kana(picked)
        }
    }

    private func character(towards move: CGSize) -> String {
        if abs(move.width) >= abs(move.height) {
            return move.width < 0 ? key.left : key.right
        }

        return move.height < 0 ? key.up : key.down
    }
}
