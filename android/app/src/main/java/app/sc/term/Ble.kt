package app.sc.term

import android.annotation.SuppressLint
import android.bluetooth.BluetoothDevice
import android.bluetooth.BluetoothGatt
import android.bluetooth.BluetoothGattCallback
import android.bluetooth.BluetoothGattCharacteristic
import android.bluetooth.BluetoothGattDescriptor
import android.bluetooth.BluetoothGattServer
import android.bluetooth.BluetoothGattServerCallback
import android.bluetooth.BluetoothGattService
import android.bluetooth.BluetoothManager
import android.bluetooth.BluetoothProfile
import android.bluetooth.BluetoothStatusCodes
import android.bluetooth.le.AdvertiseCallback
import android.bluetooth.le.AdvertiseData
import android.bluetooth.le.AdvertiseSettings
import android.bluetooth.le.ScanCallback
import android.bluetooth.le.ScanFilter
import android.bluetooth.le.ScanResult
import android.bluetooth.le.ScanSettings
import android.content.Context
import android.os.BatteryManager
import android.os.Build
import android.os.Handler
import android.os.HandlerThread
import android.os.Looper
import android.os.ParcelUuid
import android.os.SystemClock
import uniffi.sc_ffi.LocalMeet
import uniffi.sc_ffi.LocalStep
import java.security.SecureRandom
import java.util.UUID
import java.util.concurrent.ConcurrentHashMap
import kotlin.random.Random

/**
 * Carries key-exchange messages over BLE without OS pairing (spec 5.2).
 *
 *   A: advertise one random service UUID ─▶ GATT server ◀─ B: scan, pick by pseudo ID, connect
 *   B ── write (RX) ──▶ A        A ── notify (TX) ──▶ B
 *
 * OS のペアリングなしで、鍵交換のメッセージを BLE で運ぶ（仕様 5.2）。
 */
object KxBle {
    /** Fixed per protocol version; found only after connecting. 版ごとに固定。接続後にだけ見える。 */
    val SERVICE: UUID = UUID.fromString("5c3a7e10-4b2d-4f6e-9a1c-2d8e7f00a101")
    val RX: UUID = UUID.fromString("5c3a7e10-4b2d-4f6e-9a1c-2d8e7f00a102")
    val TX: UUID = UUID.fromString("5c3a7e10-4b2d-4f6e-9a1c-2d8e7f00a103")
    val CCCD: UUID = UUID.fromString("00002902-0000-1000-8000-00805f9b34fb")

    const val REQUESTED_MTU = 247
    const val RSSI_NEAR = -70
    const val MAX_PEERS = 5
    const val CONNECT_TIMEOUT_MS = 4000L
    const val EXCHANGE_MAX_MS = 120_000L

    private const val HEADER = 4
    private const val ATT_OVERHEAD = 3
    private const val MAX_ATTR = 512
    // The longest message is the list of a full pouch: 2000 ids of 16 bytes.
    // 最長のメッセージは、満杯の封筒の一覧。16 バイトの番号が 2000 個。
    const val MESSAGE_MAX = 64 * 1024
    private const val MIN_BODY = 16
    private const val MAX_FRAMES = MESSAGE_MAX / MIN_BODY
    private const val PSEUDO_ALPHABET = "23456789ABCDEFGHJKLMNPQRSTUVWXYZ"
    private const val PSEUDO_CHARS = 4
    private const val PSEUDO_BITS = 5
    // 16- and 32-bit UUIDs expand to this suffix; a random UUID never has it.
    // 16・32 ビットの UUID は、この末尾に展開される。乱数の UUID がこうなることはない。
    private const val BASE_UUID_LSB = -0x7fffff7fa064cb05L
    private const val BASE_UUID_MSB_LOW = 0x0000_1000L

    fun randomUuid(): UUID = SecureRandom().let { UUID(it.nextLong(), it.nextLong()) }

    /** First 20 bits as 4 characters (spec 5.2). 先頭 20 ビットを 4 文字にする。 */
    fun pseudoId(uuid: UUID): String {
        val top = (uuid.mostSignificantBits ushr (Long.SIZE_BITS - PSEUDO_CHARS * PSEUDO_BITS)).toInt()
        return (PSEUDO_CHARS - 1 downTo 0)
            .map { PSEUDO_ALPHABET[(top ushr (it * PSEUDO_BITS)) and 0x1F] }
            .joinToString("")
    }

    fun isShortFormUuid(uuid: UUID): Boolean {
        val lowOfMsb = uuid.mostSignificantBits and 0xFFFF_FFFFL
        return uuid.leastSignificantBits == BASE_UUID_LSB && lowOfMsb == BASE_UUID_MSB_LOW
    }

    /** Splits a message into frames `seq(2) total(2) data` that fit one ATT packet. */
    fun frames(message: ByteArray, mtu: Int): List<ByteArray> {
        val body = minOf(mtu - ATT_OVERHEAD, MAX_ATTR) - HEADER
        val total = maxOf(1, (message.size + body - 1) / body)
        return (0 until total).map { seq ->
            val chunk = message.copyOfRange(seq * body, minOf(message.size, (seq + 1) * body))
            byteArrayOf((seq shr 8).toByte(), seq.toByte(), (total shr 8).toByte(), total.toByte()) + chunk
        }
    }

    /** Collects frames; returns the message once its last frame arrives. */
    class Reassembler {
        private val parts = sortedMapOf<Int, ByteArray>()

        /** Frames kept for an unfinished message. 未完成のメッセージのために持っているフレームの数。 */
        fun held(): Int = parts.size

