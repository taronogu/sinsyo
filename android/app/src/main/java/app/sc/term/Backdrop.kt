package app.sc.term

import android.graphics.Paint
import android.provider.Settings
import androidx.compose.foundation.Canvas
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.clipRect
import androidx.compose.ui.graphics.drawscope.drawIntoCanvas
import androidx.compose.ui.graphics.drawscope.withTransform
import androidx.compose.ui.graphics.nativeCanvas
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.platform.LocalContext
import androidx.core.content.res.ResourcesCompat
import kotlinx.coroutines.delay
import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.cos
import kotlin.math.hypot
import kotlin.math.sin
import kotlin.math.sqrt

/**
 * What moves faintly behind a screen, as in the approved mock. Nothing here
 * shows a real relay, address or country.
 * 画面の後ろで薄く動くもの。承認済みのモックと同じ。実際の中継、アドレス、国は出さない。
 *
 *   map     dotted world map             lock (still), connecting (live)
 *   rain    columns of ciphertext        contacts
 *   globe   wire globe and a 6-hop path  chat
 *   radar   rings and a sweep            local mode
 *   scope   grid and two waves           recording
 *   rounds  Feistel rounds               mailbox pairing
 */
enum class Backdrop { None, MapStill, MapLive, Rain, Globe, Radar, Scope, Rounds }

// The mock's canvas: every drawing is laid out on it and scaled to the screen.
// モックの画面の大きさ。どの絵もこの上に配置し、画面に合わせて拡大する。
private const val DESIGN_WIDTH = 390f
private const val DESIGN_HEIGHT = 844f
private const val FRAME_MS = 83L
private const val LABEL_SIZE = 9f
private val GREEN = Term.Green

/** Paints for the small labels inside a drawing. 絵の中の小さな文字の描き方。 */
private class Labels(val left: Paint, val right: Paint)

@Composable
fun BackdropView(kind: Backdrop, modifier: Modifier = Modifier) {
    if (kind == Backdrop.None) {
        return
    }
    val context = LocalContext.current
    // A still picture when the user turned animations off. アニメーションを切る設定では、止まった絵にする。
    val still = remember {
        Settings.Global.getFloat(context.contentResolver, Settings.Global.ANIMATOR_DURATION_SCALE, 1f) == 0f
    }
    var time by remember { mutableStateOf(0.0) }
    if (!still && kind != Backdrop.MapStill) {
        LaunchedEffect(kind) {
            val started = System.nanoTime()
            while (true) {
                delay(FRAME_MS)
                time = (System.nanoTime() - started) / NANOS_PER_SECOND
            }
        }
    }
    val labels = remember {
        val face = ResourcesCompat.getFont(context, R.font.mplus1code)
        val left = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            typeface = face
            textSize = LABEL_SIZE
            color = GREEN.toArgb()
        }
        Labels(left, Paint(left).apply { textAlign = Paint.Align.RIGHT })
    }

    Canvas(modifier) {
        val scale = size.width / DESIGN_WIDTH
        clipRect {
            withTransform({
                translate(0f, (size.height - DESIGN_HEIGHT * scale) / 2)
                scale(scale, scale, Offset.Zero)
            }) { draw(kind, time, labels) }
        }
    }
}

private const val NANOS_PER_SECOND = 1e9

private fun DrawScope.draw(kind: Backdrop, time: Double, labels: Labels) {
    when (kind) {
        Backdrop.MapStill -> drawMap(MAP_TOP_STILL)
        Backdrop.MapLive -> {
            drawMap(MAP_TOP_LIVE)
            drawRoute(time, labels)
        }
        Backdrop.Rain -> drawRain(time, labels)
        Backdrop.Globe -> drawGlobe(time, labels)
        Backdrop.Radar -> drawRadar(time, labels)
        Backdrop.Scope -> drawScope(time, labels)
        Backdrop.Rounds -> drawRounds(time, labels)
        Backdrop.None -> {}
    }
}

private fun DrawScope.label(paint: Paint, text: String, x: Float, y: Float, alpha: Float = 1f) {
    paint.alpha = (alpha * FULL_ALPHA).toInt()
    drawIntoCanvas { it.nativeCanvas.drawText(text, x, y + LABEL_SIZE / 3, paint) }
}

private const val FULL_ALPHA = 255
private const val FAINT_LABEL = 0.35f

/** 0...1 and back, once per `period`. `period` ごとに、0 から 1 へ行って戻る。 */
private fun pulse(time: Double, period: Double, shift: Double = 0.0): Float =
    (0.5 - 0.5 * cos((time + shift) / period * 2 * PI)).toFloat()

