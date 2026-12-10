import AVFoundation

/// A device function the OS asks the user about. OS が利用者に尋ねる端末の機能。
enum Purpose {
    case camera
    case microphone

    /// Whether the OS has still to ask. OS が、まだ尋ねていないか。
    var undecided: Bool {
        switch self {
        case .camera: return AVCaptureDevice.authorizationStatus(for: .video) == .notDetermined
        case .microphone: return AVAudioApplication.shared.recordPermission == .undetermined
        }
    }
}
