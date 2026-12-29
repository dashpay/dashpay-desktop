// Whether a script's focus would raise the keyboard on iOS. WKWebView starts an input session only
// for a focus made while it handles a person's tap or key: that event's handlers, then the
// microtasks they leave (React's commit and effects), but not a later task (an IPC answer, a loaded
// chunk, a timer). A field focused outside one reads as focused and takes no keys.

const GESTURES = ["pointerdown", "pointerup", "touchend", "click", "keydown", "keyup"] as const;

let handling = false;
let watching = false;

function watch() {
  if (watching || typeof window === "undefined") return;
  watching = true;
  for (const type of GESTURES)
    window.addEventListener(
      type,
      (e) => {
        if (!e.isTrusted) return;
        handling = true;
        setTimeout(() => (handling = false), 0);
      },
      { capture: true, passive: true },
    );
}
watch();

/** A person's tap or key is being handled now. */
export const handlingUserEvent = () => handling;

const TEXT_ENTRY = 'input:not([type="checkbox"], [type="radio"], [type="button"], [type="submit"], [type="reset"], [type="range"], [type="file"]), textarea, [contenteditable]:not([contenteditable="false"])';

/** Whether `el` takes typed text: what iOS types into only after a tap. */
export const takesText = (el: Element) => el.matches(TEXT_ENTRY);

/** Where a script's focus should go instead of `target` on `os`: on iOS, away from a text field
 * when no tap or key is being handled (to `fallback`, which a screen reader reads), so no field
 * ever reads as focused while it takes no keys; elsewhere, `target` itself. A field typed on the
 * app's own keypad (`inputmode="none"`) takes its keys from that keypad, not iOS: it is focused. */
export function scriptFocus<T extends Element>(target: T, fallback: T, os: string, gesture = handlingUserEvent()): T {
  return os === "ios" && !gesture && takesText(target) && target.getAttribute("inputmode") !== "none" ? fallback : target;
}
