package app.sc.term

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import uniffi.sc_ffi.FlickKeyRow
import uniffi.sc_ffi.Ime
import uniffi.sc_ffi.ImeDict
import uniffi.sc_ffi.ImeErase
import uniffi.sc_ffi.ImeView
import uniffi.sc_ffi.KanaKeys
import uniffi.sc_ffi.SegmentChange
import uniffi.sc_ffi.flickKeys
import kotlin.math.abs

/** Which keys the keyboard shows. キーボードが表示するキーの種類。 */
enum class KeyLayout {
    /** Kana, by romaji or by flick as the user set. かな。利用者の設定で、ローマ字かフリック。 */
    Kana,

    /** Latin letters, typed as they are. 英字。そのまま入力する。 */
    Latin,

    /** Digits and signs. 数字と記号。 */
    Signs,
}

/** Letter case on the Latin keys. 英字キーの大文字・小文字。 */
enum class LetterCase { Lower, Upper }

/** Kana needs the dictionary, and English screens start on letters. かなには辞書が要る。英語の画面は英字から始める。 */
private fun firstLayout(dict: ImeDict?): KeyLayout {
    if (dict == null || ScreenLanguage.current == ScreenLanguage.ENGLISH) {
        return KeyLayout.Latin
    }

    return KeyLayout.Kana
}

/**
 * One text field and its keyboard: the text, what is being composed, and
 * which keys are on show. Text never passes through the OS keyboard (spec 7.7).
 * 入力欄 1 つと、そのキーボード。文字、変換中の文字、表示中のキー。文字は OS のキーボードを通らない。
 */
class Pad(dict: ImeDict?, private val kana: KanaKeys, private val onChange: (String) -> Unit) {
    private val ime = dict?.let { Ime(it) }
    var text by mutableStateOf("")
        private set
    var view by mutableStateOf<ImeView?>(null)
        private set
    var layout by mutableStateOf(firstLayout(dict))
    var case by mutableStateOf(LetterCase.Lower)
    var open by mutableStateOf(false)

    val flick: Boolean get() = kana == KanaKeys.FLICK
    val composing: String get() = view?.composing.orEmpty()

    /** The text with what is being composed: what the screen would send now. 変換中の文字を含む全体。今送るとしたら、この内容。 */
    val whole: String get() = text + composing

    /** Replaces the text from outside: after sending, or when a screen opens with a value. 外から文字を置き換える。 */
    fun set(value: String) {
        ime?.clear()
        view = null
        text = value
    }

    fun letter(letter: String) = apply(if (layout == KeyLayout.Kana) ime?.typeRomaji(letter) else plain(letter))

    fun kana(kana: String) = apply(ime?.typeKana(kana))

    fun cycle() = apply(ime?.cycleLast())

    fun sign(sign: String) = apply(plain(sign))

    fun backspace() = apply(ime?.backspace() ?: erased())

    fun convert() = apply(ime?.advance())

    fun pick(index: Int) = apply(ime?.pick(index.toUInt()))

    fun commit() = apply(ime?.commit())

    fun resize(change: SegmentChange) = apply(ime?.resize(change))

    /** Space converts while something is composed, and is a space otherwise. 変換中は変換、それ以外は空白。 */
    fun space() {
        if (composing.isEmpty()) sign(" ") else convert()
    }

    /** Pastes text from another app, where a field allows it (bridge lines, invitations). 他のアプリからの貼り付け。許した欄だけ。 */
    fun paste(pasted: String) = apply(plain(pasted))

    private fun plain(typed: String): ImeView = ime?.typePlain(typed) ?: ImeView(typed, ImeErase.NOTHING, "", emptyList(), null)

    private fun erased() = ImeView("", ImeErase.ONE_BEFORE, "", emptyList(), null)

    private fun apply(answer: ImeView?) {
        answer ?: return
        val kept = if (answer.erase == ImeErase.ONE_BEFORE) dropLastCharacter(text) else text
        text = kept + answer.commit
        view = answer
        onChange(whole)
    }

    // A character may take two UTF-16 units. 1 文字が UTF-16 の 2 単位を占めることがある。
    private fun dropLastCharacter(value: String): String {
        if (value.isEmpty()) {
            return value
        }

        return value.substring(0, value.offsetByCodePoints(value.length, -1))
    }
}

