//! The secure store (docs/design/MOBILE-UNLOCK.md): small secrets sealed by
//! a non-exportable hardware key that only the device's biometrics or screen
//! lock release, one system prompt per use.
//!
//! - Android (`android/src/main/java/SecureStore.kt`): an AES-256-GCM key in
//!   the Android Keystore (StrongBox when there is one, else the TEE; never a
//!   software key), usable for one operation per authentication (strong
//!   biometric or the screen lock), only while the device is unlocked. The
//!   ciphertext is in `noBackupFilesDir`. Android 11 or later; an app PIN's
//!   items, which ask for no authentication, Android 10.
//! - iOS (`ios/Sources/SecureStore.swift`): a Keychain item, accessible only
//!   when a passcode is set and only on this device, with `.userPresence`
//!   access control. Untested on hardware (see the design doc).
//!
//! Every call blocks until the native side answers: call it from a blocking
//! thread, never from the async runtime or the UI thread (the native side
//! runs on the UI thread). A prompt that gets no answer within the caller's
//! timeout is closed (`cancel`) and the call fails [`StoreError::Timeout`].
//!
//! The secret never travels as JSON. `put` leaves it here under a request
//! id and the native side takes it with `SecureStoreNative.take` (JNI) or
//! `dw_secure_store_take` (C); `get` has the native side hand it in with
//! `deliver`. Each side zeroes its copy as soon as it is handed over. A
//! delivery for a request that is no longer waited for (timed out) is
//! refused, and the native side zeroes it.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::plugin::{Builder, PluginApi, TauriPlugin};
use tauri::{AppHandle, Manager, Runtime};
use zeroize::Zeroizing;

/// The plugin's name; the Android class and the iOS binding register under it.
pub const NAME: &str = "dw-secure-store";
/// The longest secret the store hands across.
pub const MAX_SECRET: usize = 128;

/// Why a call failed. The store is unchanged by every one.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum StoreError {
    /// The device can't hold a secret now; the reason is one of
    /// `notSupported`, `noSecureLockScreen`, `noHardware`, `osTooOld`.
    #[error("unavailable: {0}")]
    Unavailable(String),
    #[error("cancelled")]
    Cancelled,
    #[error("locked out (permanent: {permanent})")]
    LockedOut { permanent: bool },
    /// The entry or its key is gone, invalidated, or does not authenticate.
    #[error("key lost: {0}")]
    KeyLost(String),
    #[error("timed out")]
    Timeout,
    #[error("{0}")]
    Failed(String),
}

/// What the device offers now.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Availability {
    /// `None` when a secret can be stored.
    pub reason: Option<String>,
    /// A strong biometric is enrolled.
    pub biometrics: bool,
}

/// An entry, read without a prompt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum KeyState {
    Present,
    Missing,
    /// The OS invalidated the key (the screen lock was removed).
    Invalidated,
}

/// The system prompt's text.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Prompt<'a> {
    pub title: &'a str,
    pub subtitle: Option<&'a str>,
    pub cancel: &'a str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LabelArgs<'a> {
    label: &'a str,
}

#[cfg(mobile)]
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SecretArgs<'a> {
    label: &'a str,
    request: u64,
    prompt: &'a Prompt<'a>,
}

#[derive(Deserialize)]
struct KeyStateReply {
    state: KeyState,
}

#[derive(Deserialize)]
struct DeleteReply {
    deleted: bool,
}

#[cfg(mobile)]
#[derive(Serialize)]
struct ConfirmArgs<'a> {
    prompt: &'a Prompt<'a>,
}

#[derive(Serialize)]
struct ProbeArgs<'a> {
    label: &'a str,
    write: bool,
}

#[derive(Deserialize)]
struct ProbeReply {
    left: bool,
}

/// A reply with nothing in it: iOS's `invoke.resolve()` with no data arrives
/// as `null`, which a struct refuses.
#[cfg(any(mobile, test))]
type Done = serde::de::IgnoredAny;

/// Maps a native rejection's code to a [`StoreError`].
pub fn rejection(code: Option<&str>, message: Option<&str>) -> StoreError {
    let message = message.unwrap_or_default().to_owned();
    match code {
        Some("cancelled") => StoreError::Cancelled,
        Some("lockedOut") => StoreError::LockedOut { permanent: false },
        Some("lockedOutPermanent") => StoreError::LockedOut { permanent: true },
        Some("unavailable") => StoreError::Unavailable(message),
        Some("keyLost") => StoreError::KeyLost(message),
        Some("timeout") => StoreError::Timeout,
        _ => StoreError::Failed(message),
    }
}

