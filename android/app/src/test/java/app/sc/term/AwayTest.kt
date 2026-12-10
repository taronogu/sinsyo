package app.sc.term

import org.junit.Assert.assertEquals
import org.junit.Test

class AwayTest {
    private val limit = 120_000L

    // The share sheet covers the app without stopping it; the next real
    // leave must lock at once.
    // 共有の画面は、アプリを止めずに上に重なる。その後で離れたら、すぐ施錠する。
    @Test
    fun aSheetThatNeverStoppedTheAppLeavesNoPass() {
        val away = Away(limit)

        away.leaveFor()
        away.resumed()

        assertEquals(OnStop.LockNow, away.stopped(0))
    }

    // The timer does not run while the device sleeps: the time away is
    // checked again on the way back.
    // 端末が眠るとタイマーは進まない。戻ったときに、離れていた時間を確かめ直す。
    @Test
    fun aLongStayAwayLocksOnTheWayBack() {
        val away = Away(limit)

        away.leaveFor()
        assertEquals(OnStop.LockLater, away.stopped(1_000))

        assertEquals(OnStart.Relock, away.started(1_000 + limit))
    }

    @Test
    fun aShortStayAwayKeepsTheAppOpen() {
        val away = Away(limit)

        away.leaveFor()
        away.stopped(1_000)

        assertEquals(OnStart.Stay, away.started(11_000))
    }

    @Test
    fun aPlainReturnStartsTheApp() {
        val away = Away(limit)

        assertEquals(OnStop.LockNow, away.stopped(0))
        assertEquals(OnStart.Open, away.started(5_000))
    }
}
