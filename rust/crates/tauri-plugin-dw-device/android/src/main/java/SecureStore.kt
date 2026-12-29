package org.dash.wallet.device

import android.app.Activity
import android.app.KeyguardManager
import android.content.pm.ApplicationInfo
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyInfo
import android.security.keystore.KeyPermanentlyInvalidatedException
import android.security.keystore.KeyProperties
import android.security.keystore.StrongBoxUnavailableException
import android.security.keystore.UserNotAuthenticatedException
import android.system.ErrnoException
import android.system.Os
import android.system.OsConstants
import android.util.Log
import androidx.annotation.RequiresApi
import androidx.biometric.BiometricManager
import androidx.biometric.BiometricManager.Authenticators.BIOMETRIC_STRONG
import androidx.biometric.BiometricManager.Authenticators.DEVICE_CREDENTIAL
import androidx.biometric.BiometricPrompt
import androidx.core.content.ContextCompat
import androidx.fragment.app.FragmentActivity
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import java.io.File
import java.io.FileOutputStream
import java.security.KeyStore
import java.util.concurrent.Executors
import javax.crypto.AEADBadTagException
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.SecretKeyFactory
import javax.crypto.spec.GCMParameterSpec

/**
 * The Rust side of the secret hand-off (src/secure_store.rs `ffi`): secrets cross as byte arrays,
 * never as strings or JSON, and each array is zeroed here as soon as it has been handed over.
 */
object SecureStoreNative {
  /** The secret Rust offered for `request` (once), or null. */
  @JvmStatic external fun take(request: Long): ByteArray?

  /** Hands `secret` to Rust's open `request`; false when nothing waits for it any more. */
  @JvmStatic external fun deliver(request: Long, secret: ByteArray): Boolean
}

@InvokeArg
class PromptText {
  var title: String = ""
  var subtitle: String? = null
  var cancel: String = ""
}

@InvokeArg
class LabelArgs {
  var label: String = ""
}

@InvokeArg
class SecretArgs {
  var label: String = ""
  var request: Long = 0
  var prompt: PromptText = PromptText()
}

@InvokeArg
class ConfirmArgs {
  var prompt: PromptText = PromptText()
}

@InvokeArg
class ProbeArgs {
  var label: String = ""
  var write: Boolean = false
}

private class Refused(val code: String, message: String) : Exception(message)

/**
 * The secure store (docs/design/MOBILE-UNLOCK.md, src/secure_store.rs).
 *
 * Each entry is a 256-bit AES-GCM key in the Android Keystore and the ciphertext of one secret in
 * `noBackupFilesDir`. The key:
 * - never leaves secure hardware (StrongBox when present, else the TEE; a software key is deleted
 *   and refused);
 * - is usable for one operation per authentication (timeout 0), and only while the device is
 *   unlocked;
 * - is invalidated by Android when the screen lock is removed (except `dw-pin`, below).
 *
 * The label's prefix sets who releases it:
 * - `dw-unlock-` (a device-protected wallet): a strong biometric or the screen lock. It survives a
 *   new fingerprint: the screen lock opens it anyway, so invalidating it would lock users out and
 *   protect nothing.
 * - `dw-biounlock-` (a passphrase wallet's biometric unlock, and a PIN wallet's biometric item
 *   `dw-biounlock-pin-`): a strong biometric only, so the phone's PIN never stands in for the
 *   passphrase or the app PIN; a new fingerprint or face invalidates it.
 * - `dw-pin` (a PIN wallet's sealed secret `dw-pin-` and its attempt record `dw-pinstate-`):
 *   bound to this device, with no user authentication: what it holds is already sealed by the PIN
 *   (src/pin_unlock.rs in dw-app), or is the attempt record, which must be readable before any
 *   attempt. It needs no screen lock, and adding, changing or removing one leaves it working.
 *   Usable only while the device is unlocked on Android 10 and 11 and from [UNLOCKED_BOUND_SINCE] on; on
 *   Android 12 to 14 Keystore refuses such a key without a screen lock and loses it when the lock
 *   is removed, so it is made without the condition there. The same key is kept across rewrites.
 *
 * Only a key or entry that is verifiably gone reads as `keyLost` (the key deleted or invalidated,
 * the entry unreadable or not authenticating); a locked device is `deviceLocked`, a missing
 * authentication `notAuthenticated`, and anything else `failed`, which may pass.
 *
 * Every refusal leaves the store as it was. Nothing falls back to a weaker key or to plaintext.
 */
