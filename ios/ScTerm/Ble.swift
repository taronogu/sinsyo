import CoreBluetooth
import Foundation

/// Carries key-exchange messages over BLE without OS pairing (spec 5.2).
///
///   A: advertise one random service UUID ─▶ GATT server ◀─ B: scan, pick by pseudo ID, connect
///   B ── write (RX) ──▶ A        A ── notify (TX) ──▶ B
///
/// OS のペアリングなしで、鍵交換のメッセージを BLE で運ぶ（仕様 5.2）。
enum KxBle {
    /// Fixed per protocol version; found only after connecting. 版ごとに固定。接続後にだけ見える。
    static let service = CBUUID(string: "5c3a7e10-4b2d-4f6e-9a1c-2d8e7f00a101")
    static let rx = CBUUID(string: "5c3a7e10-4b2d-4f6e-9a1c-2d8e7f00a102")
    static let tx = CBUUID(string: "5c3a7e10-4b2d-4f6e-9a1c-2d8e7f00a103")

    static let rssiNear = -70.0
    static let maxPeers = 5
    static let connectTimeout = 4.0
    static let exchangeMax = 120.0

    private static let header = 4
    private static let maxAttr = 512
    // The longest message is the list of a full pouch: 2000 ids of 16 bytes.
    // 最長のメッセージは、満杯の封筒の一覧。16 バイトの番号が 2000 個。
    private static let messageMax = 64 * 1024
    private static let minBody = 16
    private static let maxFrames = messageMax / minBody
    private static let uuidBytes = 16
    private static let pseudoAlphabet = Array("23456789ABCDEFGHJKLMNPQRSTUVWXYZ")
    private static let pseudoChars = 4
    private static let pseudoBits = 5

    static func randomUuid() -> CBUUID {
        var bytes = [UInt8](repeating: 0, count: uuidBytes)
        _ = SecRandomCopyBytes(kSecRandomDefault, bytes.count, &bytes)

        return CBUUID(data: Data(bytes))
    }

    /// First 20 bits as 4 characters (spec 5.2). 先頭 20 ビットを 4 文字にする。
    static func pseudoId(_ uuid: CBUUID) -> String {
        let bytes = [UInt8](uuid.data)
        let top = (Int(bytes[0]) << 12) | (Int(bytes[1]) << 4) | (Int(bytes[2]) >> 4)

        return String((0..<pseudoChars).reversed().map { pseudoAlphabet[(top >> ($0 * pseudoBits)) & 0x1F] })
    }

    /// An exchange advertises a full 128-bit UUID, never a 16- or 32-bit one.
    /// 交換の発信は 128 ビットの UUID。16・32 ビットの UUID ではない。
    static func isFullUuid(_ uuid: CBUUID) -> Bool {
        uuid.data.count == uuidBytes
    }

    /// Splits a message into frames `seq(2) total(2) data`, each within
    /// `payload` bytes (what one ATT packet carries).
    /// メッセージを、ATT の 1 パケットに収まるフレームに分ける。
    static func frames(_ message: Data, payload: Int) -> [Data] {
        let body = min(payload, maxAttr) - header
        let total = max(1, (message.count + body - 1) / body)

        return (0..<total).map { seq in
            let chunk = message.subdata(in: (seq * body)..<min(message.count, (seq + 1) * body))
            return Data([UInt8(seq >> 8), UInt8(seq & 0xff), UInt8(total >> 8), UInt8(total & 0xff)]) + chunk
        }
    }

    /// Collects frames; returns the message once its last frame arrives.
    /// フレームを集め、最後の 1 つが届いたらメッセージを返す。
    final class Reassembler {
        private var parts: [Int: Data] = [:]

        func add(_ frame: Data) -> Data? {
            let bytes = [UInt8](frame)
            if bytes.count < header {
                return nil
            }

            let seq = Int(bytes[0]) << 8 | Int(bytes[1])
            let total = Int(bytes[2]) << 8 | Int(bytes[3])
            // What the peer says is not believed: it must not make this
            // device keep more than one message of the longest kind.
            // 相手の申告は信用しない。最長のメッセージ 1 つ分を超えて、溜めさせない。
            if total > maxFrames || seq >= total {
                return nil
            }
            parts[seq] = Data(bytes[header...])
            if parts.values.reduce(0, { $0 + $1.count }) > messageMax {
                parts.removeAll()
                return nil
            }
            if parts.count < total {
                return nil
            }

            let whole = parts.keys.sorted().reduce(into: Data()) { $0.append(parts[$1] ?? Data()) }
            parts.removeAll()
            return whole
        }
    }
}