/// The native side of the secure store.
pub struct SecureStore<R: Runtime> {
    #[cfg(mobile)]
    handle: tauri::plugin::PluginHandle<R>,
    #[cfg(not(mobile))]
    _app: AppHandle<R>,
}

impl<R: Runtime> SecureStore<R> {
    pub fn availability(&self) -> Result<Availability, StoreError> {
        self.call("availability", ())
    }

    pub fn key_state(&self, label: &str) -> Result<KeyState, StoreError> {
        self.call::<KeyStateReply>("keyState", LabelArgs { label })
            .map(|r| r.state)
    }

    /// Seals `secret` under a new hardware key for `label`, after the prompt.
    pub fn put(
        &self,
        label: &str,
        secret: &[u8],
        prompt: &Prompt<'_>,
        timeout: Duration,
    ) -> Result<(), StoreError> {
        if secret.is_empty() || secret.len() > MAX_SECRET {
            return Err(StoreError::Failed(format!(
                "a secret has 1 to {MAX_SECRET} bytes"
            )));
        }
        let request = transfer::offer(secret);
        let result = self.secret_call("put", label, request, prompt, timeout);
        // Not taken (refused before the prompt, cancelled): zeroed here.
        drop(transfer::finish(request));
        result
    }

    /// The secret of `label`, after the prompt.
    pub fn get(
        &self,
        label: &str,
        prompt: &Prompt<'_>,
        timeout: Duration,
    ) -> Result<Zeroizing<Vec<u8>>, StoreError> {
        let request = transfer::expect();
        let result = self.secret_call("get", label, request, prompt, timeout);
        let secret = transfer::finish(request);
        result?;
        secret.ok_or_else(|| StoreError::Failed("the native side delivered no secret".into()))
    }

    /// The device's biometrics or screen lock, for a yes alone: no key is made and nothing is
    /// stored, so it also asks on a full disk.
    #[cfg(mobile)]
    pub fn confirm(&self, prompt: &Prompt<'_>, timeout: Duration) -> Result<(), StoreError> {
        self.prompted("confirm", ConfirmArgs { prompt }, timeout, || {})
    }

    #[cfg(not(mobile))]
    pub fn confirm(&self, _prompt: &Prompt<'_>, _timeout: Duration) -> Result<(), StoreError> {
        Err(StoreError::Unavailable("notSupported".into()))
    }

    /// Deletes the entry and its key. `false` when there was none.
    pub fn delete(&self, label: &str) -> Result<bool, StoreError> {
        self.call::<DeleteReply>("delete", LabelArgs { label })
            .map(|r| r.deleted)
    }

    /// The PIN probe, on the store's own probe worker, never in line with its other calls: with
    /// `write`, a throwaway device-bound item is kept under `label` as a PIN's are, then deleted
    /// (`true` when it was kept but not deleted); without, only the item is deleted.
    pub fn probe(&self, label: &str, write: bool) -> Result<bool, StoreError> {
        self.call::<ProbeReply>("probe", ProbeArgs { label, write })
            .map(|r| r.left)
    }

    #[cfg(mobile)]
    fn call<T: serde::de::DeserializeOwned>(
        &self,
        method: &str,
        args: impl Serialize,
    ) -> Result<T, StoreError> {
        self.handle
            .run_mobile_plugin(method, args)
            .map_err(invoke_error)
    }

    #[cfg(not(mobile))]
    fn call<T: serde::de::DeserializeOwned>(
        &self,
        _method: &str,
        _args: impl Serialize,
    ) -> Result<T, StoreError> {
        Err(StoreError::Unavailable("notSupported".into()))
    }

    /// `put` or `get`: a secret a prompt releases after `timeout` finds no
    /// request and is zeroed on the native side.
    #[cfg(mobile)]
    fn secret_call(
        &self,
        method: &str,
        label: &str,
        request: u64,
        prompt: &Prompt<'_>,
        timeout: Duration,
    ) -> Result<(), StoreError> {
        let args = SecretArgs {
            label,
            request,
            prompt,
        };
        self.prompted(method, args, timeout, || drop(transfer::finish(request)))
    }

