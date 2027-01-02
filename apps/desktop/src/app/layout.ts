// The window's layout class, decided in this one place: `compact` below the compact width token
// (a phone, or a narrow desktop window), `regular` otherwise. It is mirrored into
// `<html data-layout>`, and every compact style keys off that attribute (styles/compact.css), so a
// regular window never matches one. React reads it through `useCompact`.

import { useSyncExternalStore } from "react";
import { layout as tokens } from "../styles/tokens.generated";

export type LayoutClass = "compact" | "regular";

/** Below this width the window lays out as a phone. */
export const COMPACT_MAX_WIDTH = tokens.compactMaxWidth;
export const COMPACT_QUERY = `(max-width: ${COMPACT_MAX_WIDTH - 0.02}px)`;

const media = typeof window === "undefined" || !window.matchMedia ? null : window.matchMedia(COMPACT_QUERY);
const listeners = new Set<() => void>();

export const layoutClass = (): LayoutClass => (media?.matches ? "compact" : "regular");

function mirror() {
  if (typeof document === "undefined") return;
  const root = document.documentElement;
  if (layoutClass() === "compact") root.dataset.layout = "compact";
  else delete root.dataset.layout;
}

media?.addEventListener("change", () => {
  mirror();
  for (const l of listeners) l();
});

/** Sets `<html data-layout>` before the first render, so no frame draws the other layout. */
export function installLayoutClass() {
  mirror();
}

export function subscribeLayout(l: () => void): () => void {
  listeners.add(l);
  return () => void listeners.delete(l);
}

export function useCompact(): boolean {
  return useSyncExternalStore(subscribeLayout, () => layoutClass() === "compact", () => false);
}

/** Room for a keyboard. The system keyboard is the shell's: on iOS (DevicePlugin.swift pins the web
 * view to the keyboard's top and says so with `data-keyboard` on <html>) and on Android (the window
 * resizes) the page ends at the keyboard, so the page itself never subtracts one; a field that has
 * focus is brought into view inside its own scroller as the window shrinks, and that scroller goes
 * back where it was when the keyboard leaves. The app's own amount keypad (components/AmountInput.tsx)
 * covers the page instead: its height is `--keyboard-inset` on <html> through `setKeypadInset`, and
 * the compact shell shrinks by it. */
let keypadInset = 0;
let keypadOwner: object | null = null;
let applyInset: (() => void) | null = null;

/** The keypad `owner` shows is `px` tall; the last one shown owns the inset. */
export function setKeypadInset(owner: object, px: number) {
  keypadOwner = owner;
  keypadInset = Math.max(0, Math.round(px));
  applyInset?.();
}

/** `owner`'s keypad closed: the inset goes, unless another keypad has taken it since. */
export function clearKeypadInset(owner: object) {
  if (keypadOwner !== owner) return;
  keypadOwner = null;
  keypadInset = 0;
  applyInset?.();
}

/** A field the system keyboard comes up for. */
function raisesKeyboard(target: EventTarget | null): target is HTMLElement {
  if (typeof HTMLElement === "undefined" || !(target instanceof HTMLElement)) return false;
  if (target instanceof HTMLTextAreaElement) return !target.readOnly && !target.disabled;
  if (target instanceof HTMLInputElement) {
    const kinds = ["checkbox", "radio", "button", "submit", "reset", "range", "file", "color", "image", "hidden"];
    return !kinds.includes(target.type) && target.inputMode !== "none" && !target.readOnly && !target.disabled;
  }
  return target.isContentEditable;
}

