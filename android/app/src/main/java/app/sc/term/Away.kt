package app.sc.term

/** What leaving the screen means. 画面を離れたときの扱い。 */
enum class OnStop { LockNow, LockLater }

/** What coming back means. 画面に戻ったときの扱い。 */
enum class OnStart { Open, Stay, Relock }

/**
 * The photo picker, the file screens and the share sheet are other apps'
 * screens: leaving for them does not lock the app at once, but only for
 * [limitMs].
 * 写真の選択、ファイルの画面、共有の画面は、ほかのアプリの画面。そこへ移るときは
 * すぐには施錠しないが、[limitMs] を過ぎたら施錠する。
 */
class Away(private val limitMs: Long) {
    private var out = false
    private var stoppedAt: Long? = null

    fun leaveFor() {
        out = true
    }

    /** Back on screen: a sheet that never stopped the app is over too. 画面に戻った。アプリを止めなかった共有の画面も、終わっている。 */
    fun resumed() {
        out = false
    }

    fun stopped(nowMs: Long): OnStop {
        if (!out) {
            return OnStop.LockNow
        }
        stoppedAt = nowMs

        return OnStop.LockLater
    }

    fun started(nowMs: Long): OnStart {
        val wasOut = out
        val since = stoppedAt
        out = false
        stoppedAt = null

        if (!wasOut) {
            return OnStart.Open
        }
        // The timer that locks does not run while the device sleeps.
        // 施錠のタイマーは、端末が眠っている間は進まない。
        val tooLong = since != null && nowMs - since >= limitMs

        return if (tooLong) OnStart.Relock else OnStart.Stay
    }
}
