// Drives a running macOS app through the Accessibility API, for the installed-app QA pass on a
// GitHub macOS runner (never on a developer's Mac). WKWebView has no WebDriver, but its content is
// in the accessibility tree: elements are found by their visible text or label. Each of an
// element's texts is matched alone (a tab reads "Wallets | 0" joined).
//
//   ax trusted
//   ax dump PID FILE                         the window tree; phrase-like text is redacted
//   ax wait PID REGEX [SECONDS]              an element whose text matches
//   ax gone PID REGEX [SECONDS]              no element matches any more
//   ax press PID REGEX [SECONDS] [ROLE]      AXPress the first enabled match (buttons first)
//   ax chosen PID REGEX [SECONDS]            a radio button that matches and is the only one chosen of those shown
//   ax set PID FIELD TEXT                    FIELD: secure:N, textarea:N, field:N or field:REGEX
//   ax texts PID REGEX                       static texts that match, one per line, in tree order
//   ax buttons PID REGEX [enabled]           button titles that match, with `enabled` only those that can be pressed
//   ax value PID REGEX                       the value of the first popup button or field that matches
//   ax select PID POPUP_REGEX ITEM_REGEX     choose a menu item of a popup button (an HTML select)
//   ax key PID CODE [MODS] [hid]             one key press posted to the app; MODS: cmd, shift, cmd+shift, -
//   ax type PID TEXT [hid]                   key events for TEXT, to the app's focused field
//                                            (hid: typed through the system, for the frontmost window)
//   ax pick PID REGEX [SECONDS]              select the list row that shows REGEX (a file in a panel)
//   ax menu PID MENU_REGEX ITEM_REGEX        AXPress an item of the app's menu bar
//   ax show PID REGEX [SECONDS]              scroll the first match into view; prints its text
//   ax role PID ROLE [SECONDS] [gone]        an element of that role (AXSheet), or none any more
//   ax qr TEXT PNG                           write a QR code of TEXT as a PNG (Core Image)
//   ax syswindows                            on-screen windows of other processes (system prompts)
//   ax frame PID REGEX                       the screen centre "x y" of the first match
//   ax click X Y                             a left click at a screen point
//   ax move PID X Y                          move the app's first window
//   ax ocr PNG REGEX                         screen centre "x y" of text read in a full-screen capture
//   ax probe PID                             what the app exposes: window count, focused window, menu bar
import AppKit
import CoreImage
import Vision
import ApplicationServices
import Foundation

func attr(_ e: AXUIElement, _ name: String) -> AnyObject? {
    var v: AnyObject?
    return AXUIElementCopyAttributeValue(e, name as CFString, &v) == .success ? v : nil
}
func str(_ e: AXUIElement, _ name: String) -> String {
    if let s = attr(e, name) as? String { return s }
    if let n = attr(e, name) as? NSNumber { return n.stringValue }
    return ""
}
func role(_ e: AXUIElement) -> String { str(e, kAXRoleAttribute) }
func subrole(_ e: AXUIElement) -> String { str(e, kAXSubroleAttribute) }
func label(_ e: AXUIElement) -> String {
    [kAXTitleAttribute, kAXDescriptionAttribute, kAXValueAttribute, kAXHelpAttribute, kAXPlaceholderValueAttribute]
        .map { str(e, $0) }.filter { !$0.isEmpty }.joined(separator: " | ")
}
/// Whether any one of the element's texts matches, or all of them joined.
func hit(_ r: NSRegularExpression, _ e: AXUIElement) -> Bool {
    let parts = [kAXTitleAttribute, kAXDescriptionAttribute, kAXValueAttribute, kAXHelpAttribute, kAXPlaceholderValueAttribute].map { str(e, $0) }
    return parts.contains { !$0.isEmpty && matches(r, $0) } || matches(r, label(e))
}
/// A single lowercase word, or several in a row: could be (part of) a recovery phrase.
func phraseLike(_ l: String) -> Bool {
    l.split(separator: "|").contains { part in
        let p = part.trimmingCharacters(in: .whitespaces)
        return p.range(of: "^[a-z]{3,8}$", options: .regularExpression) != nil
            || p.range(of: "^([0-9]+[.)]?\\s*)?[a-z]{3,8}(\\s+([0-9]+[.)]?\\s*)?[a-z]{3,8}){2,}$", options: .regularExpression) != nil
    }
}
func enabled(_ e: AXUIElement) -> Bool { (attr(e, kAXEnabledAttribute) as? Bool) ?? true }