/** Whether a field takes text from other apps (spec 12.1, item 19). 入力欄が、他のアプリからの文字を受け取るか。 */
enum class Pasting { Refused, Allowed }

/**
 * The keyboard on show. The frame draws it at the foot of the screen, so the
 * keys stay where they are while the field above grows by a line.
 * 表示中のキーボード。画面の枠が、画面の下端に描く。上の入力欄が 1 行増えても、キーの
 * 位置は動かない。
 */
class PadHost {
    var pad by mutableStateOf<Pad?>(null)
        private set
    var paste: (() -> Unit)? = null
        private set

    /** Shows `pad`'s keys; the field that had them before closes. `pad` のキーを出す。前に出していた入力欄は閉じる。 */
    fun show(pad: Pad, paste: (() -> Unit)?) {
        this.pad?.takeIf { it !== pad }?.open = false
        this.paste = paste
        this.pad = pad
    }

    fun hide(pad: Pad) {
        if (this.pad === pad) {
            this.pad = null
            paste = null
        }
    }
}

val LocalPadHost = staticCompositionLocalOf { PadHost() }

/**
 * The field: `prompt`, its text, then what is being composed, underlined, and
 * `trailing` at the right end. Tapping the text opens the keyboard.
 * 入力欄。`prompt`、文字、下線つきの変換中の文字、右端に `trailing`。文字を押すとキーボードが開く。
 */
@Composable
fun PadField(pad: Pad, hint: String, prompt: String, modifier: Modifier = Modifier, trailing: (@Composable () -> Unit)? = null) {
    // The open field waits for keys: its cursor blinks. 開いた入力欄は、キーを待つ。カーソルが点滅する。
    val cursor = cursorColor()
    val shown = buildAnnotatedString {
        append(pad.text)
        withStyle(SpanStyle(textDecoration = TextDecoration.Underline)) { append(pad.composing) }
        if (pad.open) withStyle(SpanStyle(color = cursor)) { append("▮") }
    }
    val empty = pad.text.isEmpty() && pad.composing.isEmpty()

    Row(
        modifier.fillMaxWidth().padding(vertical = Term.length(4)).border(1.dp, Term.Edge)
            .heightIn(min = Term.length(44)).padding(horizontal = Term.length(10)),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Line("$prompt ", if (prompt == ">") Term.Green else Term.Dim, Term.Name)
        Box(
            Modifier.weight(1f).sounding(PressSound.Type).clickable { pad.open = true }.padding(vertical = Term.length(8))
                .semantics { contentDescription = "entry" },
        ) {
            if (empty && !pad.open) {
                Line(hint, Term.Dim, Term.Name)
            } else {
                androidx.compose.foundation.text.BasicText(shown, style = Term.Name.copy(color = Term.Bright))
            }
        }
        trailing?.invoke()
    }
}

/** The keyboard for an open field; nothing when the field is closed. 開いた入力欄のキーボード。閉じていれば何も出さない。 */
@Composable
fun PadKeys(pad: Pad, paste: (() -> Unit)? = null) {
    if (!pad.open) {
        return
    }

    Column(Modifier.fillMaxWidth().background(KEYS_GROUND).padding(horizontal = 3.dp).padding(top = 6.dp, bottom = 4.dp)) {
        Candidates(pad, paste)
        when (pad.layout) {
            KeyLayout.Kana -> if (pad.flick) FlickRows(pad) else LetterRows(pad)
            KeyLayout.Latin -> LetterRows(pad)
            KeyLayout.Signs -> SignRows(pad)
        }
        BottomRow(pad)
    }
}

/** Candidates, the keys that move the first segment's end, and the key that closes the keyboard. 候補、先頭の文節の末尾を動かすキー、キーボードを閉じるキー。 */
@Composable
private fun Candidates(pad: Pad, paste: (() -> Unit)?) {
    val view = pad.view
    val candidates = view?.candidates.orEmpty()

    Row(Modifier.fillMaxWidth().height(Term.length(CANDIDATE_HEIGHT)), verticalAlignment = Alignment.CenterVertically) {
        if (candidates.isNotEmpty()) {
            Cap("‹", "kb shrink", Term.Dim) { pad.resize(SegmentChange.SHRINK) }
            Cap("›", "kb grow", Term.Dim) { pad.resize(SegmentChange.GROW) }
        }
        Row(Modifier.weight(1f).horizontalScroll(rememberScrollState())) {
            candidates.forEachIndexed { index, candidate ->
                // Before a choice is made, the first one is what 確定 takes. 選ぶ前は、先頭が確定の対象。
                val chosen = (view?.selected?.toInt() ?: 0) == index
                Line(
                    candidate,
                    if (chosen) Term.Green else Term.Bright,
                    Term.Name,
                    Modifier.clickable {
                        Sounds.tap(PressSound.Type)
                        pad.pick(index)
                    }.padding(horizontal = 12.dp, vertical = 6.dp)
                        .semantics { contentDescription = "candidate $index" },
                )
                Box(Modifier.width(1.dp).height(Term.length(CANDIDATE_HEIGHT)).background(Term.Faint))
            }
        }
        if (paste != null) Cap(t("貼付"), "kb paste", Term.Dim, paste)
        Cap("▼", "kb close", Term.Dim) { pad.open = false }
    }
}

