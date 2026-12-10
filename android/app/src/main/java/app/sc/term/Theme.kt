package app.sc.term

import android.os.SystemClock
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.systemBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.BasicText
import androidx.compose.foundation.verticalScroll
import androidx.activity.compose.BackHandler
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ColorFilter
import androidx.compose.ui.layout.layout
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.delay
import uniffi.sc_ffi.Mode
import uniffi.sc_ffi.VerifyLevel
import kotlin.math.roundToInt

/** Whether a chat draws its moving backdrop. トークに、動く背景を描くか。 */
enum class TalkGround { Shown, Hidden }

/** Which sizes the screens use. 画面が使う大きさ。 */
enum class Look {
    /** The sizes of the approved mock: the small option. 承認済みのモックの大きさ。小さめの選択肢。 */
    Mock,

    /** Larger text and keys, for reading and touch: the default. 読みやすく押しやすい大きさ。既定。 */
    Roomy,
}

/**
 * Colours and sizes of the "D 端末" theme, taken from the approved mock
 * (mock-app/tools/screens). 承認済みのモック「D 端末」の配色と大きさ。
 */
object Term {
    var look by mutableStateOf(Look.Roomy)

    val Back = Color(0xFF000000)
    val Text = Color(0xFFAAB7AF)
    val Bright = Color(0xFFD6E2DA)
    val Green = Color(0xFF4AF2A1)
    val Warn = Color(0xFFE8C547)
    val Red = Color(0xFFFF5A4F)

    /** Lines between the bars and the body. 帯と本文の間の線。 */
    val Line = Color(0xFF1C2620)

    /** Lines between rows. 行の間の線。 */
    val Faint = Color(0xFF111814)

    /** The border of boxes and fields. 枠と入力欄の線。 */
    val Edge = Color(0xFF2A3A30)

    /** The ground of the chosen row. 選択中の行の地。 */
    val Chosen = Color(0xFF06120C)

    // The mock's grey is too dark to read at small sizes (contrast 3.1 on
    // black); the roomy look uses a lighter one (5.8).
    // モックの灰色は、小さい文字では暗くて読みにくい（黒地との対比 3.1）。案では明るい灰色（5.8）。
    val Dim: Color get() = if (look == Look.Mock) Color(0xFF55625A) else Color(0xFF7A8A80)

    /** How much larger the roomy look draws. 案での拡大率。 */
    val scale: Float get() = if (look == Look.Mock) 1f else ROOMY_SCALE

    /** The least height of a row or key that is pressed. 押す行やキーの最小の高さ。 */
    val touch: Dp get() = if (look == Look.Mock) 0.dp else 48.dp

    /** How strongly the moving backdrops show behind text. 文字の後ろの、動く背景の濃さ。 */
    val backdropFade: Float get() = if (look == Look.Mock) 1f else ROOMY_FADE

    /**
     * How strongly the backdrop shows behind the lines of a chat: faint, so
     * that it does not get in the way of reading.
     * トークの行の後ろの、背景の濃さ。読む邪魔にならないよう、薄くする。
     */
    private const val CHAT_FADE = 0.65f
    var talkGround by mutableStateOf(TalkGround.Shown)
    val chatFade: Float get() = if (talkGround == TalkGround.Shown) CHAT_FADE else 0f

    val Mono = FontFamily(Font(R.font.mplus1code))

    val Tiny: TextStyle get() = sized(10)
    val Small: TextStyle get() = sized(11)
    val Body: TextStyle get() = sized(13)
    val Name: TextStyle get() = sized(14)
    val Item: TextStyle get() = sized(15)
    val Big: TextStyle get() = sized(34)

    /** A size of the mock, scaled by the look. モックでの大きさ。見た目の設定で拡大する。 */
    fun sized(size: Int, weight: FontWeight = FontWeight.Normal): TextStyle {
        val scaled = (size * scale).roundToInt()

        return TextStyle(
            color = Text,
            fontFamily = Mono,
            fontSize = scaled.sp,
            lineHeight = (scaled * LINE_HEIGHT).sp,
            fontWeight = weight,
        )
    }

