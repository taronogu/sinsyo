import SwiftUI

/// One component and the files of its licence texts. 部品 1 つと、そのライセンス文のファイル。
struct LicensePart {
    let group: String
    let title: String
    let licence: String
    let files: [String]
}

/// The licence texts shipped with the app; tools/collect-licenses.py writes
/// them. アプリに同梱したライセンス文。tools/collect-licenses.py が書く。
enum LicenseBook {
    static let parts: [LicensePart] = load()

    /// Every text of a component, line by line. 部品の全ての文面。行ごと。
    static func texts(of part: LicensePart) -> [[String]] {
        part.files.map { read($0).components(separatedBy: "\n") }
    }

    private static let folder = Bundle.main.bundleURL.appendingPathComponent("licenses")
    private static let index = "index.tsv"
    private static let columns = 4

    private static func read(_ file: String) -> String {
        (try? String(contentsOf: folder.appendingPathComponent(file), encoding: .utf8)) ?? ""
    }

    private static func load() -> [LicensePart] {
        read(index).split(separator: "\n").compactMap { row in
            let cells = row.components(separatedBy: "\t")
            guard cells.count == columns else {
                return nil
            }

            return LicensePart(
                group: cells[0], title: cells[1], licence: cells[2], files: cells[3].components(separatedBy: ",")
            )
        }
    }
}

/// Every component shipped, by group; a row opens its licence texts.
/// 同梱した全ての部品。まとまりごと。行を押すと、ライセンス文を開く。
struct LicensesScreen: View {
    @EnvironmentObject private var model: Model
    /// The row shown again after its texts were read. 文面を読んだ後に、再び見せる行。
    let at: Int?

    var body: some View {
        let parts = LicenseBook.parts
        let keys = [FnKey(label: t("前頁")) { model.go(.help(page: helpPages.count)) }]

        Frame("licenses", keys: keys) {
            ScrollViewReader { proxy in
                ScrollView {
                    // Hundreds of rows: only those in view are built.
                    // 数百行ある。見えている行だけ作る。
                    LazyVStack(alignment: .leading, spacing: 0) {
                        Cmd("licenses")
                        Line(t("{0} 件", parts.count), Term.dim)
                        ForEach(parts.indices, id: \.self) { index in
                            if index == 0 || parts[index - 1].group != parts[index].group {
                                Sec(t(parts[index].group))
                            }
                            Ln(label: parts[index].title, value: parts[index].licence) {
                                model.go(.licenseText(index))
                            }
                            .id(index)
                        }
                    }
                }
                .onAppear {
                    if let at {
                        proxy.scrollTo(at, anchor: .center)
                    }
                }
            }
        }
    }
}

/// The licence texts of one component, unchanged. 部品 1 つのライセンス文。原文のまま。
struct LicenseTextScreen: View {
    @EnvironmentObject private var model: Model
    let index: Int
    @State private var texts: [[String]] = []

    var body: some View {
        let parts = LicenseBook.parts
        let part = parts.indices.contains(index) ? parts[index] : nil
        let keys = [FnKey(label: t("前頁")) { model.go(.licenses(at: index)) }]

        Frame("license", keys: keys) {
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 0) {
                    Cmd("license \(index + 1)")
                    Line(part?.title ?? "", Term.bright)
                    Line(part?.licence ?? "", Term.dim)
                    ForEach(texts.indices, id: \.self) { number in
                        Rule().padding(.vertical, Term.length(8))
                        ForEach(texts[number].indices, id: \.self) { row in
                            // An empty Text has no height. 空の Text は高さがない。
                            Line(texts[number][row].isEmpty ? " " : texts[number][row], Term.text, Term.small)
                        }
                    }
                    Line("(END)", Term.dim).padding(.top, Term.length(10))
                }
            }
        }
        .onAppear { texts = part.map(LicenseBook.texts) ?? [] }
    }
}