/** The point at `part` (0...1) of the way along straight pieces. 折れ線の上の、全長の `part` の位置。 */
private fun along(points: List<Offset>, part: Double): Offset {
    val lengths = points.zipWithNext { from, to -> hypot(to.x - from.x, to.y - from.y) }
    var left = lengths.sum() * part.toFloat()

    for ((index, length) in lengths.withIndex()) {
        if (left <= length && length > 0) {
            return points[index] + (points[index + 1] - points[index]) * (left / length)
        }
        left -= length
    }

    return points.lastOrNull() ?: Offset.Zero
}

private fun polyline(points: List<Offset>): Path = Path().apply {
    points.forEachIndexed { index, point -> if (index == 0) moveTo(point.x, point.y) else lineTo(point.x, point.y) }
}

private fun DrawScope.square(centre: Offset, side: Float, color: Color) {
    drawRect(color, Offset(centre.x - side / 2, centre.y - side / 2), Size(side, side))
}

private fun dashed(width: Float, on: Float, off: Float, phase: Float = 0f) =
    Stroke(width, pathEffect = PathEffect.dashPathEffect(floatArrayOf(on, off), phase))

// ---- the dotted map ----

private const val MAP_TOP_STILL = 284f
private const val MAP_TOP_LIVE = 424f
private const val MAP_LEFT = 19f
private const val MAP_STEP_X = 348f / 83
private const val MAP_STEP_Y = 173f / 31
private const val MAP_DOT = 1.2f

private fun DrawScope.drawMap(top: Float) {
    val color = GREEN.copy(alpha = 0.14f)
    dotMapRows.forEachIndexed { row, line ->
        line.forEachIndexed { column, mark ->
            if (mark == '#') {
                drawCircle(color, MAP_DOT, Offset(MAP_LEFT + column * MAP_STEP_X, top + row * MAP_STEP_Y))
            }
        }
    }
}

// A made-up path across the map: Tor is being reached. 地図の上の、作った経路。Tor へ接続中。
private val ROUTE_STOPS = listOf(
    Offset(341f, 480f), Offset(273f, 440f), Offset(206f, 460f), Offset(161f, 440f),
    Offset(116f, 471f), Offset(169f, 426f), Offset(221f, 446f), Offset(281f, 426f),
    Offset(341f, 480f),
)
private val ROUTE_NODES = listOf(0, 2, 4, 6)

private fun DrawScope.drawRoute(time: Double, labels: Labels) {
    drawPath(polyline(ROUTE_STOPS), GREEN.copy(alpha = 0.4f), style = dashed(1f, 3f, 4f))
    ROUTE_NODES.forEachIndexed { order, stop ->
        square(ROUTE_STOPS[stop], 5f, GREEN.copy(alpha = 0.1f + 0.3f * pulse(time, 2.0, order * 0.5)))
    }
    square(along(ROUTE_STOPS, time % 6 / 6), 4f, Term.Bright.copy(alpha = 0.4f))
    label(labels.right, "tor bootstrap", 374f, 700f)
}

// ---- the globe ----

private val GLOBE_CENTRE = Offset(195f, 430f)
private const val GLOBE_RADIUS = 160f

// From this device through guard, middle and the meeting point to the peer.
// この端末から、入口、中間、待ち合わせ点を経て、相手まで。
private val HOPS = listOf(
    Offset(62f, 500f) to "ME", Offset(104f, 390f) to "G", Offset(160f, 330f) to "M", Offset(195f, 292f) to "RP",
    Offset(230f, 330f) to "M", Offset(286f, 390f) to "G", Offset(328f, 500f) to "PEER",
)

private fun DrawScope.oval(centre: Offset, halfWidth: Float, halfHeight: Float, color: Color, style: Stroke) {
    drawOval(color, Offset(centre.x - halfWidth, centre.y - halfHeight), Size(halfWidth * 2, halfHeight * 2), style = style)
}

