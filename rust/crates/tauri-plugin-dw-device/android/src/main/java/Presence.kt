package org.dash.wallet.device

import android.app.Activity
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.os.Handler
import android.os.Looper
import android.view.ViewTreeObserver
import androidx.core.content.ContextCompat
import androidx.lifecycle.DefaultLifecycleObserver
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleOwner

/**
 * Whether the user is in the app, for shell::mobile's Auto-Lock (the `presence` event, as on iOS).
 * The shell keeps every clock: nothing here reads the time.
 * - `front`: in the app. Sent on every start after a stop, even when the last word was `front`, so
 *   the shell decides every return.
 * - `covered`: a surface of the app's own is over it: a system one while the window lacks focus
 *   (the fingerprint prompt, a permission dialog, the notification shade), or a screen the app
 *   opened for a result (the share chooser, the photo picker). The shell bounds it.
 * - `browsing`: the in-app browser with a Custom Tabs session is over the app, the user in it
 *   (a purchase). The shell bounds it with its own, longer allowance.
 * - `away`: the user left: home, another app, the lock screen, a sessionless in-app browser.
 *   Under a cover or the browser it is also sent as soon as there is a sign the user left it: the screen went
 *   off, the tab hid with no return to the app, or the tab showed again after it hid (the user
 *   left it and came back). A frozen process hears these only as it thaws, so after a cover the
 *   `front` waits [SETTLE_MS] for them; the window stays covered meanwhile (Privacy).
 */
class Presence(private val activity: Activity, private val send: (String) -> Unit) {
  private var state: String? = null

  /** Stopped since the last start: the next start is a return the shell decides. */
  private var stopped = false

  /** When the current return started (uptime), for the test hold. */
  private var returnedAt = 0L

  /** Started again, with the return's `front` still waiting for [settled]. */
  private var settling = false

  fun start() {
    val owner = activity as? LifecycleOwner ?: return
    live = this
    owner.lifecycle.addObserver(object : DefaultLifecycleObserver {
      override fun onStart(owner: LifecycleOwner) = back()

      // A tab or chooser closed before the app stopped: the app only resumes.
      override fun onResume(owner: LifecycleOwner) = back()

      override fun onStop(owner: LifecycleOwner) {
        if (activity.isChangingConfigurations) return
        main.removeCallbacks(settled)
        settling = false
        stopped = true
        change(
          when {
            browser && !browserAway -> BROWSING
            ownScreen && !browser -> COVERED
            else -> AWAY
          },
        )
        Privacy.coverNow()
      }
    })
    activity.window.decorView.viewTreeObserver.addOnWindowFocusChangeListener(
      ViewTreeObserver.OnWindowFocusChangeListener { focused ->
        // The in-app browser takes the focus as it opens; once stopped, only the start says front.
        if (owner.lifecycle.currentState.isAtLeast(Lifecycle.State.STARTED) && !stopped && !settling && state != AWAY && !browser) {
          change(if (focused) FRONT else COVERED)
        }
      },
    )
    val screenOff = object : BroadcastReceiver() {
      override fun onReceive(context: Context, intent: Intent) = left()
    }
    ContextCompat.registerReceiver(activity, screenOff, IntentFilter(Intent.ACTION_SCREEN_OFF), ContextCompat.RECEIVER_NOT_EXPORTED)
    owner.lifecycle.addObserver(object : DefaultLifecycleObserver {
      override fun onDestroy(owner: LifecycleOwner) {
        runCatching { activity.unregisterReceiver(screenOff) }
        main.removeCallbacks(settled)
      }
    })
  }

  private fun back() {
    Privacy.returned()
    main.removeCallbacks(leftBrowser)
    if (!stopped) {
      if (settling) return
      reset()
      change(FRONT)
      return
    }
    stopped = false
    settling = true
    returnedAt = android.os.SystemClock.uptimeMillis()
    // After a cover, the browser's queued word on where the user went lands first.
    main.postDelayed(settled, if (state == COVERED || state == BROWSING) SETTLE_MS else 0)
  }