    /** A length of the mock, scaled by the look. モックでの長さ。見た目の設定で拡大する。 */
    fun length(points: Int): Dp = (points * scale).roundToInt().dp

    /** The side margin of every screen. どの画面でも同じ、左右の余白。 */
    val Side = 16.dp

    private const val ROOMY_SCALE = 1.2f
    private const val ROOMY_FADE = 0.55f
    private const val LINE_HEIGHT = 1.55f
}

/** The line icons of the mock (Lucide, ISC). モックの線画アイコン（Lucide、ISC）。 */
enum class IconName(val res: Int) {
    Check(R.drawable.ic_check),
    Clock(R.drawable.ic_clock),
    Enter(R.drawable.ic_corner_down_left),
    Delete(R.drawable.ic_delete),
    Eye(R.drawable.ic_eye),
    Flame(R.drawable.ic_flame),
    Forward(R.drawable.ic_forward),
    Globe(R.drawable.ic_globe),
    Hourglass(R.drawable.ic_hourglass),
    Picture(R.drawable.ic_image),
    Mailbox(R.drawable.ic_mailbox),
    Message(R.drawable.ic_message_square),
    Mic(R.drawable.ic_mic),
    Radio(R.drawable.ic_radio),
    Send(R.drawable.ic_send),
    Skull(R.drawable.ic_skull),
    Users(R.drawable.ic_users),
}

/** `words` is what a screen reader and the tests read; none for decoration. `words` は、読み上げと試験が読む言葉。飾りなら付けない。 */
@Composable
fun Icon(name: IconName, color: Color = Term.Text, size: Int = 16, words: String? = null) {
    Image(painterResource(name.res), words, Modifier.size(Term.length(size)), colorFilter = ColorFilter.tint(color))
}

/** A function key in the bottom bar. 下の帯のファンクションキー。 */
/** `command` is what the key types at the prompt; by its label when null. `command` はプロンプトに打つ文字。null ならラベルから決める。 */
data class FnKey(val label: String, val color: Color = Term.Text, val command: String? = null, val action: () -> Unit)

@Composable
fun Line(text: String, color: Color = Term.Text, style: TextStyle = Term.Body, modifier: Modifier = Modifier) {
    BasicText(text, modifier, style.copy(color = color, shadow = glow(color)))
}

/** The glow of lit phosphor around a text, in its own colour. 文字の周りの蛍光体のにじみ。文字と同じ色。 */
fun glow(color: Color): androidx.compose.ui.graphics.Shadow =
    androidx.compose.ui.graphics.Shadow(color.copy(alpha = color.alpha * GLOW_ALPHA), blurRadius = GLOW_RADIUS)

/** The command a screen stands for, as a shell would show it. 画面を表すコマンド。シェル風に出す。 */
@Composable
fun Cmd(text: String) {
    // Tests tell the screens apart by this line. 試験は、この行で画面を見分ける。
    TypedLine("\$ $text")
}

/** The mark at the head of a log line. ログの行の先頭の印。 */
enum class Mark(val text: String) {
    Ok("[ ok ]"),
    Busy("[ .. ]"),
    Warn("[warn]"),
    Fail("[fail]"),
    Note("[ -- ]"),
    ;

    val color: Color
        get() = when (this) {
            Ok, Busy -> Term.Green
            Warn -> Term.Warn
            Fail -> Term.Red
            Note -> Term.Dim
        }
}

/** One log line: a mark, the text, and a dim remark. ログの 1 行。印、文、灰色の添え書き。 */
@Composable
fun Log(mark: Mark, text: String, color: Color = Term.Text, remark: String = "") {
    // One paragraph: a long text wraps under itself and the remark follows it, as on iOS.
    // 1 つの段落にする。長い文は自分の下に折り返し、添え書きが続く（iOS と同じ）。
    val line = buildAnnotatedString {
        withStyle(SpanStyle(color = color, shadow = glow(color))) { append(text) }
        if (remark.isNotEmpty()) {
            withStyle(SpanStyle(color = Term.Dim, shadow = glow(Term.Dim))) { append(" $remark") }
        }
    }

    Row(Modifier.fillMaxWidth().padding(vertical = LINE_PAD)) {
        Line(mark.text + " ", mark.color)
        BasicText(line, style = Term.Body)
    }
}