func walk(_ e: AXUIElement, depth: Int = 0, _ visit: (AXUIElement, Int) -> Void) {
    visit(e, depth)
    guard depth < 80, let kids = attr(e, kAXChildrenAttribute) as? [AXUIElement] else { return }
    for k in kids { walk(k, depth: depth + 1, visit) }
}
func all(_ pid: pid_t) -> [AXUIElement] {
    let app = AXUIElementCreateApplication(pid)
    var out: [AXUIElement] = []
    for w in (attr(app, kAXWindowsAttribute) as? [AXUIElement]) ?? [] { walk(w) { e, _ in out.append(e) } }
    return out
}
func re(_ p: String) -> NSRegularExpression { try! NSRegularExpression(pattern: p, options: [.caseInsensitive]) }
func matches(_ r: NSRegularExpression, _ s: String) -> Bool { r.firstMatch(in: s, range: NSRange(s.startIndex..., in: s)) != nil }

func poll<T>(_ seconds: Double, _ probe: () -> T?) -> T? {
    let until = Date().addingTimeInterval(seconds)
    repeat {
        if let v = probe() { return v }
        usleep(250_000)
    } while Date() < until
    return nil
}

let pressable: Set<String> = ["AXButton", "AXCheckBox", "AXRadioButton", "AXLink", "AXMenuItem", "AXPopUpButton", "AXTab", "AXDisclosureTriangle"]

/// Key events go to the app's own queue, or with `hid` through the system as typed keys, which also
/// reach panels the system hosts for the app (the open panel).
var hid = false
func post(_ pid: pid_t, _ code: CGKeyCode, _ flags: CGEventFlags = [], unicode: UInt16? = nil) {
    let src = CGEventSource(stateID: .hidSystemState)
    for down in [true, false] {
        guard let ev = CGEvent(keyboardEventSource: src, virtualKey: code, keyDown: down) else { continue }
        ev.flags = flags
        if var c = unicode { ev.keyboardSetUnicodeString(stringLength: 1, unicodeString: &c) }
        if hid { ev.post(tap: .cghidEventTap) } else { ev.postToPid(pid) }
        usleep(hid ? 25_000 : 12_000)
    }
}
func typeText(_ pid: pid_t, _ text: String) {
    for ch in text.utf16 { post(pid, 0, unicode: ch) }
}
/// Select all and delete in the focused field.
func clearField(_ pid: pid_t) {
    post(pid, 0, .maskCommand)
    post(pid, 51)
}

func findField(_ pid: pid_t, _ spec: String) -> AXUIElement? {
    let parts = spec.split(separator: ":", maxSplits: 1).map(String.init)
    let kind = parts[0], arg = parts.count > 1 ? parts[1] : "0"
    let els = all(pid)
    let fields: [AXUIElement]
    switch kind {
    case "secure": fields = els.filter { subrole($0) == "AXSecureTextField" }
    case "textarea": fields = els.filter { role($0) == "AXTextArea" }
    default: fields = els.filter { (role($0) == "AXTextField" || role($0) == "AXComboBox") && subrole($0) != "AXSecureTextField" }
    }
    if let n = Int(arg) { return n < fields.count ? fields[n] : nil }
    let r = re(arg)
    return fields.first { matches(r, label($0)) }
}

