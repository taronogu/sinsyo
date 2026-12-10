package app.sc.term

import java.util.Locale

// The screens are written in Japanese; every other language reads English.
//
//   t("保管役")  ->  "保管役"   the device reads Japanese
//               ->  "mailbox"  any other language (l10n/en.tsv, shared
//                              with the iOS app)
//
// 画面は日本語で書いてある。ほかの言語では英語で出す。コードの日本語の文言が、表
// （l10n/en.tsv。iOS 版と共通）の鍵になる。

private const val JAPANESE_CODE = "ja"
private const val TABLE_FILE = "/en.tsv"
private const val COMMENT = '#'
private const val SEPARATOR = '\t'

/** The language of the screens. 画面の言語。 */
enum class ScreenLanguage {
    JAPANESE,
    ENGLISH;

    companion object {
        val current: ScreenLanguage
            get() = if (Locale.getDefault().language == JAPANESE_CODE) JAPANESE else ENGLISH
    }
}

/** The table: one `Japanese<tab>English` pair a line. 表。1 行に「日本語<タブ>英語」。 */
private val ENGLISH_TABLE: Map<String, String> by lazy {
    val lines = object {}.javaClass.getResourceAsStream(TABLE_FILE)?.bufferedReader()?.readLines().orEmpty()

    lines.filter { !it.startsWith(COMMENT) && it.contains(SEPARATOR) }
        .associate { it.substringBefore(SEPARATOR) to it.substringAfter(SEPARATOR) }
}

/**
 * The wording in the user's language; `{0}`, `{1}` take the values. A wording
 * the table lacks stays Japanese.
 * 利用者の言語での文言。`{0}`、`{1}` に値が入る。表にない文言は、日本語のまま出る。
 */
fun t(source: String, vararg values: Any): String {
    val text = if (ScreenLanguage.current == ScreenLanguage.JAPANESE) source else ENGLISH_TABLE[source] ?: source

    return if (values.isEmpty()) text else filled(text, values)
}

/**
 * One pass: a value that itself reads "{1}", such as a contact's name, is
 * left as it is. 1 回で入れる。値そのものが「{1}」と読める場合（連絡先の名前など）は、触らない。
 */
private fun filled(text: String, values: Array<out Any>): String {
    val pieces = text.split("{")
    val out = StringBuilder(pieces[0])
    for (piece in pieces.drop(1)) {
        val slot = piece.substringBefore('}', "")
        val index = slot.toIntOrNull()
        if (index == null || index !in values.indices) {
            out.append('{').append(piece)
            continue
        }
        out.append(values[index]).append(piece.substring(slot.length + 1))
    }

    return out.toString()
}
