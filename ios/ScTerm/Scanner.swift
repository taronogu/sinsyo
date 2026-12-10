import AVFoundation
import SwiftUI

/// Whether the app may use the camera. アプリがカメラを使えるか。
enum CameraAccess {
    case granted
    case refused

    /// Asks the user when they have not chosen yet. 未選択なら利用者に尋ねる。
    static func ask(then: @escaping (CameraAccess) -> Void) {
        AVCaptureDevice.requestAccess(for: .video) { allowed in
            DispatchQueue.main.async { then(allowed ? .granted : .refused) }
        }
    }
}

/// The camera picture; reports the first QR code it reads.
/// カメラの映像。最初に読めた QR コードを知らせる。
struct QrScanner: UIViewRepresentable {
    let onRead: (String) -> Void

    func makeCoordinator() -> Reader {
        Reader(onRead: onRead)
    }

    func makeUIView(context: Context) -> PreviewView {
        let view = PreviewView()
        view.preview.session = context.coordinator.session
        view.preview.videoGravity = .resizeAspectFill
        context.coordinator.start()

        return view
    }

    func updateUIView(_ view: PreviewView, context: Context) {}

    static func dismantleUIView(_ view: PreviewView, coordinator: Reader) {
        coordinator.stop()
    }

    final class PreviewView: UIView {
        override class var layerClass: AnyClass {
            AVCaptureVideoPreviewLayer.self
        }

        var preview: AVCaptureVideoPreviewLayer {
            // The layer class is set above. レイヤーの型は上で指定している。
            layer as! AVCaptureVideoPreviewLayer
        }
    }

    final class Reader: NSObject, AVCaptureMetadataOutputObjectsDelegate {
        let session = AVCaptureSession()
        private let onRead: (String) -> Void
        private let queue = DispatchQueue(label: "sc.scanner")

        init(onRead: @escaping (String) -> Void) {
            self.onRead = onRead
        }

        func start() {
            guard let camera = AVCaptureDevice.default(for: .video),
                  let input = try? AVCaptureDeviceInput(device: camera),
                  session.canAddInput(input)
            else {
                return
            }

            let output = AVCaptureMetadataOutput()
            session.addInput(input)
            session.addOutput(output)
            output.setMetadataObjectsDelegate(self, queue: .main)
            output.metadataObjectTypes = [.qr]

            // Starting the camera blocks. カメラの開始は待ちが出る。
            queue.async { self.session.startRunning() }
        }

        func stop() {
            queue.async { self.session.stopRunning() }
        }

        func metadataOutput(
            _ output: AVCaptureMetadataOutput, didOutput objects: [AVMetadataObject], from connection: AVCaptureConnection
        ) {
            let code = objects.compactMap { ($0 as? AVMetadataMachineReadableCodeObject)?.stringValue }.first
            // Every sighting is passed on: a code in parts is read one part after another,
            // and the model drops a repeat.
            // 見えるたびに渡す。分割された QR は続けて読む。同じものの繰り返しは、モデルが捨てる。
            guard let code else {
                return
            }

            onRead(code)
        }
    }
}