  /** The return, decided: `front` always, then the browser and screen flags start over. */
  private val settled: Runnable = object : Runnable {
    override fun run() {
      if (frontHeldForTest()) {
        main.postDelayed(this, 500)
        return
      }
      settling = false
      reset()
      state = FRONT
      Privacy.fronted()
      send(FRONT)
    }
  }

  /**
   * TEST ONLY: a debuggable build on the emulator holds a return's `front` back, as the shell does
   * while it locks, to prove the cover stays up until `front`. `debug.dw.presence.hold_front`
   * (only adb sets it): `1` holds while it stays `1`; a larger number holds that many ms from the
   * return. A release build is never debuggable.
   */
  private val debuggableEmulator by lazy {
    activity.applicationInfo.flags and android.content.pm.ApplicationInfo.FLAG_DEBUGGABLE != 0 &&
      (prop("ro.kernel.qemu") == "1" || prop("ro.boot.qemu") == "1")
  }

  private fun prop(name: String) = runCatching {
    ProcessBuilder("getprop", name).start().inputStream.bufferedReader().use { it.readText().trim() }
  }.getOrDefault("")

  private fun frontHeldForTest(): Boolean {
    if (!debuggableEmulator) return false
    val hold = prop("debug.dw.presence.hold_front").toLongOrNull() ?: return false
    return hold == 1L || (hold > 1 && android.os.SystemClock.uptimeMillis() - returnedAt < hold)
  }

  private fun reset() {
    ownScreen = false
    browser = false
    browserAway = false
    browserHid = false
  }

  /** A sign the user left while the app was covered: `away` now, so the shell times it as one. */
  private fun left() {
    activity.runOnUiThread { if (stopped || settling) change(AWAY) }
  }

  private fun change(next: String) {
    activity.runOnUiThread {
      if (next != state) {
        state = next
        send(next)
      }
    }
  }

  companion object {
    private const val FRONT = "front"
    private const val COVERED = "covered"
    private const val BROWSING = "browsing"
    private const val AWAY = "away"

    /** The tab's hidden event also comes as the tab closes, just before the app starts again. */
    private const val CLOSE_GRACE_MS = 700L

    /** How long a return from a cover waits for what a frozen process heard while it was away. */
    private const val SETTLE_MS = 300L

    private val main = Handler(Looper.getMainLooper())

    @Volatile
    private var live: Presence? = null

    /** A screen the app opened for a result is up: the stop that follows is a cover. */
    @Volatile
    private var ownScreen = false

    /** The in-app browser is up; [browserAway] when it has no session to say where the user is. */
    @Volatile
    private var browser = false

    @Volatile
    private var browserAway = false

    /** The tab hid since it opened: showing again means the user left it and came back. */
    @Volatile
    private var browserHid = false

    private val leftBrowser = Runnable { if (browser) live?.left() }

    /** The app opened a screen of its own for a result (call once the launch went through). */
    @JvmStatic
    fun openedOwnScreen() {
      ownScreen = true
    }

    /** The app opened its in-app browser (call once the launch went through); without a session it is leaving. */
    fun openedBrowser(session: Boolean) {
      browser = true
      browserAway = !session
      browserHid = false
    }

    /**
     * The app came back by a new intent (a notification, a link, the launcher's icon) while the
     * in-app browser was up: the user had left the tab for it, so the absence is `away`, before the
     * return's `front`. The single-task activity gets every such intent and the tab above it is
     * finished; closing the tab, or Recents, sends none.
     */
    fun cameBackByIntent() {
      main.post { if (browser) live?.left() }
    }

    /** The in-app browser shows (Custom Tabs `TAB_SHOWN`): after it hid, the user had left it. */
    fun browserShown() {
      main.post {
        main.removeCallbacks(leftBrowser)
        if (browser && browserHid) live?.left()
      }
    }

    /** The in-app browser no longer shows (Custom Tabs `TAB_HIDDEN`): left, unless the app starts again just after (the tab closed). */
    fun browserHidden() {
      main.post {
        if (!browser) return@post
        browserHid = true
        main.removeCallbacks(leftBrowser)
        main.postDelayed(leftBrowser, CLOSE_GRACE_MS)
      }
    }
  }
}