@TauriPlugin
class SecureStorePlugin(private val activity: Activity) : Plugin(activity) {
  private val main = Handler(Looper.getMainLooper())
  private val worker = Executors.newSingleThreadExecutor { Thread(it, "dw-secure-store") }

  /** The PIN probe's own worker: a slow or stuck probe never holds up a call on [worker]. */
  private val probeWorker = Executors.newSingleThreadExecutor { Thread(it, "dw-secure-store-probe") }

  /** The prompt on screen, touched on the main thread only. */
  private var active: BiometricPrompt? = null

  private val dir: File by lazy { File(activity.noBackupFilesDir, "dw-secure-store") }

  @Command
  fun availability(invoke: Invoke) {
    val result = JSObject()
    result.put("reason", unavailableReason(false)?.let { if (it == SENSOR_BUSY) "noHardware" else it })
    result.put("biometrics", biometricsEnrolled())
    invoke.resolve(result)
  }

  @Command
  fun keyState(invoke: Invoke) {
    val args = invoke.parseArgs(LabelArgs::class.java)
    worker.execute {
      try {
        checkLabel(args.label)
        invoke.resolve(JSObject().put("state", stateOf(args.label)))
      } catch (e: Throwable) {
        // A state it cannot read is a store failure, never a lost key: an unreadable entry too.
        Log.w(TAG, "key state unread: ${causes(e)}")
        invoke.reject(e.message ?: e.toString(), "failed")
      }
    }
  }