/** A log line whose mark moves while work is going on, so a wait does not look like a fault. 作業中に印が動くログの行。待ちが故障に見えないようにする。 */
@Composable
fun Working(text: String) {
    var step by remember { mutableStateOf(0) }
    LaunchedEffect(Unit) {
        while (true) {
            delay(WORKING_STEP_MS)
            step = (step + 1) % WORKING_MARKS.size
        }
    }

    Row(Modifier.fillMaxWidth().padding(vertical = LINE_PAD)) {
        Line(WORKING_MARKS[step] + " ", Term.Green)
        Line(text, Term.Text)
    }
}

// A star that runs to and fro, as a boot log's does. 起動ログのように、星が行き来する。
private val WORKING_MARKS = listOf("[*   ]", "[ *  ]", "[  * ]", "[   *]", "[  * ]", "[ *  ]")
private const val WORKING_STEP_MS = 120L
private val LINE_PAD = 2.dp

/** A piece of text that acts when tapped, tall enough for a finger. 押すと動く文字。指で押せる高さにする。 */
@Composable
fun Tap(text: String, color: Color = Term.Text, style: TextStyle = Term.Body, action: () -> Unit) {
    Box(
        Modifier.press(verb(text), action).heightIn(min = Term.touch).padding(vertical = TAP_PAD),
        contentAlignment = Alignment.CenterStart,
    ) { Line(text, color, style) }
}

private val TAP_PAD = 8.dp

@Composable
fun Rule(color: Color = Term.Line) {
    Box(Modifier.fillMaxWidth().height(1.dp).background(color))
}

/** The name of a group of rows, as `[通信]`. 行のまとまりの名前。`[通信]` の形。 */
@Composable
fun Sec(title: String) {
    Line("[$title]", Term.Dim, Term.Small, Modifier.padding(top = Term.length(10), bottom = Term.length(2)))
}

/**
 * A row with a name on the left and its value on the right; it opens
 * something when it has an action. 左に名前、右に値の行。動作があれば、押すと開く。
 */
@Composable
fun Ln(
    label: String,
    value: String = "",
    labelColor: Color = Term.Text,
    valueColor: Color = Term.Bright,
    icon: IconName? = null,
    action: (() -> Unit)? = null,
) {
    val press = if (action == null) {
        Modifier
    } else {
        Modifier.press("select $label", action).heightIn(min = Term.touch).semantics { contentDescription = label }
    }

    Column(Modifier.fillMaxWidth()) {
        Row(press.fillMaxWidth().padding(vertical = Term.length(9)), verticalAlignment = Alignment.CenterVertically) {
            Line(label, labelColor)
            Spacer(Modifier.weight(1f).defaultMinSize(minWidth = Term.length(8)))
            if (icon != null) {
                Icon(icon, valueColor)
                Spacer(Modifier.width(Term.length(4)))
            }
            Line(value + if (action == null) "" else " >", valueColor)
        }
        Rule(Term.Faint)
    }
}

/** One choice of a menu. メニューの選択肢 1 つ。 */
class MenuItem(
    val label: String,
    val note: String = "",
    val icon: IconName? = null,
    val iconColor: Color = Term.Text,
    val action: () -> Unit,
)

/** A numbered menu; a tap on a row takes it. 番号つきのメニュー。行を押すと、その行を選ぶ。 */
@Composable
fun Menu(items: List<MenuItem>) {
    Column(Modifier.fillMaxWidth()) {
        Rule(Term.Faint)
        items.forEachIndexed { index, item -> MenuRow(index, item) }
    }
}