        fun add(frame: ByteArray): ByteArray? {
            if (frame.size < HEADER) {
                return null
            }

            val seq = ((frame[0].toInt() and 0xff) shl 8) or (frame[1].toInt() and 0xff)
            val total = ((frame[2].toInt() and 0xff) shl 8) or (frame[3].toInt() and 0xff)
            // What the peer says is not believed: it must not make this
            // device keep more than one message of the longest kind.
            // 相手の申告は信用しない。最長のメッセージ 1 つ分を超えて、溜めさせない。
            if (total > MAX_FRAMES || seq >= total) {
                return null
            }
            parts[seq] = frame.copyOfRange(HEADER, frame.size)
            if (parts.values.sumOf { it.size } > MESSAGE_MAX) {
                parts.clear()
                return null
            }
            if (parts.size < total) {
                return null
            }

            val whole = parts.values.fold(ByteArray(0)) { acc, part -> acc + part }
            parts.clear()
            return whole
        }
    }
}

/** What both BLE roles report to the key-exchange screen. 両方の役割が、鍵交換の画面に伝えること。 */
interface KxEvents {
    /** The link can carry messages now. メッセージを運べるようになった。 */
    fun onReady()
    fun onMessage(message: ByteArray)
    fun onClosed()
}

/** A nearby device offering an exchange. 交換を待っている近くの端末。 */
data class KxPeer(val address: String, val pseudoId: String, val rssi: Int)

// The value-taking GATT calls exist from Android 13 only (API 33).
// 値を引数で渡す GATT の呼び出しは、Android 13（API 33）以上にしかない。
@SuppressLint("MissingPermission")
@Suppress("DEPRECATION")
private object Compat {
    val hasValueApis: Boolean get() = Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU

    fun writeDescriptor(gatt: BluetoothGatt, descriptor: BluetoothGattDescriptor, value: ByteArray): Boolean {
        if (hasValueApis) {
            return gatt.writeDescriptor(descriptor, value) == BluetoothStatusCodes.SUCCESS
        }

        descriptor.value = value
        return gatt.writeDescriptor(descriptor)
    }

    fun write(gatt: BluetoothGatt, characteristic: BluetoothGattCharacteristic, value: ByteArray): Boolean {
        val type = BluetoothGattCharacteristic.WRITE_TYPE_DEFAULT
        if (hasValueApis) {
            return gatt.writeCharacteristic(characteristic, value, type) == BluetoothStatusCodes.SUCCESS
        }

        characteristic.writeType = type
        characteristic.value = value
        return gatt.writeCharacteristic(characteristic)
    }

    fun notify(
        server: BluetoothGattServer,
        device: BluetoothDevice,
        characteristic: BluetoothGattCharacteristic,
        value: ByteArray,
    ): Boolean {
        if (hasValueApis) {
            return server.notifyCharacteristicChanged(device, characteristic, false, value) ==
                BluetoothStatusCodes.SUCCESS
        }

        characteristic.value = value
        return server.notifyCharacteristicChanged(device, characteristic, false)
    }
}

/** Frames waiting to go out, one at a time. 1 つずつ送る、送出待ちのフレーム。 */
private class Outbox {
    private val frames = ArrayDeque<ByteArray>()
    private var busy = false

    @Synchronized
    fun add(more: List<ByteArray>) {
        frames.addAll(more)
    }

    /** The next frame, unless one is still in flight. 送信中でなければ、次のフレーム。 */
    @Synchronized
    fun take(): ByteArray? {
        if (busy) {
            return null
        }

        val frame = frames.removeFirstOrNull() ?: return null
        busy = true
        return frame
    }

    @Synchronized
    fun done() {
        busy = false
    }

    /** Nothing waits and nothing is in flight. 待っているものも、送信中のものもない。 */
    @Synchronized
    fun idle(): Boolean = frames.isEmpty() && !busy
}

