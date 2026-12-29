// A phone's sheet that opts in (`Sheet`'s `slideOut`) slides back down as it closes and its dimming fades,
// however it was closed (×, Done, the scrim, back or Escape, the flow's own close). Every other sheet closes
// in one frame, as it always has. The sheet's nodes still go at once, so focus, taps and assistive tech are
// back on the page in the same frame as before; an inert, hidden copy plays the exit and is removed when it
// ends. A sheet that opens meanwhile takes over at once, and leaving the app drops them: the copies give way.

import { useEffect, useState } from "react";
import { flushSync } from "react-dom";
import { ui } from "../app/ui";
import { dropPlace, endMorphs } from "./sheetMorph";

export const EXIT_MS = 200;

/** Under the opt-in, a sheet that holds any of these still leaves no copy and closes in one frame: a copy
 * would draw what it holds after the sheet is gone, past the capture protection that goes with it, and keep
 * a second copy in the document. A secret view is known first by `useSecretScreen` (a phrase shown, keys, an
 * import, a reset); these catch one that is not:
 * - `input[type="password"]`: a passphrase or private key being typed;
 * - `textarea`: free text, which can be a pasted link, key or note (the copy clones its value);
 * - `.pin-keys`, `.pin-dots`: the PIN pad (components/PinPad.tsx) and its entered digits;
 * - `.phrase-grid`, `.phrase-input`: a recovery phrase shown or typed (components/phrase.tsx);
 * - `video`: a live camera, which a copy would show blank.
 * Any other input with a value in it counts too (`typedIn`). */
export const NO_COPY = 'input[type="password"], textarea, .pin-keys, .pin-dots, .phrase-grid, .phrase-input, video';

/** What closing in place (`useClosing`) never keeps on screen for its exit: a passphrase or key typed, the
 * PIN pad, a recovery phrase, a live camera. Nothing is copied there, so typed text may slide out with it. */
export const SECRET_IN_VIEW = 'input[type="password"], .pin-keys, .pin-dots, .phrase-grid, .phrase-input, video';

/** Inputs whose value is a choice, not text. */
const CHOICE_INPUT = 'input:is([type="checkbox"], [type="radio"], [type="range"], [type="button"], [type="submit"], [type="reset"], [type="image"], [type="color"])';

/** Whether a field in `scrim` holds a value: text the user typed or pasted, which the copy would clone. */
function typedIn(scrim: Element): boolean {
  return [...scrim.querySelectorAll<HTMLInputElement>("input")].some((i) => !i.matches(CHOICE_INPUT) && i.value !== "");
}

/** Whether the sheet in `scrim` must close without a copy, opted in or not. */
export function keepsNoCopy(scrim: Element): boolean {
  return ui.get().secrets > 0 || scrim.querySelector(NO_COPY) !== null || typedIn(scrim);
}

/** What the copy's backdrop keeps of the scrim: it drops the scrim's class, so the rules for an open
 * sheet (the toasts' banner) and a lookup of `.sheet-scrim` do not match it. */
const SCRIM_STYLE = [
  "position",
  "top",
  "right",
  "bottom",
  "left",
  "z-index",
  "display",
  "box-sizing",
  "grid-template-rows",
  "grid-template-columns",
  "align-items",
  "justify-items",
  "padding-top",
  "padding-right",
  "padding-bottom",
  "padding-left",
  "background-color",
] as const;

/** What would let the copy be taken for an open sheet or its opener: ids (a new sheet's own would
 * repeat them), the modal mark, transaction names and form names. Test ids and roles stay: the
 * stylesheets select by them. */
const NAMES = ["id", "aria-modal", "data-txid", "name", "for", "data-autofocus"];

const leaving = new Set<HTMLElement>();

/** Leaves an inert copy of the sheet in `scrim` in its place, sliding out; the sheet's own nodes are
 * removed as usual. Only for a sheet that opted in (`slideOut`). Returns the copy, or `null` when the sheet
 * just goes (`keepsNoCopy`, reduced motion, out of the document). */
