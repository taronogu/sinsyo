import AVFoundation

/// Whether the app may use the microphone. アプリがマイクを使えるか。
enum MicAccess {
    case granted
    case refused

    /// Asks the user when they have not chosen yet. 未選択なら利用者に尋ねる。
    static func ask(then: @escaping (MicAccess) -> Void) {
        AVAudioApplication.requestRecordPermission { allowed in
            DispatchQueue.main.async { then(allowed ? .granted : .refused) }
        }
    }
}

/// Reads the microphone into the core's recorder. The sound stays in memory:
/// nothing is written to a file (spec 8.4).
/// マイクの音を、共通部品の録音に渡す。音はメモリー上にだけ置き、ファイルには書かない。
final class Mic {
    private let engine = AVAudioEngine()
    private let recorder: VoiceRecorder
    private let onFull: () -> Void
    private var interruption: NSObjectProtocol?

    /// Starts reading; `nil` when the microphone cannot be opened or its
    /// sample rate is one the core does not take. `onCut` runs when a call
    /// or another app takes the microphone.
    /// 読み取りを始める。マイクを開けない、または共通部品が扱わない周波数なら `nil`。
    /// 通話やほかのアプリがマイクを取ると、`onCut` を呼ぶ。
    init?(preset: VoicePreset, seconds: UInt32, onFull: @escaping () -> Void, onCut: @escaping () -> Void) {
        let session = AVAudioSession.sharedInstance()
        try? session.setCategory(.record, mode: .measurement)
        try? session.setActive(true)

        let format = engine.inputNode.outputFormat(forBus: 0)
        let rate = UInt32(format.sampleRate)
        guard let made = try? VoiceRecorder(preset: preset, sampleRate: rate, seconds: seconds) else {
            return nil
        }
        recorder = made
        self.onFull = onFull

        engine.inputNode.installTap(onBus: 0, bufferSize: Self.chunkFrames, format: format) { [weak self] buffer, _ in
            self?.take(buffer)
        }
        guard (try? engine.start()) != nil else {
            engine.inputNode.removeTap(onBus: 0)
            return nil
        }
        // What is recorded after the microphone was taken is silence.
        // マイクを取られた後に録れるのは、無音だけ。
        interruption = NotificationCenter.default.addObserver(
            forName: AVAudioSession.interruptionNotification, object: session, queue: .main
        ) { _ in onCut() }
    }

    var seconds: Float { recorder.seconds() }
    var level: Float { recorder.level() }

    private func take(_ buffer: AVAudioPCMBuffer) {
        guard let samples = buffer.floatChannelData?[0] else {
            return
        }
        // The first channel, as 16-bit samples. 最初のチャンネルを、16 ビットのサンプルにする。
        let pcm = (0..<Int(buffer.frameLength)).map { Int16(max(-1, min(1, samples[$0])) * Float(Int16.max)) }
        if (try? recorder.push(pcm: pcm)) != .open {
            DispatchQueue.main.async(execute: onFull)
        }
    }

    /// Stops reading and frees the microphone. 読み取りを止め、マイクを放す。
    func stop() {
        interruption.map(NotificationCenter.default.removeObserver)
        interruption = nil
        engine.inputNode.removeTap(onBus: 0)
        engine.stop()
        try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
    }

    /// Ends the recording and returns the packed message. 録音を終え、詰めたメッセージを返す。
    func finish() throws -> Data {
        try recorder.finish()
    }

    func cancel() {
        recorder.cancel()
    }

    private static let chunkFrames: AVAudioFrameCount = 4_800
}

/// Plays decoded sound once, inside the app only (spec 8.3.1). 復号した音を、アプリの中でだけ、1 回再生する。
final class Speaker: NSObject, AVAudioPlayerDelegate {
    private var player: AVAudioPlayer?

    func play(_ sound: VoicePcm) {
        stop()
        let session = AVAudioSession.sharedInstance()
        try? session.setCategory(.playback, mode: .spokenAudio)
        try? session.setActive(true)

        player = try? AVAudioPlayer(data: wave(sound))
        player?.delegate = self
        player?.play()
    }

    func stop() {
        guard let playing = player else {
            return
        }
        playing.stop()
        player = nil
        // Music another app was playing may come back. ほかのアプリが流していた音楽が、戻れるようにする。
        try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
    }

    func audioPlayerDidFinishPlaying(_ player: AVAudioPlayer, successfully flag: Bool) {
        stop()
    }

    /// The samples as a WAV file in memory, which the player takes. プレーヤーが受け取れる、メモリー上の WAV の形。
    private func wave(_ sound: VoicePcm) -> Data {
        let bytes = sound.pcm.count * MemoryLayout<Int16>.size
        var data = Data()
        func put<T: FixedWidthInteger>(_ value: T) {
            withUnsafeBytes(of: value.littleEndian) { data.append(contentsOf: $0) }
        }

        data.append(contentsOf: Array("RIFF".utf8))
        put(UInt32(Self.headerRest + bytes))
        data.append(contentsOf: Array("WAVEfmt ".utf8))
        put(UInt32(Self.formatBytes))
        put(UInt16(Self.pcmFormat))
        put(UInt16(1))
        put(UInt32(sound.sampleRate))
        put(UInt32(Int(sound.sampleRate) * MemoryLayout<Int16>.size))
        put(UInt16(MemoryLayout<Int16>.size))
        put(UInt16(Int16.bitWidth))
        data.append(contentsOf: Array("data".utf8))
        put(UInt32(bytes))
        sound.pcm.forEach(put)

        return data
    }

    // RIFF layout: 36 bytes follow the size field before the samples.
    // RIFF の形。大きさの欄の後、サンプルの前に 36 バイトある。
    private static let headerRest = 36
    private static let formatBytes = 16
    private static let pcmFormat = 1
}
