package org.dash.wallet.mobile

import android.content.Intent
import android.content.pm.ActivityInfo
import android.content.res.Configuration
import android.nfc.NfcAdapter
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.util.Log
import android.view.View
import android.webkit.WebView
import androidx.activity.OnBackPressedCallback
import androidx.activity.enableEdgeToEdge
import androidx.lifecycle.Lifecycle

class MainActivity : TauriActivity() {
  private var webView: WebView? = null
  private var fontScale = 0f
  private var densityDpi = 0
  private val main = Handler(Looper.getMainLooper())
  private var resumes = 0L

  override fun onCreate(savedInstanceState: Bundle?) {
    enableEdgeToEdge()
    lockPhoneToPortrait(resources.configuration)
    fontScale = resources.configuration.fontScale
    densityDpi = resources.configuration.densityDpi
    // Back goes back in the renderer while it has somewhere to go (its history guard,
    // navigation.ts's installSystemBack); with nothing left, it sends the app to the background, as
    // Android 12+ does for a launcher's root activity, instead of finishing it (which ends the
    // process): the wallet keeps syncing and the next open is warm. The page's own history.back()
    // is asked, not the web view's: Chromium skips a history entry the page added without a tap
    // (the guard put back after a back), so canGoBack() would say no with pages still to go back
    // to. Tauri's AppPlugin, which goes back while canGoBack(), runs before this when it can.
    onBackPressedDispatcher.addCallback(this, object : OnBackPressedCallback(true) {
      override fun handleOnBackPressed() {
        val view = webView
        if (view == null) {
          moveTaskToBack(true)
          return
        }
        view.evaluateJavascript(BACK) { went -> if (went != "true") moveTaskToBack(true) }
      }
    })
    openTagAsLink(intent)
    super.onCreate(savedInstanceState)
  }

  // An NFC tag's link takes the way of a tapped one: the deep-link plugin hears only VIEW.
  private fun openTagAsLink(intent: Intent?) {
    if (intent?.action == NfcAdapter.ACTION_NDEF_DISCOVERED) intent.action = Intent.ACTION_VIEW
  }

  // A phone stays in portrait (the compact layout is built for it); a tablet turns freely.
  private fun lockPhoneToPortrait(config: Configuration) {
    requestedOrientation = if (config.smallestScreenWidthDp < 600) {
      ActivityInfo.SCREEN_ORIENTATION_PORTRAIT
    } else {
      ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED
    }
  }

  // A screen this activity opens for a result (the share chooser, the web view's file and photo
  // picker, the camera) is the app's own: the stop that follows is not leaving (Auto-Lock).
  @Deprecated("Activity Result API callers end here too")
  override fun startActivityForResult(intent: Intent, requestCode: Int, options: Bundle?) {
    @Suppress("DEPRECATION")
    super.startActivityForResult(intent, requestCode, options)
    // startActivity comes here too, with no request code: another app (Settings, maps) is leaving.
    if (requestCode >= 0) org.dash.wallet.device.Presence.openedOwnScreen()
  }

  override fun onResume() {
    super.onResume()
    watchResume()
  }

  // A resume must show the page and take input: the web view is asked to draw its current state
  // and to answer a script. Silent after RESUME_WAIT_MS, it is shown again (a visibility cycle
  // brings its compositor output back). No reload: the renderer cannot say a payment is going out.
  private fun watchResume() {
    val view = webView ?: return
    val resume = ++resumes
    var drew = false
    var answered = false
    view.postVisualStateCallback(resume, object : WebView.VisualStateCallback() {
      override fun onComplete(requestId: Long) {
        if (requestId == resume) drew = true
      }
    })
    view.evaluateJavascript("0") { answered = true }
    main.postDelayed({
      if (resume != resumes || (drew && answered) || !lifecycle.currentState.isAtLeast(Lifecycle.State.RESUMED)) {
        return@postDelayed
      }
      Log.w(TAG, "resume: web view silent after $RESUME_WAIT_MS ms (drew=$drew, answered=$answered); showing it again")
      view.visibility = View.INVISIBLE
      view.visibility = View.VISIBLE
      view.invalidate()
    }, RESUME_WAIT_MS)
  }

  override fun onWebViewCreate(webView: WebView) {
    this.webView = webView
    super.onWebViewCreate(webView)
  }

  // The activity keeps running through text and display size changes (AndroidManifest's
  // configChanges): a new activity would get a second web view, and the plugins would stay with
  // the first. The renderer reads the OS text size at start, so a change is handed to it; the web
  // view takes a new display size only with a new view size, so it is resized for a frame.
  override fun onConfigurationChanged(newConfig: Configuration) {
    super.onConfigurationChanged(newConfig)
    lockPhoneToPortrait(newConfig)
    if (newConfig.fontScale != fontScale) {
      fontScale = newConfig.fontScale
      webView?.evaluateJavascript("dispatchEvent(new CustomEvent('dw-text-scale', { detail: $fontScale }))", null)
    }
    if (newConfig.densityDpi != densityDpi) {
      densityDpi = newConfig.densityDpi
      webView?.let { view ->
        view.post {
          view.layout(view.left, view.top, view.right, view.bottom - 1)
          view.requestLayout()
        }
      }
    }
  }

  private companion object {
    const val TAG = "dw-shell"
    const val RESUME_WAIT_MS = 2000L
    const val BACK = "history.state && history.state['dw-back'] ? (history.back(), true) : false"
  }

  // The latest intent is the activity's: a notification tapped after the process died restores the
  // task's activity with its old intent and hands the tap over here, before the plugins load
  // (DevicePlugin reads it in load).
  override fun onNewIntent(intent: Intent) {
    openTagAsLink(intent)
    setIntent(intent)
    super.onNewIntent(intent)
  }
}