@Composable
private fun Cap(label: String, name: String, color: Color, action: () -> Unit) {
    Box(
        Modifier.sounding(PressSound.Type).clickable(onClick = action).padding(horizontal = 10.dp, vertical = 6.dp)
            .semantics { contentDescription = name },
        contentAlignment = Alignment.Center,
    ) { Line(label, color) }
}

/** The QWERTY rows: romaji in the kana layout, plain letters in the Latin one. QWERTY の行。かなの配列ではローマ字、英字の配列ではそのままの文字。 */
@Composable
private fun LetterRows(pad: Pad) {
    val upper = pad.layout == KeyLayout.Latin && pad.case == LetterCase.Upper

    LETTER_ROWS.forEachIndexed { index, row ->
        Row(Modifier.fillMaxWidth()) {
            if (index == LETTER_ROWS.lastIndex) {
                val shift = if (pad.layout == KeyLayout.Latin) "⇧" else "ー"
                Key(shift, "kb shift", if (upper) Term.Green else Term.Dim, SIDE_WEIGHT) { shiftOrBar(pad) }
            }
            row.forEach { letter ->
                val shown = if (upper) letter.uppercase() else letter.toString()
                Key(shown, "kb $letter", Term.Bright) { pad.letter(shown) }
            }
            if (index == LETTER_ROWS.lastIndex) {
                Key("⌫", "kb delete", Term.Dim, SIDE_WEIGHT) { pad.backspace() }
            }
        }
    }
}

// On the kana keys this place holds the long-vowel mark, which romaji has no letter for.
// かなの配列では、この場所に長音記号を置く。ローマ字には、長音記号に当たる文字がない。
private fun shiftOrBar(pad: Pad) {
    if (pad.layout == KeyLayout.Kana) {
        pad.letter("-")
        return
    }
    pad.case = if (pad.case == LetterCase.Lower) LetterCase.Upper else LetterCase.Lower
}

/** The 12 kana keys: tap for the middle character, flick for the others. 12 個のかなのキー。タップで中央の文字、フリックで周りの文字。 */
@Composable
private fun FlickRows(pad: Pad) {
    val keys = remember { flickKeys() }

    keys.chunked(FLICK_COLUMNS).forEachIndexed { index, row ->
        Row(Modifier.fillMaxWidth()) {
            row.forEach { key -> FlickKey(key, pad) }
            // A fourth column keeps the kana keys the same width in every row.
            // 4 列目を置き、どの行でも、かなのキーの幅をそろえる。
            Box(Modifier.weight(FLICK_SIDE_WEIGHT).height(Term.length(FLICK_KEY_HEIGHT))) {
                if (index == 0) {
                    Row { Key("⌫", "kb delete", Term.Dim) { pad.backspace() } }
                }
            }
        }
    }
}

@Composable
private fun RowScope.FlickKey(key: FlickKeyRow, pad: Pad) {
    var drag by remember { mutableStateOf(Offset.Zero) }
    val around = listOf(key.left, key.up, key.right, key.down).joinToString("")

    Box(
        Modifier.weight(1f).height(Term.length(FLICK_KEY_HEIGHT)).padding(KEY_GAP).background(Term.Back).border(1.dp, Term.Line)
            .semantics { contentDescription = "kb ${key.tap}" }
            .sounding(PressSound.Type)
            .pointerInput(key) {
                detectDragGestures(
                    onDragStart = { drag = Offset.Zero },
                    onDragEnd = { typed(key, drag, FLICK_MIN_PX)?.let(pad::kana) },
                ) { _, amount -> drag += amount }
            }
            .clickable { if (key.modifies) pad.cycle() else pad.kana(key.tap) },
        contentAlignment = Alignment.Center,
    ) {
        Column(horizontalAlignment = Alignment.CenterHorizontally) {
            Line(key.tap, Term.Bright, Term.sized(20))
            Line(around, Term.Dim, Term.Small)
        }
    }
}