export function installKeyboardInset(win: Window = window) {
  const root = win.document.documentElement;
  let inset = 0;
  applyInset = () => {
    const value = keypadInset;
    if (value === inset) return;
    inset = value;
    if (value) root.style.setProperty("--keyboard-inset", `${value}px`);
    else root.style.removeProperty("--keyboard-inset");
    if (value) revealFocus(win.document);
  };
  // The keyboard shrinks the window (both phones' shells): the focused field comes into view, and
  // again as it changes height while up (its suggestion bar, a type change) or focus moves to another
  // field. Back at the height the window has with no keyboard, every scroller around the field goes
  // back to where it was just before the keyboard came (whoever moved it since: this, or the browser
  // keeping the field in view), unless the user scrolled by hand meanwhile. Phones only: a desktop
  // window that gets shorter has no keyboard.
  const phone = () => root.dataset.os === "ios" || root.dataset.os === "android";
  let height = win.innerHeight;
  let width = win.innerWidth;
  /** The window's height with no keyboard, for each width it has had (turned, split). */
  const full = new Map<number, number>([[width, height]]);
  // iOS's `data-keyboard` can come before the resize, and the layout it brings may clamp a
  // scroller: the keyboard is coming, so that is no longer where things go back to. Android marks
  // nothing, and its inset can go a frame before the resize: a scroller the shorter layout pulled up
  // to its end keeps the place it had. Every box around the field is kept, a scroller yet or not: a
  // sheet still filling in when the field took focus overflows only later, and goes back to its top.
  const remember = (field: Element | null) => {
    if (keyboardUp || root.hasAttribute("data-keyboard") || !raisesKeyboard(field)) return;
    const had = saved?.field === field ? new Map(saved.at.map(({ el, top }) => [el, top])) : null;
    saved = {
      field,
      at: boxesAround(field).map((el) => {
        const was = had?.get(el);
        const clamped = was !== undefined && el.scrollTop < was && el.scrollTop >= el.scrollHeight - el.clientHeight - 1;
        return { el, top: clamped ? was : el.scrollTop };
      }),
    };
  };
  win.addEventListener("resize", () => {
    if (!phone() || (win.innerHeight === height && win.innerWidth === width)) return;
    const turned = win.innerWidth !== width;
    height = win.innerHeight;
    width = win.innerWidth;
    // No field to type in has focus: no keyboard, whatever the size.
    const typing = raisesKeyboard(win.document.activeElement);
    if (turned) {
      // Turned: what was saved fits another layout; start over in this one.
      setKeyboardUp(false);
      saved = null;
      restoring = null;
    }
    if (!typing || height > (full.get(width) ?? 0)) full.set(width, height);
    if (!typing || height >= full.get(width)! - 1) {
      if (!turned) win.requestAnimationFrame(restoreScrollers);
      else setKeyboardUp(false);
    } else {
      if (!keyboardUp) handScrolled = false;
      setKeyboardUp(true);
      revealSettling(win);
    }
  });
  win.document.addEventListener("focusin", (event) => {
    plainSearch(event.target);
    if (!phone()) return;
    if (!keyboardUp) handScrolled = false;
    remember(event.target as Element);
    if (inset) win.requestAnimationFrame(() => revealFocus(win.document));
    else if (keyboardUp) revealSettling(win);
  });
  // Focus left for no field with no keyboard up (none came: a hardware keyboard): nothing to put back.
  win.document.addEventListener("focusout", (event) => {
    if (!raisesKeyboard(event.relatedTarget) && !keyboardUp) saved = null;
  });
  // Scrolled with no keyboard up (focusing scrolls the field into view; the user scrolls): that is
  // where things go back to.
  // Remembering walks every scroller above the field: on the first scroll of a frame, then once as the
  // frame ends for any that followed.
  let scrollFrame = 0;
  let scrolledSince = false;
  win.addEventListener(
    "scroll",
    () => {
      if (!phone()) return;
      if (scrollFrame) return void (scrolledSince = true);
      remember(win.document.activeElement);
      scrollFrame = win.requestAnimationFrame(() => {
        scrollFrame = 0;
        if (scrolledSince && phone()) remember(win.document.activeElement);
        scrolledSince = false;
      });
    },
    { capture: true, passive: true },
  );
  // A finger that moves (more than a tap's wobble) or a wheel is the user's scroll: nothing is put
  // back over it, and a putting back under way stops.
  let touchY = 0;
  const byHand = () => {
    if (keyboardUp) handScrolled = true;
    restoring = null;
  };
  win.addEventListener("touchstart", (e) => (touchY = e.touches[0]?.clientY ?? 0), { capture: true, passive: true });
  win.addEventListener(
    "touchmove",
    (e) => {
      if (Math.abs((e.touches[0]?.clientY ?? touchY) - touchY) > 10) byHand();
    },
    { capture: true, passive: true },
  );
  win.addEventListener("wheel", byHand, { capture: true, passive: true });
}

