package org.dash.wallet.device

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class DecodeFailuresTest {
  @Test
  fun aLibraryThatDoesNotLoadIsBrokenAtOnce() {
    assertTrue(DecodeFailures().failed(UnsatisfiedLinkError("dlopen failed")))
    assertTrue(DecodeFailures().failed(NoClassDefFoundError("zxingcpp.BarcodeReader")))
    assertTrue(DecodeFailures().failed(ExceptionInInitializerError(RuntimeException())))
  }

  @Test
  fun badFramesBetweenGoodOnesAreNotBroken() {
    val failures = DecodeFailures()
    repeat(10) {
      repeat(DECODE_FAILURES_MAX - 1) { assertFalse(failures.failed(IllegalStateException("bad frame"))) }
      failures.read()
    }
  }

  @Test
  fun everyFrameFailingIsBroken() {
    val failures = DecodeFailures()
    repeat(DECODE_FAILURES_MAX - 1) { assertFalse(failures.failed(IllegalStateException("bad frame"))) }
    assertTrue(failures.failed(IllegalStateException("bad frame")))
  }
}
