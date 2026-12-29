package org.dash.wallet.device

/** Failed reads in a row that count as a decoder that cannot read this camera: a second or so of frames. */
internal const val DECODE_FAILURES_MAX = 30

/**
 * Tells one bad frame from a decoder that will never read a code, so the scanner does not stay open
 * reading nothing. A `LinkageError` (the native library is missing, does not load or does not match
 * its Kotlin side) never passes; anything else counts once it has failed `DECODE_FAILURES_MAX`
 * frames in a row. A frame without a code is a successful read.
 */
internal class DecodeFailures {
  private var inARow = 0

  fun read() {
    inARow = 0
  }

  /** Whether the decoder is broken. */
  fun failed(e: Throwable): Boolean {
    inARow += 1
    return e is LinkageError || inARow >= DECODE_FAILURES_MAX
  }
}
