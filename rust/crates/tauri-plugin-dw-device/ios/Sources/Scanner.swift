import AVFoundation
import CoreImage
import Tauri
import UIKit
import WebKit

struct TorchArgs: Decodable {
  var on: Bool
}

struct ScannedEvent: Encodable {
  let texts: [String]
}

/// Hosts `AVCaptureVideoPreviewLayer` as its backing layer so resizing and
/// interface-orientation changes update the live camera preview without lag.
final class ScannerPreviewView: UIView {
  override class var layerClass: AnyClass { AVCaptureVideoPreviewLayer.self }

  var previewLayer: AVCaptureVideoPreviewLayer {
    layer as! AVCaptureVideoPreviewLayer
  }

  override func layoutSubviews() {
    super.layoutSubviews()
    updateOrientation()
  }

  func updateOrientation() {
    guard let connection = previewLayer.connection,
      let orientation = window?.windowScene?.interfaceOrientation
    else { return }
    if #available(iOS 17.0, *) {
      let angle: CGFloat
      switch orientation {
      case .portrait: angle = 90
      case .portraitUpsideDown: angle = 270
      case .landscapeLeft: angle = 180
      case .landscapeRight: angle = 0
      default: angle = 90
      }
      if connection.isVideoRotationAngleSupported(angle) {
        connection.videoRotationAngle = angle
      }
    } else if connection.isVideoOrientationSupported {
      switch orientation {
      case .portrait: connection.videoOrientation = .portrait
      case .portraitUpsideDown: connection.videoOrientation = .portraitUpsideDown
      case .landscapeLeft: connection.videoOrientation = .landscapeLeft
      case .landscapeRight: connection.videoOrientation = .landscapeRight
      default: connection.videoOrientation = .portrait
      }
    }
  }
}

/// Native live QR scanner backed by `AVFoundation`, mounted behind the
/// transparent `WKWebView` so `ScanScreen`'s chrome sits directly over the
/// live 60 fps camera preview.
final class NativeScanner: NSObject, AVCaptureMetadataOutputObjectsDelegate {
  private let queue = DispatchQueue(label: "org.dash.wallet.scanner")
  private var session: AVCaptureSession?
  private var device: AVCaptureDevice?
  private weak var preview: ScannerPreviewView?
  /// The page's own colour (ios.rs sets it once the page loads), cleared while the preview is up.
  private var cleared: (page: WKWebView, color: UIColor?)?
  /// Bumped on every `start` and `stop` so stale async callbacks tear down
  /// cleanly and never leak a running camera session.
  private var generation = 0
  private var lastTexts: [String] = []
  private var lastSentAt: CFTimeInterval = 0
  private let onCodes: ([String]) -> Void
  private let onLost: () -> Void

