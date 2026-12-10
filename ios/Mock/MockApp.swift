import SwiftUI

// The mock app: every screen of the app with made-up data, to check the looks
// on a device. The screens are the app's own; only the model differs.
//
//   status bar   [ list ][ <- ][ -> ]   three unseen keys above the screen
//                 12/120 name           what is on show
//   screen       the app's own screen, as it is
//
// モックのアプリ。アプリの全ての画面を、作ったデータで出す。端末での見え方の確認用。画面は
// アプリのものをそのまま使い、モデルだけが違う。ステータスバーの高さに、見えないキーが 3 つ
// ある（一覧、前、次）。
@main
struct MockApp: SwiftUI.App {
    @StateObject private var model = Model()
    @StateObject private var pads = PadHost()
    @StateObject private var shell = Shell()

    var body: some Scene {
        WindowGroup {
            Group {
                if model.listing {
                    MockList()
                } else {
                    Sized().overlay(alignment: .top) { MockBar() }
                }
            }
            .environmentObject(model)
            .environmentObject(pads)
            .environmentObject(shell)
            .preferredColorScheme(.dark)
            .onAppear { openAsked() }
        }
    }

    // A run can open at one entry, for a screenshot. 画面の写しを撮るため、起動時に 1 つの項目を開ける。
    private func openAsked() {
        if let asked = ProcessInfo.processInfo.environment["SC_MOCK_LOOK"].flatMap(Look.init(rawValue:)) {
            model.changeLook(asked)
        }
        if let asked = ProcessInfo.processInfo.environment["SC_MOCK_ITEM"].flatMap(itemAsked) {
            model.show(asked)
        }
    }

    /// An entry by its place, or by "group / name", which outlives a reordering.
    /// 項目は、順番か「グループ / 名前」で指定する。名前なら、並べ替えても変わらない。
    private func itemAsked(_ value: String) -> Int? {
        Int(value) ?? mockItems.firstIndex { "\($0.group) / \($0.name)" == value }
    }
}

/// The keys in the status bar's height, and the name of what is on show. They
/// sit above the app's screen and cover none of it.
/// ステータスバーの高さに置くキーと、表示中の項目の名前。アプリの画面より上にあり、画面を
/// 隠さない。
private struct MockBar: View {
    @EnvironmentObject private var model: Model

    var body: some View {
        GeometryReader { area in
            let height = area.safeAreaInsets.top

            ZStack(alignment: .bottom) {
                HStack(spacing: 0) {
                    key("mock list") { model.listing = true }
                    key("mock back") { model.show(model.item - 1) }
                    key("mock next") { model.show(model.item + 1) }
                }
                // Pictures shown to others carry no name. 外に見せる写しには、名前を出さない。
                if !Fixture.forOthers {
                    Text("\(model.item + 1)/\(mockItems.count) \(mockItems[model.item].group) · \(mockItems[model.item].name)")
                        .font(Term.sized(Self.nameSize)).foregroundColor(Term.dim).lineLimit(1)
                        .allowsHitTesting(false)
                }
            }
            .frame(height: height)
            .offset(y: -height)
        }
    }

    private func key(_ name: String, _ action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Color.clear.contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier(name)
    }

    private static let nameSize: CGFloat = 9
}

/// The list of every screen. 全ての画面の一覧。
private struct MockList: View {
    @EnvironmentObject private var model: Model
    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack {
                Text("$ mock").font(Term.small).foregroundColor(Term.green)
                Spacer()
                Text("\(mockItems.count) 画面").font(Term.small).foregroundColor(Term.dim)
            }
            .padding(.horizontal, 16)
            .padding(.vertical, 8)
            Rule()
            VStack(alignment: .leading, spacing: 0) {
                Line("見本データの表示のみ。保存・送受信なし", Term.dim, Term.small)
                Line("画面の最上部（時計の高さ）を押す: 左 一覧 · 中央 前 · 右 次", Term.warn, Term.small)
                Line("画面内のキーも動作（例: 連絡先を押すとトーク）", Term.dim, Term.small)
            }
            .padding(.horizontal, 16)
            .padding(.vertical, 8)
            Rule()
            HStack(spacing: 0) {
                lookKey(.roomy, "標準（大きめ）")
                Term.line.frame(width: 1)
                lookKey(.mock, "小（承認モックの値）")
            }
            .frame(height: 52)
            Rule()
            ScrollViewReader { proxy in
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 0) {
                        ForEach(mockItems.indices, id: \.self) { index in
                            row(index).id(index)
                        }
                    }
                    .padding(.horizontal, 16)
                }
                .onAppear { proxy.scrollTo(model.item, anchor: .center) }
            }
        }
        .background(Term.back.ignoresSafeArea())
    }

    private func lookKey(_ kind: Look, _ label: String) -> some View {
        Button { model.changeLook(kind) } label: {
            Text((model.look == kind ? "■ " : "□ ") + label).font(Term.body)
                .foregroundColor(model.look == kind ? Term.green : Term.text)
                .frame(maxWidth: .infinity, maxHeight: .infinity).contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier("look \(kind.rawValue)")
    }

    @ViewBuilder private func row(_ index: Int) -> some View {
        let entry = mockItems[index]

        if index == 0 || mockItems[index - 1].group != entry.group {
            Line("[\(entry.group)]", Term.green).padding(.top, 14)
        }
        Button { model.show(index) } label: {
            HStack(alignment: .firstTextBaseline, spacing: 0) {
                Text(String(format: "%3d  ", index + 1)).font(Term.small).foregroundColor(Term.dim)
                Text(entry.name).font(Term.body).foregroundColor(index == model.item ? Term.bright : Term.text)
                Spacer()
            }
            .padding(.vertical, 9)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier("mock \(index + 1)")
    }
}