@Composable
private fun MenuRow(index: Int, item: MenuItem) {
    Column(
        Modifier.fillMaxWidth().press("${index + 1}", item.action).semantics { contentDescription = "> ${item.label}" },
    ) {
        Row(
            Modifier.fillMaxWidth().padding(vertical = Term.length(13), horizontal = Term.length(8)),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Line(">", Term.Green, modifier = Modifier.width(Term.length(18)))
            Line("[${index + 1}]", Term.Dim, modifier = Modifier.width(Term.length(30)))
            Line(item.label, Term.Bright, Term.Item)
            Spacer(Modifier.weight(1f).defaultMinSize(minWidth = Term.length(8)))
            if (item.icon != null) {
                Icon(item.icon, item.iconColor)
            }
            Line(item.note, Term.Dim, Term.Small)
        }
        Rule(Term.Faint)
    }
}

/** A bordered box, for what a screen is about. 枠。その画面の主題を入れる。 */
@Composable
fun Boxed(color: Color = Term.Edge, content: @Composable ColumnScope.() -> Unit) {
    Column(
        Modifier.fillMaxWidth().border(1.dp, color).padding(vertical = Term.length(12), horizontal = Term.length(14)),
        content = content,
    )
}

/** A bar of blocks, as `████░░░░ 72%`. ブロックの棒。 */
@Composable
fun Meter(filled: Int, cells: Int, label: String = "", color: Color = Term.Green) {
    val done = filled.coerceIn(0, cells)

    Row(Modifier.fillMaxWidth().padding(vertical = Term.length(4)), verticalAlignment = Alignment.CenterVertically) {
        Line("█".repeat(done), color, Term.sized(METER_SIZE))
        Line("░".repeat(cells - done), Term.Dim, Term.sized(METER_SIZE))
        if (label.isNotEmpty()) {
            Line(" $label", Term.Bright, Term.Name)
        }
    }
}

private const val METER_SIZE = 18

/** The icon and colour of a way of verifying. 確認の段階のアイコンと色。 */
fun verifyIcon(level: VerifyLevel): Pair<IconName, Color> = when (level) {
    VerifyLevel.IN_PERSON -> IconName.Users to Term.Green
    VerifyLevel.REMOTE -> IconName.Globe to Term.Text
    VerifyLevel.INTRODUCED -> IconName.Forward to Term.Text
}

/**
 * A key that destroys something asks twice. The second press counts only
 * after a pause: the confirming label appears where the first press landed,
 * and a double tap must not confirm.
 * 何かを消すキーは、2 回押させる。2 回目は、少し間を置いてからだけ数える。確認の表示は
 * 1 回目に押した場所に出るので、2 度押しで確定させない。
 */
class Confirm {
    var armed by mutableStateOf(false)
        private set
    private var armedAt = 0L

    fun arm() {
        armed = true
        armedAt = SystemClock.elapsedRealtime()
    }

    /** Arms at the first press; true when a later press confirms. 1 回目で確認待ちにする。後の押下が確定なら真。 */
    fun pressed(): Boolean {
        if (!armed) {
            arm()
            return false
        }

        return SystemClock.elapsedRealtime() - armedAt >= CONFIRM_PAUSE_MS
    }
}

private const val CONFIRM_PAUSE_MS = 1000L

fun countdown(seconds: Long): String = "%d:%02d".format(seconds / 60, seconds % 60)

// ---- the frame ----

/** One end of the top bar. 上の帯の片側。 */
sealed interface BarItem {
    /** The link: `■ TOR`, or `LOCAL · n` in local mode. 回線。`■ TOR`、ローカルモードでは `LOCAL · n`。 */
    data object Link : BarItem

    /** The link before the vault is open: nothing is connected. 解錠前の回線。何もつながっていない。 */
    data object LinkOff : BarItem

    class Words(val text: String, val color: Color) : BarItem

    class Key(val label: String, val color: Color, val action: () -> Unit) : BarItem

