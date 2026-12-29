package org.dash.wallet.device

import android.Manifest
import android.app.Activity
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.ClipData
import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageManager
import android.app.UiModeManager
import android.content.res.Configuration
import android.graphics.Color
import android.graphics.drawable.ColorDrawable
import android.location.Location
import android.location.LocationManager
import android.location.LocationRequest
import android.net.ConnectivityManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.CancellationSignal
import android.os.Looper
import android.os.PersistableBundle
import android.os.PowerManager
import android.os.SystemClock
import androidx.core.app.ActivityCompat
import android.provider.OpenableColumns
import android.provider.Settings
import android.os.Vibrator
import android.util.Log
import android.view.View
import android.view.WindowManager
import android.webkit.WebView
import androidx.activity.result.ActivityResult
import androidx.browser.customtabs.CustomTabsCallback
import androidx.browser.customtabs.CustomTabsClient
import androidx.browser.customtabs.CustomTabsIntent
import androidx.browser.customtabs.CustomTabsServiceConnection
import androidx.browser.customtabs.CustomTabsSession
import androidx.core.content.ContextCompat
import androidx.core.content.FileProvider
import androidx.core.content.pm.ShortcutInfoCompat
import androidx.core.location.LocationManagerCompat
import androidx.core.content.pm.ShortcutManagerCompat
import androidx.core.graphics.drawable.IconCompat
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleOwner
import app.tauri.annotation.ActivityCallback
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.Permission
import app.tauri.annotation.PermissionCallback
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import java.io.File
import java.util.concurrent.atomic.AtomicBoolean
import kotlin.concurrent.thread

@InvokeArg
class PingArgs {
  var value: String? = null
}

@InvokeArg
class DocumentArgs {
  lateinit var uri: String
}

@InvokeArg
class SecretCopyArgs {
  var text: String = ""
  var clearAfterMs: Long = 60_000
}

@InvokeArg
class BarArgs {
  /** "light": light icons (a dark app); "dark": dark icons. */
  var style: String = "dark"
}

@InvokeArg
class ThemeArgs {
  /** "light", "dark" or "system". */
  var theme: String = "system"
}

@InvokeArg
class ShortcutArg {
  lateinit var id: String
  lateinit var title: String
  lateinit var url: String
}

@InvokeArg
class ShortcutsArgs {
  var shortcuts: Array<ShortcutArg> = arrayOf()
}

@InvokeArg
class SecureArgs {
  var on: Boolean = false
}

@InvokeArg
class BrightArgs {
  var on: Boolean = false
}

@InvokeArg
class AwakeArgs {
  var on: Boolean = false
}

@InvokeArg
class LocateArgs {
  var fresh: Boolean = false
}

@InvokeArg
class InAppArgs {
  lateinit var url: String
}

@InvokeArg
class TorchArgs {
  var on: Boolean = false
}

@InvokeArg
class ShareArgs {
  var title: String? = null
  var text: String? = null
  var url: String? = null
  /** A file in the app's cache `share/` directory (src/lib.rs writes it). */
  var path: String? = null
  var mimeType: String? = null
  /** A plaintext key export: shared as an opaque file in a clip marked sensitive. */
  var holdsKeys: Boolean = false
}

/** tauri-plugin-notification's intent extra for the tapped notification's id. */
private const val NOTIFICATION_ID = "NotificationId"

/** DashPay's Android shims (src/lib.rs). ios/Sources/DevicePlugin.swift has the same methods. */
@TauriPlugin(
  permissions = [
    Permission(
      strings = [Manifest.permission.ACCESS_COARSE_LOCATION, Manifest.permission.ACCESS_FINE_LOCATION],
      alias = "location",
    ),
    Permission(
      strings = [Manifest.permission.CAMERA],
      alias = "camera",
    ),
  ],
)
class DevicePlugin(private val activity: Activity) : Plugin(activity) {
  private var webView: WebView? = null
  /** The system bars' and the cutout's insets, in CSS pixels: top, right, bottom, left. */
  private var insets = intArrayOf(0, 0, 0, 0)
  private var shareChosen = false
  /** Taps before shell::mobile listened, for launchNotification. */
  private val pendingTaps = mutableListOf<Int>()
  private var scanner: NativeScanner? = null
  /** UI-thread generation token so `scannerStop` during a camera permission prompt cancels start. */
  private var scannerGeneration: Long = 0L
  private var pendingScannerGen: Long = -1L

  private fun liveScanner(): NativeScanner = scanner ?: NativeScanner(
    activity,
    onCodes = { texts -> trigger("scanned", JSObject().put("texts", org.json.JSONArray(texts))) },
    onLost = { trigger("scannerLost", JSObject()) },
  ).also { scanner = it }

  @Command
  fun scannerStart(invoke: Invoke) {
    activity.runOnUiThread {
      scannerGeneration += 1L
      val mine = scannerGeneration
      if (!activity.packageManager.hasSystemFeature(PackageManager.FEATURE_CAMERA_ANY)) {
        invoke.resolve(JSObject().put("kind", "noCamera"))
        return@runOnUiThread
      }
      if (granted(Manifest.permission.CAMERA)) {
        liveScanner().start(webView, invoke)
      } else {
        pendingScannerGen = mine
        requestPermissionForAlias("camera", invoke, "cameraPermission")
      }
    }
  }

