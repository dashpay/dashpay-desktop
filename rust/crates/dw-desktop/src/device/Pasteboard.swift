import AppKit

private let concealed = NSPasteboard.PasteboardType("org.nspasteboard.ConcealedType")
private let transient = NSPasteboard.PasteboardType("org.nspasteboard.TransientType")

/// Puts the `length` UTF-8 bytes at `text` on the general pasteboard for this Mac only (no Universal
/// Clipboard), marked concealed and transient for clipboard managers (nspasteboard.org). Returns the
/// pasteboard's change count after the write, or -1 when it failed.
@_cdecl("dash_pasteboard_write_secret")
public func pasteboardWriteSecret(_ text: UnsafePointer<UInt8>, _ length: Int) -> Int64 {
    autoreleasepool {
        guard let string = String(bytes: UnsafeBufferPointer(start: text, count: length), encoding: .utf8) else { return -1 }
        let board = NSPasteboard.general
        _ = board.prepareForNewContents(with: .currentHostOnly)
        let item = NSPasteboardItem()
        guard item.setString(string, forType: .string),
              item.setData(Data(), forType: concealed),
              item.setData(Data(), forType: transient),
              board.writeObjects([item])
        else {
            _ = board.clearContents()
            return -1
        }
        return Int64(board.changeCount)
    }
}

/// Empties the general pasteboard when its change count is still `count`: nothing was copied since.
@_cdecl("dash_pasteboard_clear_if_unchanged")
public func pasteboardClearIfUnchanged(_ count: Int64) -> Bool {
    autoreleasepool {
        let board = NSPasteboard.general
        guard Int64(board.changeCount) == count else { return false }
        _ = board.clearContents()
        return true
    }
}