/// Why Bluetooth cannot be used. Bluetooth を使えない理由。
enum BleFault {
    /// The user refused the permission. 利用者が権限を拒否した。
    case denied
    /// Switched off, or the device has none. 無効、または非搭載。
    case off
}

/// What both BLE roles report to the key-exchange screen. 両方の役割が、鍵交換の画面に伝えること。
protocol KxEvents: AnyObject {
    /// The link can carry messages now. メッセージを運べるようになった。
    func onReady()
    func onMessage(_ message: Data)
    func onClosed()
    func onUnavailable(_ fault: BleFault)
}

/// A nearby device offering an exchange. 交換を待っている近くの端末。
struct KxPeer: Identifiable, Equatable {
    let id: UUID
    let pseudoId: String
    let rssi: Int
}

/// Nil once Bluetooth is usable; otherwise why not, or `.none` while the OS
/// has not said yet.
/// Bluetooth が使えるなら nil。使えないなら理由。OS がまだ答えていない間は `.none`。
private enum Readiness {
    case ready
    case pending
    case fault(BleFault)

    init(_ state: CBManagerState) {
        switch state {
        case .poweredOn: self = .ready
        case .unauthorized: self = .fault(.denied)
        case .poweredOff, .unsupported: self = .fault(.off)
        default: self = .pending
        }
    }
}

/// Role A: advertises, then serves the exchange. 役割 A: 発信し、交換の相手をする。
final class KxPeripheral: NSObject, CBPeripheralManagerDelegate {
    /// Random per exchange, or the one a QR code named (spec 14.2). 交換ごとの乱数。または QR が示したもの。
    let advUuid: CBUUID
    private weak var events: KxEvents?
    private var manager: CBPeripheralManager?
    private let inbound = KxBle.Reassembler()
    private var outbox: [Data] = []
    private var tx: CBMutableCharacteristic?
    private var peer: CBCentral?
    private var exchangeLimit: DispatchWorkItem?

    init(events: KxEvents, advUuid: CBUUID = KxBle.randomUuid()) {
        self.events = events
        self.advUuid = advUuid
    }

    /// Advertising begins once the OS reports Bluetooth is on.
    /// 発信は、OS が Bluetooth の有効を知らせてから始まる。
    func start() {
        manager = CBPeripheralManager(delegate: self, queue: nil)
    }

    func send(_ message: Data) {
        guard let peer else {
            return
        }

        outbox.append(contentsOf: KxBle.frames(message, payload: peer.maximumUpdateValueLength))
        pump()
    }

    func stop() {
        exchangeLimit?.cancel()
        manager?.stopAdvertising()
        manager?.removeAllServices()
        manager?.delegate = nil
        manager = nil
    }

    // A full queue refuses the frame; the OS calls back when there is room.
    // 送出の列が満ちているとフレームは断られる。空いたら OS が知らせる。
    private func pump() {
        guard let manager, let tx, let peer else {
            return
        }

        while let frame = outbox.first, manager.updateValue(frame, for: tx, onSubscribedCentrals: [peer]) {
            outbox.removeFirst()
        }
    }

    func peripheralManagerDidUpdateState(_ peripheral: CBPeripheralManager) {
        switch Readiness(peripheral.state) {
        case .ready: advertise(peripheral)
        case .pending: break
        case let .fault(fault): events?.onUnavailable(fault)
        }
    }

    private func advertise(_ manager: CBPeripheralManager) {
        // No encryption permissions: no OS pairing prompt, nothing bonded.
        // 暗号化の権限を付けない。OS のペアリングが起きず、記録も残らない。
        let write = CBMutableCharacteristic(type: KxBle.rx, properties: .write, value: nil, permissions: .writeable)
        let notify = CBMutableCharacteristic(type: KxBle.tx, properties: .notify, value: nil, permissions: .readable)
        let service = CBMutableService(type: KxBle.service, primary: true)
        service.characteristics = [write, notify]
        tx = notify
        manager.add(service)

        // Only the random UUID: no name, no fixed UUID.
        // 乱数の UUID だけを載せる。名前、固定の UUID を含めない。
        manager.startAdvertising([CBAdvertisementDataServiceUUIDsKey: [advUuid]])

        // Not done in time (spec 11, KX_TIMEOUT): say so instead of waiting on in silence.
        // 時間内に終わらなかった。黙って待ち続けず、終わりを知らせる。
        let limit = DispatchWorkItem { [weak self] in self?.events?.onClosed() }
        exchangeLimit = limit
        DispatchQueue.main.asyncAfter(deadline: .now() + KxBle.exchangeMax, execute: limit)
    }

    func peripheralManagerDidStartAdvertising(_ peripheral: CBPeripheralManager, error: Error?) {
        if error != nil {
            events?.onClosed()
        }
    }

