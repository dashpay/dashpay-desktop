import Foundation
import MetricKit

/// The crashes iOS itself recorded (MetricKit), one line each. It hands them to the app at the next
/// start; they stay on the phone, in the app's own log.
final class CrashReports: NSObject, MXMetricManagerSubscriber {
  private static let frames = 40
  private let report: (String) -> Void

  init(_ report: @escaping (String) -> Void) {
    self.report = report
    super.init()
    MXMetricManager.shared.add(self)
  }

  func didReceive(_ payloads: [MXDiagnosticPayload]) {
    for payload in payloads {
      for crash in payload.crashDiagnostics ?? [] { report(Self.line(crash, before: payload.timeStampEnd)) }
    }
  }

  private static func line(_ crash: MXCrashDiagnostic, before: Date) -> String {
    let stack = trace(crash.callStackTree.jsonRepresentation()).joined(separator: " ")
    return "reason=crash before=\(ISO8601DateFormatter().string(from: before)) version=\(crash.applicationVersion) build=\(crash.metaData.applicationBuildVersion) "
      + "os=\(crash.metaData.osVersion) exception=\(crash.exceptionType?.stringValue ?? "-") "
      + "code=\(crash.exceptionCode?.stringValue ?? "-") signal=\(crash.signal?.stringValue ?? "-") "
      + "why=\(crash.terminationReason ?? "-") stack=\(stack)"
  }

  /// The crashed thread's frames as `binary+offset`, the innermost first.
  static func trace(_ json: Data) -> [String] {
    guard let tree = try? JSONSerialization.jsonObject(with: json) as? [String: Any],
      let stacks = tree["callStacks"] as? [[String: Any]],
      let stack = stacks.first(where: { $0["threadAttributed"] as? Bool == true }) ?? stacks.first
    else { return [] }
    var out: [String] = []
    var frame = (stack["callStackRootFrames"] as? [[String: Any]])?.first
    while let at = frame, out.count < frames {
      let offset = (at["offsetIntoBinaryTextSegment"] as? NSNumber)?.uint64Value ?? 0
      out.append("\(at["binaryName"] as? String ?? "?")+\(offset)")
      frame = (at["subFrames"] as? [[String: Any]])?.first
    }
    return out
  }
}
