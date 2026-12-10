import CoreBluetooth
import Foundation

/// Local mode (spec 18.3, 18.5): every device advertises and scans at once,
/// and two that meet hand each other the envelopes the other lacks.
///
///   advertise the fixed UUID ─▶ GATT server ◀─ scan for it, connect
///   both: HAVE ─▶  ENVELOPE × n ─▶  DONE ─▶   then the central disconnects
///
/// ローカルモード。どの端末も、発信と探索を同時に行う。出会った 2 台は、相手にない封筒を
/// 渡し合う。
enum MeshBle {
    /// Fixed per protocol version and advertised: local mode does not hide
    /// that the app is in use (spec 18.9).
    /// 版ごとに固定で、発信に載せる。ローカルモードは、アプリを使っていることを隠さない。
    static let service = CBUUID(string: "5c3a7e10-4b2d-4f6e-9a1c-2d8e7f00b101")
    static let rx = CBUUID(string: "5c3a7e10-4b2d-4f6e-9a1c-2d8e7f00b102")
    static let tx = CBUUID(string: "5c3a7e10-4b2d-4f6e-9a1c-2d8e7f00b103")

    static let connectTimeout = 8.0
    // A meeting moves at most 200 envelopes each way. 出会い 1 回で運ぶのは、片道 200 通まで。
    static let meetingMax = 90.0
    // The same address is met again after 30 seconds (spec 18.5). 同じアドレスとは 30 秒空ける。
    static let retryGap = 30.0
    // Both devices would dial each other at the same moment, every time:
    // each adds a random wait of its own.
    // 2 台が、毎回同じ瞬間に互いへ接続しに行くことになる。それぞれが、ランダムな待ちを足す。
    static let retryJitter = 15.0
    // A meeting passes packets without a pause. One that passes nothing for
    // this long is over, whatever the link says.
    // 出会いは、間を置かずに包みを交わす。これだけ何も通らなければ、接続の状態にかかわらず、
    // 終わったものとする。
    static let idle = 8.0
    // The other side answers the first packet at once. One that says nothing
    // has refused (met a moment ago) or holds no meeting.
    // 相手は、最初の包みにすぐ応える。何も返さない相手は、断った（会ったばかり）か、
    // 出会いを持っていない。
    static let firstReply = 3.0
    static let seenFor = 30.0
    static let checkEvery = 10.0
}

/// What the radio needs from the core. 無線が、共通部品に求めるもの。
protocol MeshCore: AnyObject {
    /// A device was found; `nil` when it was met a moment ago. 端末を見つけた。会ったばかりなら `nil`。
    func open(_ peer: String) -> LocalMeet?
    /// A packet came; `nil` means: disconnect. 包みが届いた。`nil` なら切断する。
    func packet(_ id: UInt64, _ packet: Data) -> LocalStep?
    func close(_ id: UInt64)
}

/// Test builds only: what the radio does, without addresses, kept in a
/// file a test can fetch.
/// 試験版だけ。無線がしていること。アドレスは出さない。試験が取り出せるファイルに残す。
private func trace(_ text: String) {
    #if SC_TEST
    let stamp = ISO8601DateFormatter.string(from: Date(), timeZone: .current, formatOptions: [.withTime, .withColonSeparatorInTime, .withFractionalSeconds])
    let line = "\(stamp) mesh \(text)\n"
    let file = FileManager.default.temporaryDirectory.appendingPathComponent("mesh-trace.log")
    guard let handle = try? FileHandle(forWritingTo: file) else {
        try? line.write(to: file, atomically: true, encoding: .utf8)
        return
    }
    handle.seekToEndOfFile()
    handle.write(Data(line.utf8))
    try? handle.close()
    #endif
}

/// Why Bluetooth cannot be used, once the OS has said so. Bluetooth が使えない理由。OS が答えた後だけ。
private func fault(of state: CBManagerState) -> BleFault? {
    switch state {
    case .unauthorized: return .denied
    case .poweredOff, .unsupported: return .off
    default: return nil
    }
}

/// One connection of the mesh, in either role. 網の接続 1 本。どちらの役割でも同じ。
private final class MeshLink {
    let peer: String
    let inbound = KxBle.Reassembler()
    var outbox: [Data] = []
    var meeting: UInt64?
    var finished = false
    /// A packet of the peer has come. 相手の包みが届いた。
    var heard = false
    /// When a frame last came in or went out. 最後にフレームを受けた、または送った時刻。
    var moved = Date()