    // The central subscribes once it found the service: the link is ready.
    // 中央側がサービスを見つけて購読したら、準備完了。
    func peripheralManager(
        _ peripheral: CBPeripheralManager, central: CBCentral, didSubscribeTo characteristic: CBCharacteristic
    ) {
        if peer != nil {
            return
        }

        peer = central
        peripheral.stopAdvertising()
        events?.onReady()
    }

    func peripheralManager(
        _ peripheral: CBPeripheralManager, central: CBCentral, didUnsubscribeFrom characteristic: CBCharacteristic
    ) {
        if central.identifier == peer?.identifier {
            events?.onClosed()
        }
    }

    func peripheralManager(_ peripheral: CBPeripheralManager, didReceiveWrite requests: [CBATTRequest]) {
        guard let first = requests.first else {
            return
        }

        peripheral.respond(to: first, withResult: .success)
        for request in requests where request.central.identifier == peer?.identifier {
            guard let value = request.value, let message = inbound.add(value) else {
                continue
            }

            events?.onMessage(message)
        }
    }

    func peripheralManagerIsReady(toUpdateSubscribers peripheral: CBPeripheralManager) {
        pump()
    }
}

/// Role B: lists nearby exchanges, connects to the one the user picks. 役割 B: 一覧から選んだ相手に接続する。
final class KxCentral: NSObject, CBCentralManagerDelegate, CBPeripheralDelegate {
    private weak var events: KxEvents?
    private let onPeers: ([KxPeer]) -> Void
    private var manager: CBCentralManager?
    private var smoothed: [UUID: Double] = [:]
    private var ids: [UUID: String] = [:]
    private var devices: [UUID: CBPeripheral] = [:]
    private let inbound = KxBle.Reassembler()
    private var outbox: [Data] = []
    private var writing = false
    private var rx: CBCharacteristic?
    private var ready = false
    private var target: CBPeripheral?
    private var tries = 0
    private var refresh: Timer?
    private var giveUp: DispatchWorkItem?
    private var wanted: CBUUID?

    init(events: KxEvents, onPeers: @escaping ([KxPeer]) -> Void) {
        self.events = events
        self.onPeers = onPeers
    }

    /// Scanning begins once the OS reports Bluetooth is on.
    /// 探索は、OS が Bluetooth の有効を知らせてから始まる。
    func startScan() {
        manager = CBCentralManager(delegate: self, queue: nil)
        refresh = Timer.scheduledTimer(withTimeInterval: Self.peerRefresh, repeats: true) { [weak self] _ in
            self?.publishPeers()
        }
    }

    /// Connects to the device that advertises `uuid`, read from the peer's QR
    /// code: no list, no choice by signal strength (spec 14.2 a).
    /// 相手の QR で読んだ `uuid` を発信している端末に接続する。一覧も、電波強度による選択もない。
    func seek(_ uuid: CBUUID) {
        wanted = uuid
        startScan()
    }

    func connect(_ peer: KxPeer) {
        stopScan()
        guard let device = devices[peer.id] else {
            return
        }

        target = device
        attempt()
    }

    func send(_ message: Data) {
        guard let target else {
            return
        }

        // The size of one packet; see `Mesh.write`. パケット 1 個の大きさ。`Mesh.write` を参照。
        let payload = target.maximumWriteValueLength(for: .withoutResponse)
        outbox.append(contentsOf: KxBle.frames(message, payload: payload))
        pump()
    }

    func stop() {
        giveUp?.cancel()
        stopScan()
        if let target {
            manager?.cancelPeripheralConnection(target)
        }
        manager?.delegate = nil
        manager = nil
    }

    // A first connection sometimes stalls or drops at once; try a few times
    // before giving up. A stalled connect never reports back, so each try
    // gets a fixed window.
    // 最初の接続は、止まったり、すぐ切れたりすることがある。何回か試してからあきらめる。
    // 応答のない接続は戻ってこないので、1 回ごとに時間を区切る。
    private func attempt() {
        guard let target, let manager else {
            return
        }

        tries += 1
        giveUp?.cancel()
        manager.cancelPeripheralConnection(target)
        target.delegate = self
        manager.connect(target)

        let limit = DispatchWorkItem { [weak self] in self?.retryOrFail() }
        giveUp = limit
        DispatchQueue.main.asyncAfter(deadline: .now() + KxBle.connectTimeout, execute: limit)
    }

    private func retryOrFail() {
        if ready {
            return
        }
        if tries >= Self.maxTries {
            events?.onClosed()
            return
        }

        attempt()
    }

    private func stopScan() {
        refresh?.invalidate()
        refresh = nil
        if manager?.state == .poweredOn {
            manager?.stopScan()
        }
    }