  init(onCodes: @escaping ([String]) -> Void, onLost: @escaping () -> Void) {
    self.onCodes = onCodes
    self.onLost = onLost
    super.init()
    let center = NotificationCenter.default
    center.addObserver(
      self, selector: #selector(sessionFailed), name: .AVCaptureSessionRuntimeError, object: nil)
    center.addObserver(
      self, selector: #selector(sessionInterrupted), name: .AVCaptureSessionWasInterrupted,
      object: nil)
  }

  @objc private func sessionFailed(_ note: Notification) {
    lose(note.object)
  }

  /// Another app, a call or Split View took the camera. Leaving the app is Presence.swift's.
  @objc private func sessionInterrupted(_ note: Notification) {
    let reason = (note.userInfo?[AVCaptureSessionInterruptionReasonKey] as? NSNumber)
      .flatMap { AVCaptureSession.InterruptionReason(rawValue: $0.intValue) }
    if reason != .videoDeviceNotAvailableInBackground { lose(note.object) }
  }

  private func lose(_ failed: Any?) {
    DispatchQueue.main.async { [weak self] in
      guard let self, let session = self.session, failed as? AVCaptureSession === session else { return }
      self.generation += 1
      self.teardownCurrent()
      self.onLost()
    }
  }

  func start(below webView: WKWebView?, completion: @escaping ([String: Any]) -> Void) {
    DispatchQueue.main.async { [weak self] in
      guard let self else { return completion(["kind": "unavailable"]) }
      self.generation += 1
      let mine = self.generation
      switch AVCaptureDevice.authorizationStatus(for: .video) {
      case .authorized:
        self.beginSession(mine, below: webView, completion: completion)
      case .notDetermined:
        OwnPrompts.begin()
        AVCaptureDevice.requestAccess(for: .video) { granted in
          OwnPrompts.end()
          DispatchQueue.main.async {
            guard self.generation == mine else { return completion(["kind": "unavailable"]) }
            if granted {
              self.beginSession(mine, below: webView, completion: completion)
            } else {
              completion(["kind": "denied"])
            }
          }
        }
      case .denied, .restricted:
        completion(["kind": "denied"])
      @unknown default:
        completion(["kind": "denied"])
      }
    }
  }

  func stop(completion: (() -> Void)? = nil) {
    DispatchQueue.main.async { [weak self] in
      guard let self else {
        completion?()
        return
      }
      self.generation += 1
      self.teardownCurrent(completion: completion)
    }
  }

  func setTorch(_ on: Bool, completion: @escaping (Bool) -> Void) {
    DispatchQueue.main.async { [weak self] in
      guard let self else { return completion(false) }
      let active = self.device
      self.queue.async {
        guard let device = active, device.hasTorch, device.isTorchAvailable else {
          DispatchQueue.main.async { completion(false) }
          return
        }
        var actual = false
        do {
          try device.lockForConfiguration()
          device.torchMode = on ? .on : .off
          actual = device.torchMode == .on
          device.unlockForConfiguration()
        } catch {
          actual = device.torchMode == .on
        }
        DispatchQueue.main.async { completion(actual) }
      }
    }
  }

  private func teardownCurrent(completion: (() -> Void)? = nil) {
    if let cleared { cleared.page.backgroundColor = cleared.color }
    cleared = nil
    preview?.removeFromSuperview()
    preview = nil
    let oldSession = session
    let oldDevice = device
    session = nil
    device = nil
    queue.async {
      self.lastTexts = []
      self.lastSentAt = 0
      if let dev = oldDevice, dev.hasTorch, dev.torchMode != .off {
        if (try? dev.lockForConfiguration()) != nil {
          dev.torchMode = .off
          dev.unlockForConfiguration()
        }
      }
      if let s = oldSession, s.isRunning {
        s.stopRunning()
      }
      if let completion {
        DispatchQueue.main.async { completion() }
      }
    }
  }

  private func show(_ view: ScannerPreviewView, behind page: WKWebView, in host: UIView) {
    cleared = (page, page.backgroundColor)
    page.backgroundColor = .clear
    host.insertSubview(view, belowSubview: page)
    preview = view
  }

  private func discoverCamera() -> AVCaptureDevice? {
    // Prefer multi-camera virtual devices so iPhone Pro automatically switches
    // to the macro lens when held close to a dense QR code on a screen.
    let rearTypes: [AVCaptureDevice.DeviceType] = [
      .builtInTripleCamera,
      .builtInDualWideCamera,
      .builtInDualCamera,
      .builtInWideAngleCamera,
    ]
    let rear = AVCaptureDevice.DiscoverySession(
      deviceTypes: rearTypes, mediaType: .video, position: .back
    ).devices
    if let best = rear.first { return best }
    return AVCaptureDevice.DiscoverySession(
      deviceTypes: [.builtInWideAngleCamera], mediaType: .video, position: .front
    ).devices.first
  }

  /// A triple or dual-wide camera opens at zoom 1.0, its ultra-wide lens, where a dense code gets
  /// half the pixels. Start at the wide lens; iOS still drops to macro when the code is close.
  /// Called after the session's preset is committed, which resets the zoom.
  private func frameWithWideLens(_ camera: AVCaptureDevice) {
    guard [.builtInTripleCamera, .builtInDualWideCamera].contains(camera.deviceType),
      let wide = camera.virtualDeviceSwitchOverVideoZoomFactors.first,
      (try? camera.lockForConfiguration()) != nil
    else { return }
    camera.videoZoomFactor = min(CGFloat(truncating: wide), camera.maxAvailableVideoZoomFactor)
    camera.unlockForConfiguration()
  }

  private func beginSession(
    _ mine: Int,
    below webView: WKWebView?,
    completion: @escaping ([String: Any]) -> Void
  ) {
    teardownCurrent()
    guard let camera = discoverCamera() else {
      return completion(["kind": "noCamera"])
    }
    guard let webView, let host = webView.superview else {
      return completion(["kind": "unavailable"])
    }
    let hasTorch = camera.hasTorch
    queue.async { [weak self] in
      guard let self else {
        DispatchQueue.main.async { completion(["kind": "unavailable"]) }
        return
      }
      let newSession = AVCaptureSession()
      newSession.beginConfiguration()
      if newSession.canSetSessionPreset(.high) {
        newSession.sessionPreset = .high
      }
      guard let input = try? AVCaptureDeviceInput(device: camera),
        newSession.canAddInput(input)
      else {
        newSession.commitConfiguration()
        DispatchQueue.main.async { completion(["kind": "unavailable"]) }
        return
      }
      newSession.addInput(input)

      if (try? camera.lockForConfiguration()) != nil {
        if camera.isFocusModeSupported(.continuousAutoFocus) {
          camera.focusMode = .continuousAutoFocus
        }
        if camera.isAutoFocusRangeRestrictionSupported {
          camera.autoFocusRangeRestriction = .near
        }
        if camera.isExposureModeSupported(.continuousAutoExposure) {
          camera.exposureMode = .continuousAutoExposure
        }
        camera.unlockForConfiguration()
      }

      let output = AVCaptureMetadataOutput()
      guard newSession.canAddOutput(output) else {
        newSession.commitConfiguration()
        DispatchQueue.main.async { completion(["kind": "unavailable"]) }
        return
      }
      newSession.addOutput(output)
      output.setMetadataObjectsDelegate(self, queue: self.queue)
      guard output.availableMetadataObjectTypes.contains(.qr) else {
        newSession.commitConfiguration()
        DispatchQueue.main.async { completion(["kind": "unavailable"]) }
        return
      }
      output.metadataObjectTypes = [.qr]
      newSession.commitConfiguration()
      self.frameWithWideLens(camera)

      DispatchQueue.main.async {
        guard self.generation == mine, webView.superview === host else {
          self.queue.async { newSession.stopRunning() }
          completion(["kind": "unavailable"])
          return
        }
        let view = ScannerPreviewView(frame: host.bounds)
        view.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        view.backgroundColor = .black
        view.previewLayer.session = newSession
        view.previewLayer.videoGravity = .resizeAspectFill
        self.show(view, behind: webView, in: host)
        view.updateOrientation()
        self.session = newSession
        self.device = camera

        self.queue.async {
          newSession.startRunning()
          let running = newSession.isRunning
          DispatchQueue.main.async {
            guard self.generation == mine else {
              self.queue.async { newSession.stopRunning() }
              completion(["kind": "unavailable"])
              return
            }
            guard running else {
              self.teardownCurrent()
              completion(["kind": "unavailable"])
              return
            }
            completion(["kind": "live", "torch": hasTorch])
          }
        }
      }
    }
  }

  /// One part of a message split over several codes (mode 0011, structured append): a payment link
  /// would lose its end.
  private func isPart(_ code: AVMetadataMachineReadableCodeObject) -> Bool {
    guard let payload = (code.descriptor as? CIQRCodeDescriptor)?.errorCorrectedPayload,
      let first = payload.first
    else { return false }
    return first >> 4 == 0b0011
  }

  func metadataOutput(
    _ output: AVCaptureMetadataOutput,
    didOutput metadataObjects: [AVMetadataObject],
    from connection: AVCaptureConnection
  ) {
    var seen = Set<String>()
    var texts: [String] = []
    // The code nearest the middle of the view first.
    let fromMiddle = { (o: AVMetadataObject) in hypot(o.bounds.midX - 0.5, o.bounds.midY - 0.5) }
    for object in metadataObjects.sorted(by: { fromMiddle($0) < fromMiddle($1) }) {
      guard let code = object as? AVMetadataMachineReadableCodeObject,
        code.type == .qr,
        let raw = code.stringValue,
        !raw.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
        !isPart(code)
      else { continue }
      if seen.insert(raw).inserted {
        texts.append(raw)
      }
    }
    guard !texts.isEmpty else { return }
    let now = CACurrentMediaTime()
    if texts == lastTexts && now - lastSentAt < 0.4 {
      return
    }
    lastTexts = texts
    lastSentAt = now
    DispatchQueue.main.async { [weak self] in
      guard let self, self.session != nil else { return }
      self.onCodes(texts)
    }
  }
}

extension DevicePlugin {
  private func liveScanner() -> NativeScanner {
    if let existing = scanner { return existing }
    let created = NativeScanner(
      onCodes: { [weak self] texts in
        try? self?.trigger("scanned", data: ScannedEvent(texts: texts))
      },
      onLost: { [weak self] in self?.trigger("scannerLost", data: JSObject()) })
    scanner = created
    return created
  }

  @objc public func scannerStart(_ invoke: Invoke) {
    DispatchQueue.main.async { [weak self] in
      guard let self else { return invoke.resolve(["kind": "unavailable"]) }
      self.liveScanner().start(below: self.hostWebView) { result in
        invoke.resolve(result)
      }
    }
  }

  @objc public func scannerStop(_ invoke: Invoke) {
    DispatchQueue.main.async { [weak self] in
      guard let scanner = self?.scanner else {
        invoke.resolve([:])
        return
      }
      scanner.stop { invoke.resolve([:]) }
    }
  }

  @objc public func scannerTorch(_ invoke: Invoke) throws {
    let args = try invoke.parseArgs(TorchArgs.self)
    DispatchQueue.main.async { [weak self] in
      guard let scanner = self?.scanner else {
        invoke.resolve(["on": false])
        return
      }
      scanner.setTorch(args.on) { actual in
        invoke.resolve(["on": actual])
      }
    }
  }
}