    /// "c" as the central, "p" as the peripheral. 中央側なら "c"、周辺側なら "p"。
    var role: String { String(peer.prefix(1)) }

    init(peer: String) {
        self.peer = peer
    }
}

/// Both roles of local mode's radio. It works while the app is open
/// (spec 18.3).
/// ローカルモードの無線。両方の役割を持つ。アプリを開いている間だけ動く。
final class Mesh: NSObject, CBPeripheralManagerDelegate, CBCentralManagerDelegate, CBPeripheralDelegate {
    private let core: MeshCore
    /// Devices in reach, for the status line. 届く範囲の端末の数。状態の表示用。
    private let onNearby: (Int) -> Void
    /// Why the radio cannot run; `nil` once it can. 無線が動けない理由。動けるようになったら `nil`。
    private let onFault: (BleFault?) -> Void
    // The core stores and decrypts: not on the main thread. One queue keeps
    // the links in step.
    // 共通部品は保存と復号を行うので、メインスレッドでは呼ばない。1 本のキューで、接続の
    // 状態をそろえる。
    private let queue = DispatchQueue(label: "mesh")
    private var server: CBPeripheralManager?
    private var scanner: CBCentralManager?
    private var tx: CBMutableCharacteristic?
    private var incoming: [UUID: (central: CBCentral, link: MeshLink)] = [:]
    private var seen: [UUID: Date] = [:]
    /// When each device may be dialed again. 端末ごとの、次に接続してよい時刻。
    private var retryAt: [UUID: Date] = [:]
    private var outgoing: MeshLink?
    private var target: CBPeripheral?
    private var rx: CBCharacteristic?
    private var writing = false
    private var limit: DispatchWorkItem?
    private var running = false

    init(core: MeshCore, onNearby: @escaping (Int) -> Void, onFault: @escaping (BleFault?) -> Void) {
        self.core = core
        self.onNearby = onNearby
        self.onFault = onFault
    }

    /// Advertising and scanning begin once the OS reports Bluetooth is on.
    /// 発信と探索は、OS が Bluetooth の有効を知らせてから始まる。
    func start() {
        queue.async {
            self.running = true
            self.server = CBPeripheralManager(delegate: self, queue: self.queue)
            self.scanner = CBCentralManager(delegate: self, queue: self.queue)
            self.check()
        }
    }

    func stop() {
        queue.async {
            self.running = false
            self.hangUp()
            self.incoming.values.forEach { self.end($0.link) }
            self.incoming.removeAll()
            if self.server?.state == .poweredOn {
                self.server?.stopAdvertising()
                self.server?.removeAllServices()
            }
            if self.scanner?.state == .poweredOn {
                self.scanner?.stopScan()
            }
            self.server = nil
            self.scanner = nil
        }
    }

    private func check() {
        guard running else {
            return
        }
        let now = Date()
        seen = seen.filter { now.timeIntervalSince($0.value) < MeshBle.seenFor }
        retryAt = retryAt.filter { $0.value > now }
        report()
        queue.asyncAfter(deadline: .now() + MeshBle.checkEvery) { [weak self] in self?.check() }
    }

    private func report() {
        let count = seen.count
        DispatchQueue.main.async { self.onNearby(count) }
    }

    // MARK: both roles

    private func begin(_ link: MeshLink) -> [Data]? {
        guard let meet = core.open(link.peer) else {
            return nil
        }
        link.meeting = meet.id
        link.moved = Date()
        watch(link)

        return [meet.first]
    }

    /// Ends a meeting that has passed nothing for a while. Two meetings of
    /// one pair share one radio link; when one of them hangs up, the other
    /// may stop without any word from the system.
    /// しばらく何も通らない出会いを終える。同じ 2 台の出会いが 2 つ重なると、無線の接続を
    /// 共有する。片方が切ると、もう片方は、OS から何も知らされないまま止まることがある。
    private func watch(_ link: MeshLink) {
        let patience = link.heard ? MeshBle.idle : MeshBle.firstReply
        queue.asyncAfter(deadline: .now() + patience) { [weak self] in
            guard let self, link.meeting != nil else {
                return
            }
            let allowed = link.heard ? MeshBle.idle : MeshBle.firstReply
            if Date().timeIntervalSince(link.moved) < allowed {
                self.watch(link)
                return
            }
            trace("\(link.role) idle, heard \(link.heard)")
            self.drop(link)
        }
    }