    /// A call that shows the prompt, closed after `timeout`; `closing` runs before that.
    #[cfg(mobile)]
    fn prompted(
        &self,
        method: &str,
        args: impl Serialize,
        timeout: Duration,
        closing: impl FnOnce(),
    ) -> Result<(), StoreError> {
        let call = self.handle.run_mobile_plugin_async::<Done>(method, args);
        match tauri::async_runtime::block_on(async { tokio::time::timeout(timeout, call).await }) {
            Ok(result) => result.map(|_| ()).map_err(invoke_error),
            Err(_) => {
                closing();
                if let Err(e) = self.handle.run_mobile_plugin::<Done>("cancel", ()) {
                    eprintln!("dw-secure-store: the timed-out prompt was not closed: {e}");
                }
                Err(StoreError::Timeout)
            }
        }
    }

    #[cfg(not(mobile))]
    fn secret_call(
        &self,
        _method: &str,
        _label: &str,
        _request: u64,
        _prompt: &Prompt<'_>,
        _timeout: Duration,
    ) -> Result<(), StoreError> {
        Err(StoreError::Unavailable("notSupported".into()))
    }
}

#[cfg(mobile)]
fn invoke_error(e: tauri::plugin::mobile::PluginInvokeError) -> StoreError {
    use tauri::plugin::mobile::PluginInvokeError as E;
    match e {
        E::InvokeRejected(r) => rejection(r.code.as_deref(), r.message.as_deref()),
        other => StoreError::Failed(other.to_string()),
    }
}

/// [`SecureStore`] from any Tauri handle.
pub trait SecureStoreExt<R: Runtime> {
    fn secure_store(&self) -> &SecureStore<R>;
}

impl<R: Runtime, T: Manager<R>> SecureStoreExt<R> for T {
    fn secure_store(&self) -> &SecureStore<R> {
        self.state::<SecureStore<R>>().inner()
    }
}

/// The plugin, for `tauri::Builder::plugin`.
pub fn init<R: Runtime>() -> TauriPlugin<R> {
    Builder::new(NAME)
        .setup(|app, api| {
            app.manage(native(app, api)?);
            Ok(())
        })
        .build()
}

#[cfg(mobile)]
fn native<R: Runtime>(
    _app: &AppHandle<R>,
    api: PluginApi<R, ()>,
) -> Result<SecureStore<R>, Box<dyn std::error::Error>> {
    ffi::keep();
    #[cfg(target_os = "android")]
    let handle = api.register_android_plugin("org.dash.wallet.device", "SecureStorePlugin")?;
    #[cfg(target_os = "ios")]
    let handle = api.register_ios_plugin(init_plugin_dw_secure_store)?;
    Ok(SecureStore { handle })
}

#[cfg(target_os = "ios")]
tauri::ios_plugin_binding!(init_plugin_dw_secure_store);

#[cfg(not(mobile))]
fn native<R: Runtime>(
    app: &AppHandle<R>,
    _api: PluginApi<R, ()>,
) -> Result<SecureStore<R>, Box<dyn std::error::Error>> {
    Ok(SecureStore { _app: app.clone() })
}