private fun DrawScope.drawGlobe(time: Double, labels: Labels) {
    val wire = GREEN.copy(alpha = 0.13f)
    val thin = Stroke(0.8f)
    oval(GLOBE_CENTRE, GLOBE_RADIUS, GLOBE_RADIUS, wire, Stroke(1f))
    oval(GLOBE_CENTRE, GLOBE_RADIUS + 14, GLOBE_RADIUS + 14, wire, dashed(0.8f, 2f, 6f))

    // Lines of latitude: flat ellipses. 緯線。平たい楕円。
    for (step in -2..2) {
        val up = step * GLOBE_RADIUS * 0.433f * (if (abs(step) == 2) 1f else 1.155f)
        val half = sqrt(GLOBE_RADIUS * GLOBE_RADIUS - up * up)
        oval(Offset(GLOBE_CENTRE.x, GLOBE_CENTRE.y + up), half, half / 5, wire, thin)
    }
    // Lines of longitude: ellipses whose width swings, so the globe seems to turn.
    // 経線。幅が変わる楕円。地球が回って見える。
    for (index in 0 until 8) {
        val half = GLOBE_RADIUS * abs(cos((time / 16 + index / 8.0) * PI)).toFloat()
        oval(GLOBE_CENTRE, half, GLOBE_RADIUS, wire, thin)
    }

    val points = HOPS.map { it.first }
    drawPath(polyline(points), GREEN.copy(alpha = 0.32f), style = dashed(1f, 3f, 4f, (time % 1).toFloat() * 14))
    HOPS.forEachIndexed { index, (point, name) ->
        square(point, 6f, GREEN.copy(alpha = 0.08f + 0.24f * pulse(time, 2.4, index * 0.4)))
        label(labels.left, name, point.x + 6, point.y - 10)
    }
    val part = time % 3.1 / 3.1
    square(along(points, part), 5f, Term.Bright.copy(alpha = 0.32f))
    square(along(points, 1 - (part + 0.5) % 1), 5f, GREEN.copy(alpha = 0.32f))
    label(labels.left, "onion v3 · 6hop", 16f, 630f, FAINT_LABEL)
    label(labels.left, "1 KiB cells", 16f, 642f, FAINT_LABEL)
}

// ---- the radar ----

private val BLIPS = listOf(
    Offset(195f, 430f) to "ME", Offset(105f, 380f) to "", Offset(235f, 310f) to "",
    Offset(315f, 460f) to "PEER", Offset(145f, 530f) to "",
)
private const val SWEEP_SECONDS = 5.0
private const val SWEEP_DEGREES = 40f

private fun DrawScope.drawRadar(time: Double, labels: Labels) {
    for (radius in listOf(50f, 105f, 160f)) {
        drawCircle(GREEN.copy(alpha = 0.13f), radius, GLOBE_CENTRE, style = Stroke(0.7f))
    }

    // The sweep: a wedge that goes round once in five seconds. 走査。5 秒で 1 周する扇形。
    val turn = (time % SWEEP_SECONDS / SWEEP_SECONDS * 360).toFloat()
    drawArc(
        GREEN.copy(alpha = 0.07f), turn - SWEEP_DEGREES, SWEEP_DEGREES, useCenter = true,
        topLeft = Offset(GLOBE_CENTRE.x - GLOBE_RADIUS, GLOBE_CENTRE.y - GLOBE_RADIUS),
        size = Size(GLOBE_RADIUS * 2, GLOBE_RADIUS * 2),
    )

    BLIPS.forEachIndexed { index, (point, name) ->
        square(point, 6f, GREEN.copy(alpha = 0.04f + 0.14f * pulse(time, 5.0, index * 1.1)))
        if (name.isNotEmpty()) {
            label(labels.left, name, point.x + 7, point.y + 3)
        }
    }
    label(labels.left, "ble sweep", 16f, 620f, FAINT_LABEL)
    label(labels.left, "1 KiB", 16f, 632f, FAINT_LABEL)
}

// ---- the oscilloscope ----

private const val SCOPE_TOP = 150f
private const val SCOPE_BOTTOM = 450f

private fun wave(x: Float, shift: Float): Float {
    val at = (x + shift).toDouble()

    return (sin(at / 9.5) * 16 + sin(at / 23) * 12 + sin(at / 4.1) * 4).toFloat()
}

private fun DrawScope.drawScope(time: Double, labels: Labels) {
    val grid = GREEN.copy(alpha = 0.08f)
    var x = 0f
    while (x <= DESIGN_WIDTH) {
        drawLine(grid, Offset(x, SCOPE_TOP), Offset(x, SCOPE_BOTTOM))
        x += 26
    }
    var y = SCOPE_TOP
    while (y <= SCOPE_BOTTOM) {
        drawLine(grid, Offset(0f, y), Offset(DESIGN_WIDTH, y))
        y += 25
    }

    // The voice as spoken, then as sent. 話した声と、送る声。
    val traces = listOf(Triple(240f, 50.0, Term.Text.copy(alpha = 0.18f)), Triple(320f, 75.0, GREEN.copy(alpha = 0.3f)))
    for ((base, speed, color) in traces) {
        val points = (0..(DESIGN_WIDTH / 4).toInt()).map { Offset(it * 4f, base + wave(it * 4f, (time * speed).toFloat())) }
        drawPath(polyline(points), color, style = Stroke(1.1f))
    }

    for (index in 0 until 32) {
        val full = 20f + (index * 37) % 57
        val height = full * (0.25f + 0.75f * pulse(time, 1.2, (index * 13) % 12 / 10.0))
        drawRect(GREEN.copy(alpha = 0.09f), Offset(8f + index * 12, SCOPE_BOTTOM - height), Size(8f, height))
    }
    label(labels.right, t("原音"), 374f, 285f, FAINT_LABEL)
    label(labels.right, t("変換後"), 374f, 365f, FAINT_LABEL)
}