    private func drop(_ link: MeshLink) {
        if outgoing === link {
            hangUp()
            return
        }
        if let id = incoming.first(where: { $0.value.link === link })?.key {
            incoming.removeValue(forKey: id)
        }
        end(link)
    }

    /// The moment after which a device may be dialed again. 次に接続してよい時刻。
    private func nextTry() -> Date {
        Date().addingTimeInterval(MeshBle.retryGap + Double.random(in: 0..<MeshBle.retryJitter))
    }

    /// The packets to send in answer to a frame; `nil` means: hang up.
    /// フレームへの返事として送る包み。`nil` なら切断する。
    private func answer(_ link: MeshLink, _ frame: Data) -> [Data]? {
        guard let id = link.meeting else {
            trace("\(link.role) frame before the meeting: dropped")
            return []
        }
        link.moved = Date()
        guard let message = link.inbound.add(frame) else {
            return []
        }
        if !link.heard {
            trace("\(link.role) heard the peer")
        }
        link.heard = true
        guard let step = core.packet(id, message) else {
            trace("\(link.role) packet refused")
            return nil
        }
        if step.finished, !link.finished {
            trace("\(link.role) finished")
        }
        link.finished = step.finished

        return step.send
    }

    private func end(_ link: MeshLink) {
        if let id = link.meeting {
            core.close(id)
        }
        link.meeting = nil
    }

    // MARK: peripheral

    func peripheralManagerDidUpdateState(_ peripheral: CBPeripheralManager) {
        guard peripheral.state == .poweredOn, running else {
            return
        }
        // No encryption permissions: no OS pairing (spec 18.3). 暗号化の権限を付けない。OS のペアリングは使わない。
        let write = CBMutableCharacteristic(type: MeshBle.rx, properties: .write, value: nil, permissions: .writeable)
        let notify = CBMutableCharacteristic(type: MeshBle.tx, properties: .notify, value: nil, permissions: .readable)
        let service = CBMutableService(type: MeshBle.service, primary: true)
        service.characteristics = [write, notify]
        tx = notify
        peripheral.removeAllServices()
        peripheral.add(service)
        // Only the fixed UUID: no name, no id of the device.
        // 固定の UUID だけを載せる。名前、端末ごとの識別子を載せない。
        peripheral.startAdvertising([CBAdvertisementDataServiceUUIDsKey: [MeshBle.service]])
    }

    func peripheralManager(
        _ peripheral: CBPeripheralManager, central: CBCentral, didSubscribeTo characteristic: CBCharacteristic
    ) {
        accept(central)
    }

    /// Starts the meeting a central asks for, by subscribing or, when it
    /// stayed subscribed since its last one, by writing.
    /// 中央側が求めた出会いを始める。求め方は、購読。前の出会いから購読したままなら、書き込み。
    private func accept(_ central: CBCentral) {
        // An entry left by a meeting that stopped: this is a new one.
        // 止まった出会いが残した項目。これは、新しい出会い。
        if let stale = incoming.removeValue(forKey: central.identifier) {
            trace("p replaced")
            end(stale.link)
        }
        // It reached us: dialing it back now would put a second meeting on
        // the same link. The two roles of a device usually share the id.
        // 相手から届いた。今こちらから接続すると、同じ接続に 2 つ目の出会いが重なる。
        // 端末の 2 つの役割は、ふつう同じ番号を持つ。
        retryAt[central.identifier] = nextTry()
        let link = MeshLink(peer: "p:\(central.identifier.uuidString)")
        // Met a moment ago: nothing is said and nothing is kept; the central
        // gives up by itself.
        // 会ったばかりなら、何も送らず、何も残さない。中央側が自分であきらめる。
        guard let first = begin(link) else {
            trace("p accepted, begun false")
            return
        }
        trace("p accepted, begun true")
        incoming[central.identifier] = (central, link)
        push(central, link, first)
        queue.asyncAfter(deadline: .now() + MeshBle.meetingMax) { [weak self] in
            self?.giveUp(central.identifier, link)
        }
    }