/// Secrets waiting to cross to or from the native side, by request id.
pub mod transfer {
    use std::collections::HashMap;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicU64, Ordering};

    use zeroize::Zeroizing;

    use super::MAX_SECRET;

    enum Slot {
        /// For the native side to take (`put`).
        Outgoing(Zeroizing<Vec<u8>>),
        /// For the native side to fill (`get`).
        Incoming(Option<Zeroizing<Vec<u8>>>),
    }

    static NEXT: AtomicU64 = AtomicU64::new(1);
    static SLOTS: Mutex<Option<HashMap<u64, Slot>>> = Mutex::new(None);

    fn with<T>(f: impl FnOnce(&mut HashMap<u64, Slot>) -> T) -> T {
        let mut slots = SLOTS.lock().unwrap_or_else(|p| p.into_inner());
        f(slots.get_or_insert_with(HashMap::new))
    }

    fn id() -> u64 {
        NEXT.fetch_add(1, Ordering::Relaxed)
    }

    /// Leaves `secret` for the native side; returns the request id.
    pub fn offer(secret: &[u8]) -> u64 {
        let id = id();
        with(|s| s.insert(id, Slot::Outgoing(Zeroizing::new(secret.to_vec()))));
        id
    }

    /// Opens a request for the native side to fill.
    pub fn expect() -> u64 {
        let id = id();
        with(|s| s.insert(id, Slot::Incoming(None)));
        id
    }

    /// Ends a request: a delivered secret, or `None`. A secret offered and
    /// not taken is zeroed.
    pub fn finish(id: u64) -> Option<Zeroizing<Vec<u8>>> {
        match with(|s| s.remove(&id))? {
            Slot::Incoming(secret) => secret,
            Slot::Outgoing(_) => None,
        }
    }

    /// The native side takes an offered secret, once.
    pub fn take(id: u64) -> Option<Zeroizing<Vec<u8>>> {
        with(|s| match s.remove(&id) {
            Some(Slot::Outgoing(secret)) => Some(secret),
            Some(other) => {
                s.insert(id, other);
                None
            }
            None => None,
        })
    }

    /// The native side hands in a secret for an open request, once.
    /// `false` (and nothing kept) for any other id or size.
    pub fn deliver(id: u64, secret: &[u8]) -> bool {
        if secret.is_empty() || secret.len() > MAX_SECRET {
            return false;
        }
        with(|s| match s.get_mut(&id) {
            Some(Slot::Incoming(slot @ None)) => {
                *slot = Some(Zeroizing::new(secret.to_vec()));
                true
            }
            _ => false,
        })
    }
}

/// The native entry points of [`transfer`].
#[cfg(mobile)]
mod ffi {
    /// References every entry point, so the linker keeps them in the app's
    /// library although no Rust code calls them.
    pub(super) fn keep() {
        #[cfg(target_os = "android")]
        {
            std::hint::black_box(
                Java_org_dash_wallet_device_SecureStoreNative_take as *const () as usize,
            );
            std::hint::black_box(
                Java_org_dash_wallet_device_SecureStoreNative_deliver as *const () as usize,
            );
        }
        #[cfg(target_os = "ios")]
        {
            std::hint::black_box(dw_secure_store_take as *const () as usize);
            std::hint::black_box(dw_secure_store_deliver as *const () as usize);
        }
    }

    #[cfg(target_os = "android")]
    use jni::JNIEnv;
    #[cfg(target_os = "android")]
    use jni::objects::{JByteArray, JClass};
    #[cfg(target_os = "android")]
    use jni::sys::{JNI_FALSE, JNI_TRUE, jboolean, jbyteArray, jlong};

    #[cfg(target_os = "android")]
    fn as_signed(bytes: &[u8]) -> &[i8] {
        // SAFETY: u8 and i8 have the same size and alignment.
        unsafe { std::slice::from_raw_parts(bytes.as_ptr().cast(), bytes.len()) }
    }