/** Brings the focused field into view on each frame for a moment: the sheet around it lays out
 * again over a few frames as the keyboard comes (its actions share a row, its foot moves), and a
 * scroller that does not overflow yet has nothing to move. Stops at a hand scroll. */
function revealSettling(win: Window) {
  const until = win.performance.now() + 400;
  const step = () => {
    if (!keyboardUp || handScrolled) return;
    revealFocus(win.document);
    if (win.performance.now() < until) win.requestAnimationFrame(step);
  };
  win.requestAnimationFrame(step);
}

/** Whether the system keyboard is up (the window shrank with a field to type in focused). */
let keyboardUp = false;

/** `data-typing` on <html>: unlike `data-keyboard`, on both phones. */
function setKeyboardUp(up: boolean) {
  keyboardUp = up;
  if (typeof document !== "undefined") document.documentElement.toggleAttribute("data-typing", up);
}

/** The focused field, and its scrollers and where they were last with no keyboard up. */
let saved: { field: Element; at: { el: Element; top: number }[] } | null = null;
let handScrolled = false;
/** The scrollers being put back, while it lasts. */
let restoring: { el: Element; top: number }[] | null = null;

/** A screen moved its own scroller for good while the keyboard was up: nothing goes back when it leaves. */
export function keepScrollers() {
  saved = null;
  restoring = null;
}

function boxesAround(el: Element): Element[] {
  const out: Element[] = [];
  for (let p = el.parentElement; p; p = p.parentElement) out.push(p);
  return out;
}

function scrollersOf(el: Element): Element[] {
  return boxesAround(el).filter((p) => p.scrollHeight > p.clientHeight);
}

/** The keyboard went: the scrollers go back where they were, unless the user scrolled meanwhile or
 * the field is gone (a form that sent, a page left). The layout settles over a few frames (iOS's
 * `data-keyboard` goes apart from the resize, and the pinned actions stack again), and a scroller too
 * short for its old place yet clamps it: each is set again on every frame for 0.4 s. */
function restoreScrollers() {
  const back = keyboardUp && saved && !handScrolled && saved.field.isConnected ? saved.at.filter(({ el }) => el.isConnected) : [];
  setKeyboardUp(false);
  if (!back.length || typeof window === "undefined") return;
  restoring = back;
  const until = performance.now() + 400;
  const apply = () => {
    if (restoring !== back) return;
    for (const { el, top } of back) if (Math.abs(el.scrollTop - top) >= 1) el.scrollTop = top;
    if (performance.now() < until) window.requestAnimationFrame(apply);
    else restoring = null;
  };
  apply();
}

/** The bars a reveal keeps the field above: those stuck to the scroller's foot (read once and shared by the frames of
 * one reveal) and, outside a sheet, the page's action bar, fixed above the keyboard outside the page's scroller.
 * A new list each time: the shared one is never added to. */
export function pinnedBars(feet: readonly Element[], actionBars: Iterable<Element>, inSheet: boolean): Element[] {
  return inSheet ? [...feet] : [...feet, ...actionBars];
}

/** What is pinned over a scroller's foot after the focused field: every bar stuck to the foot (computed `position:
 * sticky` with a bottom offset) whose own scroller is this one, whatever its class (a sheet's actions, a form's
 * submit, a masternode sheet's footer). Read once for the frames of one reveal. */