    // A central that started a meeting and went silent would keep this
    // device from meeting anyone: nothing starts while a link is open.
    // 出会いを始めたまま黙った中央側は、この端末の出会いを全て止めてしまう。接続がある間は、
    // こちらから出会いを始めないため。
    private func giveUp(_ id: UUID, _ link: MeshLink) {
        guard incoming[id]?.link === link else {
            return
        }
        trace("p gave up, heard \(link.heard), finished \(link.finished)")
        incoming.removeValue(forKey: id)
        end(link)
    }

    func peripheralManager(
        _ peripheral: CBPeripheralManager, central: CBCentral, didUnsubscribeFrom characteristic: CBCharacteristic
    ) {
        if let gone = incoming.removeValue(forKey: central.identifier) {
            trace("p unsubscribed, finished \(gone.link.finished)")
            end(gone.link)
        }
    }

    func peripheralManager(_ peripheral: CBPeripheralManager, didReceiveWrite requests: [CBATTRequest]) {
        guard let first = requests.first else {
            return
        }
        peripheral.respond(to: first, withResult: .success)
        for request in requests {
            guard let value = request.value else {
                continue
            }
            // A central that stayed connected begins its next meeting with a
            // write: the system reports no new subscription.
            // 接続したままの中央側は、次の出会いを書き込みから始める。OS は、新しい購読を
            // 知らせない。
            if incoming[request.central.identifier] == nil {
                accept(request.central)
            }
            guard let entry = incoming[request.central.identifier] else {
                continue
            }
            // A refused packet: the central is left to time out; iOS cannot
            // disconnect it.
            // 断った包み。中央側が時間切れになるのを待つ。iOS からは切断できない。
            let packets = answer(entry.link, value) ?? []
            push(entry.central, entry.link, packets)
        }
    }

    func peripheralManagerIsReady(toUpdateSubscribers peripheral: CBPeripheralManager) {
        incoming.values.forEach { pump($0.central, $0.link) }
    }

    private func push(_ central: CBCentral, _ link: MeshLink, _ packets: [Data]) {
        for packet in packets {
            link.outbox.append(contentsOf: KxBle.frames(packet, payload: central.maximumUpdateValueLength))
        }
        pump(central, link)
    }

    // A full queue refuses the frame; the OS calls back when there is room.
    // 送出の列が満ちているとフレームは断られる。空いたら OS が知らせる。
    private func pump(_ central: CBCentral, _ link: MeshLink) {
        guard let server, let tx else {
            return
        }
        while let frame = link.outbox.first, server.updateValue(frame, for: tx, onSubscribedCentrals: [central]) {
            link.outbox.removeFirst()
            link.moved = Date()
        }
        // Both are done and all is out. The central may stay connected for
        // its own meeting: this entry must not keep us from meeting others.
        // 双方が終え、全て送り終えた。中央側は、自分の出会いのために接続を続けることがある。
        // この項目が、ほかの出会いを止めてはならない。
        if link.finished, link.outbox.isEmpty, incoming[central.identifier]?.link === link {
            incoming.removeValue(forKey: central.identifier)
            end(link)
        }
    }

    // MARK: central

    func centralManagerDidUpdateState(_ central: CBCentralManager) {
        let fault = fault(of: central.state)
        DispatchQueue.main.async { self.onFault(fault) }
        guard central.state == .poweredOn, running else {
            return
        }
        central.scanForPeripherals(
            withServices: [MeshBle.service], options: [CBCentralManagerScanOptionAllowDuplicatesKey: true]
        )
    }

    func centralManager(
        _ central: CBCentralManager, didDiscover peripheral: CBPeripheral,
        advertisementData: [String: Any], rssi RSSI: NSNumber
    ) {
        let now = Date()
        let id = peripheral.identifier
        if seen.updateValue(now, forKey: id) == nil {
            report()
        }
        // One meeting at a time; while another device talks to us, it may be
        // this very one.
        // 出会いは 1 回ずつ。他の端末がこちらに話している間は、それが同じ相手かもしれない。
        let free = outgoing == nil && incoming.isEmpty
        let waited = retryAt[id].map { now >= $0 } ?? true
        guard running, free, waited else {
            return
        }

        retryAt[id] = nextTry()
        trace("c dials")
        outgoing = MeshLink(peer: "c:\(id.uuidString)")
        target = peripheral
        peripheral.delegate = self
        central.connect(peripheral)
        arm(MeshBle.connectTimeout)
    }