/** Role A: advertises, then serves the exchange. 役割 A: 発信し、交換の相手をする。 */
@SuppressLint("MissingPermission")
class KxPeripheral(
    private val context: Context,
    private val events: KxEvents,
    /** Random per exchange, or the one a QR code named (spec 14.2). 交換ごとの乱数。または QR が示したもの。 */
    val advUuid: UUID = KxBle.randomUuid(),
) {
    private val manager = context.getSystemService(BluetoothManager::class.java)
    private val main = Handler(Looper.getMainLooper())
    private val inbound = KxBle.Reassembler()
    private val outbox = Outbox()
    private var server: BluetoothGattServer? = null
    private var tx: BluetoothGattCharacteristic? = null
    private var peer: BluetoothDevice? = null
    // Per device: another one that connects must not change the peer's frame size.
    // 端末ごとに持つ。別の端末が接続しても、相手のフレームの大きさを変えない。
    private val mtus = ConcurrentHashMap<String, Int>()

    fun start(): Boolean {
        val advertiser = manager.adapter?.bluetoothLeAdvertiser ?: return false
        val notify = BluetoothGattCharacteristic(
            KxBle.TX,
            BluetoothGattCharacteristic.PROPERTY_NOTIFY,
            BluetoothGattCharacteristic.PERMISSION_READ,
        ).apply { addDescriptor(BluetoothGattDescriptor(KxBle.CCCD, BluetoothGattDescriptor.PERMISSION_WRITE)) }

        // No encryption permissions: no OS pairing prompt, nothing bonded.
        // 暗号化の権限を付けない。OS のペアリングが起きず、記録も残らない。
        val write = BluetoothGattCharacteristic(
            KxBle.RX,
            BluetoothGattCharacteristic.PROPERTY_WRITE,
            BluetoothGattCharacteristic.PERMISSION_WRITE,
        )
        val service = BluetoothGattService(KxBle.SERVICE, BluetoothGattService.SERVICE_TYPE_PRIMARY)
        service.addCharacteristic(write)
        service.addCharacteristic(notify)
        tx = notify
        // Null while Bluetooth is turning off: the same as no Bluetooth.
        // Bluetooth を切っている途中は null。Bluetooth なしと同じ扱い。
        val opened = manager.openGattServer(context, serverCallback) ?: return false
        opened.addService(service)
        server = opened

        // Only the random UUID: no name, no manufacturer data, no fixed UUID.
        // 乱数の UUID だけを載せる。名前、製造者データ、固定の UUID を含めない。
        val settings = AdvertiseSettings.Builder()
            .setAdvertiseMode(AdvertiseSettings.ADVERTISE_MODE_LOW_LATENCY)
            .setConnectable(true)
            .build()
        val data = AdvertiseData.Builder()
            .setIncludeDeviceName(false)
            .setIncludeTxPowerLevel(false)
            .addServiceUuid(ParcelUuid(advUuid))
            .build()
        advertiser.startAdvertising(settings, data, advertiseCallback)
        // Not done in time (spec 11, KX_TIMEOUT): say so instead of waiting on in silence.
        // 時間内に終わらなかった。黙って待ち続けず、終わりを知らせる。
        main.postDelayed({ events.onClosed() }, KxBle.EXCHANGE_MAX_MS)
        return true
    }

    fun send(message: ByteArray) {
        val mtu = peer?.let { mtus[it.address] } ?: DEFAULT_MTU
        outbox.add(KxBle.frames(message, mtu))
        pump()
    }

    fun stop() {
        main.removeCallbacksAndMessages(null)
        stopAdvertising()
        // Dropped, or the peer waits on a link that says nothing any more.
        // 切る。切らないと、相手は何も来ない接続で待ち続ける。
        peer?.let { server?.cancelConnection(it) }
        server?.close()
        server = null
    }

    private fun stopAdvertising() {
        manager.adapter?.bluetoothLeAdvertiser?.stopAdvertising(advertiseCallback)
    }

    private fun pump() {
        val device = peer ?: return
        val characteristic = tx ?: return
        val frame = outbox.take() ?: return
        val gattServer = server ?: return
        if (!Compat.notify(gattServer, device, characteristic, frame)) {
            main.post { events.onClosed() }
        }
    }

    private val advertiseCallback = object : AdvertiseCallback() {
        override fun onStartFailure(errorCode: Int) {
            main.post { events.onClosed() }
        }
    }

    private val serverCallback = object : BluetoothGattServerCallback() {
        override fun onConnectionStateChange(device: BluetoothDevice, status: Int, newState: Int) {
            if (newState == BluetoothProfile.STATE_CONNECTED) {
                return
            }
            if (device == peer) {
                main.post { events.onClosed() }
            }
        }

        override fun onMtuChanged(device: BluetoothDevice, newMtu: Int) {
            mtus[device.address] = newMtu
        }

        // The central subscribes once it found the service: the link is ready.
        // 中央側がサービスを見つけて購読したら、準備完了。
        override fun onDescriptorWriteRequest(
            device: BluetoothDevice, requestId: Int, descriptor: BluetoothGattDescriptor,
            preparedWrite: Boolean, responseNeeded: Boolean, offset: Int, value: ByteArray,
        ) {
            server?.sendResponse(device, requestId, BluetoothGatt.GATT_SUCCESS, 0, null)
            if (peer != null) {
                return
            }

            peer = device
            // Taken as this side's own: only then can `stop` drop it.
            // 自分側の接続として持つ。そうしないと、`stop` で切れない。
            server?.connect(device, false)
            stopAdvertising()
            main.post { events.onReady() }
        }

        override fun onCharacteristicWriteRequest(
            device: BluetoothDevice, requestId: Int, characteristic: BluetoothGattCharacteristic,
            preparedWrite: Boolean, responseNeeded: Boolean, offset: Int, value: ByteArray,
        ) {
            server?.sendResponse(device, requestId, BluetoothGatt.GATT_SUCCESS, 0, null)
            if (device != peer) {
                return
            }

            val message = inbound.add(value) ?: return
            main.post { events.onMessage(message) }
        }

        override fun onNotificationSent(device: BluetoothDevice, status: Int) {
            outbox.done()
            pump()
        }
    }

    private companion object {
        const val DEFAULT_MTU = 23
    }
}

