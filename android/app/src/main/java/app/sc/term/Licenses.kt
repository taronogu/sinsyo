package app.sc.term

import android.content.Context
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext

/** One component and the files of its licence texts. 部品 1 つと、そのライセンス文のファイル。 */
data class LicensePart(val group: String, val title: String, val licence: String, val files: List<String>)

/**
 * The licence texts shipped with the app; tools/collect-licenses.py writes
 * them. アプリに同梱したライセンス文。tools/collect-licenses.py が書く。
 */
object LicenseBook {
    private const val FOLDER = "licenses"
    private const val INDEX = "index.tsv"
    private const val COLUMNS = 4
    private var loaded: List<LicensePart>? = null

    fun parts(context: Context): List<LicensePart> =
        loaded ?: read(context, INDEX).lines().mapNotNull(::part).also { loaded = it }

    /** Every text of a component, line by line. 部品の全ての文面。行ごと。 */
    fun texts(context: Context, part: LicensePart): List<List<String>> = part.files.map { read(context, it).lines() }

    private fun part(row: String): LicensePart? {
        val cells = row.split("\t")
        if (cells.size != COLUMNS) {
            return null
        }

        return LicensePart(cells[0], cells[1], cells[2], cells[3].split(","))
    }

    private fun read(context: Context, file: String): String =
        runCatching { context.assets.open("$FOLDER/$file").bufferedReader().use { it.readText() } }.getOrDefault("")
}

/**
 * Every component shipped, by group; a row opens its licence texts. `at` is
 * the row shown again after its texts were read.
 * 同梱した全ての部品。まとまりごと。行を押すと、ライセンス文を開く。`at` は、文面を読んだ後に
 * 再び見せる行。
 */
@Composable
fun LicensesScreen(model: Model, at: Int?) {
    val context = LocalContext.current
    val parts = remember { LicenseBook.parts(context) }
    val state = rememberLazyListState(initialFirstVisibleItemIndex = at ?: 0)
    val keys = listOf(FnKey(t("前頁")) { model.go(Screen.Help(HELP_PAGES.size)) })

    Frame("licenses", keys = keys) {
        Cmd("licenses")
        Line(t("{0} 件", parts.size), Term.Dim)
        // Hundreds of rows: only those in view are built. 数百行ある。見えている行だけ作る。
        LazyColumn(Modifier.weight(1f), state) {
            itemsIndexed(parts) { index, part ->
                if (index == 0 || parts[index - 1].group != part.group) {
                    Sec(t(part.group))
                }
                Ln(part.title, part.licence) { model.go(Screen.LicenseText(index)) }
            }
        }
    }
}

/** The licence texts of one component, unchanged. 部品 1 つのライセンス文。原文のまま。 */
@Composable
fun LicenseTextScreen(model: Model, index: Int) {
    val context = LocalContext.current
    val part = remember(index) { LicenseBook.parts(context).getOrNull(index) }
    val texts = remember(index) { part?.let { LicenseBook.texts(context, it) }.orEmpty() }
    val keys = listOf(FnKey(t("前頁")) { model.go(Screen.Licenses(index)) })

    Frame("license", keys = keys) {
        Cmd("license ${index + 1}")
        LazyColumn(Modifier.weight(1f)) {
            item {
                Line(part?.title.orEmpty(), Term.Bright)
                Line(part?.licence.orEmpty(), Term.Dim)
            }
            texts.forEach { lines ->
                item {
                    Gap(8)
                    Rule()
                    Gap(8)
                }
                // An empty line keeps its height. 空の行も、高さを保つ。
                items(lines) { Line(it.ifEmpty { " " }, Term.Text, Term.Small) }
            }
            item { Line("(END)", Term.Dim, modifier = Modifier.padding(top = Term.length(10))) }
        }
    }
}