export function leaveBehind(scrim: HTMLElement): HTMLElement | null {
  const parent = scrim.parentNode;
  const panel = scrim.firstElementChild as HTMLElement | null;
  if (!parent || !panel || !scrim.isConnected || keepsNoCopy(scrim)) return null;
  if (matchMedia("(prefers-reduced-motion: reduce)").matches) return null;
  const copy = scrim.cloneNode(true) as HTMLElement;
  const shown = getComputedStyle(scrim);
  copy.removeAttribute("style");
  copy.className = "sheet-leaving";
  for (const p of SCRIM_STYLE) copy.style.setProperty(p, shown.getPropertyValue(p));
  copy.inert = true;
  copy.setAttribute("aria-hidden", "true");
  // Below the keypad's place, which goes with the sheet: the copy slides that much further.
  copy.style.setProperty("--sheet-leave-by", shown.getPropertyValue("bottom"));
  const sheet = copy.firstElementChild as HTMLElement;
  sheet.style.animation = "";
  sheet.style.transition = "";
  // Closed while still sliding in (or dragged): it leaves from where it is.
  const at = getComputedStyle(panel).transform;
  sheet.style.transform = at === "none" ? "" : at;
  sheet.style.width = `${panel.offsetWidth}px`;
  sheet.style.height = `${panel.offsetHeight}px`;
  const from = [panel, ...panel.querySelectorAll("*")];
  const to = [sheet, ...sheet.querySelectorAll("*")];
  for (const el of [copy, ...to]) for (const name of NAMES) el.removeAttribute(name);
  sheet.removeAttribute("role");
  // What was closing in place in it (a dropdown's list) has closed: the copy shows the sheet without it.
  for (const el of sheet.querySelectorAll("[data-closing]")) el.remove();
  parent.insertBefore(copy, scrim.nextSibling);
  // A copy taken out of nothing scrolled shows its top: put the scrolled parts back where they were.
  from.forEach((el, i) => {
    if (el.scrollTop > 0) to[i].scrollTop = el.scrollTop;
  });
  leaving.add(copy);
  const done = () => {
    leaving.delete(copy);
    copy.remove();
  };
  sheet.addEventListener("animationend", (e) => e.target === sheet && done());
  setTimeout(done, EXIT_MS + 100);
  return copy;
}

/** What closes in place (`useClosing`): each ends its exit at once. */
const closing = new Set<() => void>();

/** A sheet opened: the copies still leaving go at once, so two sheets never cross. So does whatever is
 * closing in place, and a closed sheet's place goes with them; a sheet still travelling into one is at its
 * own height (sheetMorph.ts). */
export function giveWay() {
  for (const copy of leaving) copy.remove();
  leaving.clear();
  for (const end of [...closing]) end();
  dropPlace();
  endMorphs();
}

/** Something drawn for a moment only (a refused PIN's dots while they shake): `end` runs when the app is
 * left, the wallet locks or a sheet opens, as for what closes in place. Returns the unregister. */
export function untilGiveWay(end: () => void): () => void {
  closing.add(end);
  return () => void closing.delete(end);
}

/** A phone's menu or pane that closes in place rather than by a copy: it stays mounted, inert, for its
 * exit (`closing`), then goes; `end` ends it early (the exit's `animationend`). It closes in one frame
 * when `animate` is false, under reduced motion, while a secret view is up (`useSecretScreen`), and when
 * a page change is already sliding (`data-nav`, app/navigation.ts): one motion a navigation. Lock and
 * leaving the app end it at once (`giveWay`). */
export function useClosing(open: boolean, animate: boolean): { shown: boolean; closing: boolean; end: () => void } {
  const [was, setWas] = useState(open);
  const [leavingNow, setLeaving] = useState(false);
  if (was !== open) {
    setWas(open);
    setLeaving(!open && animate && !away && document.visibilityState !== "hidden" && ui.get().secrets === 0 && document.documentElement.dataset.nav === undefined && !matchMedia("(prefers-reduced-motion: reduce)").matches);
  } else if (leavingNow && !animate) {
    // No longer one to animate (the window widened out of the phone layout): it goes now.
    setLeaving(false);
  }
  useEffect(() => {
    if (!leavingNow) return;
    const end = () => setLeaving(false);
    closing.add(end);
    const timer = setTimeout(end, EXIT_MS + 100);
    return () => {
      closing.delete(end);
      clearTimeout(timer);
    };
  }, [leavingNow]);
  const shut = leavingNow && !open && animate;
  return { shown: open || shut, closing: shut, end: () => setLeaving(false) };
}

/** Whether the app is away (`appLeft`) and not yet back: nothing starts an exit then, as no frame may draw it
 * until a return, which would show what had already gone. */
let away = false;
export const appAway = () => away;

/** The app went to the background (hidden, the page going away, the shell's "away"): its timers may not run
 * until it is back, and nothing should wait there. What is leaving goes now, in this call. */
export const appLeft = () => {
  away = true;
  flushSync(giveWay);
};

/** The app is in front again (the page shown, the shell's "front", the user's hand on it). */
export const appBack = () => {
  away = false;
};

if (typeof document !== "undefined") {
  document.addEventListener("visibilitychange", () => {
    if (document.visibilityState === "hidden") appLeft();
    else appBack();
  });
  window.addEventListener("pagehide", appLeft);
  window.addEventListener("pageshow", appBack);
  document.addEventListener("pointerdown", appBack, { capture: true, passive: true });
}
