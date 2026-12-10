package app.sc.term

import android.view.HapticFeedbackConstants
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.composed
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.BlendMode
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlin.random.Random

// A press is a command typed at the prompt:
//
//   press [設定]  ->  $ config▮   the command is typed at the foot
//                 ->  the row stays in reverse video while it is typed
//                 ->  then the screen it names is printed
//
// 押すことは、プロンプトにコマンドを打つこと。下端の行にコマンドが打たれ、その間、押した行は
// 反転表示のまま。打ち終わると、その画面が出力される。

/** Milliseconds between two letters of an echoed command. 打ち込まれるコマンドの 1 文字ごとの間隔。 */
private const val ECHO_LETTER_MS = 16L

/** The longest a command takes to type, however long. 長いコマンドでも、打ち終わるまでの上限。 */
private const val ECHO_LONGEST_MS = 160L

/** Milliseconds the typed command stays before it runs. 打ち終えてから実行までの間。 */
private const val ECHO_HOLD_MS = 70L

/** The prompt at the foot of a screen: what a press types before it runs. 画面下端のプロンプト。 */
class Console {
    var line by mutableStateOf("")
        private set

    /** Prompts on screen that can show the echo. 打ち込みを表示できる、画面上のプロンプトの数。 */
    var prompts by mutableIntStateOf(0)

    /** Input lines of the screen's own: the frame leaves its prompt out. 画面自前の入力行の数。枠はプロンプトを出さない。 */
    var ownPrompts by mutableIntStateOf(0)

    /** Screens showing a code a camera must read: no scan lines over it. カメラに読ませるコードを出している数。 */
    var codes by mutableIntStateOf(0)

    /** True when the system's animations are off. OS のアニメーションが切られていれば真。 */
    var still = false
    private var busy = false
    private val scope = CoroutineScope(Dispatchers.Main.immediate)

    /**
     * Types `command` at the prompt, then runs `action`. A press while one is
     * being typed is dropped: a terminal takes one command at a time.
     * `command` をプロンプトに打ってから `action` を実行する。打っている間の押下は捨てる。
     */
    fun run(command: String, action: () -> Unit) {
        if (busy) {
            return
        }
        if (prompts <= 0 || still) {
            action()
            return
        }

        busy = true
        scope.launch {
            val step = minOf(ECHO_LETTER_MS, ECHO_LONGEST_MS / maxOf(command.length, 1))

            for (letter in command) {
                line += letter
                delay(step)
            }
            delay(ECHO_HOLD_MS)
            line = ""
            busy = false
            action()
        }
    }
}

val LocalConsole = staticCompositionLocalOf { Console() }

/** Counts this composable into `count` while it is on screen. 画面にある間、`count` に数える。 */
@Composable
private fun Counted(change: (Int) -> Unit) {
    DisposableEffect(Unit) {
        change(1)
        onDispose { change(-1) }
    }
}

/** Marks the screen as having its own input line. 画面に自前の入力行があることを伝える。 */
@Composable
fun OwnPrompt() {
    val shell = LocalConsole.current

    Counted { shell.ownPrompts += it }
}

/** Marks the screen as showing a code a camera must read. カメラに読ませるコードを出していることを伝える。 */
@Composable
fun PlainTube() {
    val shell = LocalConsole.current

    Counted { shell.codes += it }
}

/** The prompt line: `$ `, what is being typed, and the cursor. プロンプトの行。 */
@Composable
fun ConsoleLine() {
    val shell = LocalConsole.current
    Counted { shell.prompts += it }
    val cursor = cursorColor()

    androidx.compose.foundation.layout.Row(Modifier.padding(horizontal = Term.Side, vertical = Term.length(5))) {
        Line("\$ ", Term.Dim)
        Line(shell.line, Term.Bright)
        Line("▮", if (shell.line.isEmpty()) cursor else Term.Green)
    }
}

/** A question that waits for a key: the answer is typed after it. キーを待つ問い。答えは、その後ろに打たれる。 */
@Composable
fun Prompt(text: String) {
    val shell = LocalConsole.current
    Counted { shell.prompts += it }
    OwnPrompt()
    val cursor = cursorColor()

    androidx.compose.foundation.layout.Row(Modifier.padding(vertical = 2.dp)) {
        Line("$text ${shell.line}", Term.Bright)
        Line("▮", if (shell.line.isEmpty()) cursor else Term.Green)
    }
}

/** Reverse video: the black ground turns green and every text turns dark. 反転表示。黒い地は緑に、文字は暗く。 */
fun DrawScope.reverseVideo() {
    drawRect(Color.White, blendMode = BlendMode.Difference)
    drawRect(Term.Green, blendMode = BlendMode.Multiply)
}

/**
 * A key or row: pressing it types `command` at the prompt, then acts. It
 * stays in reverse video from the press until the command has run.
 * キーや行。押すと `command` がプロンプトに打たれ、それから動く。押してから実行まで反転表示。
 */