    // A stalled connection never reports back: each stage gets a window.
    // 応答のない接続は戻ってこない。段階ごとに、時間を区切る。
    private func arm(_ seconds: Double) {
        limit?.cancel()
        let item = DispatchWorkItem { [weak self] in self?.hangUp() }
        limit = item
        queue.asyncAfter(deadline: .now() + seconds, execute: item)
    }

    private func hangUp() {
        limit?.cancel()
        limit = nil
        if let outgoing {
            trace("c hangs up, begun \(outgoing.meeting != nil), heard \(outgoing.heard), finished \(outgoing.finished)")
            end(outgoing)
        }
        outgoing = nil
        rx = nil
        writing = false
        if let target, scanner?.state == .poweredOn {
            scanner?.cancelPeripheralConnection(target)
        }
        target = nil
    }

    func centralManager(_ central: CBCentralManager, didConnect peripheral: CBPeripheral) {
        peripheral.discoverServices([MeshBle.service])
    }

    func centralManager(_ central: CBCentralManager, didFailToConnect peripheral: CBPeripheral, error: Error?) {
        hangUp()
    }

    func centralManager(_ central: CBCentralManager, didDisconnectPeripheral peripheral: CBPeripheral, error: Error?) {
        if peripheral.identifier == target?.identifier {
            hangUp()
        }
    }

    func peripheral(_ peripheral: CBPeripheral, didDiscoverServices error: Error?) {
        guard let service = peripheral.services?.first(where: { $0.uuid == MeshBle.service }) else {
            hangUp()
            return
        }
        peripheral.discoverCharacteristics([MeshBle.rx, MeshBle.tx], for: service)
    }

    func peripheral(_ peripheral: CBPeripheral, didDiscoverCharacteristicsFor service: CBService, error: Error?) {
        let found = service.characteristics ?? []
        rx = found.first { $0.uuid == MeshBle.rx }
        guard rx != nil, let notify = found.first(where: { $0.uuid == MeshBle.tx }) else {
            hangUp()
            return
        }
        peripheral.setNotifyValue(true, for: notify)
    }

    func peripheral(
        _ peripheral: CBPeripheral, didUpdateNotificationStateFor characteristic: CBCharacteristic, error: Error?
    ) {
        guard error == nil, let link = outgoing, link.meeting == nil, let first = begin(link) else {
            trace("c subscribed, not begun")
            hangUp()
            return
        }
        trace("c subscribed, begun true")
        arm(MeshBle.meetingMax)
        write(link, first)
    }

    func peripheral(_ peripheral: CBPeripheral, didWriteValueFor characteristic: CBCharacteristic, error: Error?) {
        writing = false
        guard error == nil, let link = outgoing else {
            hangUp()
            return
        }
        link.moved = Date()
        pump(link)
    }

    func peripheral(_ peripheral: CBPeripheral, didUpdateValueFor characteristic: CBCharacteristic, error: Error?) {
        guard let value = characteristic.value, let link = outgoing else {
            return
        }
        guard let packets = answer(link, value) else {
            hangUp()
            return
        }
        write(link, packets)
    }

    private func write(_ link: MeshLink, _ packets: [Data]) {
        guard let target else {
            return
        }
        // What one packet takes. For a write with a response the system
        // names 512, more than a packet may hold, and then splits the write
        // into a long one, which an Android device does not answer.
        // 1 個のパケットに入る大きさ。応答つきの書き込みについて OS が答えるのは 512 で、
        // パケットに入らないことがある。その場合は分割書き込みになり、Android は応えない。
        let payload = target.maximumWriteValueLength(for: .withoutResponse)
        for packet in packets {
            link.outbox.append(contentsOf: KxBle.frames(packet, payload: payload))
        }
        pump(link)
    }

    private func pump(_ link: MeshLink) {
        guard let target, let rx, !writing else {
            return
        }
        guard let frame = link.outbox.first else {
            // Everything is out and both sides are done. 全て送り終え、双方が終えた。
            if link.finished {
                hangUp()
            }
            return
        }
        link.outbox.removeFirst()
        writing = true
        target.writeValue(frame, for: rx, type: .withResponse)
    }
}
