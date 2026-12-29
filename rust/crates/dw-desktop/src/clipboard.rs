//! A secret (recovery words, a key) on the clipboard, kept out of the
//! places that keep or share what is copied (#2225), and taken off it on
//! request while it is still there.
//!
//! - Windows: `CF_UNICODETEXT` with the registered formats
//!   `ExcludeClipboardContentFromMonitorProcessing`,
//!   `CanIncludeInClipboardHistory` = 0 and `CanUploadToCloudClipboard` = 0:
//!   no Win+V history, no cloud clipboard, no monitoring apps.
//! - macOS: this Mac only (`NSPasteboard.ContentsOptions.currentHostOnly`:
//!   no Universal Clipboard), marked `org.nspasteboard.ConcealedType` and
//!   `org.nspasteboard.TransientType` for clipboard managers
//!   (`src/device/Pasteboard.swift`).
//! - Elsewhere `Unsupported`: X11 and Wayland have no standard concealed
//!   type, and the caller writes plain text.
//!
//! Whether the clipboard still holds the secret is read from the OS's
//! clipboard change counter (`GetClipboardSequenceNumber`,
//! `NSPasteboard.changeCount`), not from its contents: nothing keeps the
//! words, and nothing reads what another app copied since. UNVERIFIED: not
//! run on Windows or macOS yet.

use std::sync::Mutex;

use crate::DesktopError;

/// The OS clipboard as [`SecretClipboard`] uses it.
pub trait Board {
    /// Puts `text` on the clipboard, kept out of history and other
    /// devices; returns the change count that names this write.
    fn write_secret(&self, text: &str) -> Result<u64, DesktopError>;
    /// Empties the clipboard when its change count is still `count`;
    /// whether it did.
    fn clear_if_unchanged(&self, count: u64) -> Result<bool, DesktopError>;
}

/// The last secret this process copied, by the change count of its write.
pub struct SecretClipboard<B> {
    board: B,
    held: Mutex<Option<u64>>,
}

impl<B: Board> SecretClipboard<B> {
    pub const fn new(board: B) -> Self {
        Self {
            board,
            held: Mutex::new(None),
        }
    }

    fn held(&self) -> std::sync::MutexGuard<'_, Option<u64>> {
        self.held.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Copies `text` as a secret. A failed write forgets the last one: the
    /// clipboard may hold anything now.
    pub fn copy(&self, text: &str) -> Result<(), DesktopError> {
        let mut held = self.held();
        *held = None;
        *held = Some(self.board.write_secret(text)?);
        Ok(())
    }

    /// Empties the clipboard if it still holds the last secret copied, and
    /// forgets it either way; whether it emptied it.
    pub fn clear(&self) -> Result<bool, DesktopError> {
        let mut held = self.held();
        match held.take() {
            Some(count) => self.board.clear_if_unchanged(count),
            None => Ok(false),
        }
    }
}

/// The OS clipboard.
pub struct System;

/// The secrets this process copies to the OS clipboard.
pub static SECRETS: SecretClipboard<System> = SecretClipboard::new(System);

#[cfg(not(any(windows, target_os = "macos")))]
impl Board for System {
    fn write_secret(&self, _text: &str) -> Result<u64, DesktopError> {
        Err(DesktopError::Unsupported("a concealed clipboard".into()))
    }

    fn clear_if_unchanged(&self, _count: u64) -> Result<bool, DesktopError> {
        Ok(false)
    }
}

#[cfg(target_os = "macos")]
impl Board for System {
    fn write_secret(&self, text: &str) -> Result<u64, DesktopError> {
        unsafe extern "C" {
            fn dash_pasteboard_write_secret(text: *const u8, length: usize) -> i64;
        }
        // SAFETY: `text` is valid for `text.len()` bytes during the call,
        // which copies them.
        let count = unsafe { dash_pasteboard_write_secret(text.as_ptr(), text.len()) };
        u64::try_from(count)
            .map_err(|_| DesktopError::OsError("the pasteboard refused the text".into()))
    }

    fn clear_if_unchanged(&self, count: u64) -> Result<bool, DesktopError> {
        unsafe extern "C" {
            fn dash_pasteboard_clear_if_unchanged(count: i64) -> bool;
        }
        let Ok(count) = i64::try_from(count) else {
            return Ok(false);
        };
        // SAFETY: no pointers.
        Ok(unsafe { dash_pasteboard_clear_if_unchanged(count) })
    }
}