  @Command
  fun put(invoke: Invoke) {
    val args = invoke.parseArgs(SecretArgs::class.java)
    if (bound(args.label)) return putBound(invoke, args)
    worker.execute {
      val alias = aliasOf(args.label)
      try {
        checkLabel(args.label)
        val biometricOnly = biometricOnly(args.label)
        refuseUnavailable(biometricOnly)
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.R) throw Refused("unavailable", "osTooOld")
        val key = newKey(alias, biometricOnly)
        val cipher = Cipher.getInstance(TRANSFORMATION)
        cipher.init(Cipher.ENCRYPT_MODE, key)
        authenticate(invoke, args.prompt, cipher, biometricOnly, onError = { deleteKey(alias) }) { authorized ->
          val secret = SecureStoreNative.take(args.request) ?: throw Refused("failed", "no secret was offered")
          try {
            val sealed = authorized.doFinal(secret)
            write(args.label, authorized.iv, sealed)
          } finally {
            secret.fill(0)
          }
          Log.i(TAG, "stored ${args.label}")
          invoke.resolve(JSObject())
        }
      } catch (e: Throwable) {
        deleteKey(alias)
        reject(invoke, e)
      }
    }
  }

  @Command
  fun get(invoke: Invoke) {
    val args = invoke.parseArgs(SecretArgs::class.java)
    if (bound(args.label)) return getBound(invoke, args)
    worker.execute {
      try {
        checkLabel(args.label)
        val (iv, sealed) = read(args.label) ?: throw Refused("keyLost", "no entry")
        val key = loadKey(aliasOf(args.label)) ?: throw Refused("keyLost", "no key")
        val cipher = Cipher.getInstance(TRANSFORMATION)
        try {
          cipher.init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(TAG_BITS, iv))
        } catch (e: KeyPermanentlyInvalidatedException) {
          throw Refused("keyLost", "invalidated")
        }
        val biometricOnly = biometricOnly(args.label)
        refuseUnavailable(biometricOnly)
        authenticate(invoke, args.prompt, cipher, biometricOnly, onError = {}) { authorized ->
          val secret = try {
            authorized.doFinal(sealed)
          } catch (e: AEADBadTagException) {
            throw Refused("keyLost", "the entry does not authenticate")
          }
          val delivered = try {
            SecureStoreNative.deliver(args.request, secret)
          } finally {
            secret.fill(0)
          }
          if (!delivered) throw Refused("failed", "nothing waits for the secret any more")
          Log.i(TAG, "released ${args.label}")
          invoke.resolve(JSObject())
        }
      } catch (e: Throwable) {
        reject(invoke, e)
      }
    }
  }

  /** The screen lock or a strong biometric, asked for a yes alone: no key, no entry, nothing written. */
  @Command
  fun confirm(invoke: Invoke) {
    val args = invoke.parseArgs(ConfirmArgs::class.java)
    worker.execute {
      try {
        refuseUnavailable(false)
        prompt(invoke, args.prompt, null, false, onError = {}) {
          Log.i(TAG, "confirmed")
          invoke.resolve(JSObject())
        }
      } catch (e: Throwable) {
        reject(invoke, e)
      }
    }
  }

  @Command
  fun delete(invoke: Invoke) {
    val args = invoke.parseArgs(LabelArgs::class.java)
    worker.execute {
      try {
        invoke.resolve(JSObject().put("deleted", remove(args.label)))
      } catch (e: Throwable) {
        reject(invoke, e)
      }
    }
  }

  /**
   * The PIN probe, on [probeWorker], never in line with the store's other calls. With `write`, a
   * throwaway device-bound entry is kept under the probe's label exactly as a PIN's are
   * ([keepBound]: the same key, StrongBox first, then the TEE, refused outside secure hardware),
   * then deleted; `left` when it was kept but not deleted. Without, only the entry is deleted.
   */
  @Command
  fun probe(invoke: Invoke) {
    val args = invoke.parseArgs(ProbeArgs::class.java)
    probeWorker.execute {
      try {
        if (args.label != PROBE_LABEL) throw Refused("failed", "not the probe's label")
        if (args.write) keepBound(args.label) { ByteArray(PROBE_BYTES) }
        val left = try {
          remove(args.label)
          false
        } catch (e: Throwable) {
          if (!args.write) throw e
          Log.w(TAG, "the probe entry was not deleted: ${causes(e)}")
          true
        }
        Log.i(TAG, "probed on ${Thread.currentThread().name}")
        invoke.resolve(JSObject().put("left", left))
      } catch (e: Throwable) {
        reject(invoke, e)
      }
    }
  }

  /** Deletes the label's entry and key; whether there was either. */
  private fun remove(label: String): Boolean {
    checkLabel(label)
    val file = fileOf(label)
    val hadFile = file.exists()
    if (hadFile && !file.delete()) throw Refused("failed", "the entry was not deleted")
    val hadKey = deleteKey(aliasOf(label))
    Log.i(TAG, "deleted $label")
    return hadFile || hadKey
  }

  /** A device-bound entry: sealed with the label's key, created once and kept; no prompt. */
  private fun putBound(invoke: Invoke, args: SecretArgs) {
    worker.execute {
      try {
        keepBound(args.label) { SecureStoreNative.take(args.request) }
        invoke.resolve(JSObject())
      } catch (e: Throwable) {
        reject(invoke, e)
      }
    }
  }

  /** The label's device-bound entry, sealed with what `secret` hands over; a key made here goes again on a refusal. */
  private fun keepBound(label: String, secret: () -> ByteArray?) {
    val alias = aliasOf(label)
    var created = false
    try {
      checkLabel(label)
      if (Build.VERSION.SDK_INT < BOUND_SINCE) throw Refused("unavailable", "osTooOld")
      val key = loadKey(alias) ?: newKey(alias, biometricOnly = false, bound = true).also { created = true }
      val cipher = Cipher.getInstance(TRANSFORMATION)
      cipher.init(Cipher.ENCRYPT_MODE, key)
      val bytes = secret() ?: throw Refused("failed", "no secret was offered")
      try {
        write(label, cipher.iv, cipher.doFinal(bytes))
      } finally {
        bytes.fill(0)
      }
    } catch (e: Throwable) {
      if (created) deleteKey(alias)
      throw e
    }
  }

  private fun getBound(invoke: Invoke, args: SecretArgs) {
    worker.execute {
      try {
        checkLabel(args.label)
        val (iv, sealed) = read(args.label) ?: throw Refused("keyLost", "no entry")
        val key = loadKey(aliasOf(args.label)) ?: throw Refused("keyLost", "no key")
        val cipher = Cipher.getInstance(TRANSFORMATION)
        val secret = try {
          cipher.init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(TAG_BITS, iv))
          cipher.doFinal(sealed)
        } catch (e: KeyPermanentlyInvalidatedException) {
          throw Refused("keyLost", "invalidated")
        } catch (e: AEADBadTagException) {
          throw Refused("keyLost", "the entry does not authenticate")
        }
        val delivered = try {
          SecureStoreNative.deliver(args.request, secret)
        } finally {
          secret.fill(0)
        }
        if (!delivered) throw Refused("failed", "nothing waits for the secret any more")
        invoke.resolve(JSObject())
      } catch (e: Throwable) {
        reject(invoke, e)
      }
    }
  }

  /** Closes the prompt on screen (Rust's timeout); its call is rejected `cancelled`. */
  @Command
  fun cancel(invoke: Invoke) {
    main.post {
      active?.cancelAuthentication()
      // The next prompt may open at once; the closed one's callback clears only itself.
      active = null
      invoke.resolve(JSObject())
    }
  }

  /** [prompt] for `cipher`: `then` gets it authorized, or the call is refused. */
  private fun authenticate(
    invoke: Invoke,
    text: PromptText,
    cipher: Cipher,
    biometricOnly: Boolean,
    onError: () -> Unit,
    then: (Cipher) -> Unit,
  ) = prompt(invoke, text, BiometricPrompt.CryptoObject(cipher), biometricOnly, onError) { authorized ->
    then(authorized ?: throw Refused("failed", "the prompt returned no cipher"))
  }

  /**
   * Shows the system prompt; `then` runs on the worker with the cipher of `crypto` authorized. One
   * prompt at a time. A biometric-only prompt offers no screen lock: its button cancels.
   */
  private fun prompt(
    invoke: Invoke,
    text: PromptText,
    crypto: BiometricPrompt.CryptoObject?,
    biometricOnly: Boolean,
    onError: () -> Unit,
    then: (Cipher?) -> Unit,
  ) {
    main.post {
      val host = activity as? FragmentActivity
      if (host == null || active != null) {
        onError()
        invoke.reject(if (host == null) "the activity cannot host a prompt" else "a prompt is already open", "failed")
        return@post
      }
      val info = BiometricPrompt.PromptInfo.Builder()
        .setTitle(text.title)
        .apply { text.subtitle?.let { setSubtitle(it) } }
        .apply {
          if (biometricOnly) {
            setAllowedAuthenticators(BIOMETRIC_STRONG)
            setNegativeButtonText(text.cancel)
          } else {
            setAllowedAuthenticators(BIOMETRIC_STRONG or DEVICE_CREDENTIAL)
          }
        }
        .build()
      var self: BiometricPrompt? = null
      val callback = object : BiometricPrompt.AuthenticationCallback() {
        override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult) {
          if (active === self) active = null
          val authorized = result.cryptoObject?.cipher
          worker.execute {
            try {
              then(authorized)
            } catch (e: Throwable) {
              onError()
              reject(invoke, e)
            }
          }
        }

        override fun onAuthenticationError(code: Int, message: CharSequence) {
          if (active === self) active = null
          Log.i(TAG, "prompt closed: $code $message")
          worker.execute {
            onError()
            val (refusal, detail) = refusalOf(code)
            invoke.reject(detail ?: message.toString(), refusal)
          }
        }

        override fun onAuthenticationFailed() {
          // Not recognized: the prompt stays open, and Android locks the biometric out after
          // too many (onAuthenticationError, ERROR_LOCKOUT), offering the screen lock.
          Log.i(TAG, "biometric not recognized")
        }
      }
      val prompt = BiometricPrompt(host, ContextCompat.getMainExecutor(activity), callback)
      self = prompt
      active = prompt
      if (crypto == null) prompt.authenticate(info) else prompt.authenticate(info, crypto)
    }
  }

  /** The code Rust maps (src/secure_store.rs `rejection`) and, for `unavailable`, the reason. */
  private fun refusalOf(code: Int): Pair<String, String?> = when (code) {
    BiometricPrompt.ERROR_USER_CANCELED,
    BiometricPrompt.ERROR_NEGATIVE_BUTTON,
    BiometricPrompt.ERROR_CANCELED -> "cancelled" to null
    BiometricPrompt.ERROR_LOCKOUT -> "lockedOut" to null
    BiometricPrompt.ERROR_LOCKOUT_PERMANENT -> "lockedOutPermanent" to null
    BiometricPrompt.ERROR_TIMEOUT -> "timeout" to null
    BiometricPrompt.ERROR_NO_BIOMETRICS -> "unavailable" to "noBiometrics"
    BiometricPrompt.ERROR_NO_DEVICE_CREDENTIAL -> "unavailable" to "noSecureLockScreen"
    BiometricPrompt.ERROR_HW_NOT_PRESENT,
    BiometricPrompt.ERROR_SECURITY_UPDATE_REQUIRED -> "unavailable" to "noHardware"
    else -> "failed" to null
  }

  private fun reject(invoke: Invoke, e: Throwable) {
    if (e is Refused) {
      if (e.code != "cancelled") Log.i(TAG, "refused ${e.code}: ${e.message}")
      invoke.reject(e.message, e.code)
      return
    }
    val code = keystoreRefusal(e)
    Log.w(TAG, "secure store failed ($code): ${causes(e)}", e)
    invoke.reject(e.toString(), code)
  }

  /**
   * What a Keystore failure means for the caller: `keyLost` only when the key is permanently
   * invalidated; a locked device or a missing authentication is said as such; the rest may pass.
   */
  private fun keystoreRefusal(e: Throwable): String {
    val chain = generateSequence(e) { it.cause }.take(8).toList()
    if (chain.any { it is KeyPermanentlyInvalidatedException }) return "keyLost"
    if (chain.any { it is UserNotAuthenticatedException }) return "notAuthenticated"
    val keystore = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
      chain.filterIsInstance<android.security.KeyStoreException>().firstOrNull()
    } else {
      null
    }
    if (keystore != null && Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
      if (keystore.numericErrorCode == android.security.KeyStoreException.ERROR_KEY_DOES_NOT_EXIST) return "keyLost"
      if (keystore.requiresUserAuthentication()) return if (deviceLocked()) "deviceLocked" else "notAuthenticated"
    }
    return if (deviceLocked()) "deviceLocked" else "failed"
  }

  private fun deviceLocked(): Boolean = activity.getSystemService(KeyguardManager::class.java)?.isDeviceLocked == true

  /** The exception chain's classes and Keystore codes, for the log: never a secret. */
  private fun causes(e: Throwable): String = generateSequence(e) { it.cause }.take(8).joinToString(" <- ") {
    val code = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU && it is android.security.KeyStoreException) {
      " (code ${it.numericErrorCode}, transient ${it.isTransientFailure})"
    } else {
      ""
    }
    it.javaClass.name + code
  }

  /** Refuses before a prompt: `unavailable` with its reason, or `failed` while the sensor is busy (a retry may work). */
  private fun refuseUnavailable(biometricOnly: Boolean) {
    val reason = unavailableReason(biometricOnly) ?: return
    if (reason == SENSOR_BUSY) throw Refused("failed", "the biometric hardware is unavailable for now")
    throw Refused("unavailable", reason)
  }

  private fun unavailableReason(biometricOnly: Boolean): String? {
    if (Build.VERSION.SDK_INT < Build.VERSION_CODES.R) return "osTooOld"
    val keyguard = activity.getSystemService(KeyguardManager::class.java)
    if (keyguard == null || !keyguard.isDeviceSecure) return "noSecureLockScreen"
    val allowed = if (biometricOnly) BIOMETRIC_STRONG else BIOMETRIC_STRONG or DEVICE_CREDENTIAL
    return when (BiometricManager.from(activity).canAuthenticate(allowed)) {
      BiometricManager.BIOMETRIC_SUCCESS -> null
      BiometricManager.BIOMETRIC_ERROR_NONE_ENROLLED -> if (biometricOnly) "noBiometrics" else "noSecureLockScreen"
      BiometricManager.BIOMETRIC_ERROR_HW_UNAVAILABLE,
      BiometricManager.BIOMETRIC_STATUS_UNKNOWN -> SENSOR_BUSY
      else -> "noHardware"
    }
  }

  private fun biometricOnly(label: String) = label.startsWith(BIOMETRIC_PREFIX)

  private fun bound(label: String) = label.startsWith(BOUND_PREFIX)

  private fun biometricsEnrolled(): Boolean =
    Build.VERSION.SDK_INT >= Build.VERSION_CODES.R &&
      BiometricManager.from(activity).canAuthenticate(BIOMETRIC_STRONG) == BiometricManager.BIOMETRIC_SUCCESS

  /**
   * `present`: the entry and its key are there and usable now or once the device is unlocked;
   * `missing`: no entry or no key; `invalidated`: Keystore invalidated the key for good. A failure
   * that says none of these is thrown, and the caller takes it as a store failure.
   */
  private fun stateOf(label: String): String {
    val stored = read(label) ?: return "missing"
    val key = loadKey(aliasOf(label)) ?: return "missing"
    return try {
      Cipher.getInstance(TRANSFORMATION).init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(TAG_BITS, stored.first))
      "present"
    } catch (e: java.security.InvalidKeyException) {
      val chain = generateSequence<Throwable>(e) { it.cause }.take(8).toList()
      when {
        chain.any { it is KeyPermanentlyInvalidatedException } -> "invalidated"
        else -> when (keystoreRefusal(e)) {
          "keyLost" -> "missing"
          "deviceLocked", "notAuthenticated" -> "present"
          else -> throw e
        }
      }
    }
  }

  /**
   * A new key for `alias`, replacing any. Refuses one outside secure hardware. A `bound` key needs
   * no user authentication (only an unlocked device); the others need one per use.
   */
  @RequiresApi(BOUND_SINCE)
  private fun newKey(alias: String, biometricOnly: Boolean, bound: Boolean = false): SecretKey {
    deleteKey(alias)
    fun generate(strongBox: Boolean): SecretKey {
      val builder = KeyGenParameterSpec.Builder(alias, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
        .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
        .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
        .setKeySize(256)
        .setUnlockedDeviceRequired(!bound || Build.VERSION.SDK_INT <= Build.VERSION_CODES.R || Build.VERSION.SDK_INT >= UNLOCKED_BOUND_SINCE)
        .setIsStrongBoxBacked(strongBox)
      if (!bound) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.R) throw Refused("unavailable", "osTooOld")
        builder
          .setUserAuthenticationRequired(true)
          .setUserAuthenticationParameters(
            0,
            if (biometricOnly) {
              KeyProperties.AUTH_BIOMETRIC_STRONG
            } else {
              KeyProperties.AUTH_BIOMETRIC_STRONG or KeyProperties.AUTH_DEVICE_CREDENTIAL
            },
          )
          .setInvalidatedByBiometricEnrollment(biometricOnly)
      }
      val spec = builder.build()
      val generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, KEYSTORE)
      generator.init(spec)
      return generator.generateKey()
    }
    val key = try {
      generate(strongBox = true)
    } catch (e: StrongBoxUnavailableException) {
      generate(strongBox = false)
    }
    val info = SecretKeyFactory.getInstance(key.algorithm, KEYSTORE).getKeySpec(key, KeyInfo::class.java) as KeyInfo
    val level = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
      when (info.securityLevel) {
        KeyProperties.SECURITY_LEVEL_STRONGBOX -> "strongbox"
        KeyProperties.SECURITY_LEVEL_TRUSTED_ENVIRONMENT -> "tee"
        else -> null
      }
    } else {
      @Suppress("DEPRECATION")
      if (info.isInsideSecureHardware) "tee" else null
    }
    // A bound key has no authentication to enforce: only where it lives counts.
    val enforced = bound || info.isUserAuthenticationRequirementEnforcedBySecureHardware
    if (level == null || !enforced) {
      if (softwareKeyAllowedForTest()) {
        Log.w(TAG, "TEST ONLY: emulator software key accepted (level $level, enforced $enforced)")
        return key
      }
      Log.w(TAG, "refused a key outside secure hardware (level $level, enforced $enforced)")
      deleteKey(alias)
      throw Refused("unavailable", "noHardware")
    }
    Log.i(TAG, "new key in $level")
    return key
  }

  /**
   * TEST ONLY. The Android emulator's KeyMint is software, so every key above is refused there. A
   * debuggable build on the emulator takes it when `debug.dw.secure_store.software` is `1`, which
   * only adb can set, so the prompts and flows can be proven on the emulator. A release build is
   * never debuggable, and a phone is not the emulator.
   */
  private fun softwareKeyAllowedForTest(): Boolean {
    if (activity.applicationInfo.flags and ApplicationInfo.FLAG_DEBUGGABLE == 0) return false
    val emulator = systemProperty("ro.kernel.qemu") == "1" || systemProperty("ro.boot.qemu") == "1"
    return emulator && systemProperty("debug.dw.secure_store.software") == "1"
  }

  /**
   * TEST ONLY. A debuggable build on the emulator fails the directory sync after an entry whose
   * label starts with `debug.dw.secure_store.fail_dir_sync` (set only by adb) is replaced, as an
   * I/O error would.
   */
  private fun dirSyncFailsForTest(label: String): Boolean {
    if (activity.applicationInfo.flags and ApplicationInfo.FLAG_DEBUGGABLE == 0) return false
    val emulator = systemProperty("ro.kernel.qemu") == "1" || systemProperty("ro.boot.qemu") == "1"
    val prefix = systemProperty("debug.dw.secure_store.fail_dir_sync")
    return emulator && prefix.length > 1 && label.startsWith(prefix)
  }

  private fun systemProperty(name: String): String = try {
    val process = ProcessBuilder("getprop", name).redirectErrorStream(true).start()
    process.inputStream.bufferedReader().use { it.readText().trim() }.also { process.waitFor() }
  } catch (e: Exception) {
    ""
  }

  private fun keyStore(): KeyStore = KeyStore.getInstance(KEYSTORE).apply { load(null) }

  private fun loadKey(alias: String): SecretKey? = keyStore().getKey(alias, null) as? SecretKey

  private fun deleteKey(alias: String): Boolean {
    val store = keyStore()
    if (!store.containsAlias(alias)) return false
    store.deleteEntry(alias)
    return true
  }

  private fun fileOf(label: String) = File(dir, "$label.bin")

  /** version ‖ iv length ‖ iv ‖ ciphertext and tag, written to a temporary file and renamed. */
  private fun write(label: String, iv: ByteArray, sealed: ByteArray) {
    if (!dir.isDirectory) {
      // The probe's worker may make it at the same moment.
      if (!dir.mkdirs() && !dir.isDirectory) throw Refused("failed", "no store directory")
      dir.parentFile?.let { syncDir(it) }
    }
    val tmp = File(dir, "$label.tmp")
    FileOutputStream(tmp).use { out ->
      out.write(byteArrayOf(FORMAT, iv.size.toByte()))
      out.write(iv)
      out.write(sealed)
      out.fd.sync()
    }
    if (!tmp.renameTo(fileOf(label))) {
      tmp.delete()
      throw Refused("failed", "the entry was not written")
    }
    // The rename is the commit: the new entry is in place. A directory sync that fails now cannot
    // undo it, so it is logged, not reported: an error would tell the caller nothing changed.
    try {
      if (dirSyncFailsForTest(label)) throw ErrnoException("fsync", OsConstants.EIO)
      syncDir(dir)
    } catch (e: Exception) {
      Log.w(TAG, "the store directory was not synced after an entry was replaced", e)
    }
  }

  /** The new name survives a power loss before the caller relies on the entry. */
  private fun syncDir(of: File) {
    val fd = Os.open(of.path, OsConstants.O_RDONLY, 0)
    try {
      Os.fsync(fd)
    } finally {
      Os.close(fd)
    }
  }

  private fun read(label: String): Pair<ByteArray, ByteArray>? {
    val file = fileOf(label)
    if (!file.isFile) return null
    val bytes = file.readBytes()
    if (bytes.size < 2 || bytes[0] != FORMAT) throw Refused("keyLost", "unknown entry format")
    val ivLen = bytes[1].toInt()
    if (ivLen < 12 || bytes.size < 2 + ivLen + TAG_BITS / 8) throw Refused("keyLost", "truncated entry")
    return bytes.copyOfRange(2, 2 + ivLen) to bytes.copyOfRange(2 + ivLen, bytes.size)
  }

  private fun checkLabel(label: String) {
    if (!LABEL.matches(label)) throw Refused("failed", "bad label")
  }

  private fun aliasOf(label: String) = "dw-secure-store:$label"

  private companion object {
    const val TAG = "DwSecureStore"
    const val KEYSTORE = "AndroidKeyStore"
    const val TRANSFORMATION = "AES/GCM/NoPadding"
    const val TAG_BITS = 128
    const val FORMAT: Byte = 1
    val LABEL = Regex("^[A-Za-z0-9._-]{1,64}$")
    const val BIOMETRIC_PREFIX = "dw-biounlock-"
    const val BOUND_PREFIX = "dw-pin"
    /** [unavailableReason]: the sensor is there but busy or not ready; a retry may work. */
    const val SENSOR_BUSY = "sensorBusy"
    /** The PIN probe's label (dw-app's `PIN_PROBE`): an attempt record's label no PIN slot has. */
    const val PROBE_LABEL = "dw-pinstate-ffffffffffffffffffffffffffffffff"
    const val PROBE_BYTES = 32

    /**
     * A bound key needs nothing newer than Android 9; Android 10 is the oldest this was proven on.
     * The other kinds need Android 11: before it no key can take both the biometrics and the
     * screen lock once per use.
     */
    const val BOUND_SINCE = Build.VERSION_CODES.Q

    /**
     * From this API level a bound key may be usable only while the device is unlocked: Keystore
     * makes one without a screen lock and keeps it when the lock is added, changed or removed.
     * On Android 12 to 14 it refuses to make one without a lock, and one made with a lock reads
     * as gone once the lock is removed (emulators, API 33 and 34); Android 11 keeps it.
     */
    const val UNLOCKED_BOUND_SINCE = Build.VERSION_CODES.VANILLA_ICE_CREAM
  }
}
