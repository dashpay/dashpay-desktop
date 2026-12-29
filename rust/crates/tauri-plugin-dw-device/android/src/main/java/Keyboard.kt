package org.dash.wallet.device

import android.text.InputType
import android.view.inputmethod.EditorInfo

/**
 * What the web view tells the keyboard about a field. The generated `RustWebView` calls [harden]
 * from its `onCreateInputConnection` (rust/.cargo/config.toml, `WRY_RUSTWEBVIEW_CLASS_EXTENSION`).
 * - No field of the app teaches the keyboard: no personalized learning, so a name typed here never
 *   reaches the keyboard's dictionary or its cloud.
 * - While a secret screen is up (the recovery phrase, its passphrase, the keys: [secret], set with
 *   the window's FLAG_SECURE), a text field is a password to the keyboard, which keyboards neither
 *   learn, suggest nor sync: the phrase stays readable (a visible password: lowercase, no
 *   capitals, no correction), a passphrase keeps its hidden password kind.
 */
object Keyboard {
  @Volatile
  var secret = false

  private const val PLAIN_FLAGS = InputType.TYPE_TEXT_FLAG_CAP_CHARACTERS or InputType.TYPE_TEXT_FLAG_CAP_WORDS or
    InputType.TYPE_TEXT_FLAG_CAP_SENTENCES or InputType.TYPE_TEXT_FLAG_AUTO_CORRECT or InputType.TYPE_TEXT_FLAG_AUTO_COMPLETE

  @JvmStatic
  fun harden(attrs: EditorInfo) {
    attrs.imeOptions = attrs.imeOptions or EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING
    if (!secret || attrs.inputType and InputType.TYPE_MASK_CLASS != InputType.TYPE_CLASS_TEXT) return
    val variation = attrs.inputType and InputType.TYPE_MASK_VARIATION
    val password = variation == InputType.TYPE_TEXT_VARIATION_PASSWORD ||
      variation == InputType.TYPE_TEXT_VARIATION_WEB_PASSWORD ||
      variation == InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD
    val flags = attrs.inputType and InputType.TYPE_MASK_FLAGS and PLAIN_FLAGS.inv()
    attrs.inputType = InputType.TYPE_CLASS_TEXT or
      (if (password) variation else InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD) or
      flags or InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
  }
}
