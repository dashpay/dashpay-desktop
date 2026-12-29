use dw_vault::DeviceAuth;
use std::sync::Arc;

// Phones unlock through their own device store (shell::mobile), not this one.
#[cfg_attr(mobile, allow(dead_code))]
pub(crate) fn provider() -> Option<Arc<dyn DeviceAuth>> {
    #[cfg(any(windows, target_os = "macos"))]
    if !cfg!(any(test, feature = "selftest"))
        && (!cfg!(debug_assertions) || std::env::var("DW_TEST_DEVICE_AUTH").as_deref() == Ok("1"))
    {
        return Some(Arc::new(Native));
    }
    None
}

#[cfg(any(windows, target_os = "macos"))]
struct Native;

#[cfg(any(windows, target_os = "macos"))]
impl DeviceAuth for Native {
    fn available(&self) -> bool {
        dw_desktop::device::available()
    }

    fn derive(
        &self,
        dir: &std::path::Path,
        label: &str,
        operation: dw_vault::DeviceOperation,
    ) -> Result<zeroize::Zeroizing<[u8; 32]>, dw_vault::DeviceFailure> {
        use dw_desktop::device::DeviceError;
        dw_desktop::device::derive(dir, label, operation == dw_vault::DeviceOperation::Enroll)
            .map_err(|failure| dw_vault::DeviceFailure {
                created: failure.created,
                error: match failure.error {
                    DeviceError::Unavailable => dw_vault::VaultError::QuickUnlockUnavailable,
                    DeviceError::AttestationUnsupported => {
                        dw_vault::VaultError::AttestationUnsupported
                    }
                    DeviceError::AttestationFailed => dw_vault::VaultError::AttestationFailed,
                },
            })
    }

    fn remove(&self, dir: &std::path::Path, label: &str) -> Result<(), dw_vault::VaultError> {
        dw_desktop::device::remove(dir, label)
            .then_some(())
            .ok_or(dw_vault::VaultError::QuickUnlockUnavailable)
    }
}
