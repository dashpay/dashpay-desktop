//! What the iOS shell adds (docs/mobile.md, iOS).
//!
//! [`forward_stdio`]: the app's stdout and stderr (`DW_LOG`, startup lines)
//! go to the unified log, as tao sends them to logcat on Android. iOS
//! otherwise drops them unless a debugger is attached.
//!
//! [`install`], the main web view's settings that Tauri's config lacks (the
//! back swipe and, on iOS 17+, the keyboard are tauri-plugin-dw-device's
//! `DevicePlugin.swift`):
//! - Before iOS 17 the web view ends at the keyboard's top edge, as on
//!   Android (`interactive-widget=resizes-content` in index.html). Left under
//!   the keyboard, WebKit scrolls the whole document to show the field: the
//!   top bar leaves the screen and a pinned action goes under the keyboard.
//! - Behind the page is the launch screen's colour (`LaunchBackground` in
//!   `gen/apple/Assets.xcassets`, the renderer's canvas in light and dark),
//!   not the white or black wry picks, so nothing flashes before it paints.

use std::ffi::{CString, c_void};
use std::io::{BufRead as _, BufReader};
use std::os::fd::AsRawFd as _;
use std::ptr;
use std::sync::atomic::{AtomicPtr, Ordering};

use objc2::encode::{Encode, Encoding};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol};
use objc2::{AnyThread as _, class, define_class, msg_send, sel};
use tauri::{AppHandle, Manager, Runtime, Wry};

use crate::state::AppState;

/// Closes the wallet data, within the quit's limit, then ends the process:
/// tao ignores an exit request on iOS and never sends `RunEvent::Exit`. The
/// process ends too when the close panics or its thread does not start.
pub fn end<R: Runtime>(app: &AppHandle<R>, code: i32) {
    struct Ends(i32);
    impl Drop for Ends {
        fn drop(&mut self) {
            if std::thread::panicking() {
                let line = "closing the wallet data panicked; ending the app";
                tracing::error!("{line}");
                log_now(line);
                std::process::exit(1);
            }
            std::process::exit(self.0);
        }
    }
    let app = app.clone();
    let close = move || {
        let _ends = Ends(code);
        if let Some(state) = app.try_state::<AppState>()
            && let Err(e) = tauri::async_runtime::block_on(Box::pin(state.shutdown_engine()))
        {
            tracing::error!(error = %e, "the wallet data did not close before the app ended");
        }
    };
    if let Err(e) = std::thread::Builder::new()
        .name("dw-quit".into())
        .spawn(close)
    {
        let line = format!("no thread to close the wallet data; ending the app: {e}");
        tracing::error!("{line}");
        log_now(&line);
        std::process::exit(1);
    }
}

/// Sends every line written to stdout or stderr to the unified log
/// (`syslog`, which, unlike `NSLog`, never writes back to stderr), from a
/// thread that reads them through a pipe. Call first, before anything prints.
/// Under a debugger (stderr is a terminal) the output stays where it is.
/// A line printed just before the process ends may not reach the log: see
/// [`log_now`].
pub fn forward_stdio() {
    // SAFETY: isatty only inspects the descriptor.
    if unsafe { libc::isatty(libc::STDERR_FILENO) } == 1 {
        return;
    }
    let Ok((reader, writer)) = std::io::pipe() else {
        return;
    };
    // The reader first: with fd 1 and 2 on a pipe nobody reads, a print
    // would block, or end the app with SIGPIPE.
    let spawned = std::thread::Builder::new()
        .name("stdio-to-log".into())
        .spawn(move || {
            for line in BufReader::new(reader).split(b'\n').map_while(Result::ok) {
                log_bytes(line);
            }
        });
    if spawned.is_err() {
        return;
    }
    super::stdio::redirect(
        writer.as_raw_fd(),
        &[libc::STDOUT_FILENO, libc::STDERR_FILENO],
    );
}

/// Logs `line` at once, for a message printed just before the process ends.
pub fn log_now(line: &str) {
    log_bytes(line.as_bytes().to_vec());
}

fn log_bytes(line: Vec<u8>) {
    let Ok(line) = CString::new(line) else {
        return;
    };
    // SAFETY: a "%s" format with one NUL-terminated string argument.
    unsafe { libc::syslog(libc::LOG_NOTICE, c"%s".as_ptr(), line.as_ptr()) };
}

/// The main WKWebView, for the keyboard observer; used on the main thread only.
static WEB_VIEW: AtomicPtr<AnyObject> = AtomicPtr::new(ptr::null_mut());

