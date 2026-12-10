import AudioToolbox
import Foundation

/// Whether keys make a sound. キーが音を出すか。
enum KeySound: String {
    case on
    case off

    // Outside the vault, like the sizes: a taste, not a secret.
    // 大きさと同じく、保管庫の外に置く。好みであって、秘密ではない。
    private static let key = "keySound"

    static var saved: KeySound {
        UserDefaults.standard.string(forKey: key).flatMap(KeySound.init(rawValue:)) ?? .on
    }

    func save() {
        UserDefaults.standard.set(rawValue, forKey: KeySound.key)
    }

    static func forget() {
        UserDefaults.standard.removeObject(forKey: key)
    }
}

/// What a press sounds like. 押したときの音の種類。
enum PressSound: String {
    /// Keys and rows. キーと行。
    case key
    /// The keys of the keyboard. キーボードのキー。
    case type
    /// Nothing: a passcode's length must not be heard. 無音。パスコードの桁数を、音で知らせない。
    case silent
}

enum Stroke: String {
    case down
    case up
}

/// A sound of its own, played whole. 単独で、通して鳴らす音。
enum Chime: String {
    case lock
    case unlock
}

/// The sounds of keys: recordings of real buttons, several takes each, one
/// picked at random (button-sounds, MIT). They go out as system sounds: the
/// silent switch mutes them and other audio is left alone.
/// キーの音。実物のボタンの録音で、1 つの音に数テイクあり、毎回無作為に選ぶ。システム音として
/// 鳴らすので、消音スイッチで消え、ほかの音声を止めない。
enum Sounds {
    static var setting = KeySound.saved
    /// The microphone is open: a click would be recorded. マイクが開いている。音を出すと録音に入る。
    static var recording = false

    private static let takes: [String: Int] = ["key": 7, "type": 6, "lock": 3, "unlock": 3]
    private static var loaded: [String: SystemSoundID] = [:]

    static func press(_ sound: PressSound, _ stroke: Stroke) {
        if sound == .silent {
            return
        }
        play(sound.rawValue, "\(sound.rawValue)_\(stroke.rawValue)")
    }

    static func chime(_ chime: Chime) {
        play(chime.rawValue, chime.rawValue)
    }

    private static func play(_ kind: String, _ file: String) {
        guard setting == .on, !recording, let count = takes[kind] else {
            return
        }
        let name = "se_\(file)_\(Int.random(in: 1...count))"

        if let id = loaded[name] ?? load(name) {
            AudioServicesPlaySystemSound(id)
        }
    }

    private static func load(_ name: String) -> SystemSoundID? {
        guard let url = Bundle.main.url(forResource: name, withExtension: "wav") else {
            return nil
        }
        var id: SystemSoundID = 0

        guard AudioServicesCreateSystemSoundID(url as CFURL, &id) == kAudioServicesNoError else {
            return nil
        }
        loaded[name] = id
        return id
    }
}
