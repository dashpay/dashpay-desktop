// A phone's pressed look, decided here rather than by `:active`: WebKit marks a row active the
// moment a finger lands on it and can keep it so while that finger scrolls or the page bounces. A
// control takes `data-pressed` once a touch has stayed on it for `PRESS_DELAY_MS`, or briefly when
// a quick tap ends on it, and loses it the moment the touch moves, the page scrolls or the browser
// takes the gesture over (`pointercancel`). Keypads keep `:active`: they never scroll.

export const PRESS_DELAY_MS = 90;
/** How long a quick tap's pressed look lasts after the finger lifts. */
export const TAP_FLASH_MS = 110;
/** How far a touch may wander and still be a press, in CSS pixels. */
export const PRESS_SLOP_PX = 8;

const PRESSABLE = 'button, a[href], [role="button"], [role="link"], [role="tab"], [role="menuitem"], [role="option"], label, summary';
/** Where Space and Enter type or edit rather than press: a key there never presses the label around it. */
const TYPING = 'input:not([type="checkbox"], [type="radio"], [type="button"], [type="submit"], [type="reset"]), textarea, select, [contenteditable]:not([contenteditable="false"])';

function pressable(target: EventTarget | null): HTMLElement | null {
  if (!(target instanceof Element)) return null;
  const el = target.closest<HTMLElement>(PRESSABLE);
  if (!el || el.matches(":disabled, [aria-disabled='true']")) return null;
  return el;
}

/** Watches `root` for touches and keeps `data-pressed` on the control being pressed. */
export function watchPresses(root: Document | HTMLElement = document): () => void {
  let current: { el: HTMLElement; x: number; y: number; id: number; timer: ReturnType<typeof setTimeout> | null } | null = null;
  let flash: { el: HTMLElement; timer: ReturnType<typeof setTimeout> } | null = null;
  const clearFlash = () => {
    if (!flash) return;
    clearTimeout(flash.timer);
    flash.el.removeAttribute("data-pressed");
    flash = null;
  };
  const cancel = () => {
    if (!current) return;
    if (current.timer) clearTimeout(current.timer);
    current.el.removeAttribute("data-pressed");
    current = null;
  };
  const down = (e: PointerEvent) => {
    if (!e.isPrimary) return;
    cancel();
    clearFlash();
    const el = pressable(e.target);
    if (!el) return;
    // A mouse or a pen does not scroll by dragging: it presses at once, as :active did.
    if (e.pointerType !== "touch") {
      el.setAttribute("data-pressed", "");
      current = { el, x: e.clientX, y: e.clientY, id: e.pointerId, timer: null };
      return;
    }
    const press = { el, x: e.clientX, y: e.clientY, id: e.pointerId, timer: null as ReturnType<typeof setTimeout> | null };
    press.timer = setTimeout(() => {
      press.timer = null;
      el.setAttribute("data-pressed", "");
    }, PRESS_DELAY_MS);
    current = press;
  };
  const move = (e: PointerEvent) => {
    if (!current || e.pointerId !== current.id) return;
    if (Math.hypot(e.clientX - current.x, e.clientY - current.y) > PRESS_SLOP_PX) cancel();
  };
  const up = (e: PointerEvent) => {
    if (!current || e.pointerId !== current.id) return;
    const { el, timer } = current;
    if (timer) clearTimeout(timer);
    current = null;
    el.setAttribute("data-pressed", "");
    flash = { el, timer: setTimeout(clearFlash, TAP_FLASH_MS) };
  };
  // Space and Enter press a focused control as a finger does.
  let keyed: HTMLElement | null = null;
  const keyDown = (e: KeyboardEvent) => {
    if (e.key !== " " && e.key !== "Enter") return;
    if (e.target instanceof Element && e.target.matches(TYPING)) return;
    const el = pressable(e.target);
    if (!el || keyed === el) return;
    keyed = el;
    el.setAttribute("data-pressed", "");
  };
  const keyUp = () => {
    keyed?.removeAttribute("data-pressed");
    keyed = null;
  };
  // Focus that leaves the pressed control, or the window, ends a key's press: its keyup never comes.
  const focusOut = (e: FocusEvent) => {
    if (keyed && e.target instanceof Node && keyed.contains(e.target)) keyUp();
  };
  const blur = () => {
    cancel();
    keyUp();
  };
  const opts = { capture: true, passive: true } as const;
  root.addEventListener("keydown", keyDown as EventListener, opts);
  root.addEventListener("keyup", keyUp, opts);
  root.addEventListener("focusout", focusOut as EventListener, opts);
  root.addEventListener("pointerdown", down as EventListener, opts);
  root.addEventListener("pointermove", move as EventListener, opts);
  root.addEventListener("pointerup", up as EventListener, opts);
  root.addEventListener("pointercancel", cancel, opts);
  root.addEventListener("scroll", cancel, opts);
  window.addEventListener("blur", blur);
  return () => {
    cancel();
    clearFlash();
    keyUp();
    root.removeEventListener("keydown", keyDown as EventListener, opts);
    root.removeEventListener("keyup", keyUp, opts);
    root.removeEventListener("focusout", focusOut as EventListener, opts);
    root.removeEventListener("pointerdown", down as EventListener, opts);
    root.removeEventListener("pointermove", move as EventListener, opts);
    root.removeEventListener("pointerup", up as EventListener, opts);
    root.removeEventListener("pointercancel", cancel, opts);
    root.removeEventListener("scroll", cancel, opts);
    window.removeEventListener("blur", blur);
  };
}

/** Marks a page or sheet scroller `data-scrolled` while it is scrolled from its top, so what reaches
 * the bar above it fades into the bar instead of being cut (compact.css). */
export function watchScrolled(root: Document = document): () => void {
  const SCROLLERS = ".page, .sheet-body";
  const look = (e: Event) => {
    const el = e.target;
    if (!(el instanceof HTMLElement) || !el.matches(SCROLLERS)) return;
    el.toggleAttribute("data-scrolled", el.scrollTop > 0);
  };
  const opts = { capture: true, passive: true } as const;
  root.addEventListener("scroll", look, opts);
  return () => root.removeEventListener("scroll", look, opts);
}