/** Role B: lists nearby exchanges, connects to the one the user picks. 役割 B: 一覧から選んだ相手に接続する。 */
@SuppressLint("MissingPermission")
class KxCentral(
    private val context: Context,
    private val events: KxEvents,
    private val onPeers: (List<KxPeer>) -> Unit,
) {
    private val manager = context.getSystemService(BluetoothManager::class.java)
    private val main = Handler(Looper.getMainLooper())
    private val smoothed = mutableMapOf<String, Double>()
    private val ids = mutableMapOf<String, String>()
    private val devices = mutableMapOf<String, BluetoothDevice>()
    private val inbound = KxBle.Reassembler()
    private val outbox = Outbox()
    private var gatt: BluetoothGatt? = null
    private var rx: BluetoothGattCharacteristic? = null
    private var mtu = DEFAULT_MTU
    private var ready = false
    private var target: BluetoothDevice? = null
    private var tries = 0
    private var wanted: UUID? = null

    fun startScan(): Boolean {
        val scanner = manager.adapter?.bluetoothLeScanner ?: return false
        val settings = ScanSettings.Builder().setScanMode(ScanSettings.SCAN_MODE_LOW_LATENCY).build()
        scanner.startScan(null, settings, scanCallback)
        main.postDelayed(::publishPeers, PEER_REFRESH_MS)
        return true
    }

    fun connect(peer: KxPeer) {
        stopScan()
        target = devices[peer.address] ?: return
        attempt()
    }

    /**
     * Connects to the device that advertises `uuid`, read from the peer's QR
     * code: no list, no choice by signal strength (spec 14.2 a).
     * 相手の QR で読んだ `uuid` を発信している端末に接続する。一覧も、電波強度による選択もない。
     */
    fun seek(uuid: UUID): Boolean {
        wanted = uuid

        return startScan()
    }

    // A first connection sometimes stalls or drops at once; try a few times
    // before giving up. A stalled connect never reports back, so each try
    // gets a fixed window.
    // 最初の接続は、止まったり、すぐ切れたりすることがある。何回か試してからあきらめる。
    // 応答のない接続は戻ってこないので、1 回ごとに時間を区切る。
    private fun attempt() {
        val device = target ?: return
        tries += 1
        main.removeCallbacks(giveUp)
        gatt?.close()
        gatt = device.connectGatt(context, false, gattCallback, BluetoothDevice.TRANSPORT_LE)
        main.postDelayed(giveUp, KxBle.CONNECT_TIMEOUT_MS)
    }

    private val giveUp = Runnable { if (!ready) retryOrFail() }

    private fun retryOrFail() {
        if (ready || tries >= MAX_TRIES) {
            fail()
            return
        }

        main.post(::attempt)
    }

    fun send(message: ByteArray) {
        outbox.add(KxBle.frames(message, mtu))
        pump()
    }

    fun stop() {
        main.removeCallbacksAndMessages(null)
        stopScan()
        gatt?.close()
        gatt = null
    }

    private fun stopScan() {
        manager.adapter?.bluetoothLeScanner?.stopScan(scanCallback)
    }

    private fun fail() {
        main.post { events.onClosed() }
    }

    private fun publishPeers() {
        val near = synchronized(smoothed) {
            smoothed.filterValues { it >= KxBle.RSSI_NEAR }
                .entries.sortedByDescending { it.value }
                .take(KxBle.MAX_PEERS)
                .mapNotNull { entry -> ids[entry.key]?.let { KxPeer(entry.key, it, entry.value.toInt()) } }
        }
        onPeers(near)
        main.postDelayed(::publishPeers, PEER_REFRESH_MS)
    }

    private fun pump() {
        val connection = gatt ?: return
        val characteristic = rx ?: return
        val frame = outbox.take() ?: return
        if (!Compat.write(connection, characteristic, frame)) {
            fail()
        }
    }

    private val scanCallback = object : ScanCallback() {
        override fun onScanResult(callbackType: Int, result: ScanResult) {
            // An exchange advertises exactly one 128-bit random service UUID.
            // 交換の発信は、128 ビットの乱数のサービス UUID をちょうど 1 つ載せる。
            val uuid = result.scanRecord?.serviceUuids?.singleOrNull()?.uuid ?: return
            // A device in local mode advertises one UUID too; it offers no exchange.
            // ローカルモードの端末も UUID を 1 つ発信するが、交換の相手ではない。
            if (!result.isConnectable || KxBle.isShortFormUuid(uuid) || uuid == MeshBle.SERVICE) {
                return
            }

            if (uuid == wanted && target == null) {
                stopScan()
                target = result.device
                main.post(::attempt)
                return
            }

            val address = result.device.address
            synchronized(smoothed) {
                val previous = smoothed[address] ?: result.rssi.toDouble()
                smoothed[address] = previous * (1 - SMOOTHING) + result.rssi * SMOOTHING
                ids[address] = KxBle.pseudoId(uuid)
                devices[address] = result.device
            }
        }
    }

    private val gattCallback = object : BluetoothGattCallback() {
        override fun onConnectionStateChange(connection: BluetoothGatt, status: Int, newState: Int) {
            if (connection !== gatt) {
                return
            }
            if (newState == BluetoothProfile.STATE_CONNECTED) {
                connection.requestMtu(KxBle.REQUESTED_MTU)
                return
            }

            // Before the exchange started a drop is retried; after, it ends it.
            // 交換が始まる前の切断は、やり直す。始まった後の切断は、交換を終わらせる。
            if (ready) fail() else retryOrFail()
        }

        override fun onMtuChanged(connection: BluetoothGatt, newMtu: Int, status: Int) {
            mtu = newMtu
            connection.discoverServices()
        }

        override fun onServicesDiscovered(connection: BluetoothGatt, status: Int) {
            val service = connection.getService(KxBle.SERVICE)
            if (service == null) {
                fail()
                return
            }

            rx = service.getCharacteristic(KxBle.RX)
            val notify = service.getCharacteristic(KxBle.TX)
            connection.setCharacteristicNotification(notify, true)
            val cccd = notify.getDescriptor(KxBle.CCCD)
            Compat.writeDescriptor(connection, cccd, BluetoothGattDescriptor.ENABLE_NOTIFICATION_VALUE)
        }

        override fun onDescriptorWrite(connection: BluetoothGatt, descriptor: BluetoothGattDescriptor, status: Int) {
            ready = true
            main.post { events.onReady() }
        }

        override fun onCharacteristicWrite(
            connection: BluetoothGatt, characteristic: BluetoothGattCharacteristic, status: Int,
        ) {
            outbox.done()
            if (status != BluetoothGatt.GATT_SUCCESS) {
                fail()
                return
            }

            pump()
        }

        // Android 12 calls the two-argument form; 13 and later the three-argument one.
        // Android 12 は引数 2 つの形、13 以上は 3 つの形を呼ぶ。
        @Deprecated("Android 12 only")
        @Suppress("DEPRECATION")
        override fun onCharacteristicChanged(connection: BluetoothGatt, characteristic: BluetoothGattCharacteristic) {
            if (!Compat.hasValueApis) {
                onFrame(characteristic.value)
            }
        }

        override fun onCharacteristicChanged(
            connection: BluetoothGatt, characteristic: BluetoothGattCharacteristic, value: ByteArray,
        ) {
            onFrame(value)
        }

        private fun onFrame(value: ByteArray) {
            val message = inbound.add(value) ?: return
            main.post { events.onMessage(message) }
        }
    }

    private companion object {
        const val DEFAULT_MTU = 23
        const val MAX_TRIES = 3
        const val SMOOTHING = 0.3
        const val PEER_REFRESH_MS = 1000L
    }
}