    /** A name with its identifier; it opens the details when tapped. 名前と識別子。押すと詳細を開く。 */
    class Title(val label: String, val mark: String, val name: String, val action: () -> Unit) : BarItem

    /** Days until everything is erased when the app is not opened. 開かないと全消去されるまでの日数。 */
    class Wipe(val days: Int) : BarItem

    data object None : BarItem
}

/** The square that tells the state of the Tor link. Tor の回線の状態を表す四角。 */
enum class LinkState {
    Up,
    Connecting,
    Down,
    Off,
    ;

    val color: Color
        get() = when (this) {
            Up -> Term.Green
            Connecting -> Term.Warn
            Down -> Term.Red
            Off -> Term.Dim
        }
}

@Composable
fun LinkMark(state: LinkState, label: String = "TOR", style: TextStyle = Term.Small) {
    val square = Modifier.size(Term.length(7))

    Row(verticalAlignment = Alignment.CenterVertically) {
        Box(if (state == LinkState.Off) square.border(1.dp, Term.Dim) else square.background(state.color))
        if (label.isNotEmpty()) {
            Spacer(Modifier.width(Term.length(5)))
            Line(label, if (state == LinkState.Up) Term.Text else state.color, style)
        }
    }
}

/** The Tor link as the bar shows it. 帯に出す Tor の回線の状態。 */
private fun linkState(model: Model): LinkState = when {
    model.reach == Reach.Offline -> LinkState.Down
    model.connecting -> LinkState.Connecting
    else -> LinkState.Up
}

/** The device's network state, for the frame of every screen. 端末のネットワークの状態。どの画面の枠でも使う。 */
val LocalReach = compositionLocalOf { Reach.Online }

/** The model, for the parts every screen shares. どの画面にも共通の部品が使うモデル。 */
val LocalModel = staticCompositionLocalOf<Model?> { null }

@Composable
private fun BarPart(item: BarItem) {
    when (item) {
        BarItem.Link -> BarLink()
        BarItem.LinkOff -> LinkMark(LinkState.Off)
        is BarItem.Words -> Line(item.text, item.color, Term.Small.copy(lineHeight = Term.Small.fontSize), maxLines = 1)
        is BarItem.Key -> Box(
            Modifier.press(verb(item.label), item.action).defaultMinSize(Term.touch, Term.touch)
                .padding(top = 8.dp, bottom = 8.dp, end = 8.dp).semantics { contentDescription = item.label },
            contentAlignment = Alignment.CenterStart,
        ) { Line(item.label, item.color, Term.Small) }
        is BarItem.Title -> Row(
            Modifier.press("info", item.action).heightIn(min = Term.touch).padding(vertical = 8.dp)
                .semantics { contentDescription = item.name },
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Line(item.label, Term.Bright, Term.Name, maxLines = 1)
            Spacer(Modifier.width(Term.length(6)))
            Line(item.mark, Term.Dim, Term.Small)
        }
        is BarItem.Wipe -> Row(verticalAlignment = Alignment.CenterVertically) {
            Icon(IconName.Skull, Term.Warn, size = 14)
            Spacer(Modifier.width(Term.length(3)))
            Line("${item.days}d", Term.Warn, Term.Small)
        }
        BarItem.None -> {}
    }
}

@Composable
private fun Line(text: String, color: Color, style: TextStyle, maxLines: Int) {
    BasicText(text, style = style.copy(color = color, shadow = glow(color)), maxLines = maxLines, overflow = TextOverflow.Ellipsis)
}

// Local mode shows on every screen, with the devices in reach.
// ローカルモードであることを、届く範囲の端末の数と一緒に、どの画面にも出す。
@Composable
private fun BarLink() {
    val model = LocalModel.current
    if (model?.mode == Mode.LOCAL) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Icon(IconName.Radio, Term.Warn, size = 14)
            Spacer(Modifier.width(Term.length(4)))
            Line("LOCAL · ${Shell.nearby}", Term.Warn, Term.Small)
        }
        return
    }

    LinkMark(if (model == null) LinkState.Off else linkState(model))
}

