package app.sc.term

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network

/** Whether the device has any network. 端末にネットワークがあるか。 */
enum class Reach { Online, Offline }

/**
 * Reports when the device gains or loses its network, so a wait with no
 * network is not shown as "connecting".
 * 端末がネットワークを得た・失ったことを知らせる。ネットワークがない待ちを、
 * 「接続中」と表示しないため。
 */
class NetWatch(context: Context, private val onChange: (Reach) -> Unit) : ConnectivityManager.NetworkCallback() {
    private val manager = context.getSystemService(ConnectivityManager::class.java)

    // "Validated" is not asked for: where Tor needs a bridge, the system's
    // own check of the internet may fail while Tor still works.
    // 「検証済み」は条件にしない。ブリッジが要る環境では、OS の疎通確認が失敗しても Tor は通じる。
    fun start() {
        onChange(if (manager.activeNetwork == null) Reach.Offline else Reach.Online)
        manager.registerDefaultNetworkCallback(this)
    }

    /** Ends the reports. 知らせるのをやめる。 */
    fun stop() {
        runCatching { manager.unregisterNetworkCallback(this) }
    }

    override fun onAvailable(network: Network) {
        onChange(Reach.Online)
    }

    override fun onLost(network: Network) {
        onChange(Reach.Offline)
    }
}
