//! Registers the Kotlin class or the Swift plugin.

use tauri::Runtime;
use tauri::plugin::{PluginApi, PluginHandle, mobile::PluginInvokeError};

#[cfg(target_os = "ios")]
tauri::ios_plugin_binding!(init_plugin_dw_device);

pub(crate) fn register<R: Runtime>(
    api: PluginApi<R, ()>,
) -> Result<PluginHandle<R>, PluginInvokeError> {
    #[cfg(target_os = "android")]
    return api.register_android_plugin("org.dash.wallet.device", "DevicePlugin");
    #[cfg(target_os = "ios")]
    return api.register_ios_plugin(init_plugin_dw_device);
}
