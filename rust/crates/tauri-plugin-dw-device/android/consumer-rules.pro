# Rust calls these by their JNI names (src/secure_store.rs `ffi`); R8 must not rename or drop them.
-keep class org.dash.wallet.device.SecureStoreNative {
    native <methods>;
}
