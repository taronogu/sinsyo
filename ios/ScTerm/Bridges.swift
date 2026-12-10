import Foundation
import IPtProxy

/// Runs obfs4 and Snowflake inside the app: iOS cannot start a helper
/// program (spec 9). The core decides when they start and stop.
///
///     core ── start(.snowflake) ──▶ Bridges ──▶ IPtProxy ──▶ 127.0.0.1:port
///     Tor (in the core) ── SOCKS5, bridge arguments ──▶ that port ──▶ bridge
///
/// obfs4 と Snowflake をアプリの中で動かす。iOS は補助プログラムを起動できない（仕様 9）。
/// いつ起動し、いつ止めるかは、共通部品が決める。
final class Bridges: BridgeRunner, @unchecked Sendable {
    private static let stateDir = FileManager.default
        .urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        .appendingPathComponent("pt-state")
    private static let logLevel = "ERROR"

    // The library allows one controller in a process; the function form
    // gives nil where the initialiser would crash later. No log file: it
    // grows without limit.
    // ライブラリが作れるコントローラーは、プロセスに 1 つ。関数の形は、作れないときに nil を
    // 返す（初期化子の形は、後で落ちる）。ログのファイルは作らない。際限なく大きくなる。
    private static let controller = IPtProxyNewController(stateDir.path, false, false, logLevel, nil)

    func start(transport: BridgeTransport) -> UInt16? {
        guard let controller = Self.controller else {
            return nil
        }
        let name = Self.name(of: transport)
        // `forget` removes it. `forget` が消している。
        try? FileManager.default.createDirectory(at: Self.stateDir, withIntermediateDirectories: true)

        do {
            try controller.start(name, proxy: "")
        } catch {
            return nil
        }

        // Each start listens on a new port. 起動のたびに、ポートが変わる。
        guard let port = UInt16(exactly: controller.port(name)), port != 0 else {
            return nil
        }

        return port
    }

    func stop() {
        for transport in [BridgeTransport.obfs4, .snowflake] {
            Self.controller?.stop(Self.name(of: transport))
        }
    }

    func forget() {
        try? FileManager.default.removeItem(at: Self.stateDir)
    }

    private static func name(of transport: BridgeTransport) -> String {
        switch transport {
        case .obfs4: return IPtProxyObfs4
        case .snowflake: return IPtProxySnowflake
        }
    }
}