// ---- the rounds ----

private const val ROUND_COUNT = 8
private const val ROUND_TOP = 130f
private const val ROUND_STEP = 66f
private const val LEFT_X = 110f
private const val RIGHT_X = 280f

private fun DrawScope.drawRounds(time: Double, labels: Labels) {
    val ink = GREEN.copy(alpha = 0.14f)
    val boxes = Path()
    val links = Path()
    val path = mutableListOf(Offset(LEFT_X, ROUND_TOP))

    for (round in 0..ROUND_COUNT) {
        val y = ROUND_TOP + round * ROUND_STEP
        boxes.addRect(Rect(LEFT_X - 28, y, LEFT_X + 28, y + 18))
        boxes.addRect(Rect(RIGHT_X - 28, y, RIGHT_X + 28, y + 18))
        if (round == ROUND_COUNT) {
            break
        }

        // The right half goes through F into the left, then the halves swap.
        // 右半分が F を通って左に混ざり、その後、左右が入れ替わる。
        boxes.addRect(Rect(181f, y + 28, 209f, y + 44))
        links.moveTo(RIGHT_X, y + 18)
        links.lineTo(209f, y + 36)
        links.moveTo(181f, y + 36)
        links.lineTo(LEFT_X + 10, y + 36)
        links.moveTo(LEFT_X, y + 44)
        links.lineTo(RIGHT_X, y + ROUND_STEP)
        links.moveTo(RIGHT_X, y + 18)
        links.lineTo(LEFT_X, y + ROUND_STEP)

        val even = round % 2 == 0
        path.add(Offset(if (even) LEFT_X else RIGHT_X, y + 40))
        path.add(Offset(if (even) RIGHT_X else LEFT_X, y + ROUND_STEP))
    }
    drawPath(boxes, ink, style = Stroke(1f))
    drawPath(links, ink, style = Stroke(0.6f))

    val packet = along(path, time % 5 / 5)
    drawRect(Term.Bright.copy(alpha = 0.5f), Offset(packet.x - 4, packet.y - 2), Size(8f, 4f))
    label(labels.right, "round 1 → 8", 374f, 668f, FAINT_LABEL)
}

// ---- the rain ----

private const val RAIN_COLUMNS = 9
private const val RAIN_PITCH = 14f
// A column repeats after this many lines, so a shift by them cannot be seen.
// 列はこの行数で繰り返す。その分だけずらしても、見た目は変わらない。
private const val RAIN_REPEAT = 30
private const val RAIN_ALPHA = 0.055f
private const val BAND_HEIGHT = 40f
private const val BAND_SECONDS = 6.0

// Made once: eight hex digits a line. 1 回だけ作る。1 行に 16 進 8 桁。
private val RAIN_TEXTS: List<List<String>> = (0 until RAIN_COLUMNS).map { column ->
    var seed = 0x9E3779B9u * (column + 1).toUInt()
    (0 until RAIN_REPEAT).map {
        seed = seed * 1664525u + 1013904223u
        "%08x".format(seed.toInt())
    }
}

/**
 * Columns of made-up ciphertext drifting up, and a band of light going down.
 * The text never changes; only its place does.
 * 作った暗号文の列が上へ流れ、光の帯が下へ動く。文字は変わらず、位置だけが動く。
 */
private fun DrawScope.drawRain(time: Double, labels: Labels) {
    val lines = (DESIGN_HEIGHT / RAIN_PITCH).toInt() + 2
    for (column in 0 until RAIN_COLUMNS) {
        val loop = RAIN_PITCH * RAIN_REPEAT
        val moved = (time / (18 + column * 3) * loop % loop).toFloat()
        val first = (moved / RAIN_PITCH).toInt()
        for (line in 0 until lines) {
            val y = (first + line) * RAIN_PITCH - moved
            label(labels.left, RAIN_TEXTS[column][(first + line) % RAIN_REPEAT], 14f + column * 42, y, RAIN_ALPHA)
        }
    }

    val top = (time % BAND_SECONDS / BAND_SECONDS).toFloat() * (DESIGN_HEIGHT + BAND_HEIGHT) - BAND_HEIGHT
    drawRect(
        Brush.verticalGradient(listOf(GREEN.copy(alpha = 0f), GREEN.copy(alpha = 0.08f)), top, top + BAND_HEIGHT),
        Offset(0f, top), Size(DESIGN_WIDTH, BAND_HEIGHT),
    )
}