pub fn install(app: &AppHandle<Wry>) {
    keep_data_out_of_backups(app);
    let Some(window) = app.get_webview_window("main") else {
        eprintln!("dashpay: web view settings: no main window");
        return;
    };
    if let Err(e) = window.with_webview(|webview| unsafe { configure(webview.inner()) }) {
        eprintln!("dashpay: web view settings: {e}");
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
#[allow(dead_code)] // Objective-C fills it; only `y` is read here.
struct CGPoint {
    x: f64,
    y: f64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct CGSize {
    width: f64,
    height: f64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct CGRect {
    origin: CGPoint,
    size: CGSize,
}

// SAFETY: the layouts of CoreGraphics' structs on 64-bit targets.
unsafe impl Encode for CGPoint {
    const ENCODING: Encoding = Encoding::Struct("CGPoint", &[f64::ENCODING, f64::ENCODING]);
}
unsafe impl Encode for CGSize {
    const ENCODING: Encoding = Encoding::Struct("CGSize", &[f64::ENCODING, f64::ENCODING]);
}
unsafe impl Encode for CGRect {
    const ENCODING: Encoding = Encoding::Struct("CGRect", &[CGPoint::ENCODING, CGSize::ENCODING]);
}

/// How far above the bottom edge (points) a keyboard may end and still be
/// docked.
const DOCKED_GAP: f64 = 60.0;

/// An NSString, autoreleased.
unsafe fn ns_string(s: &std::ffi::CStr) -> *mut AnyObject {
    unsafe { msg_send![class!(NSString), stringWithUTF8String: s.as_ptr()] }
}

#[link(name = "Foundation", kind = "framework")]
unsafe extern "C" {
    static NSURLIsExcludedFromBackupKey: *mut AnyObject;
}

/// The data root (every network's vault, databases, Shielded notes and PIN index) stays out of
/// iCloud and computer backups: a restored or new phone takes the recovery phrase, not a copy of
/// the wallet (docs/design/MOBILE-UNLOCK.md, backups). The flag is on the directory, so whatever
/// is written inside it later is excluded with it; it is set again at every start, in case the
/// directory was made anew.
fn keep_data_out_of_backups(app: &AppHandle<Wry>) {
    let Ok(root) = app.path().app_data_dir() else {
        eprintln!("dashpay: data root unknown; not excluded from backups");
        return;
    };
    match exclude_from_backup(&root).and_then(|()| excluded_from_backup(&root)) {
        Ok(true) => eprintln!("dashpay: data root excluded from backups"),
        Ok(false) => eprintln!("dashpay: data root still in backups"),
        Err(e) => eprintln!("dashpay: data root not excluded from backups: {e}"),
    }
}

/// Whether `path` reads back as excluded from backups (`NSURLIsExcludedFromBackupKey`).
fn excluded_from_backup(path: &std::path::Path) -> std::io::Result<bool> {
    use std::os::unix::ffi::OsStrExt as _;
    let path = CString::new(path.as_os_str().as_bytes()).map_err(std::io::Error::other)?;
    objc2::rc::autoreleasepool(|_| {
        // SAFETY: NSURL class and instance methods with a NUL-terminated path; the autoreleased
        // objects live until the pool drains; `value` and `error` are out-pointers.
        unsafe {
            let path = ns_string(&path);
            if path.is_null() {
                return Err(std::io::Error::other("the path is not UTF-8"));
            }
            let url: *mut AnyObject = msg_send![class!(NSURL), fileURLWithPath: path];
            if url.is_null() {
                return Err(std::io::Error::other("no file URL"));
            }
            let mut value: *mut AnyObject = ptr::null_mut();
            let mut error: *mut AnyObject = ptr::null_mut();
            let read: bool = msg_send![
                url,
                getResourceValue: &mut value as *mut *mut AnyObject,
                forKey: NSURLIsExcludedFromBackupKey,
                error: &mut error as *mut *mut AnyObject
            ];
            if !read {
                return Err(std::io::Error::other("the backup flag could not be read"));
            }
            Ok(match value.as_ref() {
                Some(value) => msg_send![value, boolValue],
                None => false,
            })
        }
    })
}

/// Keeps `path` out of iCloud and computer backups
/// (`NSURLIsExcludedFromBackupKey`), from any thread.
pub(crate) fn exclude_from_backup(path: &std::path::Path) -> std::io::Result<()> {
    use std::os::unix::ffi::OsStrExt as _;
    let path = CString::new(path.as_os_str().as_bytes()).map_err(std::io::Error::other)?;
    objc2::rc::autoreleasepool(|_| {
        // SAFETY: NSURL and NSNumber class methods with a NUL-terminated path; the
        // autoreleased objects live until the pool drains; `error` is an out-pointer.
        unsafe {
            let path = ns_string(&path);
            if path.is_null() {
                return Err(std::io::Error::other("the path is not UTF-8"));
            }
            let url: *mut AnyObject = msg_send![class!(NSURL), fileURLWithPath: path];
            if url.is_null() {
                return Err(std::io::Error::other("no file URL"));
            }
            let yes: *mut AnyObject = msg_send![class!(NSNumber), numberWithBool: true];
            let mut error: *mut AnyObject = ptr::null_mut();
            let excluded: bool = msg_send![
                url,
                setResourceValue: yes,
                forKey: NSURLIsExcludedFromBackupKey,
                error: &mut error as *mut *mut AnyObject
            ];
            if excluded {
                return Ok(());
            }
            let text: *mut AnyObject = match error.as_ref() {
                Some(error) => msg_send![error, localizedDescription],
                None => ptr::null_mut(),
            };
            let text: *const std::ffi::c_char = match text.as_ref() {
                Some(text) => msg_send![text, UTF8String],
                None => ptr::null(),
            };
            let text = match text.is_null() {
                true => "unknown error".into(),
                false => std::ffi::CStr::from_ptr(text).to_string_lossy(),
            };
            Err(std::io::Error::other(format!(
                "not excluded from backup: {text}"
            )))
        }
    })
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements, and Shell has no Drop.
    #[unsafe(super(NSObject))]
    #[name = "DWShell"]
    struct Shell;

    impl Shell {
        /// UIKeyboardWillChangeFrameNotification: the web view's bottom edge
        /// follows a docked keyboard's top edge (the parent's bottom when it
        /// hides, floats or is split on an iPad).
        #[unsafe(method(keyboardWillChangeFrame:))]
        fn keyboard_will_change_frame(&self, note: &AnyObject) {
            // SAFETY: the notification's userInfo holds an NSValue of a CGRect in
            // screen coordinates; everything runs on the main thread.
            unsafe {
                let Some(webview) = WEB_VIEW.load(Ordering::Relaxed).as_ref() else {
                    return;
                };
                // iOS 17+: the keyboard layout guide places it (tauri-plugin-dw-device).
                let autoresized: bool = msg_send![webview, translatesAutoresizingMaskIntoConstraints];
                if !autoresized {
                    return;
                }
                let host: *mut AnyObject = msg_send![webview, superview];
                let Some(host) = host.as_ref() else { return };
                let info: *mut AnyObject = msg_send![note, userInfo];
                let value: *mut AnyObject =
                    msg_send![info, objectForKey: ns_string(c"UIKeyboardFrameEndUserInfoKey")];
                let Some(value) = value.as_ref() else { return };
                let end: CGRect = msg_send![value, CGRectValue];
                // The frame is in screen coordinates; a window in Split View or Stage
                // Manager does not start at the screen's origin.
                let window: *mut AnyObject = msg_send![host, window];
                let Some(window) = window.as_ref() else { return };
                let screen: *mut AnyObject = msg_send![window, screen];
                let Some(screen) = screen.as_ref() else { return };
                let space: *mut AnyObject = msg_send![screen, coordinateSpace];
                let end: CGRect = msg_send![host, convertRect: end, fromCoordinateSpace: space];
                let bounds: CGRect = msg_send![host, bounds];
                let bottom = bounds.origin.y + bounds.size.height;
                // Only a keyboard at the bottom edge covers the page. iOS floats the
                // accessory bar of a hardware keyboard a little above it; an iPad's
                // floating keyboard sits far higher.
                let docked = end.origin.y + end.size.height >= bottom - DOCKED_GAP;
                let covered = if docked {
                    (bottom - end.origin.y).clamp(0.0, bounds.size.height)
                } else {
                    0.0
                };
                let frame = CGRect {
                    origin: bounds.origin,
                    size: CGSize { width: bounds.size.width, height: bounds.size.height - covered },
                };
                let () = msg_send![webview, setFrame: frame];
            }
        }
    }

    unsafe impl NSObjectProtocol for Shell {}
);

/// `webview` is the WKWebView, on the main thread.
unsafe fn configure(webview: *mut c_void) {
    let webview = webview.cast::<AnyObject>();
    let Some(view) = (unsafe { webview.as_ref() }) else {
        return;
    };
    unsafe {
        let parent: *mut AnyObject = msg_send![view, superview];
        let host = parent.as_ref().unwrap_or(view);
        let shell: Retained<Shell> = msg_send![Shell::alloc(), init];
        // Kept for as long as the app runs, like the observer that reads it.
        let _: *mut AnyObject = msg_send![view, retain];
        WEB_VIEW.store(webview, Ordering::Relaxed);
        let center: *mut AnyObject = msg_send![class!(NSNotificationCenter), defaultCenter];
        let () = msg_send![
            center,
            addObserver: &*shell,
            selector: sel!(keyboardWillChangeFrame:),
            name: ns_string(c"UIKeyboardWillChangeFrameNotification"),
            object: ptr::null_mut::<AnyObject>()
        ];
        // The notification center does not keep its observer: this one lives
        // as long as the app.
        std::mem::forget(shell);

        let color: *mut AnyObject =
            msg_send![class!(UIColor), colorNamed: ns_string(c"LaunchBackground")];
        if !color.is_null() {
            let () = msg_send![view, setBackgroundColor: color];
            let () = msg_send![host, setBackgroundColor: color];
        }
    }
}
