//! Registers the Kotlin library (`android/`) and the Swift package (`ios/`)
//! with the app's mobile build. The plugin has no IPC commands of its own:
//! the renderer reaches it through dw-app's commands (`api::device`).

fn main() {
    tauri_plugin::Builder::new(&[])
        .android_path("android")
        .ios_path("ios")
        .build();
}
