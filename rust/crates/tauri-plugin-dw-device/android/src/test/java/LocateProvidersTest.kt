package org.dash.wallet.device

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class LocateProvidersTest {
  @Test
  fun preciseOnAndroid12AsksFusedAtHighAccuracyAndGpsLater() {
    assertEquals(
      LocatePlan(FUSED, highAccuracy = true, gpsAfterMs = GPS_AFTER_MS),
      locatePlan(sdk = 34, fine = true, fused = true, network = true, gps = true),
    )
  }

  @Test
  fun approximateNeverAsksGps() {
    assertEquals(
      LocatePlan(FUSED, highAccuracy = false, gpsAfterMs = null),
      locatePlan(sdk = 34, fine = false, fused = true, network = true, gps = true),
    )
    assertEquals(
      LocatePlan(NETWORK, highAccuracy = false, gpsAfterMs = null),
      locatePlan(sdk = 30, fine = false, fused = false, network = true, gps = true),
    )
  }

  @Test
  fun preciseBeforeAndroid12AsksNetworkThenGps() {
    assertEquals(
      LocatePlan(NETWORK, highAccuracy = false, gpsAfterMs = GPS_AFTER_MS),
      locatePlan(sdk = 30, fine = true, fused = true, network = true, gps = true),
    )
  }

  @Test
  fun preciseWithoutNetworkAsksGpsAlone() {
    assertEquals(
      LocatePlan(GPS, highAccuracy = false, gpsAfterMs = null),
      locatePlan(sdk = 30, fine = true, fused = false, network = false, gps = true),
    )
  }

  @Test
  fun gpsOffAddsNoGps() {
    assertEquals(
      LocatePlan(FUSED, highAccuracy = true, gpsAfterMs = null),
      locatePlan(sdk = 34, fine = true, fused = true, network = true, gps = false),
    )
  }

  /** A phone without `missing`: Android throws for it, as LocationManager does for an unknown name. */
  private fun phone(vararg missing: String): Pair<(String) -> Boolean, (String) -> Boolean> {
    val read = { name: String -> if (name in missing) throw IllegalArgumentException("provider \"$name\" does not exist") else true }
    return read to read
  }

  @Test
  fun aPhoneWithoutGpsAsksItsOtherProviders() {
    val (has, enabled) = phone(GPS)
    assertEquals(LocatePlan(FUSED, highAccuracy = true, gpsAfterMs = null), locatePlan(34, fine = true, has, enabled))
    assertEquals(LocatePlan(NETWORK, highAccuracy = false, gpsAfterMs = null), locatePlan(30, fine = true, has, enabled))
  }

  @Test
  fun aPhoneWithoutNetworkAsksGps() {
    val (has, enabled) = phone(NETWORK, FUSED)
    assertEquals(LocatePlan(GPS, highAccuracy = true, gpsAfterMs = null), locatePlan(34, fine = true, has, enabled))
    assertEquals(LocatePlan(GPS, highAccuracy = false, gpsAfterMs = null), locatePlan(30, fine = true, has, enabled))
  }

  @Test
  fun aPhoneWithNeitherHasNoPlanSoThePressAnswersUnavailable() {
    val (has, enabled) = phone(NETWORK, GPS, FUSED)
    assertNull(locatePlan(34, fine = true, has, enabled))
    assertNull(locatePlan(30, fine = true, has, enabled))
    assertNull(locatePlan(30, fine = false, phone(NETWORK).first, phone(NETWORK).second))
  }

  @Test
  fun noProviderNoPlan() {
    assertNull(locatePlan(sdk = 30, fine = false, fused = false, network = false, gps = true))
    assertNull(locatePlan(sdk = 34, fine = true, fused = false, network = false, gps = false))
  }

  @Test
  fun theFirstFixIsTheOnlyAnswer() {
    val race = LocateRace(gpsLater = true)
    race.asked()
    race.asked(gps = true)
    assertTrue(race.fix())
    assertFalse(race.fix())
    assertEquals(AfterNone.WAIT, race.none())
    assertFalse(race.timeUp())
  }

  @Test
  fun noFixFromTheFirstAsksGpsAtOnce() {
    val race = LocateRace(gpsLater = true)
    race.asked()
    assertTrue(race.gpsStillToAsk())
    assertEquals(AfterNone.ASK_GPS_NOW, race.none())
    race.asked(gps = true)
    assertFalse(race.gpsStillToAsk())
    assertTrue(race.fix())
  }

  @Test
  fun noFixWhileGpsIsAskingWaitsForGps() {
    val race = LocateRace(gpsLater = true)
    race.asked()
    race.asked(gps = true)
    assertEquals(AfterNone.WAIT, race.none())
    assertTrue(race.fix())
  }

  @Test
  fun noFixFromEveryProviderIsUnavailable() {
    val race = LocateRace(gpsLater = true)
    race.asked()
    race.asked(gps = true)
    assertEquals(AfterNone.WAIT, race.none())
    assertEquals(AfterNone.UNAVAILABLE, race.none())
    assertFalse(race.timeUp())
  }

  @Test
  fun approximateWithNoFixIsUnavailable() {
    val race = LocateRace(gpsLater = false)
    race.asked()
    assertFalse(race.gpsStillToAsk())
    assertEquals(AfterNone.UNAVAILABLE, race.none())
  }

  @Test
  fun timeUpAnswersOnce() {
    val race = LocateRace(gpsLater = true)
    race.asked()
    assertTrue(race.timeUp())
    assertFalse(race.fix())
    assertFalse(race.gpsStillToAsk())
  }
}