@Composable
fun TopBar(left: BarItem, center: BarItem, right: BarItem) {
    Box(
        Modifier.fillMaxWidth().heightIn(min = Term.length(34)).padding(horizontal = Term.Side),
        contentAlignment = Alignment.Center,
    ) {
        Row(Modifier.fillMaxWidth(), Arrangement.SpaceBetween, Alignment.CenterVertically) {
            BarPart(left)
            BarPart(right)
        }
        BarPart(center)
    }
    Rule()
}

/** The function keys: cells divided by lines, as in the mock. ファンクションキー。モックと同じ、線で区切ったマス。 */
@Composable
fun FnBar(keys: List<FnKey>, perRow: Int, height: Dp) {
    keys.chunked(perRow).forEach { row ->
        Rule()
        Row(Modifier.fillMaxWidth().height(height)) {
            row.forEachIndexed { column, key ->
                if (column > 0) {
                    Box(Modifier.width(1.dp).fillMaxHeight().background(Term.Line))
                }
                Box(
                    Modifier.weight(1f).fillMaxHeight().press(key.command ?: verb(key.label), key.action).semantics {
                        contentDescription = key.label
                    },
                    contentAlignment = Alignment.Center,
                    // Brackets, as a text screen draws a button. 括弧つき。文字だけの画面でのボタンの描き方。
                ) { KeyLabel("[${key.label}]", key.color) }
            }
        }
    }
}

/**
 * A key's label on one line. One wider than its cell is drawn smaller, as iOS
 * does: an English label is longer than the Japanese one.
 * キーの文字。1 行。マスより広いものは、iOS と同じく小さく描く。英語は日本語より長い。
 */
@Composable
private fun KeyLabel(text: String, color: Color) {
    val full = Term.Body.fontSize
    var size by remember(text, full) { mutableStateOf(full) }

    BasicText(
        text,
        style = Term.Body.copy(color = color, shadow = glow(color), fontSize = size),
        maxLines = 1,
        softWrap = false,
        overflow = TextOverflow.Ellipsis,
        onTextLayout = { drawn ->
            if (drawn.hasVisualOverflow && size > full * KEY_SHRINK_FLOOR) {
                size *= KEY_SHRINK_STEP
            }
        },
    )
}

// As far as iOS shrinks a label (minimumScaleFactor). iOS が文字を縮める下限と同じ。
private const val KEY_SHRINK_FLOOR = 0.7f
private const val KEY_SHRINK_STEP = 0.95f

/** The line of feedback above the keys. キーの上の、知らせの 1 行。 */
@Composable
fun NoticeLine(notice: String, color: Color = Term.Bright) {
    if (notice.isEmpty()) {
        return
    }

    Row(Modifier.fillMaxWidth().padding(horizontal = Term.Side, vertical = Term.length(6))) {
        Line("[warn] ", Term.Warn)
        Line(notice, color)
    }
}

/**
 * The frame every screen shares: top bar, body, notice line, function keys,
 * and the keyboard of the open field at the foot. `name` is the screen's name
 * on the right of the bar, unless `right` says otherwise.
 * どの画面にも共通の枠。上の帯、本文、知らせの 1 行、ファンクションキー、下端に開いた入力欄の
 * キーボード。`name` は帯の右に出す画面の名前。`right` があれば、そちらを出す。
 */