    /// `SecureStoreNative.take(request)`: a new byte array with the offered
    /// secret, or null. The Kotlin caller zeroes the array after use.
    #[cfg(target_os = "android")]
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_dash_wallet_device_SecureStoreNative_take<'l>(
        env: JNIEnv<'l>,
        _class: JClass<'l>,
        request: jlong,
    ) -> jbyteArray {
        let Some(secret) = super::transfer::take(request as u64) else {
            return std::ptr::null_mut();
        };
        let Ok(len) = i32::try_from(secret.len()) else {
            return std::ptr::null_mut();
        };
        match env.new_byte_array(len) {
            Ok(array) => {
                if env
                    .set_byte_array_region(&array, 0, as_signed(&secret))
                    .is_err()
                {
                    return std::ptr::null_mut();
                }
                array.into_raw()
            }
            Err(_) => std::ptr::null_mut(),
        }
    }

    /// `SecureStoreNative.deliver(request, secret)`: copies the secret into
    /// the open request. The Kotlin caller zeroes its array either way.
    #[cfg(target_os = "android")]
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_dash_wallet_device_SecureStoreNative_deliver<'l>(
        env: JNIEnv<'l>,
        _class: JClass<'l>,
        request: jlong,
        secret: JByteArray<'l>,
    ) -> jboolean {
        let len = match env.get_array_length(&secret) {
            Ok(n) if n > 0 && (n as usize) <= super::MAX_SECRET => n as usize,
            _ => return JNI_FALSE,
        };
        let mut buf = zeroize::Zeroizing::new(vec![0i8; len]);
        if env.get_byte_array_region(&secret, 0, &mut buf).is_err() {
            return JNI_FALSE;
        }
        // SAFETY: as in `as_signed`, the other way.
        let bytes = unsafe { std::slice::from_raw_parts(buf.as_ptr().cast::<u8>(), len) };
        if super::transfer::deliver(request as u64, bytes) {
            JNI_TRUE
        } else {
            JNI_FALSE
        }
    }

    /// Swift's `take`: copies the offered secret into `buf` (`cap` bytes)
    /// and returns its length, or -1.
    ///
    /// # Safety
    /// `buf` must be valid for `cap` bytes of writes.
    #[cfg(target_os = "ios")]
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn dw_secure_store_take(request: u64, buf: *mut u8, cap: usize) -> isize {
        let Some(secret) = super::transfer::take(request) else {
            return -1;
        };
        if buf.is_null() || secret.len() > cap {
            return -1;
        }
        // SAFETY: the caller's contract; `secret` fits in `cap`.
        unsafe { std::ptr::copy_nonoverlapping(secret.as_ptr(), buf, secret.len()) };
        secret.len() as isize
    }

    /// Swift's `deliver`: copies `len` bytes at `ptr` into the open request.
    ///
    /// # Safety
    /// `ptr` must be valid for `len` bytes of reads.
    #[cfg(target_os = "ios")]
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn dw_secure_store_deliver(
        request: u64,
        ptr: *const u8,
        len: usize,
    ) -> bool {
        if ptr.is_null() || len == 0 || len > super::MAX_SECRET {
            return false;
        }
        // SAFETY: the caller's contract.
        let bytes = unsafe { std::slice::from_raw_parts(ptr, len) };
        super::transfer::deliver(request, bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_offered_secret_is_taken_once_and_dropped_if_not() {
        let id = transfer::offer(b"secret");
        assert_eq!(&transfer::take(id).unwrap()[..], b"secret");
        assert!(transfer::take(id).is_none());
        assert!(transfer::finish(id).is_none());

        let untaken = transfer::offer(b"other");
        assert!(transfer::finish(untaken).is_none());
        assert!(transfer::take(untaken).is_none());
    }

    #[test]
    fn an_empty_reply_reads_as_done_on_both_platforms() {
        // iOS's invoke.resolve() with no data is null; an empty object too.
        assert!(serde_json::from_value::<super::Done>(serde_json::Value::Null).is_ok());
        assert!(serde_json::from_value::<super::Done>(serde_json::json!({})).is_ok());
    }

    #[test]
    fn a_delivery_fills_only_its_open_request_once() {
        let id = transfer::expect();
        assert!(
            transfer::take(id).is_none(),
            "an incoming request is not takeable"
        );
        assert!(!transfer::deliver(id, &[]));
        assert!(!transfer::deliver(id, &[0; MAX_SECRET + 1]));
        assert!(transfer::deliver(id, b"value"));
        assert!(!transfer::deliver(id, b"again"), "one delivery per request");
        assert_eq!(&transfer::finish(id).unwrap()[..], b"value");
        // Closed (a timeout): a late delivery is refused.
        assert!(!transfer::deliver(id, b"late"));
        assert!(!transfer::deliver(u64::MAX, b"unknown"));
    }

    #[test]
    fn an_offered_secret_cannot_be_overwritten_by_a_delivery() {
        let id = transfer::offer(b"mine");
        assert!(!transfer::deliver(id, b"theirs"));
        assert_eq!(&transfer::take(id).unwrap()[..], b"mine");
    }

    #[test]
    fn rejections_map_to_errors() {
        assert_eq!(rejection(Some("cancelled"), None), StoreError::Cancelled);
        assert_eq!(
            rejection(Some("lockedOutPermanent"), None),
            StoreError::LockedOut { permanent: true }
        );
        assert_eq!(
            rejection(Some("unavailable"), Some("noSecureLockScreen")),
            StoreError::Unavailable("noSecureLockScreen".into())
        );
        assert_eq!(
            rejection(Some("keyLost"), Some("invalidated")),
            StoreError::KeyLost("invalidated".into())
        );
        assert_eq!(rejection(Some("timeout"), None), StoreError::Timeout);
        assert_eq!(
            rejection(None, Some("boom")),
            StoreError::Failed("boom".into())
        );
    }
}