  @PermissionCallback
  private fun cameraPermission(invoke: Invoke) {
    activity.runOnUiThread {
      val cancelled = pendingScannerGen != scannerGeneration
      pendingScannerGen = -1L
      if (cancelled) {
        invoke.resolve(JSObject().put("kind", "unavailable"))
      } else if (granted(Manifest.permission.CAMERA)) {
        liveScanner().start(webView, invoke)
      } else {
        invoke.resolve(JSObject().put("kind", "denied"))
      }
    }
  }

  @Command
  fun scannerStop(invoke: Invoke) {
    activity.runOnUiThread {
      scannerGeneration += 1L
      pendingScannerGen = -1L
      val active = scanner
      if (active == null) {
        invoke.resolve(JSObject())
      } else {
        active.stop { invoke.resolve(JSObject()) }
      }
    }
  }

  @Command
  fun scannerTorch(invoke: Invoke) {
    val on = runCatching { invoke.parseArgs(TorchArgs::class.java).on }.getOrDefault(false)
    activity.runOnUiThread {
      val active = scanner
      if (active == null) {
        invoke.resolve(JSObject().put("on", false))
      } else {
        active.setTorch(on) { actual -> invoke.resolve(JSObject().put("on", actual)) }
      }
    }
  }

  override fun load(webView: WebView) {
    this.webView = webView
    Privacy.attach(activity, webView)
    takeTap(activity.intent)?.let(::tapped)
    // The theme's window background (the renderer's canvas) shows until the page paints: no white flash.
    webView.setBackgroundColor(Color.TRANSPARENT)
    // The web view draws under the system bars (MainActivity's enableEdgeToEdge). Android's web
    // view may report env(safe-area-inset-*) as zero there, so the insets go to the renderer as
    // CSS variables (styles/compact.css reads them first). The keyboard pads the content view, so
    // the web view ends at the keyboard's top edge as adjustResize did.
    val content = activity.findViewById<View>(android.R.id.content)
    ViewCompat.setOnApplyWindowInsetsListener(content) { view, all ->
      val bars = all.getInsets(WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout())
      val ime = all.getInsets(WindowInsetsCompat.Type.ime())
      val density = activity.resources.displayMetrics.density
      val keyboard = ime.bottom > bars.bottom
      view.setPadding(0, 0, 0, if (keyboard) ime.bottom else 0)
      insets = intArrayOf(
        kotlin.math.ceil(bars.top / density).toInt(),
        kotlin.math.ceil(bars.right / density).toInt(),
        if (keyboard) 0 else kotlin.math.ceil(bars.bottom / density).toInt(),
        kotlin.math.ceil(bars.left / density).toInt(),
      )
      pushInsets()
      all
    }
    ViewCompat.requestApplyInsets(content)
    Presence(activity) { trigger("presence", JSObject().put("state", it)) }.start()
  }

  /** A new page (a reload) starts without the variables: send them again. */
  override fun onWebViewHistoryChanged(webView: WebView) {
    pushInsets()
  }

  private fun pushInsets() {
    val names = arrayOf("top", "right", "bottom", "left")
    val js = names.indices.joinToString("") {
      "s.setProperty('--native-safe-${names[it]}','${insets[it]}px');"
    }
    webView?.post {
      // Run at a page's start the root element may not exist yet: set them again once it does.
      webView?.evaluateJavascript(
        "(function(){var a=function(){var s=document.documentElement&&document.documentElement.style;if(s){$js}};" +
          "a();if(document.readyState==='loading')document.addEventListener('DOMContentLoaded',a,{once:true});})()",
        null,
      )
    }
  }

  @Command
  fun ping(invoke: Invoke) {
    val args = invoke.parseArgs(PingArgs::class.java)
    invoke.resolve(JSObject().put("value", args.value ?: ""))
  }

  /** The secret copy still on the clipboard: known by its description's timestamp (Android 8+) or, below, its text. */
  private class CopiedSecret(val stamp: Long?, val text: String?, val due: Long)
  private var copiedSecret: CopiedSecret? = null
  private var focusWatched = false
  private val clipboardHandler = Handler(Looper.getMainLooper())
  private val clearSecret = Runnable { clearSecretIfDue() }