const feetRead = new WeakMap<Element, { until: number; field: Element; bars: readonly Element[] }>();
function stickyFeet(s: Element, field: Element, view: Window): readonly Element[] {
  const now = view.performance.now();
  const read = feetRead.get(s);
  if (read && read.field === field && read.until > now) return read.bars;
  const bars: Element[] = [];
  for (const p of s.querySelectorAll("*")) {
    const style = view.getComputedStyle(p);
    if (style.position !== "sticky" || !style.bottom.endsWith("px")) continue;
    if (!(field.compareDocumentPosition(p) & Node.DOCUMENT_POSITION_FOLLOWING)) continue;
    let up = p.parentElement;
    while (up && up !== s && !/(auto|scroll)/.test(view.getComputedStyle(up).overflowY)) up = up.parentElement;
    if (up === s) bars.push(p);
  }
  feetRead.set(s, { until: now + 500, field, bars });
  return bars;
}

/** Scrolls a row of a phone's sheet into view, the least, past what is pinned over its scroller's foot
 * (the row's scroll-margin); nothing when it shows. An amount row on the app's own keypad, also as a
 * sheet's form lays out, before it is painted, so the row never jumps into view after the first frame;
 * a fee line's reason as it lands. */
export function revealRow(row: Element) {
  if (layoutClass() !== "compact") return;
  const view = row.ownerDocument.defaultView!;
  const s = scrollersOf(row).find((p) => /(auto|scroll)/.test(view.getComputedStyle(p).overflowY));
  if (!s) return;
  const box = s.getBoundingClientRect();
  const r = row.getBoundingClientRect();
  const bottom = box.bottom - (parseFloat(view.getComputedStyle(row).scrollMarginBlockEnd) || 0);
  const delta = r.bottom > bottom ? Math.min(r.bottom - bottom, r.top - box.top) : r.top < box.top ? r.top - box.top : 0;
  if (Math.abs(delta) >= 1) s.scrollTo({ top: s.scrollTop + delta, behavior: "instant" });
}

/** Brings the focused field and its label (its `.form-field`) into view, in a sheet with its form down to the
 * form's own button, by the least scrolling of the scrollers around it, inside what each shows less what is
 * pinned over its foot (a form sheet's actions, a page's action bar) or its scroll padding; the field alone
 * when it and its label do not fit. An amount row on the app's own keypad is the one case apart (above). The
 * scrollers are set directly: WebKit's `scrollIntoView` does not reach one inside a fixed sheet. */
function revealFocus(doc: Document) {
  if (layoutClass() !== "compact") return;
  const el = doc.activeElement;
  if (!(el instanceof HTMLElement) || !el.matches("input, textarea, select, [contenteditable]")) return;
  const view = doc.defaultView!;
  // An amount row on the app's own keypad (no system keyboard) sits where its sheet put it: scrolled only when
  // hidden, the least, past what is pinned over its scroller's foot (the row's scroll-margin), so the fields above
  // it stay; at once, and a frame later while it keeps focus, once every engine has taken the keypad's inset.
  const row = el.getAttribute("inputmode") === "none" ? el.closest(".ph-amount-row") : null;
  if (row) {
    // Now, before the frame that shows the keypad is painted (the inset was just set), and again a frame
    // later where an engine takes the inset late.
    revealRow(row);
    view.requestAnimationFrame(() => {
      if (doc.activeElement === el) revealRow(row);
    });
    return;
  }
  const label = el.closest(".form-field") ?? el;
  const inSheet = el.closest(".sheet") !== null;
  const submit = inSheet ? (el.closest("form")?.querySelector<HTMLElement>('button[type="submit"]') ?? null) : null;
  for (const s of scrollersOf(el)) {
    if (s === doc.body || s === doc.documentElement) continue;
    const style = view.getComputedStyle(s);
    if (!/(auto|scroll)/.test(style.overflowY)) continue;
    const box = s.getBoundingClientRect();
    const pad = (v: string) => (v.endsWith("px") ? parseFloat(v) : 0);
    let foot = box.bottom - pad(style.scrollPaddingBottom);
    const pinned = pinnedBars(stickyFeet(s, el, view), doc.querySelectorAll(".action-bar"), inSheet);
    for (const p of pinned) {
      if (p.contains(el)) continue;
      const r = p.getBoundingClientRect();
      if (r.height <= 0) continue;
      // WebKit keeps a bar stuck to the scroller's foot where it was before the scroller shrank until a
      // frame later: it sits no lower than where it sticks, so the field comes into view in one step.
      const ps = view.getComputedStyle(p);
      const sticks = ps.position === "sticky" && ps.bottom.endsWith("px") ? box.bottom - pad(style.borderBottomWidth) - pad(style.paddingBottom) - parseFloat(ps.bottom) - r.height : Infinity;
      const at = Math.min(r.top, sticks);
      if (at < foot) foot = Math.min(foot, at - 8);
    }
    const top = Math.max(box.top + pad(style.scrollPaddingTop), 0);
    const bottom = Math.min(foot, view.innerHeight);
    const field = el.getBoundingClientRect();
    const whole = label.getBoundingClientRect();
    // In a sheet, the form down to its own button, or as much of it as fits under the label. That button stands
    // where a pinned one would, so the scroll padding kept for one is not kept under it.
    const send = submit && s.contains(submit) && !pinned.some((p) => p.contains(submit)) ? submit.getBoundingClientRect() : null;
    const end = pinned.length ? bottom : Math.min(box.bottom, view.innerHeight);
    const rest = send && send.height > 0 ? Math.min(send.bottom + 8 - end, whole.top - top) : 0;
    // The field's foot in view, then its label too if both fit, else the field's top.
    let delta = Math.max(field.bottom - bottom, rest, 0);
    if (whole.top - delta < top) delta = field.bottom - (whole.top - top) <= bottom ? whole.top - top : Math.max(delta, field.top - top);
    if (Math.abs(delta) >= 1) s.scrollTop += delta;
  }
}