/**
 * Local mode (spec 18.3, 18.5): every device advertises and scans at once,
 * and two that meet hand each other the envelopes the other lacks.
 *
 *   advertise the fixed UUID ─▶ GATT server ◀─ scan for it, connect
 *   both: HAVE ─▶  ENVELOPE × n ─▶  DONE ─▶   then the central disconnects
 *
 * ローカルモード。どの端末も、発信と探索を同時に行う。出会った 2 台は、相手にない封筒を
 * 渡し合う。
 */
object MeshBle {
    /**
     * Fixed per protocol version and advertised: local mode does not hide
     * that the app is in use (spec 18.9).
     * 版ごとに固定で、発信に載せる。ローカルモードは、アプリを使っていることを隠さない。
     */
    val SERVICE: UUID = UUID.fromString("5c3a7e10-4b2d-4f6e-9a1c-2d8e7f00b101")
    val RX: UUID = UUID.fromString("5c3a7e10-4b2d-4f6e-9a1c-2d8e7f00b102")
    val TX: UUID = UUID.fromString("5c3a7e10-4b2d-4f6e-9a1c-2d8e7f00b103")

    const val REQUESTED_MTU = 517
    const val CONNECT_TIMEOUT_MS = 8_000L
    // A meeting moves at most 200 envelopes each way. 出会い 1 回で運ぶのは、片道 200 通まで。
    const val MEETING_MAX_MS = 90_000L
    // The same address is met again after 30 seconds (spec 18.5). 同じアドレスとは 30 秒空ける。
    const val RETRY_GAP_MS = 30_000L
    // Both devices would dial each other at the same moment, every time:
    // each adds a random wait of its own.
    // 2 台が、毎回同じ瞬間に互いへ接続しに行くことになる。それぞれが、ランダムな待ちを足す。
    const val RETRY_JITTER_MS = 15_000L
    // A meeting passes packets without a pause. One that passes nothing for
    // this long is over, whatever the link says.
    // 出会いは、間を置かずに包みを交わす。これだけ何も通らなければ、接続の状態にかかわらず、
    // 終わったものとする。
    const val MEETING_IDLE_MS = 8_000L
    // The other side answers the first packet at once. One that says nothing
    // has refused (met a moment ago) or holds no meeting.
    // 相手は、最初の包みにすぐ応える。何も返さない相手は、断った（会ったばかり）か、
    // 出会いを持っていない。
    const val FIRST_REPLY_MS = 3_000L
    const val SEEN_FOR_MS = 30_000L
    const val LINGER_MS = 5_000L
    const val CHECK_EVERY_MS = 30_000L
    // Android stops a scan that runs too long; it is started anew before that.
    // Android は、長く続く探索を止める。その前に、始め直す。
    const val SCAN_RENEW_MS = 15 * 60_000L
    const val LOW_BATTERY_PERCENT = 20
    const val DEFAULT_MTU = 23
}

/** What the radio needs from the core. 無線が、共通部品に求めるもの。 */
interface MeshCore {
    /** A device was found; `null` when it was met a moment ago. 端末を見つけた。会ったばかりなら `null`。 */
    fun open(peer: String): LocalMeet?

    /** A packet came; `null` means: disconnect. 包みが届いた。`null` なら切断する。 */
    fun packet(id: ULong, packet: ByteArray): LocalStep?
    fun close(id: ULong)
}

/** One connection of the mesh, in either role. 網の接続 1 本。どちらの役割でも同じ。 */
private class MeshLink(
    val peer: String,
    /** Sends one frame; false when the connection is gone. フレームを 1 つ送る。接続が切れていれば false。 */
    val send: (ByteArray) -> Boolean,
    val hangUp: () -> Unit,
) {
    val inbound = KxBle.Reassembler()
    val outbox = Outbox()
    var mtu = MeshBle.DEFAULT_MTU
    var meeting: ULong? = null
    var finished = false

    /** A packet of the peer has come. 相手の包みが届いた。 */
    var heard = false

    /** When a frame last came in or went out. 最後にフレームを受けた、または送った時刻。 */
    var moved = SystemClock.elapsedRealtime()
}

/** Whether the device's Bluetooth is switched on. 端末の Bluetooth が有効か。 */
enum class RadioPower { ON, OFF }

