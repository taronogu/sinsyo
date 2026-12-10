package app.sc.term

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import uniffi.sc_ffi.App
import uniffi.sc_ffi.BridgeHelper
import uniffi.sc_ffi.Change
import uniffi.sc_ffi.ChangeListener
import uniffi.sc_ffi.LocalMeet
import uniffi.sc_ffi.LocalStep
import uniffi.sc_ffi.Mode

/**
 * The one core of the process. It outlives the screen: in local mode the
 * radio goes on while the app is locked or closed (spec 18.3).
 *
 *   MainActivity ─▶ Model ─┐
 *                          ├─▶ Shell.core ◀─ Mesh ◀─ MeshService (keeps the process)
 *
 * プロセスに 1 つだけの共通部品。画面より長く生きる。ローカルモードでは、アプリを施錠したり
 * 閉じたりしても、無線が動き続ける。
 */
object Shell : ChangeListener, MeshCore {
    private var core: App? = null
    private var mesh: Mesh? = null

    /** The screen that is told about changes. 変化を伝える先の画面。 */
    @Volatile
    var screen: ChangeListener? = null

    /** Devices of local mode in reach. 届く範囲にある、ローカルモードの端末の数。 */
    var nearby by mutableStateOf(0)
        private set

    /** Local mode's radio, as last seen. ローカルモードの無線の、最後に見た状態。 */
    var radio by mutableStateOf(RadioPower.ON)
        private set

    @Synchronized
    fun core(context: Context, helper: BridgeHelper): App {
        core?.let { return it }
        val app = context.applicationContext
        val made = App(app.filesDir.path, helper, AndroidKeystore(app), this)
        core = made

        return made
    }

    override fun onChange(change: Change, contact: Long) {
        screen?.onChange(change, contact)
    }

    override fun open(peer: String): LocalMeet? = core?.localMeetOpen(peer)

    override fun packet(id: ULong, packet: ByteArray): LocalStep? =
        runCatching { core?.localMeetPacket(id, packet) }.getOrNull()

    override fun close(id: ULong) {
        core?.localMeetClose(id)
    }

    /** What keeps the process alive in the background, if anything. 裏でプロセスを生かしておく理由。なければ `null`。 */
    internal fun duty(): Duty? {
        val running = core ?: return null

        return when {
            running.mode() == Mode.LOCAL -> Duty.Carry
            running.keeperStatus().running -> Duty.Keep
            else -> null
        }
    }

    /**
     * Starts or stops the background service to match what the app does:
     * local mode's radio, or the mailbox of a mailbox-only device.
     * アプリがしていることに合わせて、裏のサービスを始める、または止める。ローカルモードの
     * 無線か、預かり専用の端末の預かり役。
     */
    fun followMode(context: Context) {
        val app = context.applicationContext
        val service = Intent(app, MeshService::class.java)
        if (duty() != null) {
            // Refused while the app is not on screen (Android 12); the next start of the screen asks again.
            // 画面が出ていない間は断られる（Android 12 以上）。次に画面が出たときに、もう一度始める。
            runCatching { app.startForegroundService(service) }
        } else {
            app.stopService(service)
        }
    }

    @Synchronized
    internal fun startMesh(context: Context) {
        if (mesh != null) {
            return
        }
        // The radio reports from its own thread. 無線は、自分のスレッドから知らせる。
        val main = Handler(Looper.getMainLooper())
        mesh = Mesh(
            context.applicationContext, this,
            onNearby = { count -> main.post { nearby = count } },
            onRadio = { power -> main.post { radio = power } },
        ).also { it.start() }
    }

    @Synchronized
    internal fun stopMesh() {
        mesh?.stop()
        mesh = null
        nearby = 0
        radio = RadioPower.ON
    }
}

/** Why the process must stay alive in the background. 裏でもプロセスを生かしておく理由。 */
internal enum class Duty {
    /** Local mode: the radio carries envelopes (spec 18.3). ローカルモード。無線が封筒を運ぶ。 */
    Carry,

    /** Mailbox-only mode: the mailbox serves its owner (spec 6.1). 預かり専用。預かり役が持ち主に応える。 */
    Keep,
}

/**
 * Keeps the process alive: for the radio of local mode, or for the mailbox
 * of a mailbox-only device. Android asks for a lasting notice in return.
 * プロセスを生かしておく。ローカルモードの無線か、預かり専用の端末の預かり役のため。Android は、
 * その代わりに常駐の通知を求める。
 */
class MeshService : Service() {
    override fun onBind(intent: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        val duty = Shell.duty()
        val carries = duty == Duty.Carry
        val title = if (carries) R_LOCAL_NOTICE_TITLE else R_KEEPER_NOTICE_TITLE
        val notices = getSystemService(NotificationManager::class.java)
        notices.createNotificationChannel(NotificationChannel(CHANNEL, title, NotificationManager.IMPORTANCE_LOW))
        // Pressing the notice opens the app, where the mode is changed or the mailbox erased.
        // 通知を押すとアプリが開く。モードの切り替えも、預かり役の消去も、そこで行う。
        val open = PendingIntent.getActivity(this, 0, packageManager.getLaunchIntentForPackage(packageName), PendingIntent.FLAG_IMMUTABLE)
        val notice = Notification.Builder(this, CHANNEL)
            .setSmallIcon(if (carries) R.drawable.ic_radio else R.drawable.ic_mailbox)
            .setContentTitle(title)
            .setContentText(if (carries) R_LOCAL_NOTICE_TEXT else R_KEEPER_NOTICE_TEXT)
            .setContentIntent(open)
            .setOngoing(true)
            .build()
        startForeground(NOTICE_ID, notice, serviceType(carries))
        if (carries) {
            Shell.startMesh(this)
        }
    }

    // The radio is a "connected device". A mailbox has no type of its own:
    // Android 14 has "special use" for that; older versions ask for no type.
    // 無線は「接続中の機器」。預かり役に当てはまる種類はない。Android 14 以上は「特別な用途」、
    // それより前は種類を求めない。
    private fun serviceType(carries: Boolean): Int = when {
        carries -> ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE
        Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE -> ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE
        else -> ServiceInfo.FOREGROUND_SERVICE_TYPE_NONE
    }

    // After the process was killed the mode is gone with it: nothing to restart.
    // プロセスが終わると、モードも一緒に消える。始め直すものはない。
    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int = START_NOT_STICKY

    override fun onDestroy() {
        Shell.stopMesh()
        super.onDestroy()
    }

    private companion object {
        const val CHANNEL = "local"
        const val NOTICE_ID = 1
    }
}
