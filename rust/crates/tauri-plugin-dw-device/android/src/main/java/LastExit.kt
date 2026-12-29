package org.dash.wallet.device

import android.app.Activity
import android.app.ActivityManager
import android.app.ApplicationExitInfo
import android.os.Build
import androidx.core.content.ContextCompat

/** How the app's last run ended, where Android keeps it (11+): a crash the app could not log itself. */
internal fun lastExit(activity: Activity): String? {
  if (Build.VERSION.SDK_INT < Build.VERSION_CODES.R) return null
  val manager = ContextCompat.getSystemService(activity, ActivityManager::class.java) ?: return null
  val last = manager.getHistoricalProcessExitReasons(null, 0, 8)
    .firstOrNull { it.processName == activity.packageName } ?: return null
  return "reason=${exitReason(last.reason)} status=${last.status} importance=${last.importance} " +
    "rss_kb=${last.rss} at=${java.time.Instant.ofEpochMilli(last.timestamp)} ${last.description ?: ""}".trimEnd()
}

private fun exitReason(reason: Int): String = when (reason) {
  ApplicationExitInfo.REASON_ANR -> "not responding"
  ApplicationExitInfo.REASON_CRASH -> "crash"
  ApplicationExitInfo.REASON_CRASH_NATIVE -> "native crash"
  ApplicationExitInfo.REASON_LOW_MEMORY -> "low memory"
  ApplicationExitInfo.REASON_EXCESSIVE_RESOURCE_USAGE -> "too much CPU or memory"
  ApplicationExitInfo.REASON_INITIALIZATION_FAILURE -> "failed start"
  ApplicationExitInfo.REASON_EXIT_SELF -> "exit"
  ApplicationExitInfo.REASON_SIGNALED -> "signal"
  ApplicationExitInfo.REASON_USER_REQUESTED -> "user"
  else -> reason.toString()
}