fun Modifier.press(command: String, action: () -> Unit): Modifier = composed {
    val shell = LocalConsole.current
    val view = LocalView.current
    var chosen by remember { mutableStateOf(false) }

    clickable {
        chosen = true
        view.performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP)
        Sounds.tap(PressSound.Key)
        shell.run(command) {
            chosen = false
            action()
        }
    }.drawWithContent {
        drawContent()
        if (chosen) {
            reverseVideo()
        }
    }
}

/**
 * The command a key types, by its label as shown; a label without one is typed as it is.
 * キーが打つコマンド。表示どおりのラベルで引く。ないラベルは、そのまま打つ。
 */
fun verb(label: String): String = TYPED.entries.firstOrNull { t(it.key) == label }?.value ?: label

private val TYPED = mapOf(
    "復帰" to "cd ..", "中止" to "^C", "取消" to "^C", "終了" to "exit", "省略" to "skip", "保留" to "hold",
    "続行" to "next", "次頁" to "next", "退室" to "cd ..", "訂正" to "bs", "前頁" to "prev", "help" to "help", "全文" to "licenses",
    "追加" to "add", "設定" to "config", "施錠" to "lock", "一斉" to "send --all", "紹介" to "intro",
    "照合" to "verify", "一致" to "verify --match", "不一致" to "verify --differ", "削除実行" to "rm --force",
    "QR 読取" to "scan", "相手 QR 読取" to "scan", "待受" to "listen", "参加" to "join", "作成" to "new",
    "送信" to "send", "送付" to "share", "承諾" to "accept", "拒否" to "deny", "保存" to "save", "登録" to "register",
    "読込" to "load", "書出" to "export", "同期" to "sync", "全選択" to "select --all", "改名" to "rename",
    "解除" to "unset", "切替" to "mode --switch", "全消去" to "wipe --all",
    "公開追加" to "mailbox add --public", "保管専用化" to "mailbox serve",
    "退出" to "leave", "退出実行" to "leave --force", "破棄" to "drop", "破棄実行" to "drop --force",
    "モード" to "mode", "LOCAL 起動" to "mode local", "接続方法変更" to "setup bridges", "グループ" to "group",
    "アプリ配布" to "share",
)

// The tube. ブラウン管。

/** Dp from one scan line to the next. 走査線の間隔。 */
private val TUBE_PITCH = 3.dp
private const val TUBE_LINE_SHADE = 0.22f
private const val TUBE_CORNER_SHADE = 0.45f

/** Milliseconds the bright band takes to roll down the screen. 明るい帯が画面を下りきる時間。 */
private const val TUBE_ROLL_MS = 7000L
private val TUBE_BAND = 90.dp
private const val TUBE_BAND_LIGHT = 0.035f

/** How much the picture dims at its darkest flicker. ちらつきで最も暗くなる量。 */
private const val TUBE_FLICKER = 0.035f
private const val TUBE_STEP_MS = 90L

/** The share of the text's own colour in its glow. 文字のにじみに使う、文字の色の濃さ。 */
const val GLOW_ALPHA = 0.55f
const val GLOW_RADIUS = 7f

/**
 * The face of a cathode-ray tube over the screens: scan lines, dark corners,
 * a band that rolls down, and a faint flicker. Nothing moves when the
 * system's animations are off.
 * 画面に重ねるブラウン管の面。走査線、暗い四隅、下りていく帯、わずかなちらつき。OS の
 * アニメーションを切る設定では動かさない。
 */
@Composable
fun Tube(content: @Composable () -> Unit) {
    val shell = LocalConsole.current
    val still = motionOff()
    val plain = shell.codes > 0
    var clock by remember { mutableStateOf(0L) }
    var dim by remember { mutableStateOf(0f) }
    LaunchedEffect(still) {
        shell.still = still
        while (!still) {
            delay(TUBE_STEP_MS)
            clock += TUBE_STEP_MS
            dim = Random.nextFloat() * TUBE_FLICKER
        }
    }

    Box(Modifier.fillMaxSize()) {
        content()
        Canvas(Modifier.fillMaxSize()) {
            if (!plain) {
                var y = 0f
                while (y < size.height) {
                    drawRect(Color.Black.copy(alpha = TUBE_LINE_SHADE), Offset(0f, y), Size(size.width, 1.dp.toPx()))
                    y += TUBE_PITCH.toPx()
                }
            }
            drawRect(
                Brush.radialGradient(
                    0.6f to Color.Transparent, 1f to Color.Black.copy(alpha = TUBE_CORNER_SHADE),
                    radius = maxOf(size.width, size.height) * 0.75f,
                ),
            )
            if (!still && !plain) {
                val band = TUBE_BAND.toPx()
                val top = (size.height + band) * (clock % TUBE_ROLL_MS) / TUBE_ROLL_MS - band

                drawRect(Color.Black.copy(alpha = dim))
                drawRect(
                    Brush.verticalGradient(
                        listOf(Color.Transparent, Color.White.copy(alpha = TUBE_BAND_LIGHT), Color.Transparent),
                        startY = top, endY = top + band,
                    ),
                    Offset(0f, top), Size(size.width, band),
                )
            }
        }
    }
}
