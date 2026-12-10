import Foundation
import Network

/// Whether the device has any network. 端末にネットワークがあるか。
enum Reach {
    case online
    case offline
}

/// Reports when the device gains or loses its network, so a wait with no
/// network is not shown as "connecting".
/// 端末がネットワークを得た・失ったことを知らせる。ネットワークがない待ちを、
/// 「接続中」と表示しないため。
final class NetWatch {
    private let monitor = NWPathMonitor()

    func start(onChange: @escaping (Reach) -> Void) {
        monitor.pathUpdateHandler = { path in
            onChange(path.status == .satisfied ? .online : .offline)
        }
        monitor.start(queue: .main)
    }
}