/** Both roles of local mode's radio. ローカルモードの無線。両方の役割を持つ。 */
@SuppressLint("MissingPermission")
class Mesh(
    private val context: Context,
    private val core: MeshCore,
    /** Devices in reach, for the status line. 届く範囲の端末の数。状態の表示用。 */
    private val onNearby: (Int) -> Unit,
    /** Whether Bluetooth is switched on, each time it is looked at. Bluetooth が有効か。確かめるたびに知らせる。 */
    private val onRadio: (RadioPower) -> Unit,
) {
    private val manager = context.getSystemService(BluetoothManager::class.java)
    // The core stores and decrypts: not on the screen's thread. One thread
    // keeps the links in step.
    // 共通部品は保存と復号を行うので、画面のスレッドでは呼ばない。1 本のスレッドで、接続の
    // 状態をそろえる。
    private val thread = HandlerThread("mesh").apply { start() }
    private val worker = Handler(thread.looper)
    private var server: BluetoothGattServer? = null
    private var tx: BluetoothGattCharacteristic? = null
    private val incoming = mutableMapOf<String, MeshLink>()
    private val mtus = mutableMapOf<String, Int>()
    private val seen = mutableMapOf<String, Long>()
    /** When each address may be dialed again. アドレスごとの、次に接続してよい時刻。 */
    private val retryAt = mutableMapOf<String, Long>()
    private var outgoing: MeshLink? = null
    private var gatt: BluetoothGatt? = null
    private var rx: BluetoothGattCharacteristic? = null
    private var scanSince = 0L
    private var running = false

    fun start() = worker.post {
        running = true
        bringUp()
        worker.postDelayed(::check, MeshBle.CHECK_EVERY_MS)
    }

    fun stop() = worker.post {
        running = false
        worker.removeCallbacksAndMessages(null)
        takeDown()
        thread.quitSafely()
    }

    // Bluetooth may be switched off and on while the mode lasts.
    // モードの間に、Bluetooth が切られ、また入れられることがある。
    private fun check() {
        if (!running) {
            return
        }
        val now = SystemClock.elapsedRealtime()
        val enabled = manager.adapter?.isEnabled == true
        onRadio(if (enabled) RadioPower.ON else RadioPower.OFF)
        if (!enabled || now - scanSince > MeshBle.SCAN_RENEW_MS) {
            takeDown()
        }
        if (enabled && server == null) {
            bringUp()
        }
        seen.values.removeAll { now - it > MeshBle.SEEN_FOR_MS }
        retryAt.values.removeAll { it <= now }
        onNearby(seen.size)
        worker.postDelayed(::check, MeshBle.CHECK_EVERY_MS)
    }

    private fun bringUp() {
        val adapter = manager.adapter ?: return
        val advertiser = adapter.bluetoothLeAdvertiser ?: return
        val scanner = adapter.bluetoothLeScanner ?: return

        val notify = BluetoothGattCharacteristic(
            MeshBle.TX,
            BluetoothGattCharacteristic.PROPERTY_NOTIFY,
            BluetoothGattCharacteristic.PERMISSION_READ,
        ).apply { addDescriptor(BluetoothGattDescriptor(KxBle.CCCD, BluetoothGattDescriptor.PERMISSION_WRITE)) }
        // No encryption permissions: no OS pairing (spec 18.3). 暗号化の権限を付けない。OS のペアリングは使わない。
        val write = BluetoothGattCharacteristic(
            MeshBle.RX,
            BluetoothGattCharacteristic.PROPERTY_WRITE,
            BluetoothGattCharacteristic.PERMISSION_WRITE,
        )
        val service = BluetoothGattService(MeshBle.SERVICE, BluetoothGattService.SERVICE_TYPE_PRIMARY)
        service.addCharacteristic(write)
        service.addCharacteristic(notify)
        tx = notify
        server = manager.openGattServer(context, serverCallback)?.apply { addService(service) }

        // Only the fixed UUID: no name, no manufacturer data, no id of the device.
        // 固定の UUID だけを載せる。名前、製造者データ、端末ごとの識別子を載せない。
        val settings = AdvertiseSettings.Builder()
            .setAdvertiseMode(AdvertiseSettings.ADVERTISE_MODE_BALANCED)
            .setConnectable(true)
            .build()
        val data = AdvertiseData.Builder()
            .setIncludeDeviceName(false)
            .setIncludeTxPowerLevel(false)
            .addServiceUuid(ParcelUuid(MeshBle.SERVICE))
            .build()
        advertiser.startAdvertising(settings, data, advertiseCallback)

        val filter = ScanFilter.Builder().setServiceUuid(ParcelUuid(MeshBle.SERVICE)).build()
        scanner.startScan(listOf(filter), ScanSettings.Builder().setScanMode(scanMode()).build(), scanCallback)
        scanSince = SystemClock.elapsedRealtime()
    }

    // With little battery left the search is spread out; carrying never
    // stops (spec 18.5).
    // 電池が少ないときは、探索の間隔を広げる。中継は止めない。
    private fun scanMode(): Int {
        val battery = context.getSystemService(BatteryManager::class.java)
        val percent = battery?.getIntProperty(BatteryManager.BATTERY_PROPERTY_CAPACITY) ?: FULL_BATTERY
        if (percent in 1 until MeshBle.LOW_BATTERY_PERCENT) {
            return ScanSettings.SCAN_MODE_LOW_POWER
        }

        return ScanSettings.SCAN_MODE_BALANCED
    }

    private fun takeDown() {
        val adapter = manager.adapter
        if (adapter?.isEnabled == true) {
            adapter.bluetoothLeAdvertiser?.stopAdvertising(advertiseCallback)
            adapter.bluetoothLeScanner?.stopScan(scanCallback)
        }
        incoming.values.toList().forEach(::end)
        incoming.clear()
        outgoing?.let(::end)
        server?.close()
        server = null
    }

    // ---- both roles ----

    private fun begin(link: MeshLink): Boolean {
        val meet = core.open(link.peer) ?: return false
        link.meeting = meet.id
        link.moved = SystemClock.elapsedRealtime()
        worker.postDelayed({ watch(link) }, MeshBle.FIRST_REPLY_MS)
        queue(link, listOf(meet.first))

        return true
    }

    // Ends a meeting that has passed nothing for a while. Two meetings of
    // one pair share one radio link; when one of them hangs up, the other
    // may stop without any word from the system.
    // しばらく何も通らない出会いを終える。同じ 2 台の出会いが 2 つ重なると、無線の接続を
    // 共有する。片方が切ると、もう片方は、OS から何も知らされないまま止まることがある。
    private fun watch(link: MeshLink) {
        if (link.meeting == null) {
            return
        }
        val quiet = SystemClock.elapsedRealtime() - link.moved
        val allowed = if (link.heard) MeshBle.MEETING_IDLE_MS else MeshBle.FIRST_REPLY_MS
        if (quiet < allowed) {
            worker.postDelayed({ watch(link) }, allowed - quiet)
            return
        }
        trace("${link.peer.take(1)} idle, heard ${link.heard}")
        drop(link)
    }

    private fun drop(link: MeshLink) {
        if (link === outgoing) {
            hangUp()
            return
        }
        incoming.entries.firstOrNull { it.value === link }?.let { incoming.remove(it.key) }
        end(link)
    }

    private fun nextTry(): Long =
        SystemClock.elapsedRealtime() + MeshBle.RETRY_GAP_MS + Random.nextLong(MeshBle.RETRY_JITTER_MS)

    // Test builds only: what the radio does, without addresses.
    // 試験版だけ。無線がしていること。アドレスは出さない。
    private fun trace(text: String) {
        if (BuildConfig.TEST_HOOKS) {
            android.util.Log.i(TRACE_TAG, "mesh $text")
        }
    }

    private fun onFrame(link: MeshLink, frame: ByteArray) {
        val id = link.meeting ?: return
        link.moved = SystemClock.elapsedRealtime()
        val message = link.inbound.add(frame) ?: return
        if (!link.heard) {
            trace("${link.peer.take(1)} heard the peer")
        }
        link.heard = true
        val step = core.packet(id, message)
        if (step == null) {
            trace("${link.peer.take(1)} packet refused")
            link.hangUp()
            return
        }
        if (step.finished && !link.finished) {
            trace("${link.peer.take(1)} finished")
        }
        link.finished = step.finished
        queue(link, step.send)
    }

    private fun queue(link: MeshLink, packets: List<ByteArray>) {
        packets.forEach { link.outbox.add(KxBle.frames(it, link.mtu)) }
        pump(link)
    }

    private fun pump(link: MeshLink) {
        val frame = link.outbox.take()
        if (frame == null) {
            // Everything is out and both sides are done. 全て送り終え、双方が終えた。
            if (link.finished && link.outbox.idle()) {
                link.hangUp()
            }
            return
        }
        if (!link.send(frame)) {
            trace("${link.peer.take(1)} frame not sent")
            link.hangUp()
        }
    }

    private fun end(link: MeshLink) {
        link.meeting?.let(core::close)
        link.meeting = null
    }

    // ---- peripheral ----

    private val advertiseCallback = object : AdvertiseCallback() {}

    private fun accept(device: BluetoothDevice) {
        val address = device.address
        if (incoming.containsKey(address)) {
            return
        }
        lateinit var link: MeshLink
        link = MeshLink(
            peer = "p:$address",
            send = { frame -> notifyFrame(device, frame) },
            hangUp = { release(device, link) },
        )
        link.mtu = mtus[address] ?: MeshBle.DEFAULT_MTU
        incoming[address] = link
        // It reached us: dialing it back now would put a second meeting on
        // the same link.
        // 相手から届いた。今こちらから接続すると、同じ接続に 2 つ目の出会いが重なる。
        retryAt[address] = nextTry()
        val begun = begin(link)
        trace("p accepted, begun $begun")
        // Met a moment ago: nothing is kept. 会ったばかり。何も残さない。
        if (!begun) {
            release(device, link)
            return
        }
        worker.postDelayed({ giveUp(device, link) }, MeshBle.MEETING_MAX_MS)
    }

    // The meeting on an incoming link is over. The entry goes at once: the
    // central may stay connected for a meeting of its own, and must not keep
    // this device from meeting others. The central disconnects; one that
    // stays without a meeting is dropped.
    // 受けた接続の出会いが終わった。項目はすぐ消す。中央側は、自分の出会いのために接続を
    // 続けることがあり、この端末のほかの出会いを止めてはならない。切断は中央側が行う。
    // 出会いがないまま残る接続は、こちらから切る。
    private fun release(device: BluetoothDevice, link: MeshLink) {
        if (incoming[device.address] === link) {
            incoming.remove(device.address)
            end(link)
        }
        worker.postDelayed({
            val inUse = incoming.containsKey(device.address) || gatt?.device?.address == device.address
            if (!inUse) {
                server?.cancelConnection(device)
            }
        }, MeshBle.LINGER_MS)
    }

    // A central that started a meeting and went silent would keep this
    // device from meeting anyone: nothing starts while a link is open.
    // 出会いを始めたまま黙った中央側は、この端末の出会いを全て止めてしまう。接続がある間は、
    // こちらから出会いを始めないため。
    private fun giveUp(device: BluetoothDevice, link: MeshLink) {
        if (incoming[device.address] !== link) {
            return
        }
        trace("p gave up, heard ${link.heard}")
        incoming.remove(device.address)
        end(link)
        server?.cancelConnection(device)
    }

    private fun notifyFrame(device: BluetoothDevice, frame: ByteArray): Boolean {
        val gattServer = server ?: return false
        val characteristic = tx ?: return false

        return Compat.notify(gattServer, device, characteristic, frame)
    }

    private val serverCallback = object : BluetoothGattServerCallback() {
        override fun onConnectionStateChange(device: BluetoothDevice, status: Int, newState: Int) {
            if (newState == BluetoothProfile.STATE_CONNECTED) {
                return
            }
            worker.post {
                mtus.remove(device.address)
                incoming.remove(device.address)?.let {
                    trace("p disconnected, finished ${it.finished}")
                    end(it)
                }
            }
        }

        override fun onMtuChanged(device: BluetoothDevice, newMtu: Int) {
            worker.post {
                mtus[device.address] = newMtu
                incoming[device.address]?.mtu = newMtu
            }
        }

        override fun onDescriptorWriteRequest(
            device: BluetoothDevice, requestId: Int, descriptor: BluetoothGattDescriptor,
            preparedWrite: Boolean, responseNeeded: Boolean, offset: Int, value: ByteArray,
        ) {
            server?.sendResponse(device, requestId, BluetoothGatt.GATT_SUCCESS, 0, null)
            worker.post { accept(device) }
        }

        override fun onCharacteristicWriteRequest(
            device: BluetoothDevice, requestId: Int, characteristic: BluetoothGattCharacteristic,
            preparedWrite: Boolean, responseNeeded: Boolean, offset: Int, value: ByteArray,
        ) {
            server?.sendResponse(device, requestId, BluetoothGatt.GATT_SUCCESS, 0, null)
            worker.post {
                // A central that stayed connected begins its next meeting
                // with a write: it does not subscribe again.
                // 接続したままの中央側は、次の出会いを書き込みから始める。購読はし直さない。
                if (!incoming.containsKey(device.address)) {
                    accept(device)
                }
                incoming[device.address]?.let { onFrame(it, value) }
            }
        }

        override fun onNotificationSent(device: BluetoothDevice, status: Int) {
            worker.post {
                val link = incoming[device.address] ?: return@post
                link.moved = SystemClock.elapsedRealtime()
                link.outbox.done()
                pump(link)
            }
        }
    }

    // ---- central ----

    private val scanCallback = object : ScanCallback() {
        override fun onScanResult(callbackType: Int, result: ScanResult) {
            worker.post { found(result.device) }
        }
    }

    private fun found(device: BluetoothDevice) {
        val now = SystemClock.elapsedRealtime()
        val address = device.address
        if (seen.put(address, now) == null) {
            onNearby(seen.size)
        }
        // One meeting at a time; while another device talks to us, it may be
        // this very one.
        // 出会いは 1 回ずつ。他の端末がこちらに話している間は、それが同じ相手かもしれない。
        val free = outgoing == null && incoming.isEmpty()
        val waited = retryAt[address]?.let { now >= it } ?: true
        if (!running || !free || !waited) {
            return
        }

        retryAt[address] = nextTry()
        val link = MeshLink(
            peer = "c:$address",
            send = { frame -> writeFrame(frame) },
            hangUp = { worker.post(::hangUp) },
        )
        outgoing = link
        trace("c dials")
        gatt = device.connectGatt(context, false, gattCallback, BluetoothDevice.TRANSPORT_LE)
        worker.postDelayed(connectTimeout, MeshBle.CONNECT_TIMEOUT_MS)
        worker.postDelayed(meetingTimeout, MeshBle.MEETING_MAX_MS)
    }

    private val connectTimeout = Runnable {
        if (outgoing?.meeting == null) {
            hangUp()
        }
    }
    private val meetingTimeout = Runnable {
        trace("c meeting timed out, heard ${outgoing?.heard}")
        hangUp()
    }

    private fun hangUp() {
        worker.removeCallbacks(connectTimeout)
        worker.removeCallbacks(meetingTimeout)
        outgoing?.let { trace("c hangs up, begun ${it.meeting != null}, heard ${it.heard}, finished ${it.finished}") }
        outgoing?.let(::end)
        outgoing = null
        rx = null
        gatt?.disconnect()
        gatt?.close()
        gatt = null
    }

    private fun writeFrame(frame: ByteArray): Boolean {
        val connection = gatt ?: return false
        val characteristic = rx ?: return false

        return Compat.write(connection, characteristic, frame)
    }

    private val gattCallback = object : BluetoothGattCallback() {
        override fun onConnectionStateChange(connection: BluetoothGatt, status: Int, newState: Int) {
            if (newState == BluetoothProfile.STATE_CONNECTED) {
                connection.requestMtu(MeshBle.REQUESTED_MTU)
                return
            }
            worker.post { if (connection === gatt) hangUp() }
        }

        override fun onMtuChanged(connection: BluetoothGatt, newMtu: Int, status: Int) {
            worker.post { outgoing?.mtu = newMtu }
            connection.discoverServices()
        }

        override fun onServicesDiscovered(connection: BluetoothGatt, status: Int) {
            val service = connection.getService(MeshBle.SERVICE)
            if (service == null) {
                worker.post(::hangUp)
                return
            }

            val notify = service.getCharacteristic(MeshBle.TX)
            connection.setCharacteristicNotification(notify, true)
            val cccd = notify.getDescriptor(KxBle.CCCD)
            Compat.writeDescriptor(connection, cccd, BluetoothGattDescriptor.ENABLE_NOTIFICATION_VALUE)
            worker.post { rx = service.getCharacteristic(MeshBle.RX) }
        }

        override fun onDescriptorWrite(connection: BluetoothGatt, descriptor: BluetoothGattDescriptor, status: Int) {
            worker.post {
                val link = outgoing ?: return@post
                val begun = begin(link)
                trace("c subscribed, begun $begun")
                if (!begun) {
                    hangUp()
                }
            }
        }

        override fun onCharacteristicWrite(
            connection: BluetoothGatt, characteristic: BluetoothGattCharacteristic, status: Int,
        ) {
            worker.post {
                val link = outgoing ?: return@post
                link.moved = SystemClock.elapsedRealtime()
                link.outbox.done()
                if (status != BluetoothGatt.GATT_SUCCESS) hangUp() else pump(link)
            }
        }

        @Deprecated("Android 12 only")
        @Suppress("DEPRECATION")
        override fun onCharacteristicChanged(connection: BluetoothGatt, characteristic: BluetoothGattCharacteristic) {
            if (!Compat.hasValueApis) {
                taken(characteristic.value)
            }
        }

        override fun onCharacteristicChanged(
            connection: BluetoothGatt, characteristic: BluetoothGattCharacteristic, value: ByteArray,
        ) {
            taken(value)
        }

        private fun taken(value: ByteArray) {
            worker.post { outgoing?.let { onFrame(it, value) } }
        }
    }

    private companion object {
        const val FULL_BATTERY = 100
        const val TRACE_TAG = "sc-test"
    }
}