/** On a phone a search field takes addresses, ids and usernames: unless the field says otherwise, the
 * keyboard does not capitalise, correct or spell-check them (iOS's would turn "yQ8V" into "YQ8V"). */
export function plainSearch(target: EventTarget | null) {
  if (layoutClass() !== "compact" || typeof HTMLInputElement === "undefined" || !(target instanceof HTMLInputElement) || target.type !== "search") return;
  if (!target.hasAttribute("autocapitalize")) target.setAttribute("autocapitalize", "off");
  if (!target.hasAttribute("autocorrect")) target.setAttribute("autocorrect", "off");
  if (!target.hasAttribute("spellcheck")) target.spellcheck = false;
}


/** On a phone, Return on a one-line field ends its typing: the field's own Return runs (save, search, submit), then
 * it lets go of the focus and the keyboard goes down. iOS has no Done bar above its keyboard here, so nothing else
 * closes it. Not a field whose key moves on or sends ("next", "send"), nor a keypad's field (no system keyboard), nor the
 * Return that ends an IME composition (WebKit sends it as keyCode 229 after compositionend). */
const KEEPS_FOCUS = ["next", "previous", "send"];
export function installReturnCloses(win: Window = window) {
  const root = win.document.documentElement;
  win.document.addEventListener("keydown", (e) => {
    if (e.key !== "Enter" || e.isComposing || e.keyCode === 229 || (root.dataset.os !== "ios" && root.dataset.os !== "android")) return;
    const field = e.target;
    if (typeof HTMLInputElement === "undefined" || !(field instanceof HTMLInputElement) || !raisesKeyboard(field)) return;
    if (KEEPS_FOCUS.includes(field.enterKeyHint)) return;
    win.setTimeout(() => {
      if (win.document.activeElement === field) field.blur();
    });
  });
}

/** How the user last acted, as `<html data-input>`: `keyboard` after Tab or an arrow key (keys that move focus), `touch`
 * after a tap or a click. The compact layout draws focus rings for the keyboard only. */
export function installInputModality(win: Window = window) {
  const root = win.document.documentElement;
  const set = (mode: "keyboard" | "touch") => {
    if (root.dataset.input !== mode) root.dataset.input = mode;
  };
  win.addEventListener("keydown", (e) => {
    if (e.key === "Tab" || e.key?.startsWith("Arrow")) set("keyboard");
  }, true);
  win.addEventListener("pointerdown", () => set("touch"), true);
}
