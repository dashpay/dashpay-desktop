package org.dash.wallet.device

/** LocationManager's provider names. */
internal const val FUSED = "fused"
internal const val NETWORK = "network"
internal const val GPS = "gps"

/** How long the first provider has before GPS is asked as well. */
internal const val GPS_AFTER_MS = 2_500L

/**
 * What one location request asks. `first`: fused on Android 12+ where the phone has it, else
 * network, else GPS (precise access only). `highAccuracy`: precise access on Android 12+, where
 * LocationManager takes a quality, so fused may turn GPS on. `gpsAfterMs`: precise access with GPS
 * on and a first provider other than GPS, so GPS is asked as well when the first has not answered
 * by then: a balanced or network answer needs network positioning, which a phone may not have.
 * Approximate access asks the first provider at balanced quality and never GPS. Null: no provider.
 */
internal data class LocatePlan(val first: String, val highAccuracy: Boolean, val gpsAfterMs: Long?)

internal fun locatePlan(sdk: Int, fine: Boolean, fused: Boolean, network: Boolean, gps: Boolean): LocatePlan? {
  val first = when {
    sdk >= 31 && fused -> FUSED
    network -> NETWORK
    fine && gps -> GPS
    else -> return null
  }
  val alsoGps = fine && gps && first != GPS
  return LocatePlan(first, highAccuracy = fine && sdk >= 31, gpsAfterMs = if (alsoGps) GPS_AFTER_MS else null)
}

/**
 * The plan from the phone's providers. A provider the phone does not have is off: Android throws
 * for it (a Wi-Fi-only tablet has no GPS), and the press then answers "unavailable", never hangs.
 */
internal fun locatePlan(sdk: Int, fine: Boolean, has: (String) -> Boolean, enabled: (String) -> Boolean): LocatePlan? {
  fun on(read: () -> Boolean) = runCatching(read).getOrDefault(false)
  return locatePlan(
    sdk,
    fine,
    fused = sdk >= 31 && on { has(FUSED) },
    network = on { enabled(NETWORK) },
    gps = on { enabled(GPS) },
  )
}

/** What the request does after a provider answers with no fix. */
internal enum class AfterNone { WAIT, ASK_GPS_NOW, UNAVAILABLE }

/**
 * One answer from the providers a request asks. The first fix is the answer. A provider that
 * answers with no fix ends the request only when no other provider is asking and none is still to
 * be asked; with GPS still to be asked, GPS is asked at once.
 */
internal class LocateRace(gpsLater: Boolean) {
  private var asking = 0
  private var gpsLater = gpsLater
  var done = false
    private set

  /** A provider is asked; `gps`: the GPS provider planned for later. */
  fun asked(gps: Boolean = false) {
    asking++
    if (gps) gpsLater = false
  }

  /** Whether GPS, planned for later, is still to be asked (no answer yet). */
  fun gpsStillToAsk(): Boolean = !done && gpsLater

  /** A provider answered with a fix: whether it is the answer. */
  fun fix(): Boolean {
    if (done) return false
    done = true
    return true
  }

  /** A provider answered with no fix. */
  fun none(): AfterNone {
    if (done) return AfterNone.WAIT
    asking--
    if (asking > 0) return AfterNone.WAIT
    if (gpsLater) return AfterNone.ASK_GPS_NOW
    done = true
    return AfterNone.UNAVAILABLE
  }

  /** The time is up: whether the request still needs its answer. */
  fun timeUp(): Boolean {
    if (done) return false
    done = true
    return true
  }
}
