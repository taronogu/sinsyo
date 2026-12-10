package app.sc.term

import android.content.Context
import android.media.AudioAttributes
import android.media.SoundPool
import android.os.Handler
import android.os.Looper
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.waitForUpOrCancellation
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.pointer.pointerInput

/** Whether keys make a sound. キーが音を出すか。 */
enum class KeySound { On, Off }

enum class Stroke { Down, Up }

/** What a press sounds like: several takes of each stroke. 押したときの音の種類。押す・離すごとに数テイク。 */
enum class PressSound(val down: IntArray, val up: IntArray) {
    /** Keys and rows. キーと行。 */
    Key(
        intArrayOf(
            R.raw.se_key_down_1, R.raw.se_key_down_2, R.raw.se_key_down_3, R.raw.se_key_down_4,
            R.raw.se_key_down_5, R.raw.se_key_down_6, R.raw.se_key_down_7,
        ),
        intArrayOf(
            R.raw.se_key_up_1, R.raw.se_key_up_2, R.raw.se_key_up_3, R.raw.se_key_up_4,
            R.raw.se_key_up_5, R.raw.se_key_up_6, R.raw.se_key_up_7,
        ),
    ),

    /** The keys of the keyboard. キーボードのキー。 */
    Type(
        intArrayOf(
            R.raw.se_type_down_1, R.raw.se_type_down_2, R.raw.se_type_down_3,
            R.raw.se_type_down_4, R.raw.se_type_down_5, R.raw.se_type_down_6,
        ),
        intArrayOf(
            R.raw.se_type_up_1, R.raw.se_type_up_2, R.raw.se_type_up_3,
            R.raw.se_type_up_4, R.raw.se_type_up_5, R.raw.se_type_up_6,
        ),
    ),

    /** Nothing: a passcode's length must not be heard. 無音。パスコードの桁数を、音で知らせない。 */
    Silent(intArrayOf(), intArrayOf()),
}

/** A sound of its own, played whole. 単独で、通して鳴らす音。 */
enum class Chime(val takes: IntArray) {
    Lock(intArrayOf(R.raw.se_lock_1, R.raw.se_lock_2, R.raw.se_lock_3)),
    Unlock(intArrayOf(R.raw.se_unlock_1, R.raw.se_unlock_2, R.raw.se_unlock_3)),
}

// Between the two strokes of a tap that is reported only once it is over.
// 終わってから知らされるタップの、押す音と離す音の間隔。
private const val TAP_GAP_MS = 70L
private const val VOICES = 4

/**
 * The sounds of keys: recordings of real buttons, one take picked at random
 * (button-sounds, MIT). Played as system sounds: silent mode mutes them.
 * キーの音。実物のボタンの録音で、毎回テイクを無作為に選ぶ。システム音として鳴らすので、
 * マナーモードで消える。
 */
object Sounds {
    var setting by mutableStateOf(KeySound.On)

    /** The microphone is open: a click would be recorded. マイクが開いている。音を出すと録音に入る。 */
    var recording = false

    private var pool: SoundPool? = null
    private val loaded = HashMap<Int, Int>()
    private val later = Handler(Looper.getMainLooper())

    fun start(context: Context) {
        if (pool != null) {
            return
        }
        val system = AudioAttributes.Builder()
            .setUsage(AudioAttributes.USAGE_ASSISTANCE_SONIFICATION)
            .setContentType(AudioAttributes.CONTENT_TYPE_SONIFICATION)
            .build()
        val made = SoundPool.Builder().setMaxStreams(VOICES).setAudioAttributes(system).build()
        val files = PressSound.entries.flatMap { it.down.asList() + it.up.asList() } + Chime.entries.flatMap { it.takes.asList() }

        files.forEach { loaded[it] = made.load(context, it, 1) }
        pool = made
    }

    fun press(sound: PressSound, stroke: Stroke) = play(if (stroke == Stroke.Down) sound.down else sound.up)

    /** Both strokes, for a press known only when it is over. 押す音と離す音。終わってから分かる押下用。 */
    fun tap(sound: PressSound) {
        press(sound, Stroke.Down)
        later.postDelayed({ press(sound, Stroke.Up) }, TAP_GAP_MS)
    }

    fun chime(chime: Chime) = play(chime.takes)

    private fun play(takes: IntArray) {
        if (setting == KeySound.Off || recording || takes.isEmpty()) {
            return
        }
        val id = loaded[takes.random()] ?: return

        pool?.play(id, 1f, 1f, 1, 0, 1f)
    }
}

/**
 * Sounds with the finger: down and up. For keys outside lists; in a list, a
 * scroll would click.
 * 指の動きに合わせて鳴らす。一覧の外のキー用。一覧の中では、スクロールでも鳴ってしまう。
 */
fun Modifier.sounding(sound: PressSound): Modifier = pointerInput(sound) {
    awaitEachGesture {
        awaitFirstDown(requireUnconsumed = false)
        Sounds.press(sound, Stroke.Down)
        waitForUpOrCancellation()
        Sounds.press(sound, Stroke.Up)
    }
}