let a = CommandLine.arguments
func die(_ m: String) -> Never { FileHandle.standardError.write("ax: \(m)\n".data(using: .utf8)!); exit(1) }
guard a.count >= 2 else { die("usage") }
if a[1] == "trusted" { print(AXIsProcessTrusted()); exit(AXIsProcessTrusted() ? 0 : 1) }
if a[1] == "click" {
    let point = CGPoint(x: Double(a[2])!, y: Double(a[3])!)
    for type: CGEventType in [.mouseMoved, .leftMouseDown, .leftMouseUp] {
        CGEvent(mouseEventSource: nil, mouseType: type, mouseCursorPosition: point, mouseButton: .left)?.post(tap: .cghidEventTap)
        usleep(120_000)
    }
    print("clicked \(Int(point.x)) \(Int(point.y))")
    exit(0)
}
if a[1] == "ocr" {
    let request = VNRecognizeTextRequest()
    request.recognitionLevel = .accurate
    do { try VNImageRequestHandler(url: URL(fileURLWithPath: a[2])).perform([request]) } catch { die("ocr: \(error)") }
    let screen = CGDisplayBounds(CGMainDisplayID()), r = re(a[3])
    for item in request.results ?? [] {
        guard let text = item.topCandidates(1).first?.string, matches(r, text) else { continue }
        let b = item.boundingBox
        print("\(Int(b.midX * screen.width)) \(Int((1 - b.midY) * screen.height))")
        exit(0)
    }
    die("no text /\(a[3])/ on screen")
}
if a[1] == "qr" {
    guard a.count >= 4, let f = CIFilter(name: "CIQRCodeGenerator") else { die("qr TEXT PNG") }
    f.setValue(a[2].data(using: .utf8), forKey: "inputMessage")
    f.setValue("M", forKey: "inputCorrectionLevel")
    guard let code = f.outputImage?.transformed(by: CGAffineTransform(scaleX: 12, y: 12)) else { die("no QR image") }
    let quiet = code.extent.insetBy(dx: -48, dy: -48)
    let white = CIImage(color: CIColor.white).cropped(to: quiet)
    let ctx = CIContext()
    guard let cg = ctx.createCGImage(code.composited(over: white), from: quiet),
          let png = NSBitmapImageRep(cgImage: cg).representation(using: .png, properties: [:]) else { die("could not render the QR code") }
    do { try png.write(to: URL(fileURLWithPath: a[3])) } catch { die("\(error)") }
    print("wrote \(a[3]) (\(cg.width)x\(cg.height))")
    exit(0)
}
if a[1] == "syswindows" {
    let me = a.count > 2 ? Int(a[2]) ?? -1 : -1
    for w in (CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]]) ?? [] {
        let owner = w[kCGWindowOwnerName as String] as? String ?? "?"
        let opid = w[kCGWindowOwnerPID as String] as? Int ?? 0
        let layer = w[kCGWindowLayer as String] as? Int ?? 0
        if opid == me || layer > 100 && owner == "Window Server" { continue }
        print("\(owner)\tpid \(opid)\tlayer \(layer)\t\(w[kCGWindowName as String] as? String ?? "")")
    }
    exit(0)
}
guard a.count >= 3, let pid = pid_t(a[2]) else { die("need a pid") }

