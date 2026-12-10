import Foundation

// The screens are written in Japanese; every other language reads English.
//
//   t("保管役")  ->  "保管役"   the device reads Japanese
//               ->  "mailbox"  any other language (l10n/en.tsv, shared
//                              with the Android app)
//
// 画面は日本語で書いてある。ほかの言語では英語で出す。コードの日本語の文言が、表
// （l10n/en.tsv。Android 版と共通）の鍵になる。

/// The language of the screens. 画面の言語。
enum ScreenLanguage {
    case japanese
    case english

    static let current: ScreenLanguage = Bundle.main.preferredLocalizations.first == "ja" ? .japanese : .english
}

private enum English {
    static let table = ScreenLanguage.current == .english ? loaded() : [:]

    private static let file = (name: "en", kind: "tsv")
    private static let comment: Character = "#"
    private static let separator: Character = "\t"

    /// The table: one `Japanese<tab>English` pair a line. 表を読む。1 行に「日本語<タブ>英語」。
    private static func loaded() -> [String: String] {
        guard let url = Bundle.main.url(forResource: file.name, withExtension: file.kind),
              let text = try? String(contentsOf: url, encoding: .utf8)
        else {
            return [:]
        }
        var table: [String: String] = [:]
        for line in text.split(separator: "\n") where line.first != comment {
            let pair = line.split(separator: separator, maxSplits: 1)
            if pair.count == 2 {
                table[String(pair[0])] = String(pair[1])
            }
        }

        return table
    }
}

/// The wording in the user's language; `{0}`, `{1}` take the values. A wording
/// the table lacks stays Japanese.
/// 利用者の言語での文言。`{0}`、`{1}` に値が入る。表にない文言は、日本語のまま出る。
func t(_ source: String, _ values: Any...) -> String {
    let text = English.table[source] ?? source

    return values.isEmpty ? text : filled(text, with: values)
}

/// One pass: a value that itself reads "{1}", such as a contact's name, is
/// left as it is. 1 回で入れる。値そのものが「{1}」と読める場合（連絡先の名前など）は、触らない。
private func filled(_ text: String, with values: [Any]) -> String {
    let pieces = text.components(separatedBy: "{")
    var out = pieces[0]
    for piece in pieces.dropFirst() {
        let slot = piece.prefix { $0 != "}" }
        guard let index = Int(slot), values.indices.contains(index), piece.count > slot.count else {
            out += "{" + piece
            continue
        }
        out += "\(values[index])" + piece.dropFirst(slot.count + 1)
    }

    return out
}