/** The character a drag picks: the direction the finger moved furthest in. ドラッグで選ぶ文字。指がいちばん大きく動いた向きの文字。 */
private fun typed(key: FlickKeyRow, drag: Offset, least: Float): String? {
    if (key.modifies || maxOf(abs(drag.x), abs(drag.y)) < least) {
        return null
    }
    val picked = when {
        abs(drag.x) >= abs(drag.y) -> if (drag.x < 0) key.left else key.right
        else -> if (drag.y < 0) key.up else key.down
    }

    return picked.ifEmpty { null }
}

@Composable
private fun SignRows(pad: Pad) {
    SIGN_ROWS.forEachIndexed { index, row ->
        Row(Modifier.fillMaxWidth()) {
            row.forEach { sign -> Key(sign, "kb $sign", Term.Bright) { pad.sign(sign) } }
            if (index == SIGN_ROWS.lastIndex) {
                Key("⌫", "kb delete", Term.Dim, SIDE_WEIGHT) { pad.backspace() }
            }
        }
    }
}

@Composable
private fun BottomRow(pad: Pad) {
    val kana = pad.layout == KeyLayout.Kana

    Row(Modifier.fillMaxWidth()) {
        Key(if (kana) "EN" else "JA", if (kana) "kb to-latin" else "kb to-kana", Term.Dim, SIDE_WEIGHT) {
            pad.commit()
            pad.layout = if (kana) KeyLayout.Latin else KeyLayout.Kana
        }
        val signs = pad.layout == KeyLayout.Signs
        Key(if (signs) "abc" else "123", if (signs) "kb to-letters" else "kb to-signs", Term.Dim, SIDE_WEIGHT) {
            pad.commit()
            pad.layout = if (pad.layout == KeyLayout.Signs) KeyLayout.Latin else KeyLayout.Signs
        }
        Key(t("空白"), "kb space", Term.Text, SPACE_WEIGHT) { pad.space() }
        Key(t("変換"), "kb convert", if (kana) Term.Text else Term.Line, SIDE_WEIGHT) { pad.convert() }
        Key(t("確定"), "kb commit", Term.Green, SIDE_WEIGHT) { pad.commit() }
    }
}

@Composable
private fun RowScope.Key(label: String, name: String, color: Color, weight: Float = 1f, action: () -> Unit) {
    Box(
        Modifier.weight(weight).height(Term.length(KEY_HEIGHT)).padding(KEY_GAP).background(Term.Back).border(1.dp, Term.Line)
            .sounding(PressSound.Type).clickable(onClick = action).semantics { contentDescription = name },
        contentAlignment = Alignment.Center,
    ) { Line(label, color, Term.sized(if (label.length > 1) WORD_KEY_SIZE else LETTER_KEY_SIZE)) }
}

private val LETTER_ROWS = listOf("qwertyuiop".toList(), "asdfghjkl".toList(), "zxcvbnm".toList())
private val SIGN_ROWS = listOf(
    "1234567890".map { it.toString() },
    listOf("-", "/", ":", ";", "(", ")", "@", "&", "\"", "'"),
    listOf(".", ",", "?", "!", "、", "。", "「", "」", "ー", "〜"),
    listOf("#", "%", "*", "+", "=", "_", "¥", "…"),
)
private const val FLICK_COLUMNS = 3
private const val KEY_HEIGHT = 42
private const val FLICK_KEY_HEIGHT = 54
private const val CANDIDATE_HEIGHT = 40
private const val LETTER_KEY_SIZE = 15
private const val WORD_KEY_SIZE = 11
private val KEY_GAP = 2.dp
private val KEYS_GROUND = Color(0xFF050806)
private const val SIDE_WEIGHT = 1.5f
private const val FLICK_SIDE_WEIGHT = 0.6f
private const val SPACE_WEIGHT = 3f
// A drag shorter than this counts as a tap. これより短いドラッグは、タップとして扱う。
private const val FLICK_MIN_PX = 24f