switch a[1] {
case "dump":
    // A phrase screen is never dumped, whatever its markup.
    if all(pid).contains(where: { hit(re("^(Your recovery phrase|Verify your recovery phrase|Restore a wallet)$"), $0) }) {
        try! "a recovery phrase screen is open: not dumped\n".write(toFile: a[3], atomically: true, encoding: .utf8)
        print("not dumped")
        exit(0)
    }
    let app = AXUIElementCreateApplication(pid)
    var lines: [String] = []
    for w in (attr(app, kAXWindowsAttribute) as? [AXUIElement]) ?? [] {
        walk(w) { e, d in
            // Lowercase single words could be a recovery phrase: never written to a dump.
            var l = label(e).replacingOccurrences(of: "\n", with: " ")
            if phraseLike(l) || role(e) == "AXTextArea" || subrole(e) == "AXSecureTextField" { l = "<redacted>" }
            lines.append("\(String(repeating: " ", count: d))\(role(e))\(subrole(e).isEmpty ? "" : "/" + subrole(e))\(enabled(e) ? "" : " [disabled]") \(l.prefix(160))")
        }
    }
    try! lines.joined(separator: "\n").write(toFile: a[3], atomically: true, encoding: .utf8)
    print("\(lines.count) elements")
case "wait":
    let r = re(a[3]), secs = a.count > 4 ? Double(a[4])! : 60
    guard let found = poll(secs, { all(pid).first { hit(r, $0) } }) else { die("timed out waiting for /\(a[3])/") }
    print(label(found))
case "press":
    // ROLE@last picks the last match in tree order: a dialog's button rather than the sidebar's.
    let r = re(a[3]), secs = a.count > 4 ? Double(a[4])! : 60
    let spec = a.count > 5 ? a[5] : "", last = spec.hasSuffix("@last")
    let want: String? = { let w = last ? String(spec.dropLast(5)) : spec; return w.isEmpty ? nil : w }()
    let target = poll(secs) { () -> AXUIElement? in
        let els = all(pid).filter { hit(r, $0) }
        let ranked = els.filter { want == nil ? pressable.contains(role($0)) : role($0) == want } + (want == nil ? els.filter { !pressable.contains(role($0)) } : [])
        return last ? ranked.last { enabled($0) } : ranked.first { enabled($0) }
    }
    guard let el = target else { die("nothing enabled matches /\(a[3])/") }
    let err = AXUIElementPerformAction(el, kAXPressAction as CFString)
    print("pressed \(role(el)) \(label(el).prefix(80)) (\(err.rawValue))")
    if err != .success { die("AXPress failed: \(err.rawValue)") }
case "chosen":
    let r = re(a[3]), secs = a.count > 4 ? Double(a[4])! : 60
    guard let one = poll(secs, { () -> AXUIElement? in
        let on = all(pid).filter { role($0) == "AXRadioButton" && str($0, kAXValueAttribute) == "1" }
        return on.count == 1 && hit(r, on[0]) ? on[0] : nil
    }) else { die("not the only one chosen: /\(a[3])/") }
    print(label(one))
case "set":
    guard a.count >= 5 else { die("set PID FIELD TEXT") }
    guard let f = poll(60, { findField(pid, a[3]) }) else { die("no field \(a[3])") }
    AXUIElementSetAttributeValue(f, kAXFocusedAttribute as CFString, kCFBooleanTrue)
    usleep(200_000)
    let secure = subrole(f) == "AXSecureTextField"
    // Key events, as a user types: the page's own input handlers see them. A secure field reads
    // back as bullets of the same length.
    let want = a[4].count
    var how = "typed"
    for attempt in 0..<3 {
        AXUIElementSetAttributeValue(f, kAXFocusedAttribute as CFString, kCFBooleanTrue)
        usleep(200_000)
        clearField(pid)
        if attempt < 2 {
            typeText(pid, a[4])
        } else {
            // Last resort: set the value, then one key and its deletion so the page sees an input event.
            how = "set+key"
            AXUIElementSetAttributeValue(f, kAXValueAttribute as CFString, a[4] as CFString)
            typeText(pid, " ")
            post(pid, 51)
        }
        usleep(400_000)
        if str(f, kAXValueAttribute).count == want { break }
    }
    let held = str(f, kAXValueAttribute)
    print("set \(a[3]) (\(secure ? "secure" : role(f))): \(how), length \(held.count)/\(want)")
    if held.count != want { die("\(a[3]) holds \(held.count) characters, not \(want)") }
case "gone":
    let r = re(a[3]), secs = a.count > 4 ? Double(a[4])! : 60
    let cleared: Bool? = poll(secs) { () -> Bool? in
        let showing = all(pid).contains(where: { hit(r, $0) })
        return showing ? nil : true
    }
    guard cleared != nil else { die("still showing /\(a[3])/") }
    print("gone")
case "value":
    let r = re(a[3])
    guard let e = all(pid).first(where: { ["AXPopUpButton", "AXTextField", "AXComboBox"].contains(role($0)) && hit(r, $0) }) else { die("no control /\(a[3])/") }
    print(str(e, kAXValueAttribute))
case "select":
    let r = re(a[3]), item = re(a[4])
    guard let popup = poll(30, { all(pid).first { role($0) == "AXPopUpButton" && hit(r, $0) } }) else { die("no popup /\(a[3])/") }
    AXUIElementPerformAction(popup, kAXPressAction as CFString)
    usleep(600_000)
    // The open menu hangs off the popup button or the application.
    var menuItems: [AXUIElement] = []
    walk(popup) { e, _ in if role(e) == "AXMenuItem" { menuItems.append(e) } }
    if menuItems.isEmpty { walk(AXUIElementCreateApplication(pid)) { e, d in if role(e) == "AXMenuItem" && d < 6 { menuItems.append(e) } } }
    if let m = menuItems.first(where: { hit(item, $0) }) {
        AXUIElementPerformAction(m, kAXPressAction as CFString)
        usleep(600_000)
        print("menu item \(label(m)); popup now \(str(popup, kAXValueAttribute))")
    } else {
        // No AX menu: close it and type the item's first letters to the focused select.
        post(pid, 53)
        usleep(300_000)
        AXUIElementSetAttributeValue(popup, kAXFocusedAttribute as CFString, kCFBooleanTrue)
        typeText(pid, a.count > 5 ? a[5] : "")
        usleep(600_000)
        print("typed to the select (\(menuItems.count) menu items seen); popup now \(str(popup, kAXValueAttribute))")
    }
    if !hit(item, popup) { die("popup reads \(str(popup, kAXValueAttribute)), not /\(a[4])/") }
case "frame":
    let r = re(a[3])
    guard let e = all(pid).first(where: { hit(r, $0) }) else { die("no element /\(a[3])/") }
    var p = CGPoint.zero, z = CGSize.zero
    if let v = attr(e, kAXPositionAttribute) { AXValueGetValue(v as! AXValue, .cgPoint, &p) }
    if let v = attr(e, kAXSizeAttribute) { AXValueGetValue(v as! AXValue, .cgSize, &z) }
    print("\(Int(p.x + z.width / 2)) \(Int(p.y + z.height / 2))")
case "move":
    let app = AXUIElementCreateApplication(pid)
    guard let w = (attr(app, kAXWindowsAttribute) as? [AXUIElement])?.first else { die("no window") }
    var p = CGPoint(x: Double(a[3])!, y: Double(a[4])!)
    let err = AXUIElementSetAttributeValue(w, kAXPositionAttribute as CFString, AXValueCreate(.cgPoint, &p)!)
    print("moved the window to \(Int(p.x)) \(Int(p.y)) (\(err.rawValue))")
case "probe":
    let app = AXUIElementCreateApplication(pid)
    var v: AnyObject?
    let w = AXUIElementCopyAttributeValue(app, kAXWindowsAttribute as CFString, &v)
    print("windows: error \(w.rawValue), count \((v as? [AXUIElement])?.count ?? -1)")
    let f = AXUIElementCopyAttributeValue(app, kAXFocusedWindowAttribute as CFString, &v)
    print("focused window: error \(f.rawValue)")
    let m = AXUIElementCopyAttributeValue(app, kAXMenuBarAttribute as CFString, &v)
    print("menu bar: error \(m.rawValue)")
    let k = AXUIElementCopyAttributeValue(app, kAXChildrenAttribute as CFString, &v)
    print("children: error \(k.rawValue), \(((v as? [AXUIElement]) ?? []).map { role($0) })")
case "key":
    hid = a.count > 5 && a[5] == "hid"
    let mods = a.count > 4 && a[4] != "-" ? a[4].split(separator: "+") : []
    var flags: CGEventFlags = []
    if mods.contains("cmd") { flags.insert(.maskCommand) }
    if mods.contains("shift") { flags.insert(.maskShift) }
    post(pid, CGKeyCode(a[3])!, flags)
    print("key \(a[3])\(mods.isEmpty ? "" : " with " + a[4])")
case "type":
    hid = a.count > 4 && a[4] == "hid"
    typeText(pid, a[3])
    print("typed \(a[3].count) characters")
case "menu":
    let app = AXUIElementCreateApplication(pid)
    guard let bar = attr(app, kAXMenuBarAttribute) else { die("no menu bar") }
    let top = re(a[3]), want = re(a[4])
    guard let menu = ((attr(bar as! AXUIElement, kAXChildrenAttribute) as? [AXUIElement]) ?? []).first(where: { matches(top, str($0, kAXTitleAttribute)) }) else { die("no menu /\(a[3])/") }
    var items: [AXUIElement] = []
    walk(menu) { e, d in if d <= 3 && role(e) == "AXMenuItem" { items.append(e) } }
    guard let item = items.first(where: { matches(want, str($0, kAXTitleAttribute)) }) else { die("no item /\(a[4])/ in \(str(menu, kAXTitleAttribute)): \(items.map { str($0, kAXTitleAttribute) })") }
    let err = AXUIElementPerformAction(item, kAXPressAction as CFString)
    print("menu \(str(menu, kAXTitleAttribute)) ▸ \(str(item, kAXTitleAttribute)) (\(err.rawValue))")
    if err != .success { die("AXPress failed: \(err.rawValue)") }
case "show":
    let r = re(a[3]), secs = a.count > 4 ? Double(a[4])! : 60
    guard let e = poll(secs, { all(pid).first { hit(r, $0) } }) else { die("timed out waiting for /\(a[3])/") }
    AXUIElementPerformAction(e, "AXScrollToVisible" as CFString)
    usleep(400_000)
    print(label(e))
case "pick":
    let r = re(a[3]), secs = a.count > 4 ? Double(a[4])! : 30
    guard let e = poll(secs, { all(pid).first { hit(r, $0) } }) else { die("timed out waiting for /\(a[3])/") }
    var row: AXUIElement? = e
    while let x = row, role(x) != "AXRow" { row = attr(x, kAXParentAttribute).map { $0 as! AXUIElement } }
    guard let target = row else { die("/\(a[3])/ is not in a list row") }
    let err = AXUIElementSetAttributeValue(target, kAXSelectedAttribute as CFString, kCFBooleanTrue)
    usleep(400_000)
    print("selected the row of \(label(e).prefix(80)) (\(err.rawValue)); selected now \((attr(target, kAXSelectedAttribute) as? Bool) ?? false)")
    if err != .success { die("could not select the row: \(err.rawValue)") }
case "role":
    let want = a[3], secs = a.count > 4 ? Double(a[4])! : 60, gone = a.count > 5 && a[5] == "gone"
    var seen = ""
    let done: Bool? = poll(secs) { () -> Bool? in
        let e = all(pid).first { role($0) == want }
        if let e = e { seen = label(e) }
        return (e == nil) == gone ? true : nil
    }
    guard done != nil else { die(gone ? "still showing a \(want)" : "no \(want) within \(Int(secs)) s") }
    print(gone ? "no \(want)" : "\(want) \(seen)")
case "texts":
    let r = re(a[3])
    for e in all(pid) where role(e) == "AXStaticText" {
        let v = str(e, kAXValueAttribute)
        if matches(r, v) { print(v) }
    }
case "buttons":
    let r = re(a[3])
    for e in all(pid) where pressable.contains(role(e)) {
        if hit(r, e) && (a.count < 5 || a[4] != "enabled" || enabled(e)) { print(label(e)) }
    }
default:
    die("unknown command \(a[1])")
}