  /**
   * Clears the secret copy once it is due, if the clipboard still holds it. Android 10+ lets only
   * the app in focus read the clipboard: there, away (or behind a prompt), nothing is read and the
   * next focus tries again; older versions clear it in the background. Only the description is compared, so Android 12+ shows no "pasted" toast.
   */
  private fun clearSecretIfDue() {
    val ours = copiedSecret ?: return
    if (SystemClock.uptimeMillis() < ours.due) return
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q && !activity.hasWindowFocus()) return
    val board = ContextCompat.getSystemService(activity, ClipboardManager::class.java) ?: return
    copiedSecret = null
    val still = if (ours.stamp != null) {
      Build.VERSION.SDK_INT >= Build.VERSION_CODES.O && board.primaryClipDescription?.timestamp == ours.stamp
    } else {
      board.primaryClip?.takeIf { it.itemCount > 0 }?.getItemAt(0)?.text?.toString() == ours.text
    }
    if (!still) return
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) board.clearPrimaryClip() else board.setPrimaryClip(ClipData.newPlainText("", ""))
  }

  /**
   * A secret (a key) on the clipboard: marked sensitive, so Android 13+ leaves it out of its
   * clipboard preview and keyboards out of their suggestions (the same extra, by name, below
   * 13), and cleared after `clearAfterMs` if the clipboard still holds it (at the app's next
   * focus when it is away then).
   */
  @Command
  fun copySecret(invoke: Invoke) {
    val args = invoke.parseArgs(SecretCopyArgs::class.java)
    activity.runOnUiThread {
      val board = ContextCompat.getSystemService(activity, ClipboardManager::class.java)
      if (board == null) return@runOnUiThread invoke.reject("no clipboard")
      val clip = ClipData.newPlainText("", args.text)
      clip.description.extras = PersistableBundle().apply { putBoolean(SENSITIVE_EXTRA, true) }
      board.setPrimaryClip(clip)
      val stamp = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) board.primaryClipDescription?.timestamp?.takeIf { it > 0 } else null
      val due = SystemClock.uptimeMillis() + args.clearAfterMs.coerceAtLeast(1_000)
      copiedSecret = CopiedSecret(stamp, if (stamp == null) args.text else null, due)
      if (!focusWatched) {
        focusWatched = true
        activity.window.decorView.viewTreeObserver.addOnWindowFocusChangeListener { focused -> if (focused) clearSecretIfDue() }
      }
      clipboardHandler.removeCallbacks(clearSecret)
      clipboardHandler.postAtTime(clearSecret, due)
      invoke.resolve()
    }
  }

  /** Whether the clipboard holds text, from its description alone: no read, so no "pasted" toast. */
  @Command
  fun pasteHint(invoke: Invoke) {
    activity.runOnUiThread {
      val board = ContextCompat.getSystemService(activity, ClipboardManager::class.java)
      val description = board?.primaryClipDescription
      val hasText = description != null &&
        (description.hasMimeType(ClipDescription.MIMETYPE_TEXT_PLAIN) || description.hasMimeType(ClipDescription.MIMETYPE_TEXT_HTML))
      invoke.resolve(JSObject().put("hasText", hasText))
    }
  }

  /**
   * The clipboard's text, read on the user's tap while the app is in front (Android 10+ allows
   * no other read; 12+ shows its "pasted" toast). No text: no `text`, as on iOS; an image or a
   * file (a `content:` or `file:` item) is not text, and is never opened. The web view's own
   * `navigator.clipboard.readText` is refused in an Android web view.
   */
  @Command
  fun pasteText(invoke: Invoke) {
    activity.runOnUiThread {
      val board = ContextCompat.getSystemService(activity, ClipboardManager::class.java)
      val item = board?.primaryClip?.takeIf { it.itemCount > 0 }?.getItemAt(0)
      val text = item?.text?.toString()
        ?: item?.uri?.takeIf { it.scheme !in setOf("content", "file", "android.resource") }?.toString()
      invoke.resolve(if (text.isNullOrEmpty()) JSObject() else JSObject().put("text", text))
    }
  }

  /**
   * The document a picker answered with, as a descriptor the caller owns, and its name. The picker is
   * another app: only another app's document is opened, never one of our own files it may name.
   */
  @Command
  fun openDocument(invoke: Invoke) {
    val uri = Uri.parse(invoke.parseArgs(DocumentArgs::class.java).uri)
    // An authority may carry a user ("0@org…"), which the resolver drops.
    if (uri.scheme != "content" || uri.authority.orEmpty().substringAfterLast('@').startsWith(activity.packageName)) {
      invoke.reject("not a document")
      return
    }
    // A cloud document that never comes is given up, though its app may not hear it: one that comes
    // later is closed.
    val late = CancellationSignal()
    val answered = AtomicBoolean()
    val giveUp = Handler(Looper.getMainLooper())
    giveUp.postDelayed({
      late.cancel()
      if (answered.compareAndSet(false, true)) invoke.reject("the document did not open")
    }, DOCUMENT_WAIT_MS)
    thread(name = "dw-document") {
      try {
        val name = activity.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null, late)
          ?.use { if (it.moveToFirst()) it.getString(0) else null }
        val file = activity.contentResolver.openFileDescriptor(uri, "r", late) ?: throw java.io.IOException("no document")
        if (answered.compareAndSet(false, true)) invoke.resolve(JSObject().put("fd", file.detachFd()).put("name", name ?: ""))
        else file.close()
      } catch (e: Exception) {
        if (answered.compareAndSet(false, true)) invoke.reject(e.message ?: "the document did not open")
      } finally {
        giveUp.removeCallbacksAndMessages(null)
      }
    }
  }

  /** Whether the activity is resumed (shell::mobile's Auto-Lock in the background). */
  @Command
  fun foreground(invoke: Invoke) {
    activity.runOnUiThread {
      val resumed = (activity as? androidx.lifecycle.LifecycleOwner)?.lifecycle?.currentState
        ?.isAtLeast(androidx.lifecycle.Lifecycle.State.RESUMED) == true
      invoke.resolve(JSObject().put("active", resumed))
    }
  }

  /**
   * The ids of the notifications tapped before shell::mobile listened (the one that started the
   * app), once. A tap's intent carries only the id: tauri-plugin-notification never fills the
   * notification object its own event reports.
   */
  @Command
  fun launchNotification(invoke: Invoke) {
    activity.runOnUiThread {
      takeTap(activity.intent)?.let(pendingTaps::add)
      val ids = org.json.JSONArray(pendingTaps)
      pendingTaps.clear()
      invoke.resolve(JSObject().put("ids", ids))
    }
  }

  /** How the last run ended ([lastExit]); iOS reports it later, through `exitReport`. */
  @Command
  fun exitReports(invoke: Invoke) {
    invoke.resolve(JSObject().put("reports", org.json.JSONArray(listOfNotNull(lastExit(activity)))))
  }

  /**
   * The app brought back by an intent (a notification, a link, the launcher's icon): with the in-app
   * browser open the user had left it, not closed it (Presence). A notification's tap is reported.
   */
  override fun onNewIntent(intent: Intent) {
    Presence.cameBackByIntent()
    takeTap(intent)?.let(::tapped)
  }

  private fun tapped(id: Int) {
    if (hasListener("notificationTap")) {
      trigger("notificationTap", JSObject().put("id", id))
    } else {
      pendingTaps.add(id)
    }
  }

  /** The tapped notification's id in `intent`, removed so it is reported once. */
  private fun takeTap(intent: Intent?): Int? {
    val id = intent?.getIntExtra(NOTIFICATION_ID, Int.MIN_VALUE) ?: return null
    intent.removeExtra(NOTIFICATION_ID)
    return id.takeIf { it != Int.MIN_VALUE }
  }

  /** What this device has. */
  @Command
  fun info(invoke: Invoke) {
    val vibrator = ContextCompat.getSystemService(activity, Vibrator::class.java)
    val ret = JSObject()
    ret.put("haptics", vibrator?.hasVibrator() == true)
    ret.put("camera", activity.packageManager.hasSystemFeature(PackageManager.FEATURE_CAMERA_ANY))
    // The web view does not follow the system font size by itself: the renderer scales its type.
    ret.put("textScale", activity.resources.configuration.fontScale.toDouble())
    biometricKind()?.let { ret.put("biometricKind", it) }
    invoke.resolve(ret)
  }

  /**
   * What the phone's biometric reads, from its hardware: "fingerprint" or "face" where it has only
   * that one; nothing (the renderer names it generically) where it has both, iris, or none, since
   * Android does not say which one a strong-biometric prompt will offer.
   */
  private fun biometricKind(): String? {
    val pm = activity.packageManager
    val fingerprint = pm.hasSystemFeature(PackageManager.FEATURE_FINGERPRINT)
    val face = Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q && pm.hasSystemFeature(PackageManager.FEATURE_FACE)
    val iris = Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q && pm.hasSystemFeature(PackageManager.FEATURE_IRIS)
    return when {
      fingerprint && !face && !iris -> "fingerprint"
      face && !fingerprint && !iris -> "face"
      else -> null
    }
  }

  @Command
  fun setStatusBar(invoke: Invoke) {
    val args = invoke.parseArgs(BarArgs::class.java)
    activity.runOnUiThread {
      val controller = WindowCompat.getInsetsController(activity.window, activity.window.decorView)
      val darkIcons = args.style != "light"
      controller.isAppearanceLightStatusBars = darkIcons
      controller.isAppearanceLightNavigationBars = darkIcons
      invoke.resolve()
    }
  }

  /** The app's night mode: the window background now and, from Android 12, the launch screen of
   * the next start (the system keeps the application night mode). */
  @Command
  fun setTheme(invoke: Invoke) {
    val args = invoke.parseArgs(ThemeArgs::class.java)
    activity.runOnUiThread {
      val night = when (args.theme) {
        "dark" -> true
        "light" -> false
        // The system's own setting, not this app's configuration (which a forced mode overrides).
        else -> (android.content.res.Resources.getSystem().configuration.uiMode and
          Configuration.UI_MODE_NIGHT_MASK) == Configuration.UI_MODE_NIGHT_YES
      }
      if (Build.VERSION.SDK_INT >= 31) {
        val mode = when (args.theme) {
          "dark" -> UiModeManager.MODE_NIGHT_YES
          "light" -> UiModeManager.MODE_NIGHT_NO
          else -> UiModeManager.MODE_NIGHT_AUTO
        }
        activity.getSystemService(UiModeManager::class.java)?.setApplicationNightMode(mode)
      }
      // The renderer's canvas colours, as in the app's res/values*/colors.xml (dw_canvas).
      activity.window.setBackgroundDrawable(ColorDrawable(if (night) 0xFF0D0D0F.toInt() else 0xFFF7F7F7.toInt()))
      invoke.resolve()
    }
  }

  /** The launcher's long-press shortcuts, titled in the user's language (dynamic, so the
   * renderer's catalog names them; each opens its link in this activity). */
  @Command
  fun setShortcuts(invoke: Invoke) {
    val args = invoke.parseArgs(ShortcutsArgs::class.java)
    val shortcuts = args.shortcuts.map { s ->
      val icon = activity.resources.getIdentifier("ic_shortcut_${s.id}", "drawable", activity.packageName)
      val intent = Intent(Intent.ACTION_VIEW, Uri.parse(s.url)).setPackage(activity.packageName)
      ShortcutInfoCompat.Builder(activity, s.id)
        .setShortLabel(s.title)
        .setIntent(intent)
        .apply { if (icon != 0) setIcon(IconCompat.createWithResource(activity, icon)) }
        .build()
    }
    ShortcutManagerCompat.setDynamicShortcuts(activity, shortcuts)
    invoke.resolve()
  }

  /** FLAG_SECURE: no screenshots, recordings, casting or app-switcher thumbnail. Answers once set. */
  @Command
  fun setSecure(invoke: Invoke) {
    val args = invoke.parseArgs(SecureArgs::class.java)
    activity.runOnUiThread {
      Privacy.secureScreen(args.on)
      val held = !args.on && Privacy.holdsSecure()
      if (args.on) {
        activity.window.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
      } else if (!held) {
        activity.window.clearFlags(WindowManager.LayoutParams.FLAG_SECURE)
      }
      val set = activity.window.attributes.flags and WindowManager.LayoutParams.FLAG_SECURE != 0
      if (set == args.on || held) invoke.resolve() else invoke.reject("the window did not take FLAG_SECURE")
    }
  }

  /** The renderer drew the app's return (the lock screen, or the app): the cover over it goes once that frame is on screen. */
  @Command
  fun uncover(invoke: Invoke) {
    Privacy.uncover()
    invoke.resolve()
  }

  /** The app's page in the system settings (a permission the user refused). */
  @Command
  fun openAppSettings(invoke: Invoke) {
    activity.runOnUiThread {
      val intent = Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", activity.packageName, null))
      val opened = runCatching { activity.startActivity(intent) }.isSuccess
      invoke.resolve(JSObject().put("opened", opened))
    }
  }

  /** The system's location switch (location off for the whole phone). */
  @Command
  fun openLocationSettings(invoke: Invoke) {
    activity.runOnUiThread {
      val opened = runCatching { activity.startActivity(Intent(Settings.ACTION_LOCATION_SOURCE_SETTINGS)) }.isSuccess
      invoke.resolve(JSObject().put("opened", opened))
    }
  }

  /**
   * Full brightness and the screen kept on while `on` (a gift card's code at a till). The window's
   * override applies only while the window shows: the user's brightness is back whenever the app
   * leaves, and full again on return while the view is still open.
   */
  @Command
  fun setScreenBright(invoke: Invoke) {
    val args = invoke.parseArgs(BrightArgs::class.java)
    activity.runOnUiThread {
      val window = activity.window
      val attributes = window.attributes
      attributes.screenBrightness = if (args.on) {
        WindowManager.LayoutParams.BRIGHTNESS_OVERRIDE_FULL
      } else {
        WindowManager.LayoutParams.BRIGHTNESS_OVERRIDE_NONE
      }
      window.attributes = attributes
      bright = args.on
      keepScreen()
      invoke.resolve()
    }
  }

  private var bright = false
  private var awake = false
  private var saverWatched = false

  /** The screen on while a long catch-up runs, unless Battery Saver is on. Android ends it by itself while the app is away. */
  @Command
  fun setKeepAwake(invoke: Invoke) {
    val args = invoke.parseArgs(AwakeArgs::class.java)
    activity.runOnUiThread {
      awake = args.on
      if (awake && !saverWatched) {
        saverWatched = true
        val saver = object : BroadcastReceiver() {
          override fun onReceive(context: Context, intent: Intent) = keepScreen()
        }
        ContextCompat.registerReceiver(
          activity, saver, IntentFilter(PowerManager.ACTION_POWER_SAVE_MODE_CHANGED), ContextCompat.RECEIVER_NOT_EXPORTED,
        )
      }
      keepScreen()
      invoke.resolve(screenKept())
    }
  }

  private var kept = false
  private var keptChange = 0L

  private fun screenKept() = JSObject().put("on", kept).put("change", keptChange)

  private fun keepScreen() {
    val saving = ContextCompat.getSystemService(activity, PowerManager::class.java)?.isPowerSaveMode == true
    val keeps = awake && !saving
    if (keeps != kept) {
      kept = keeps
      keptChange += 1
      trigger("screenKept", screenKept())
    }
    if (bright || keeps) {
      activity.window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
    } else {
      activity.window.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
    }
  }

  /** Whether the connection may charge for data; yes without one. */
  @Command
  fun metered(invoke: Invoke) {
    val network = ContextCompat.getSystemService(activity, ConnectivityManager::class.java)
    val none = network?.activeNetwork == null
    invoke.resolve(JSObject().put("metered", none || network?.isActiveNetworkMetered != false).put("none", none))
  }

  /**
   * One location fix, asked of the OS on every call. Precise and approximate are asked together, so
   * Android 12+ offers the choice; with only approximate granted each call asks again (the system's
   * upgrade dialog, or its answer at once once the user has declined it), and approximate is used
   * when that is all there is. "Only this time" gone: asked again. Refused this time: "dismissed"
   * (the next call asks again); refused for good: "denied", and the renderer offers Settings.
   * Not `fresh`: the last known fix at once when it is at most 2 minutes old (`recent`); `fresh`:
   * only a new one.
   */
  @Command
  fun locate(invoke: Invoke) {
    // Location off for the whole phone: no app setting turns it back on, so no prompt and no Settings.
    if (!locationOn()) {
      invoke.resolve(JSObject().put("kind", "off"))
      return
    }
    val fresh = runCatching { invoke.parseArgs(LocateArgs::class.java).fresh }.getOrDefault(false)
    val coarse = granted(Manifest.permission.ACCESS_COARSE_LOCATION)
    val fine = granted(Manifest.permission.ACCESS_FINE_LOCATION)
    if (fine || coarse) locationAsks.granted()
    when {
      fine -> fix(invoke)
      // The background request after a recent answer never prompts.
      fresh && coarse -> fix(invoke)
      fresh -> invoke.resolve(JSObject().put("kind", "unavailable"))
      else -> {
        locationAsks.start(shouldAskAgain())
        requestPermissionForAlias("location", invoke, "locationPermission")
      }
    }
  }

  /** Whether the OS would show a refused location permission's dialog again (it was refused once). */
  private fun shouldAskAgain() =
    ActivityCompat.shouldShowRequestPermissionRationale(activity, Manifest.permission.ACCESS_COARSE_LOCATION)

  /** The location permission requests (LocatePermission.kt). */
  private val locationAsks = LocationAsks(
    SystemClock::elapsedRealtime,
    object : RefusalMemory {
      private val prefs get() = activity.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
      override var askAgainSeen: Boolean
        get() = prefs.getBoolean(LOCATION_ASK_AGAIN_SEEN, false)
        set(value) = prefs.edit().putBoolean(LOCATION_ASK_AGAIN_SEEN, value).apply()
    },
  )

  @PermissionCallback
  private fun locationPermission(invoke: Invoke) {
    if (granted(Manifest.permission.ACCESS_FINE_LOCATION) || granted(Manifest.permission.ACCESS_COARSE_LOCATION)) {
      locationAsks.granted()
      fix(invoke)
    } else {
      // Only a refusal for good leads to Settings (LocatePermission.kt).
      val forGood = locationAsks.refusedForGood(shouldAskAgain())
      invoke.resolve(JSObject().put("kind", if (forGood) "denied" else "dismissed"))
    }
  }

  private fun locationOn(): Boolean {
    val manager = ContextCompat.getSystemService(activity, LocationManager::class.java) ?: return true
    return LocationManagerCompat.isLocationEnabled(manager)
  }

  private fun granted(permission: String) =
    ContextCompat.checkSelfPermission(activity, permission) == PackageManager.PERMISSION_GRANTED

  private fun fix(invoke: Invoke) {
    val fresh = runCatching { invoke.parseArgs(LocateArgs::class.java).fresh }.getOrDefault(false)
    val manager = ContextCompat.getSystemService(activity, LocationManager::class.java)
    val plan = if (manager == null || !LocationManagerCompat.isLocationEnabled(manager)) {
      null
    } else {
      locatePlan(
        Build.VERSION.SDK_INT,
        fine = granted(Manifest.permission.ACCESS_FINE_LOCATION),
        has = { LocationManagerCompat.hasProvider(manager, it) },
        enabled = manager::isProviderEnabled,
      )
    }
    if (manager == null || plan == null) {
      invoke.resolve(JSObject().put("kind", if (locationOn()) "unavailable" else "off"))
      return
    }
    val main = Handler(Looper.getMainLooper())
    val race = LocateRace(gpsLater = plan.gpsAfterMs != null)
    val cancels = mutableListOf<CancellationSignal>()
    val answer = { at: Location?, recent: Boolean ->
      cancels.forEach { it.cancel() }
      if (at == null) {
        invoke.resolve(JSObject().put("kind", "unavailable"))
      } else {
        invoke.resolve(
          JSObject().put("kind", "found").put("lat", at.latitude).put("lon", at.longitude).put("recent", recent),
        )
      }
    }
    // The newest fix the OS kept from the providers this request asks.
    val lastKnown = {
      listOfNotNull(plan.first, if (plan.gpsAfterMs != null) GPS else null)
        .mapNotNull { runCatching { manager.getLastKnownLocation(it) }.getOrNull() }
        .maxByOrNull { it.elapsedRealtimeNanos }
    }
    val last = lastKnown()
    // A recent last fix answers at once; the renderer then asks for a new one (`fresh`).
    if (!fresh && last != null && SystemClock.elapsedRealtimeNanos() - last.elapsedRealtimeNanos <= RECENT_FIX_NANOS) {
      race.fix()
      answer(last, true)
      return
    }
    fun ask(provider: String, highAccuracy: Boolean, gpsLater: Boolean) {
      val cancel = CancellationSignal().also { cancels += it }
      race.asked(gps = gpsLater)
      val heard = { at: Location? ->
        if (at != null) {
          if (race.fix()) answer(at, false)
        } else {
          when (race.none()) {
            AfterNone.ASK_GPS_NOW -> ask(GPS, highAccuracy = false, gpsLater = true)
            AfterNone.UNAVAILABLE -> answer(null, false)
            AfterNone.WAIT -> Unit
          }
        }
      }
      // A refused or missing provider is an answer with no fix, never a press left waiting.
      try {
        currentLocation(manager, provider, highAccuracy, cancel, heard)
      } catch (e: RuntimeException) {
        heard(null)
      }
    }
    main.post {
      ask(plan.first, plan.highAccuracy, gpsLater = false)
      plan.gpsAfterMs?.let { wait ->
        main.postDelayed({ if (race.gpsStillToAsk()) ask(GPS, highAccuracy = false, gpsLater = true) }, wait)
      }
      main.postDelayed({
        // A fresh request that heard nothing new leaves the recent answer as it is.
        if (race.timeUp()) answer(if (fresh) null else lastKnown(), false)
      }, LOCATE_TIMEOUT_MS)
    }
  }

  /** One fix from `provider`; at high accuracy (Android 12+), fused may turn GPS on. */
  private fun currentLocation(
    manager: LocationManager,
    provider: String,
    highAccuracy: Boolean,
    cancel: CancellationSignal,
    heard: (Location?) -> Unit,
  ) {
    val executor = ContextCompat.getMainExecutor(activity)
    if (highAccuracy && Build.VERSION.SDK_INT >= 31) {
      val request = LocationRequest.Builder(0L)
        .setQuality(LocationRequest.QUALITY_HIGH_ACCURACY)
        .setDurationMillis(LOCATE_TIMEOUT_MS)
        .build()
      manager.getCurrentLocation(provider, request, cancel, executor) { heard(it) }
    } else {
      LocationManagerCompat.getCurrentLocation(manager, provider, cancel, executor) { heard(it) }
    }
  }

  private var tabConnection: CustomTabsServiceConnection? = null
  private var tabRequest = 0

  /**
   * An https page dw-app built (a Buy Dash provider) in a Custom Tab over the app: the user stays
   * in the app and comes back with back or the tab's close button. The tab's session reports when
   * it shows and hides, so a purchase that takes minutes is time in the app (Presence).
   */
  @Command
  fun openInApp(invoke: Invoke) {
    val args = invoke.parseArgs(InAppArgs::class.java)
    val url = Uri.parse(args.url)
    if (url.scheme != "https") {
      invoke.reject("only https pages open in the app")
      return
    }
    activity.runOnUiThread {
      val request = ++tabRequest
      var launched = false
      val launch = launch@{ session: CustomTabsSession? ->
        if (!launched) {
          launched = true
          // A newer page opens instead, or the user left before the browser answered: nothing opens.
          val left = (activity as? LifecycleOwner)?.lifecycle?.currentState?.isAtLeast(Lifecycle.State.STARTED) == false
          if (request != tabRequest || left) return@launch invoke.resolve()
          val builder = if (session != null) CustomTabsIntent.Builder(session) else CustomTabsIntent.Builder()
          runCatching { builder.setShowTitle(true).build().launchUrl(activity, url) }
            .onSuccess {
              // With a session the tab is a cover that says when it hides; without one, leaving.
              Presence.openedBrowser(session = session != null)
              invoke.resolve()
            }
            .onFailure { invoke.reject(it.message ?: "no browser") }
        }
      }
      tabConnection?.let { runCatching { activity.unbindService(it) } }
      tabConnection = null
      val provider = CustomTabsClient.getPackageName(activity, null)
      val connection = object : CustomTabsServiceConnection() {
        override fun onCustomTabsServiceConnected(name: ComponentName, client: CustomTabsClient) {
          // The browser reconnects the service when its process restarts: the tab is already open.
          if (launched) return
          val session = client.newSession(object : CustomTabsCallback() {
            override fun onNavigationEvent(navigationEvent: Int, extras: Bundle?) {
              Log.d(TAG, "in-app browser event $navigationEvent")
              when (navigationEvent) {
                TAB_SHOWN -> Presence.browserShown()
                TAB_HIDDEN -> Presence.browserHidden()
              }
            }
          })
          if (session == null) Log.w(TAG, "in-app browser: no session; the app counts as away while it is open")
          activity.runOnUiThread { launch(session) }
        }

        override fun onServiceDisconnected(name: ComponentName) {}
      }
      val bound = provider != null && runCatching {
        CustomTabsClient.bindCustomTabsService(activity, provider, connection)
      }.getOrDefault(false)
      if (bound) {
        tabConnection = connection
        // A browser that never answers the binding still opens the page, without a session.
        Handler(Looper.getMainLooper()).postDelayed({ launch(null) }, TAB_CONNECT_MS)
      } else {
        launch(null)
      }
    }
  }

  /** The share sheet; answers "shared" when the user picked a target, "cancelled" otherwise. */
  @Command
  fun share(invoke: Invoke) {
    val args = invoke.parseArgs(ShareArgs::class.java)
    val send = Intent(Intent.ACTION_SEND)
    val text = listOfNotNull(args.text, args.url).joinToString("\n")
    if (text.isNotEmpty()) send.putExtra(Intent.EXTRA_TEXT, text)
    args.title?.let { send.putExtra(Intent.EXTRA_SUBJECT, it) }
    val path = args.path
    if (path != null) {
      val uri: Uri = FileProvider.getUriForFile(activity, "${activity.packageName}.dwshare", File(path))
      send.putExtra(Intent.EXTRA_STREAM, uri)
      if (args.holdsKeys) {
        // Private keys in plain text. The chooser's own Copy action has no public switch: an
        // opaque type gives it no text to preview or copy, and the clip it would copy is marked
        // sensitive, which keeps it out of clipboard previews and keyboard clipboard history.
        send.type = "application/octet-stream"
        send.clipData = ClipData.newRawUri(null, uri).also { clip ->
          clip.description.extras = PersistableBundle().apply { putBoolean(SENSITIVE_EXTRA, true) }
        }
      } else {
        send.type = args.mimeType ?: "application/octet-stream"
      }
      send.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
    } else {
      send.type = "text/plain"
    }
    // The chooser tells which target was picked through this broadcast; its own result does not.
    val action = "${activity.packageName}.DW_SHARE_CHOSEN"
    shareChosen = false
    val receiver = object : BroadcastReceiver() {
      override fun onReceive(context: Context, intent: Intent) {
        shareChosen = true
      }
    }
    ContextCompat.registerReceiver(activity, receiver, IntentFilter(action), ContextCompat.RECEIVER_NOT_EXPORTED)
    chosenReceiver?.let { runCatching { activity.unregisterReceiver(it) } }
    chosenReceiver = receiver
    pendingShare = invoke
    val flags = PendingIntent.FLAG_UPDATE_CURRENT or
      (if (Build.VERSION.SDK_INT >= 31) PendingIntent.FLAG_MUTABLE else 0)
    val callback = PendingIntent.getBroadcast(
      activity, 0, Intent(action).setPackage(activity.packageName), flags,
    )
    val chooser = Intent.createChooser(send, args.title, callback.intentSender)
    startActivityForResult(invoke, chooser, "shareClosed")
  }

  private var chosenReceiver: BroadcastReceiver? = null

  private var pendingShare: Invoke? = null

  @ActivityCallback
  fun shareClosed(invoke: Invoke, result: ActivityResult) {
    // The chosen-target broadcast can land just after the chooser closes: give it a moment.
    Handler(Looper.getMainLooper()).postDelayed({ finishShare() }, 300)
  }

  private fun finishShare() {
    chosenReceiver?.let { runCatching { activity.unregisterReceiver(it) } }
    chosenReceiver = null
    pendingShare?.resolve(JSObject().put("outcome", if (shareChosen) "shared" else "cancelled"))
    pendingShare = null
  }

  /** The activity goes with the chooser still open: the call answers "cancelled" rather than never. */
  override fun onDestroy() {
    scanner?.destroy()
    scanner = null
    shareChosen = false
    finishShare()
    tabConnection?.let { runCatching { activity.unbindService(it) } }
    tabConnection = null
  }

  private companion object {
    const val TAG = "dw-device"

    /** Longest wait for a fix before the last known one (or none) answers. */
    const val LOCATE_TIMEOUT_MS = 10_000L

    /** Longest wait for a picked document to open. */
    const val DOCUMENT_WAIT_MS = 60_000L
    const val RECENT_FIX_NANOS = 120_000_000_000L
    /** The plugin's SharedPreferences (app data is never backed up). */
    const val PREFS = "dw-device"
    const val LOCATION_ASK_AGAIN_SEEN = "location-ask-again-seen"

    /** Longest wait for the browser's Custom Tabs service before the tab opens without a session. */
    const val TAB_CONNECT_MS = 3_000L

    /** `ClipDescription.EXTRA_IS_SENSITIVE` (API 33); the same name was honoured by keyboards before it. */
    const val SENSITIVE_EXTRA = "android.content.extra.IS_SENSITIVE"
  }
}