    private func publishPeers() {
        let near = smoothed.filter { $0.value >= KxBle.rssiNear }
            .sorted { $0.value > $1.value }
            .prefix(KxBle.maxPeers)
            .compactMap { entry in ids[entry.key].map { KxPeer(id: entry.key, pseudoId: $0, rssi: Int(entry.value)) } }

        onPeers(Array(near))
    }

    private func pump() {
        guard let target, let rx, !writing, let frame = outbox.first else {
            return
        }

        outbox.removeFirst()
        writing = true
        target.writeValue(frame, for: rx, type: .withResponse)
    }

    func centralManagerDidUpdateState(_ central: CBCentralManager) {
        switch Readiness(central.state) {
        case .ready:
            central.scanForPeripherals(withServices: nil, options: [CBCentralManagerScanOptionAllowDuplicatesKey: true])
        case .pending: break
        case let .fault(fault): events?.onUnavailable(fault)
        }
    }

    func centralManager(
        _ central: CBCentralManager, didDiscover peripheral: CBPeripheral,
        advertisementData: [String: Any], rssi RSSI: NSNumber
    ) {
        // An exchange advertises exactly one 128-bit random service UUID.
        // 交換の発信は、128 ビットの乱数のサービス UUID をちょうど 1 つ載せる。
        let uuids = advertisementData[CBAdvertisementDataServiceUUIDsKey] as? [CBUUID] ?? []
        let connectable = (advertisementData[CBAdvertisementDataIsConnectable] as? NSNumber)?.boolValue ?? false
        let strength = RSSI.doubleValue
        // A device in local mode advertises one UUID too; it offers no exchange.
        // ローカルモードの端末も UUID を 1 つ発信するが、交換の相手ではない。
        let exchange = uuids.count == 1 && KxBle.isFullUuid(uuids[0]) && uuids[0] != MeshBle.service
        guard exchange, connectable, strength < Self.rssiUnknown else {
            return
        }

        if uuids[0] == wanted, target == nil {
            stopScan()
            target = peripheral
            attempt()
            return
        }

        let id = peripheral.identifier
        let previous = smoothed[id] ?? strength
        smoothed[id] = previous * (1 - Self.smoothing) + strength * Self.smoothing
        ids[id] = KxBle.pseudoId(uuids[0])
        devices[id] = peripheral
    }

    func centralManager(_ central: CBCentralManager, didConnect peripheral: CBPeripheral) {
        peripheral.discoverServices([KxBle.service])
    }

    func centralManager(_ central: CBCentralManager, didFailToConnect peripheral: CBPeripheral, error: Error?) {
        retryOrFail()
    }

    // Before the exchange started a drop is retried; after, it ends it.
    // 交換が始まる前の切断は、やり直す。始まった後の切断は、交換を終わらせる。
    func centralManager(_ central: CBCentralManager, didDisconnectPeripheral peripheral: CBPeripheral, error: Error?) {
        if ready {
            events?.onClosed()
            return
        }

        retryOrFail()
    }

    func peripheral(_ peripheral: CBPeripheral, didDiscoverServices error: Error?) {
        guard let service = peripheral.services?.first(where: { $0.uuid == KxBle.service }) else {
            events?.onClosed()
            return
        }

        peripheral.discoverCharacteristics([KxBle.rx, KxBle.tx], for: service)
    }

    func peripheral(_ peripheral: CBPeripheral, didDiscoverCharacteristicsFor service: CBService, error: Error?) {
        let found = service.characteristics ?? []
        rx = found.first { $0.uuid == KxBle.rx }
        guard rx != nil, let notify = found.first(where: { $0.uuid == KxBle.tx }) else {
            events?.onClosed()
            return
        }

        peripheral.setNotifyValue(true, for: notify)
    }

    func peripheral(
        _ peripheral: CBPeripheral, didUpdateNotificationStateFor characteristic: CBCharacteristic, error: Error?
    ) {
        if error != nil || ready {
            return
        }

        ready = true
        giveUp?.cancel()
        events?.onReady()
    }

    func peripheral(_ peripheral: CBPeripheral, didWriteValueFor characteristic: CBCharacteristic, error: Error?) {
        writing = false
        if error != nil {
            events?.onClosed()
            return
        }

        pump()
    }

    func peripheral(_ peripheral: CBPeripheral, didUpdateValueFor characteristic: CBCharacteristic, error: Error?) {
        guard let value = characteristic.value, let message = inbound.add(value) else {
            return
        }

        events?.onMessage(message)
    }

    private static let maxTries = 3
    private static let smoothing = 0.3
    private static let peerRefresh = 1.0
    // The OS reports 127 when it has no reading. 値がないとき、OS は 127 を返す。
    private static let rssiUnknown = 0.0
}