@Composable
fun Frame(
    name: String,
    left: BarItem = BarItem.Link,
    center: BarItem = BarItem.None,
    right: BarItem? = null,
    backdrop: Backdrop = Backdrop.None,
    notice: String = "",
    keys: List<FnKey>,
    body: @Composable ColumnScope.() -> Unit,
) {
    val local = LocalModel.current?.mode == Mode.LOCAL
    val host = LocalPadHost.current
    LeaveOnBack(keys)
    ClosePadOnBack()

    Ground(backdrop) {
        TopBar(left, center, right ?: BarItem.Words(name, Term.Dim))
        if (!local && LocalReach.current == Reach.Offline) {
            OfflineLine()
        }

        Column(
            Modifier.weight(1f).fillMaxWidth().padding(horizontal = Term.Side).padding(top = Term.length(12)).printDown(),
            content = body,
        )

        NoticeLine(notice)
        // The field being typed into is the prompt while its keyboard is open.
        // キーボードが開いている間は、入力中の欄がプロンプトの役をする。
        if (host.pad == null && LocalConsole.current.ownPrompts == 0) {
            ConsoleLine()
        }
        FnBar(keys, KEYS_PER_ROW, Term.length(if (host.pad == null) 52 else 40))
        host.pad?.let { PadKeys(it, host.paste) }
    }
}

/**
 * The system's back gesture presses the key that leaves the screen, when the
 * screen has one. Keys that decide something are never pressed by it.
 * OS の「戻る」は、画面を離れるキーがあれば、それを押す。何かを決めるキーは、押さない。
 */
@Composable
fun LeaveOnBack(keys: List<FnKey>) {
    val leaving = setOf(t("前頁"), t("復帰"), t("取消"))
    val leave = keys.firstOrNull { it.label in leaving }

    BackHandler(enabled = leave != null) { leave?.action?.invoke() }
}

/** While the app's keyboard is open, the back gesture closes it first. アプリのキーボードが開いている間は、「戻る」で先にそれを閉じる。 */
@Composable
fun ClosePadOnBack() {
    val host = LocalPadHost.current

    BackHandler(enabled = host.pad != null) { host.pad?.open = false }
}

/** The black ground of a screen, with what moves behind it. 画面の黒い地と、その後ろで動くもの。 */
@Composable
fun Ground(backdrop: Backdrop, fade: Float = Term.backdropFade, content: @Composable ColumnScope.() -> Unit) {
    Box(Modifier.fillMaxSize().background(Term.Back)) {
        BackdropView(backdrop, Modifier.matchParentSize().alpha(fade))
        Column(Modifier.fillMaxSize().systemBarsPadding(), content = content)
    }
}

@Composable
fun OfflineLine() {
    Box(Modifier.padding(horizontal = Term.Side)) { Log(Mark.Fail, R_OFFLINE, Term.Red) }
}

/**
 * Draws wider than the body by the side margin on both sides: keys and rows
 * that run edge to edge, as in the mock.
 * 本文より、左右の余白の分だけ広く描く。モックと同じ、端から端まで並ぶキーと行のため。
 */
fun Modifier.bleed(): Modifier = layout { measurable, constraints ->
    val extra = Term.Side.roundToPx() * 2
    val width = constraints.maxWidth + extra
    val placed = measurable.measure(constraints.copy(minWidth = width, maxWidth = width))

    layout(constraints.maxWidth, placed.height) { placed.place(-extra / 2, 0) }
}

/**
 * What the device scripts read where the screen shows a picture or has no
 * line of its own: a name with no text on screen (tools/adbui.py).
 * 端末の試験のスクリプトが読むもの。画面に文字がない所に置く、名前だけの印。
 */
@Composable
fun TestMark(words: String) {
    // Not in a released app: the mark would read the exchange code to any screen reader.
    // 公開版には置かない。交換の番号が、読み上げの仕組みに渡ってしまう。
    if (!BuildConfig.TEST_HOOKS) {
        return
    }
    Box(Modifier.size(1.dp).semantics { contentDescription = words })
}

private const val KEYS_PER_ROW = 4

/** A body that scrolls when it is taller than the screen. 画面より長いときに、縦に送れる本文。 */
@Composable
fun ColumnScope.Scroll(content: @Composable ColumnScope.() -> Unit) {
    Column(Modifier.weight(1f).fillMaxWidth().verticalScroll(rememberScrollState()), content = content)
}

/** Empty space of a length of the mock. モックでの長さの、空き。 */
@Composable
fun Gap(points: Int) {
    Spacer(Modifier.height(Term.length(points)))
}
