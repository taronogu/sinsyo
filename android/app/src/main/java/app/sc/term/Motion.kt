package app.sc.term

import android.provider.Settings
import androidx.compose.foundation.IndicationNodeFactory
import androidx.compose.foundation.interaction.InteractionSource
import androidx.compose.foundation.interaction.PressInteraction
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.composed
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.ContentDrawScope
import androidx.compose.ui.graphics.drawscope.clipRect
import androidx.compose.ui.node.DelegatableNode
import androidx.compose.ui.node.DrawModifierNode
import androidx.compose.ui.node.invalidateDraw
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

// The screens move as a terminal does:
//
//   $ contacts▮        the command is typed, a letter at a time
//   [ ok ] ...         then the lines below are printed, top to bottom
//   passcode: **▮      a field that waits for input blinks its cursor
//   > [1] 対面 · 番号   what is pressed turns to reverse video
//
// All of it takes well under half a second and stops when the user turned
// the system's animations off.
// 画面は、端末のように動く。コマンドは 1 文字ずつ入力され、その下の行は上から順に出力される。
// 入力を待つ欄はカーソルが点滅し、押したものは光る。全体で 0.5 秒未満。OS のアニメーションを
// 切る設定では止める。

/** Milliseconds between two typed letters. 1 文字ごとの間隔（ミリ秒）。 */
private const val LETTER_MS = 22L

/** Milliseconds between two printed rows. 1 行ごとの間隔（ミリ秒）。 */
private const val ROW_MS = 12L

/** Milliseconds the printing waits for the command to be typed. コマンドの入力を待つ時間（ミリ秒）。 */
private const val LEAD_MS = 200L

/** Rows enough for the tallest screen. いちばん高い画面でも足りる行数。 */
private const val ROWS = 60

/** Milliseconds the cursor stays on, and off. カーソルが点いている時間と、消えている時間（ミリ秒）。 */
private const val BLINK_MS = 500L
private val ROW_HEIGHT = 26.dp
private val HEAD_HEIGHT = 44.dp

// As tall as the padding of a log line. ログの行の余白と同じ。
private val ROW_PAD = 2.dp

/** True when the user turned the system's animations off. OS のアニメーションを切る設定なら真。 */
@Composable
fun motionOff(): Boolean {
    val context = LocalContext.current

    return remember {
        Settings.Global.getFloat(context.contentResolver, Settings.Global.ANIMATOR_DURATION_SCALE, 1f) == 0f
    }
}

/** A line typed a letter at a time when it appears. 表示のときに、1 文字ずつ入力される行。 */
@Composable
fun TypedLine(text: String, color: Color = Term.Dim) {
    val still = motionOff()
    var shown by remember(text) { mutableStateOf(if (still) text.length else 0) }
    LaunchedEffect(text) {
        while (shown < text.length) {
            delay(LETTER_MS)
            shown += 1
        }
    }

    Line(if (shown < text.length) text.take(shown) + "▮" else text, color, modifier = Modifier.padding(vertical = ROW_PAD))
}

/** Prints the content from the top down, a row at a time, once. 中身を、上から 1 行ずつ、1 回だけ出力する。 */
fun Modifier.printDown(): Modifier = composed {
    val still = motionOff()
    var rows by remember { mutableStateOf(if (still) ROWS else 0) }
    LaunchedEffect(Unit) {
        delay(LEAD_MS)
        while (rows < ROWS) {
            delay(ROW_MS)
            rows += 1
        }
    }
    if (rows >= ROWS) {
        return@composed this
    }

    drawWithContent {
        clipRect(bottom = (HEAD_HEIGHT + ROW_HEIGHT * rows).toPx()) { this@drawWithContent.drawContent() }
    }
}

/** The colour of a cursor that waits for input: it blinks. 入力を待つカーソルの色。点滅する。 */
@Composable
fun cursorColor(): Color {
    val still = motionOff()
    val lit by produceState(true) {
        while (!still) {
            delay(BLINK_MS)
            value = !value
        }
    }

    return if (lit) Term.Green else Color.Transparent
}

/** What is pressed turns to reverse video. 押したものは反転表示になる。 */
object TermPress : IndicationNodeFactory {
    override fun create(interactionSource: InteractionSource): DelegatableNode = PressGlow(interactionSource)

    override fun equals(other: Any?): Boolean = other === this

    override fun hashCode(): Int = -1
}

private class PressGlow(private val source: InteractionSource) : Modifier.Node(), DrawModifierNode {
    private var pressed = false

    override fun onAttach() {
        coroutineScope.launch {
            source.interactions.collect { interaction ->
                pressed = interaction is PressInteraction.Press
                invalidateDraw()
            }
        }
    }

    override fun ContentDrawScope.draw() {
        drawContent()
        if (pressed) {
            reverseVideo()
        }
    }
}
