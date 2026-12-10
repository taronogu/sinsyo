package app.sc.term

import android.annotation.SuppressLint
import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioRecord
import android.media.AudioTrack
import android.media.MediaRecorder
import uniffi.sc_ffi.VoicePcm
import uniffi.sc_ffi.VoiceRecorder
import uniffi.sc_ffi.VoiceRoom
import kotlin.concurrent.thread

/**
 * Reads the microphone into the core's recorder. The sound stays in memory:
 * nothing is written to a file (spec 8.4).
 * マイクの音を、共通部品の録音に渡す。音はメモリー上にだけ置き、ファイルには書かない。
 */
@SuppressLint("MissingPermission")
class Mic(private val recorder: VoiceRecorder, private val onFull: () -> Unit, private val onFailed: () -> Unit) {
    @Volatile
    private var running = true
    private val reader: Thread

    init {
        val size = maxOf(AudioRecord.getMinBufferSize(RATE, CHANNEL, ENCODING), CHUNK_SAMPLES * Short.SIZE_BYTES)
        val source = AudioRecord(MediaRecorder.AudioSource.VOICE_RECOGNITION, RATE, CHANNEL, ENCODING, size)
        reader = thread(name = "sc-mic") { read(source) }
    }

    private fun read(source: AudioRecord) {
        val chunk = ShortArray(CHUNK_SAMPLES)
        // A microphone held by a call or another recorder does not start;
        // that must not end the app.
        // 通話やほかの録音が使っているマイクは、始められない。それでアプリを落とさない。
        val started = runCatching { source.startRecording() }.isSuccess &&
            source.recordingState == AudioRecord.RECORDSTATE_RECORDING
        if (!started) {
            source.release()
            onFailed()
            return
        }
        while (running) {
            val count = source.read(chunk, 0, chunk.size)
            if (count <= 0) {
                break
            }
            val room = runCatching { recorder.push(chunk.take(count)) }.getOrNull()
            if (room != VoiceRoom.OPEN) {
                onFull()
                break
            }
        }
        source.stop()
        source.release()
        chunk.fill(0)
    }

    /** Stops reading and waits until the microphone is released. 読み取りを止め、マイクを放すまで待つ。 */
    fun stop() {
        running = false
        reader.join(STOP_WAIT_MS)
    }

    companion object {
        /** The microphone's sample rate; the core converts it. マイクのサンプリング周波数。共通部品が変換する。 */
        const val RATE = 16_000
        private const val CHANNEL = AudioFormat.CHANNEL_IN_MONO
        private const val ENCODING = AudioFormat.ENCODING_PCM_16BIT
        private const val CHUNK_SAMPLES = 1_600
        private const val STOP_WAIT_MS = 1_000L
    }
}

/** Plays decoded sound once, inside the app only (spec 8.3.1). 復号した音を、アプリの中でだけ、1 回再生する。 */
class Speaker {
    private var track: AudioTrack? = null

    fun play(sound: VoicePcm) {
        stop()
        val samples = sound.pcm.toShortArray()
        if (samples.isEmpty()) {
            return
        }
        val format = AudioFormat.Builder()
            .setSampleRate(sound.sampleRate.toInt())
            .setEncoding(AudioFormat.ENCODING_PCM_16BIT)
            .setChannelMask(AudioFormat.CHANNEL_OUT_MONO)
            .build()
        val attributes = AudioAttributes.Builder()
            .setUsage(AudioAttributes.USAGE_MEDIA)
            .setContentType(AudioAttributes.CONTENT_TYPE_SPEECH)
            .build()
        val made = AudioTrack.Builder()
            .setAudioAttributes(attributes)
            .setAudioFormat(format)
            .setTransferMode(AudioTrack.MODE_STATIC)
            .setBufferSizeInBytes(samples.size * Short.SIZE_BYTES)
            .build()
        made.write(samples, 0, samples.size)
        made.play()
        track = made
    }

    fun stop() {
        track?.let {
            runCatching { it.stop() }
            it.release()
        }
        track = null
    }
}
