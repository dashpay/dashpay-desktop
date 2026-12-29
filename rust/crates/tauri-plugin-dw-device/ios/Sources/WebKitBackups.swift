import Foundation

/// The web view's website data (`Library/WebKit`: local storage, caches) stays out of iCloud and
/// computer backups, as the data root does (dw-app shell/ios.rs): the flag on the folder covers what
/// WebKit writes inside it later. The folder is made if WebKit has not made it yet, and the flag is
/// set again at every start and return, in case it was made anew (website data cleared).
enum WebKitBackups {
  static func exclude() {
    guard let library = FileManager.default.urls(for: .libraryDirectory, in: .userDomainMask).first
    else { return }
    var folder = library.appendingPathComponent("WebKit", isDirectory: true)
    do {
      try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
      var values = URLResourceValues()
      values.isExcludedFromBackup = true
      try folder.setResourceValues(values)
    } catch {
      NSLog("dw-device: website data not excluded from backups: %@", "\(error)")
    }
  }
}