/// `text` as `CF_UNICODETEXT` holds it: UTF-16, NUL-terminated.
#[cfg_attr(not(windows), allow(dead_code))]
fn utf16_with_nul(text: &str) -> zeroize::Zeroizing<Vec<u16>> {
    zeroize::Zeroizing::new(text.encode_utf16().chain(Some(0)).collect())
}

/// The registered formats a secret's write carries, each with a DWORD 0
/// (Windows' "Cloud Clipboard and Clipboard History Formats").
#[cfg_attr(not(windows), allow(dead_code))]
const WINDOWS_EXCLUSIONS: [&str; 3] = [
    "ExcludeClipboardContentFromMonitorProcessing",
    "CanIncludeInClipboardHistory",
    "CanUploadToCloudClipboard",
];

#[cfg(windows)]
mod windows {
    use std::time::Duration;

    use windows_sys::Win32::Foundation::GlobalFree;
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, GetClipboardSequenceNumber, OpenClipboard,
        RegisterClipboardFormatW, SetClipboardData,
    };
    use windows_sys::Win32::System::Memory::{
        GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock,
    };
    use windows_sys::Win32::System::Ole::CF_UNICODETEXT;

    use super::{Board, System, WINDOWS_EXCLUSIONS, utf16_with_nul};
    use crate::DesktopError;

    /// The clipboard, opened for this thread and closed on drop. Another
    /// app may hold it a moment: a few tries, 10 ms apart.
    struct Open;

    impl Open {
        fn new() -> Result<Self, DesktopError> {
            for _ in 0..10 {
                // SAFETY: a null owner is allowed.
                if unsafe { OpenClipboard(std::ptr::null_mut()) } != 0 {
                    return Ok(Open);
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(DesktopError::OsError(format!(
                "could not open the clipboard: {}",
                std::io::Error::last_os_error()
            )))
        }
    }

    impl Drop for Open {
        fn drop(&mut self) {
            // SAFETY: balances the successful OpenClipboard.
            unsafe { CloseClipboard() };
        }
    }

    /// Hands `bytes` to the clipboard as `format`; the clipboard owns the
    /// memory once this succeeds.
    fn set(format: u32, bytes: &[u8]) -> Result<(), DesktopError> {
        let failed = |what: &str| {
            DesktopError::OsError(format!("{what}: {}", std::io::Error::last_os_error()))
        };
        // SAFETY: the allocation is checked, written within its size while
        // locked, and freed unless SetClipboardData took it.
        unsafe {
            let memory = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1));
            if memory.is_null() {
                return Err(failed("GlobalAlloc"));
            }
            let target = GlobalLock(memory) as *mut u8;
            if target.is_null() {
                GlobalFree(memory);
                return Err(failed("GlobalLock"));
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), target, bytes.len());
            GlobalUnlock(memory);
            if SetClipboardData(format, memory).is_null() {
                GlobalFree(memory);
                return Err(failed("SetClipboardData"));
            }
        }
        Ok(())
    }

    impl Board for System {
        fn write_secret(&self, text: &str) -> Result<u64, DesktopError> {
            let wide = utf16_with_nul(text);
            // SAFETY: plain reinterpretation of initialized u16s as bytes.
            let bytes =
                unsafe { std::slice::from_raw_parts(wide.as_ptr().cast::<u8>(), wide.len() * 2) };
            let open = Open::new()?;
            // SAFETY: the clipboard is open on this thread.
            if unsafe { EmptyClipboard() } == 0 {
                return Err(DesktopError::OsError(format!(
                    "could not empty the clipboard: {}",
                    std::io::Error::last_os_error()
                )));
            }
            set(u32::from(CF_UNICODETEXT), bytes)?;
            for name in WINDOWS_EXCLUSIONS {
                let wide: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
                // SAFETY: a NUL-terminated name that outlives the call.
                let format = unsafe { RegisterClipboardFormatW(wide.as_ptr()) };
                if format == 0 {
                    // The text without the marks would land in history:
                    // take it back off.
                    // SAFETY: the clipboard is still open on this thread.
                    unsafe { EmptyClipboard() };
                    return Err(DesktopError::OsError(format!(
                        "could not register {name}: {}",
                        std::io::Error::last_os_error()
                    )));
                }
                if let Err(e) = set(format, &0u32.to_ne_bytes()) {
                    // SAFETY: as above.
                    unsafe { EmptyClipboard() };
                    return Err(e);
                }
            }
            drop(open);
            // SAFETY: no arguments.
            Ok(u64::from(unsafe { GetClipboardSequenceNumber() }))
        }

        fn clear_if_unchanged(&self, count: u64) -> Result<bool, DesktopError> {
            // Read and emptied while open: no other app writes between.
            let _open = Open::new()?;
            // SAFETY: no arguments.
            if u64::from(unsafe { GetClipboardSequenceNumber() }) != count {
                return Ok(false);
            }
            // SAFETY: the clipboard is open on this thread.
            Ok(unsafe { EmptyClipboard() } != 0)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    /// A clipboard with a change count; `None` text: emptied.
    #[derive(Default)]
    struct Fake {
        state: Mutex<(u64, Option<String>)>,
        refuse: Mutex<bool>,
    }

    impl Fake {
        fn other_app_copies(&self, text: &str) {
            let mut state = self.state.lock().unwrap();
            state.0 += 1;
            state.1 = Some(text.into());
        }

        fn text(&self) -> Option<String> {
            self.state.lock().unwrap().1.clone()
        }
    }

    impl Board for &Fake {
        fn write_secret(&self, text: &str) -> Result<u64, DesktopError> {
            if *self.refuse.lock().unwrap() {
                return Err(DesktopError::OsError("refused".into()));
            }
            self.other_app_copies(text);
            Ok(self.state.lock().unwrap().0)
        }

        fn clear_if_unchanged(&self, count: u64) -> Result<bool, DesktopError> {
            let mut state = self.state.lock().unwrap();
            if state.0 != count {
                return Ok(false);
            }
            state.0 += 1;
            state.1 = None;
            Ok(true)
        }
    }

    #[test]
    fn clearing_empties_the_clipboard_only_while_it_holds_the_last_secret() {
        let board = Fake::default();
        let secrets = SecretClipboard::new(&board);
        assert!(!secrets.clear().unwrap(), "nothing copied yet");

        secrets.copy("abandon ability able").unwrap();
        assert!(secrets.clear().unwrap());
        assert_eq!(board.text(), None);
        assert!(!secrets.clear().unwrap(), "forgotten once cleared");

        secrets.copy("abandon ability able").unwrap();
        board.other_app_copies("a note");
        assert!(!secrets.clear().unwrap());
        assert_eq!(
            board.text().as_deref(),
            Some("a note"),
            "another app's copy stays"
        );

        secrets.copy("first").unwrap();
        secrets.copy("second").unwrap();
        assert!(secrets.clear().unwrap(), "the last copy is the one held");

        secrets.copy("words").unwrap();
        *board.refuse.lock().unwrap() = true;
        assert!(secrets.copy("other words").is_err());
        assert!(
            !secrets.clear().unwrap(),
            "a failed write forgets the last one"
        );
        assert_eq!(board.text().as_deref(), Some("words"));
    }

    #[test]
    fn windows_text_is_nul_terminated_utf16() {
        assert_eq!(
            &*utf16_with_nul("zoo ä"),
            &[0x7a, 0x6f, 0x6f, 0x20, 0xe4, 0]
        );
        assert_eq!(&*utf16_with_nul(""), &[0]);
        assert_eq!(
            WINDOWS_EXCLUSIONS,
            [
                "ExcludeClipboardContentFromMonitorProcessing",
                "CanIncludeInClipboardHistory",
                "CanUploadToCloudClipboard",
            ]
        );
    }

    /// Opt-in (`DW_REAL_CLIPBOARD=1`, Windows or macOS): writes the real
    /// clipboard, so it never runs by default.
    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn the_real_clipboard_gives_back_only_a_secret_it_still_holds() {
        if std::env::var_os("DW_REAL_CLIPBOARD").is_none() {
            return;
        }
        let secrets = SecretClipboard::new(System);
        secrets.copy("dw-desktop clipboard test").unwrap();
        assert!(secrets.clear().unwrap());
        secrets.copy("dw-desktop clipboard test").unwrap();
        let other = SecretClipboard::new(System);
        other.copy("another copy").unwrap();
        assert!(!secrets.clear().unwrap(), "a later copy stays");
        assert!(other.clear().unwrap());
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    #[test]
    fn elsewhere_the_caller_writes_plain_text() {
        let secrets = SecretClipboard::new(System);
        assert!(matches!(
            secrets.copy("words"),
            Err(DesktopError::Unsupported(_))
        ));
        assert!(!secrets.clear().unwrap());
    }
}
