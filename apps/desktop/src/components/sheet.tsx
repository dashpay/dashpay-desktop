// SheetScaffold (UX-SPEC C23): a modal dialog with the 64 pt header (title, close), Escape to
// close, focus kept inside while open and returned to the opener on close. Focus starts on a
// finished result's marked action, else the element marked `data-autofocus` (when enabled), else on
// the first focusable one (the close button), and again whenever `focusKey` changes (a sheet with
// steps). `closable={false}` holds the sheet open while something it must report back is running.
//
// A finished result's only action (Done, Close) is marked `data-result-action`: it takes focus on open
// and on a `focusKey` change, and when it shows inside a step unless the user has moved focus elsewhere
// in the sheet, so Enter or Return presses it. Only a result step marks it, never a step that confirms. The Enter that presses it is held to one press:
// its auto-repeat presses nothing that gets focus next.
//
// A sheet opened from inside the shell (Pay, Receive) renders into App's sheet layer, above the
// shell and below the lock screen, and the shell goes inert while it is open (U-03 D22).

import { device } from "../app/device";
import { placePageFocus } from "../app/currentPage";
import { useCompact } from "../app/layout";
import { scriptFocus } from "../app/userGesture";
import { useSheetDrag } from "./sheetDrag";
import { useFitFigures } from "./fitFigures";
import { createContext, useContext, useEffect, useLayoutEffect, useRef, useState, useSyncExternalStore, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { notePressedAction, type GrantModel } from "../tools/grant";
import type { GrantPurposeSpec } from "../api/generated/types";
import { CREDITS_PER_DUFF } from "../api/pending";
import { useBackHandler } from "../app/navigation";
import { t, useT } from "../i18n";
import { DashButton } from "./basics";
import { splitLastWords } from "./sheetTitle";
import { lastSheetOpened, sheetCovered, sheetOpened, watchSheets } from "./sheetOrder";
import { appAway, giveWay, leaveBehind } from "./sheetExit";
import { holdPinKeys } from "./sheetArrival";
import { leavePlace, morphInto, stepTravels, takePlace } from "./sheetMorph";
import { markAt, markSays, type StepSummary } from "./stepSummary";

// What last lost focus: a sheet opened before its code arrived reads its opener from here (the page
// goes inert first, and the browser moves focus to the body).
let lastBlurred: HTMLElement | null = null;
if (typeof document !== "undefined") {
  document.addEventListener("focusout", (e) => {
    if (e.target instanceof HTMLElement) lastBlurred = e.target;
  }, true);
}

/** App's layer for sheets opened inside the shell; `null` renders a sheet in place. */
export const SheetLayer = createContext<HTMLElement | null>(null);
/** The enclosing sheet's close: a step inside that hands over to another sheet closes this one first. */
export const SheetClose = createContext<(() => void) | null>(null);
/** A PIN step inside the sheet says whether it can be left by closing the sheet (`true` while it
 * waits for the PIN, `false` while one is checked or once it is gone): a sheet held open while its
 * action runs can still be closed from the step that action waits on. */
export const SheetStep = createContext<((closable: boolean) => void) | null>(null);

let layered = 0;
const watchers = new Set<() => void>();
function hold(by: number) {
  layered += by;
  for (const w of watchers) w();
}

/** The last press (a click, a tap, Enter or Space on a button: not a scroll's start), when, and
 * whether a grant's automatic prompt has taken it. A tap does not focus a button on iOS, so focus
 * cannot tell. */
let lastPress: { el: Element; at: number; taken: boolean } | null = null;
/** Records a press on `el`. */
export function notePress(el: Element, at = performance.now()) {
  lastPress = { el, at, taken: false };
}

/** A review as an action pressed in it found it: what it said it approves (`components/stepSummary.tsx`),
 * its total row (the PIN step's line) and its place (the height the step keeps, the scroll leaving it
 * restores), read before the action's own handler builds its grant or changes the review. */
export type ReviewAtPress = { summary: StepSummary; line: StepLine; place: SheetPlace; mark: HTMLElement | null };
/** Each panel's review at the last action pressed in it: kept until the next action there, so a tap
 * that starts nothing, or a step asked long after, never reads anything but what the action saw. */
const atAction = new WeakMap<Element, ReviewAtPress>();
/** `panel`'s review as its last action found it; `null` when no action was pressed in it. */
export function reviewAtAction(panel: HTMLElement | null): ReviewAtPress | null {
  return panel ? (atAction.get(panel) ?? null) : null;
}
/** What can start a request: a control, not text or a title. A key of a PIN step is not one. */
const ACTION = 'button, [role="button"], input[type="submit"], input[type="button"]';
function noteAction(el: Element) {
  const control = el.closest(ACTION);
  if (!control || control.closest(".sheet-credential, .grant-in-place, .cred-step")) return;
  const at = (panel: HTMLElement): ReviewAtPress => {
    const mark = markAt(panel, el);
    const cap = mark?.dataset.stepCap;
    const label = t("transfer.review.rows.totalAtMost");
    return { summary: markSays(mark), line: cap ? { label, figure: cap, text: `${label} ${cap}` } : stepLine(panel), place: sheetPlace(panel), mark };
  };
  const sheet = el.closest<HTMLElement>(".sheet");
  if (sheet) atAction.set(sheet, at(sheet));
  notePressedAction();
  // The request the action starts carries what its review said: each model this review hosts is named.
  for (const host of hosts.filter((h) => h.panel.contains(el))) {
    const review = at(host.panel);
    atAction.set(host.panel, review);
    for (const grants of host.grants) grants.name({ ...review, own: true });
  }
}
if (typeof document !== "undefined") {
  // Before React's own handler: the press is known when the action it starts asks. A press on an
  // action still arming (`DashButton`'s `arm`) does nothing, so it asks nothing either.
  document.addEventListener(
    "click",
    (e) => {
      if (!(e.target instanceof Element) || e.target.closest("[data-arming]")) return;
      notePress(e.target);
      noteAction(e.target);
    },
    true,
  );
}

/** A review's total: what leaves the wallet with every fee, its row holding the review's own words
 * for it (`.detail-label`: "Total", "Total, up to") and its figure (`.detail-value`). A fees
 * breakdown's sum (`FeeParts`) is not one. */
const totalRows = (panel: HTMLElement) => [...panel.querySelectorAll(".review-summary-total")].filter((row) => !row.closest(".review-fee-sheet-parts"));

/** A PIN step's one line above its dots, as the review draws it: `label` its words ("Total, up
 * to"), `figure` the figure's own text as drawn ("1.85 tDASH", `lineDuffs` reads it), `text` the two
 * as one line, for a name. All `""` when the review has no total row, or one without both (the title
 * says it). */
export type StepLine = { label: string; figure: string; text: string };
export const NO_STEP_LINE: StepLine = { label: "", figure: "", text: "" };
export function stepLine(panel: HTMLElement | null): StepLine {
  const rows = panel ? totalRows(panel) : [];
  if (rows.length !== 1) return NO_STEP_LINE;
  const drawn = (part: string) => rows[0].querySelector(part)?.textContent ?? "";
  const label = drawn(".detail-label").replace(/\s+/g, " ").trim();
  const figure = drawn(".detail-value").trim();
  return label && figure ? { label, figure, text: `${label} ${figure.replace(/\s+/g, " ")}` } : NO_STEP_LINE;
}

/** A PIN step's line: the review's words, then its figure isolated left to right as the review draws
 * it (an amount's own `dir`), so right to left it reads in the review's order. Its slot is kept when
 * it is blank. */
export function PinStepLine({ line, testId }: { line: StepLine; testId: string }) {
  return (
    <p className="pin-step-line" data-testid={testId}>
      {line.text && (
        <>
          {line.label} <bdi dir="ltr">{line.figure.replace(/[^\S\u2009]+/gu, " ")}</bdi>
        </>
      )}
    </p>
  );
}

/** Duffs per unit, by the unit's name as an amount draws it (amount.ts `unitName`). */
const UNIT_DUFFS: ReadonlyArray<[RegExp, bigint, number]> = [
  [/^μt?DASH$/u, 100n, 2],
  [/^mt?DASH$/u, 100_000n, 5],
  [/^t?DASH$/u, 100_000_000n, 8],
  [/^t?duffs$/u, 1n, 0],
];

/** A review's figure in duffs, read exactly as the app draws it (amount.ts `format` with its unit's
 * name: "1.845 tDASH", "12\u2009345.5 mDASH"): digits grouped by U+2009 only, a "." and at most the
 * unit's decimals, one space, the unit. `null` for anything else (hidden amounts, another currency, a
 * sign, a comma, another space, a second number): the line then shows nothing. */
export function lineDuffs(figure: string): bigint | null {
  const m = /^(\d{1,3}(?:\u2009\d{3})+|\d+)(?:\.(\d+))? (\S+)$/u.exec(figure);
  if (!m) return null;
  const unit = UNIT_DUFFS.find(([name]) => name.test(m[3]));
  if (!unit) return null;
  const [, factor, decimals] = unit;
  const frac = m[2] ?? "";
  if (frac.length > decimals) return null;
  return BigInt(m[1].replaceAll("\u2009", "")) * factor + BigInt(frac.padEnd(decimals, "0") || "0");
}

/** What a grant for `purposes` lets leave, in duffs: its `maxDuffs`, and its `maxCredits` rounded up
 * to the duff; `null` for a grant that names no amount. */
export function grantCapDuffs(purposes: readonly GrantPurposeSpec[]): bigint | null {
  let duffs = 0n;
  let credits = 0n;
  let capped = false;
  for (const p of purposes) {
    if ("maxDuffs" in p) {
      duffs += BigInt(p.maxDuffs);
      capped = true;
    }
    if ("maxCredits" in p) {
      credits += BigInt(p.maxCredits);
      capped = true;
    }
  }
  return capped ? duffs + (credits + CREDITS_PER_DUFF - 1n) / CREDITS_PER_DUFF : null;
}

/** A PIN step's line for a grant for `purposes`: the review's total only when its figure is what the
 * grant lets leave; otherwise none (a total above a PIN pad is the grant's cap, or is not shown). */
export function lineForGrant(line: StepLine, purposes: readonly GrantPurposeSpec[]): StepLine {
  const cap = grantCapDuffs(purposes);
  return line.text !== "" && cap !== null && lineDuffs(line.figure) === cap ? line : NO_STEP_LINE;
}

/** Each sheet's last growth. */
const growths = new WeakMap<HTMLElement, Animation>();

/** Keeps a sheet's bottom edge, its PIN step's pad and Cancel still while a step makes it taller:
 * from `from` (its height before the step was drawn) it grows, top edge only, once per change of
 * height, with the sheet's own easing in 200 ms, at once under reduced motion. Returns a stop. */
export function growWithStep(panel: HTMLElement, from: number | null): () => void {
  let last = from ?? panel.getBoundingClientRect().height;
  // An animation's own frames are not a change of height.
  const animating = () => panel.getAnimations().some((a) => a.playState === "running" && (a.effect as KeyframeEffect | null)?.getKeyframes().some((k) => "height" in k));
  const grow = () => {
    if (animating()) return;
    // Over by the clock, a growth can still be drawn part way (WebKit, on a page too busy to draw its last frames):
    // off the sheet, what is read is the sheet's own height.
    const over = growths.get(panel);
    if (over?.playState === "finished") over.cancel();
    const to = panel.getBoundingClientRect().height;
    if (to > last + 0.5 && !matchMedia("(prefers-reduced-motion: reduce)").matches) {
      const easing = getComputedStyle(panel).getPropertyValue("--compact-ease").trim() || "ease-out";
      growths.set(panel, panel.animate([{ height: `${last}px` }, { height: `${to}px` }], { duration: 200, easing }));
    }
    last = to;
  };
  grow();
  // What the step draws grows the sheet in the frame it is drawn (a mutation's callback runs before
  // that frame is laid out), never from a ResizeObserver's callback: an animation started there
  // resizes what it watches, a loop the browser reports as an error.
  const drawn = new MutationObserver(grow);
  drawn.observe(panel, { subtree: true, childList: true, attributes: true, characterData: true });
  // A window that changes size resizes the sheet at once, as without a step: that is its height now.
  const sized = new ResizeObserver(() => {
    if (!animating()) last = panel.getBoundingClientRect().height;
  });
  sized.observe(panel);
  return () => {
    drawn.disconnect();
    sized.disconnect();
  };
}

/** A sheet as a step is asked for, read before the step is drawn into it (and before what the press
 * changes): its height, which the step keeps, and its body's scroll, which leaving the step restores. */
export type SheetPlace = { height: number | null; scroll: number | null };
export const NO_PLACE: SheetPlace = { height: null, scroll: null };
export function sheetPlace(sheet: HTMLElement | null): SheetPlace {
  if (!sheet) return NO_PLACE;
  const body = sheet.querySelector<HTMLElement>(":scope > .sheet-body");
  return { height: sheet.getBoundingClientRect().height, scroll: body ? body.scrollTop : null };
}

/** A step drawn in a sheet's place (a PIN step): marks `panel` with `mark` (its styles hide the
 * sheet's body for the step) and, when `hold`, holds the sheet's place (`holdPlace`): marked first,
 * so it grows to the step alone, never to the body and the step together. */
export function stepInPlace(panel: HTMLElement, mark: "authorizing" | "pinStep", hold: boolean, place: SheetPlace): () => void {
  panel.dataset[mark] = "";
  const release = hold ? holdPlace(panel, place) : () => undefined;
  return () => {
    delete panel.dataset[mark];
    release();
  };
}

/** Keeps a sheet at least as tall as it was (`place`) while a step takes its place, and grows it to
 * the step (`growWithStep`). The undo scrolls the body back to where it was before the next frame is
 * drawn, once the renders that end the step have put back what it hides (a footer drawn again):
 * before, the body could be too short to scroll that far. */
export function holdPlace(panel: HTMLElement, place: SheetPlace): () => void {
  const body = panel.querySelector<HTMLElement>(":scope > .sheet-body");
  if (place.height) panel.style.minHeight = `${place.height}px`;
  const stopGrowing = growWithStep(panel, place.height);
  return () => {
    stopGrowing();
    panel.style.minHeight = "";
    const { scroll } = place;
    if (!body || scroll === null) return;
    // At once, so no frame is drawn at the top; again once the review's own parts are back in place.
    body.scrollTop = scroll;
    requestAnimationFrame(() => void (body.scrollTop = scroll));
  };
}

/** How long a press in a review stays the one that asked (a Platform read can run in between). */
const ASKED_BY_PRESS_MS = 30_000;
/** How soon after a press a sheet it opened is up (Finish opens its transfer and asks at once). */
const OPENED_BY_PRESS_MS = 5_000;

/** A place for a grant's credential step: a review sheet, or a page step (`CredentialPlace`), that
 * hosts the grants of its own flows, and only those. */
export type SheetHost = { panel: HTMLElement; slot: HTMLElement; openedAt: number; grants: readonly GrantModel[] };
let hosts: readonly SheetHost[] = [];
const hostWatchers = new Set<() => void>();
function setHosts(next: readonly SheetHost[]) {
  hosts = next;
  for (const w of hostWatchers) w();
}

/** Registers `slot` as the place for `grants`' credential step while it is mounted. */
function useCredentialHost(panel: () => HTMLElement | null | undefined, slot: { current: HTMLDivElement | null }, grants: GrantModel | readonly GrantModel[] | undefined) {
  const host = useRef<SheetHost | null>(null);
  const list = grants === undefined ? [] : Array.isArray(grants) ? (grants as readonly GrantModel[]) : [grants as GrantModel];
  if (host.current) host.current.grants = list;
  useLayoutEffect(() => {
    const el = panel();
    if (!el || !slot.current) return;
    const own = { panel: el, slot: slot.current, openedAt: performance.now(), grants: list };
    host.current = own;
    setHosts([...hosts, own]);
    return () => {
      host.current = null;
      setHosts(hosts.filter((h) => h !== own));
    };
    // The host is registered once; its grants are kept current above.
  }, []);
}

/** The open sheets and page steps that host credential steps, newest last. */
export function useSheetHosts(): readonly SheetHost[] {
  return useSyncExternalStore(
    (w) => {
      hostWatchers.add(w);
      return () => void hostWatchers.delete(w);
    },
    () => hosts,
    () => hosts,
  );
}

/** Whether `host` is still open. */
export function hostOpen(host: SheetHost): boolean {
  return hosts.includes(host);
}

/** Whether the press that asked for a grant in `host` is still untaken: a press in its
 * review (not in a credential step), or the press that just opened it. Taking it is once per
 * press, so one tap asks at most one prompt by itself. */
export function takePress(host: SheetHost): boolean {
  const p = lastPress;
  if (!p || p.taken || performance.now() - p.at >= ASKED_BY_PRESS_MS) return false;
  // A press in a credential step (a PIN key, Face ID, Cancel) answered that step: it asks nothing more.
  if (p.el.closest(".sheet-credential")) return false;
  const opened = host.openedAt >= p.at && host.openedAt - p.at < OPENED_BY_PRESS_MS;
  if (!host.panel.contains(p.el) && !opened) return false;
  p.taken = true;
  return true;
}

/** A page step's place for the credential step of `grants`, as a review sheet has its own: the
 * step is the element this sits in, and its `[data-gives-way]` actions give way while it shows. */
export function CredentialPlace({ grants }: { grants: GrantModel | readonly GrantModel[] }) {
  const slot = useRef<HTMLDivElement>(null);
  // The parent's own ref is not attached yet when this registers (children's layout effects run first).
  useCredentialHost(() => slot.current?.parentElement, slot, grants);
  return <div ref={slot} className="sheet-credential" />;
}

/** Whether a sheet is open in the layer: the shell behind it takes no focus. */
export function useLayeredSheet(): boolean {
  return useSyncExternalStore(
    (w) => {
      watchers.add(w);
      return () => void watchers.delete(w);
    },
    () => layered > 0,
    () => false,
  );
}

/** A scrim press this soon after a sheet opens is the rest of the click that opened it (a quick
 * second click on the button the sheet replaced), not a dismissal. */
const CARRIED_PRESS_MS = 600;

export const FOCUSABLE = 'button:not([disabled]), [href], input:not([disabled]), select, textarea, summary, [tabindex]:not([tabindex="-1"])';
export const RESULT_ACTION = "[data-result-action]:not(:disabled)";
export const AUTOFOCUS = "[data-autofocus]:not(:disabled)";

export function tabbable(el: HTMLElement): boolean {
  if (el.matches(":disabled") || el.closest("[inert]") || getComputedStyle(el).visibility !== "visible") return false;
  const ownDetails = el.tagName === "SUMMARY" && el.parentElement?.tagName === "DETAILS" ? el.parentElement.parentElement : el;
  if (ownDetails?.closest("details:not([open])")) return false;
  return el.checkVisibility ? el.checkVisibility({ checkVisibilityCSS: true }) : el.getClientRects().length > 0;
}

/** Brings `part` of a form out from behind the buttons that stay in view over it (pinnedFoot.tsx StayingActions). The
 * browser leaves it there, as it counts it as in view. */
export function showAboveActions(part: Element | null | undefined) {
  const body = part?.closest(".sheet-body");
  const row = body?.querySelector(".sheet-actions.is-staying");
  if (!part || !body || !row || row.contains(part) || getComputedStyle(row).position !== "sticky") return;
  // The row's soft edge covers nothing yet.
  const under = part.getBoundingClientRect().bottom - row.getBoundingClientRect().top - parseFloat(getComputedStyle(row).paddingTop);
  if (under > 0) body.scrollTop += Math.ceil(under);
}

/** Where focus starts in `panel`: a finished result's marked action, else `data-autofocus`, else the
 * first control. A disabled field takes no focus: the first control that can does, else the dialog
 * itself, so a screen reader says its title (a payment being sent has nothing to press). */
export function focusTarget(panel: HTMLElement): HTMLElement {
  return panel.querySelector<HTMLElement>(RESULT_ACTION) ?? panel.querySelector<HTMLElement>(AUTOFOCUS) ?? panel.querySelector<HTMLElement>(FOCUSABLE) ?? panel;
}

const CAPTURE = { capture: true };

/** Until Enter is released, its auto-repeat presses nothing: the sheet it dismissed gives focus back
 * to its opener, which can be a confirm button. It only ever drops repeats: a release the page never
 * sees (the window lost focus meanwhile) ends it at the next fresh Enter. It outlasts the window losing
 * focus: an OS prompt raised by the press (the device's unlock) gives it back with the key still down. */
export function holdEnterRepeat(on: EventTarget = window) {
  const repeat = (e: Event) => {
    const k = e as KeyboardEvent;
    if (k.key !== "Enter") return;
    if (!k.repeat) return end();
    k.preventDefault();
    k.stopPropagation();
  };
  const release = (e: Event) => {
    if ((e as KeyboardEvent).key === "Enter") end();
  };
  const end = () => {
    on.removeEventListener("keydown", repeat, CAPTURE);
    on.removeEventListener("keyup", release, CAPTURE);
  };
  on.addEventListener("keydown", repeat, CAPTURE);
  on.addEventListener("keyup", release, CAPTURE);
}

/** Enter on this sheet's marked result action: a held Enter (the passphrase's, say) does not press it,
 * and a fresh one holds its own repeats until it is released. */
export function enterOnResult(e: Pick<KeyboardEvent, "key" | "repeat" | "target" | "preventDefault">, panel: Element | null, on?: EventTarget) {
  const target = e.target as Element;
  if (e.key !== "Enter" || target.closest('[aria-modal="true"]') !== panel || !target.matches(RESULT_ACTION)) return;
  if (e.repeat) return e.preventDefault();
  holdEnterRepeat(on);
}

/** A control whose held Enter is meant to repeat (a date picker's month arrows) carries this attribute. */
export const ENTER_REPEATS = "data-enter-repeats";

/** What a held Enter presses once: a control, never a field (a textarea's newlines, a field's own Enter). */
function pressedOnce(el: Element): boolean {
  return el.matches('button, a[href], [role="button"]') && !el.hasAttribute(ENTER_REPEATS);
}

/** In a sheet, a held Enter on a control presses it once: a fresh Enter on one holds its repeats until the key
 * is released, wherever focus goes meanwhile (Try again taking focus back after its retry). */
export function enterOnControl(e: Pick<KeyboardEvent, "key" | "repeat" | "target">, panel: Element | null, on?: EventTarget) {
  const target = e.target as Element;
  if (e.key !== "Enter" || e.repeat || target.closest('[aria-modal="true"]') !== panel || target.matches(RESULT_ACTION) || !pressedOnce(target)) return;
  holdEnterRepeat(on);
}

/** A held Enter's repeat onto the control this sheet put focus on (`placed`) presses nothing: a key held down
 * from a field before (the review's passphrase) does not press a result's Try again over and over. */
export function enterRepeatOnPlaced(e: Pick<KeyboardEvent, "key" | "repeat" | "target" | "preventDefault">, placed: Element | null) {
  if (e.key === "Enter" && e.repeat && placed !== null && e.target === placed && pressedOnce(placed)) e.preventDefault();
}

/** Whether a result action that just showed takes focus from `at`: only from focus the sheet lost (on
 * nothing, the page, the dialog itself or a removed node) or still holds where it put it. Never from
 * what the user moved to, and never from another sheet. */
export function resultTakesFocus(at: Element | null, panel: Element, placed: Element | null): boolean {
  return !at || at === at.ownerDocument.body || at === panel || !at.isConnected || at === placed;
}

/** Focuses where the sheet starts (`focusTarget`) and remembers it as the sheet's own placement. `data-autofocus="top"`
 * leaves a sheet too long for the screen at its top, for one whose first lines have to be read. */
export function placeFocus(panel: HTMLElement, placed: { current: Element | null }) {
  // iOS types only into a field focused while a tap is handled (app/userGesture.ts): a sheet that
  // opened by itself (a background step's grant) starts on the dialog, and the field waits for a tap.
  // A field typed on the app's own keypad (`inputmode="none"`) takes no keys from iOS: it is focused.
  placed.current = scriptFocus(focusTarget(panel), panel, device.info.os);
  const at = placed.current as HTMLElement;
  if (at.dataset?.autofocus === "top") at.focus({ preventScroll: true });
  else at.focus();
}

/** Focus moved to `target`: anywhere else in this sheet than where the sheet put it, the user moved it. */
export function focusMoved(target: Element, panel: Element | null, placed: { current: Element | null }) {
  if (target !== placed.current && target.closest('[aria-modal="true"]') === panel) placed.current = null;
}

/** Moves focus to a result action when one shows in `panel` (`resultTakesFocus`); `placed` is where
 * the sheet last put focus. Returns the disconnect. */
export function watchResultAction(panel: HTMLElement, placed: { current: Element | null }, Observer: typeof MutationObserver = MutationObserver): () => void {
  let shown = panel.querySelector(RESULT_ACTION);
  const watch = new Observer(() => {
    const now = panel.querySelector<HTMLElement>(RESULT_ACTION);
    if (now && now !== shown && resultTakesFocus(panel.ownerDocument.activeElement, panel, placed.current)) {
      placed.current = now;
      now.focus();
    }
    shown = now;
  });
  watch.observe(panel, { subtree: true, childList: true, attributes: true, attributeFilter: ["data-result-action", "disabled"] });
  return () => watch.disconnect();
}

/** Clears the selection when it is in `panel`, as the sheet closes and before its nodes go. A click on
 * the sheet's text (its Details summary) leaves a caret there; removing it under that caret while a
 * screen reader or another AT-SPI client reads the window aborts WebKitGTK's web process (issue 1635). */
export function dropSelectionIn(panel: Node, selection: Selection | null) {
  if (!selection || selection.rangeCount === 0) return;
  if (panel.contains(selection.anchorNode) || panel.contains(selection.focusNode)) selection.removeAllRanges();
}

/** Focus that left `panel` for nothing (a focused button went disabled while its action runs, or
 * the element was removed) comes back to the panel itself on the next frame, so Escape and Tab still
 * reach the sheet. Not when another sheet covers this one (`covered`), when focus went somewhere,
 * or when the window itself lost focus (its active element stays). */
export function keepFocusIn(e: Pick<FocusEvent, "relatedTarget" | "target">, panel: HTMLElement | null, covered: () => boolean, frame: (run: () => void) => void = requestAnimationFrame) {
  const from = e.target as Element | null;
  if (e.relatedTarget !== null || !panel || !from || from.closest('[aria-modal="true"]') !== panel) return;
  frame(() => {
    const at = panel.ownerDocument.activeElement;
    if (!panel.isConnected || covered() || panel.closest("[inert]") || (at && at !== panel.ownerDocument.body)) return;
    panel.focus({ preventScroll: true });
  });
}

/** Whether focus has nowhere to be: on nothing or the page, or, for `el`, parked on the panel of the sheet
 * that holds `el` (`keepFocusIn` puts focus that fell to nothing there). Code that gives focus back only
 * when it is lost asks this, so a control in that sheet may take it back from its own panel. */
export function focusIsLost(el?: Element | null, doc: Pick<Document, "activeElement" | "body"> = el?.ownerDocument ?? document): boolean {
  const at = doc.activeElement;
  return at === null || at === doc.body || (!!el && at.matches('[aria-modal="true"]') && at.contains(el));
}

/** How many frames a closed sheet keeps trying to give focus back while it is lost. */
const RETURN_FOCUS_FRAMES = 30;

/** A selector that finds `el` again if it is drawn anew: its transaction. A test id names a kind of
 * control (every request's Accept), not the one that opened the sheet. */
function openerName(el: HTMLElement | null): string | null {
  return el?.dataset.txid ? `[data-txid="${CSS.escape(el.dataset.txid)}"]` : null;
}

/** Whether `body` has content past its end. A footer pinned over that content is marked
 * `data-covers` and draws its top edge, so what scrolls under it does not look like the end. */
export function moreBelow(body: Pick<HTMLElement, "scrollHeight" | "scrollTop" | "clientHeight">): boolean {
  return body.scrollHeight - body.scrollTop - body.clientHeight > 1;
}

/** A sheet's own pinned footers: its actions, or a form's submit (compact.css). */
const FOOTERS = ".sheet-actions, form > .dash-button[type='submit']";

/** Marks a sheet's pinned footers `data-covers` while its body has more below them. Only a phone styles the
 * mark, so only a phone watches (`enabled`). */
function useMoreBelow(panel: { current: HTMLElement | null }, body: { current: HTMLElement | null }, enabled: boolean) {
  useEffect(() => {
    const el = body.current;
    const at = panel.current;
    if (!enabled || !el || !at) return;
    const mark = () => {
      const more = moreBelow(el);
      // A sheet opened from inside this one is drawn inside it, and marks its own.
      for (const footer of el.querySelectorAll(FOOTERS)) if (footer.closest(".sheet") === at) footer.toggleAttribute("data-covers", more);
    };
    const sizes = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(mark);
    const watch = () => {
      sizes?.disconnect();
      sizes?.observe(el);
      for (const child of el.children) sizes?.observe(child);
      mark();
    };
    const added = typeof MutationObserver === "undefined" ? null : new MutationObserver(watch);
    added?.observe(el, { childList: true, subtree: true });
    el.addEventListener("scroll", mark, { passive: true });
    watch();
    return () => {
      sizes?.disconnect();
      added?.disconnect();
      el.removeEventListener("scroll", mark);
    };
  }, [enabled]);
}

/** A phone sheet's title, its last two words kept together where they fit (components/sheetTitle.ts). */
function PhoneTitle({ title }: { title: string }) {
  const [head, end] = splitLastWords(title, useT().language.dir === "rtl");
  if (!end) return title;
  return (
    <>
      {head}
      <span className="sheet-title-end">{end}</span>
    </>
  );
}

export function Sheet({
  title,
  onClose,
  width,
  testId,
  focusKey,
  closable = true,
  stepped = false,
  inert = false,
  slideOut = false,
  takesPlaceOf,
  stepKey,
  stepHolds,
  returnFocus,
  grants,
  children,
}: {
  title: ReactNode;
  onClose: () => void;
  width: "small" | "medium" | "large";
  testId: string;
  focusKey?: string;
  closable?: boolean;
  /** A flow of steps (a wizard): on a phone the sheet takes one height, the screen's, from its first
   * step to its last, and each step scrolls inside it. */
  stepped?: boolean;
  /** Another sheet covers this one: no focus, hidden from assistive tech. */
  inert?: boolean;
  /** Where focus goes on close, instead of the element focused at open (gone, or `<body>`
   * when one sheet replaced another). */
  returnFocus?: () => HTMLElement | null;
  /** The flows whose credential step this sheet hosts in place: its review's Confirm asks them. */
  grants?: GrantModel | readonly GrantModel[];
  /** On a phone, slide back down as it closes (sheetExit.ts). Only for a sheet that holds no secret, no
   * bearer value (an invitation or saved link, a gift-card code) and no text the user typed or pasted;
   * every such sheet is listed in sheetSlideOut.test.ts. Others close in one frame. */
  slideOut?: boolean;
  /** On a phone, the sheets (by test id) whose place this one takes when it opens as one of them closes: it
   * starts where that one was and travels to its own height (sheetMorph.ts). */
  takesPlaceOf?: string | readonly string[];
  /** On a phone, the step the sheet shows when its steps swap in place (a payment's confirm, progress and outcome):
   * when it changes, the sheet travels from the height it had to its new one and the new step takes no press for a
   * moment (sheetMorph.ts, `stepTravels`). A sheet given one at first that is given none for a while shows what it
   * shows then at its own height at once, as without one; given one again, it travels from there. */
  stepKey?: string;
  /** With `stepKey`: the step shown is one the payment only passes through while it works, replaced without anything
   * the user does (its Sending). The sheet keeps its height a moment before travelling into it, so a step that comes
   * at once after is travelled to straight; into any other step it travels at once. Timing only: the guard, what may
   * close and what is drawn are the same either way. */
  stepHolds?: boolean;
  children: ReactNode;
}) {
  const t = useT();
  const panel = useRef<HTMLDivElement>(null);
  const openedAt = useRef(performance.now());
  const layer = useContext(SheetLayer);
  const [stepClosable, setStepClosable] = useState(false);
  closable ||= stepClosable;
  // On a phone a downward drag closes it too (sheetDrag.ts).
  const compact = useCompact();
  useSheetDrag(panel, compact && !inert, closable, onClose);
  // System back (Android back, iOS edge swipe) closes the sheet, or does nothing while it is held open.
  useBackHandler(true, () => {
    if (closable) onClose();
  });
  useEffect(() => {
    if (!layer) return;
    hold(1);
    return () => hold(-1);
  }, [layer]);
  // Its place in the stack: a sheet opened over this one covers it (`data-covered`).
  const order = useRef(0);
  useEffect(() => {
    const close = sheetOpened(panel.current);
    order.current = lastSheetOpened();
    return close;
  }, []);
  const covered = useSyncExternalStore(watchSheets, () => sheetCovered(order.current, panel.current), () => false);
  useEffect(() => {
    // The opener first: the effect below moves focus away from it. A sheet whose code arrived late
    // finds the page already inert and focus on the body: its opener is what lost focus to that.
    const active = document.activeElement as HTMLElement | null;
    const opener = active && active !== document.body ? active : lastBlurred;
    // A list read again while the sheet was open may have drawn the opener anew: found by its name.
    const name = openerName(opener);
    return () => {
      const target = () => returnFocus?.() ?? (opener?.isConnected ? opener : name ? document.querySelector<HTMLElement>(name) : null);
      const lost = () => focusIsLost(target());
      // Focus into an inert part of the page does nothing: while the opener is still inside one (the
      // shell under a layer, until React has committed its release), wait a frame and look again,
      // returning focus only while it is still lost (not if another sheet or the user took it).
      const back = (frames = RETURN_FOCUS_FRAMES) => {
        const to = target();
        if (!to?.isConnected) return;
        // An opener in a row that is leaving its list (components/leavingRows.tsx) is gone: the sheet that
        // holds the row takes focus, as it takes focus that falls from it.
        const leaving = to.closest("[data-collapsing]");
        if (leaving) {
          if (focusIsLost()) leaving.closest<HTMLElement>('[aria-modal="true"]')?.focus({ preventScroll: true });
          return;
        }
        if (!to.closest("[inert]")) placePageFocus(to);
        // A part of the page that goes inert for a moment as the sheet leaves drops focus without a
        // word: look again next frame while it is still lost.
        if (frames > 0 && document.activeElement !== to) requestAnimationFrame(() => lost() && back(frames - 1));
      };
      if (!layer) return back();
      requestAnimationFrame(() => lost() && back());
    };
    // The opener and the return target are read when the sheet opens and closes.
  }, []);
  const slot = useRef<HTMLDivElement>(null);
  const body = useRef<HTMLDivElement>(null);
  useMoreBelow(panel, body, compact);
  useFitFigures(body, compact);
  useCredentialHost(() => panel.current, slot, grants);
  // Where the sheet last put focus; cleared once the user moves it within the sheet.
  const placed = useRef<Element | null>(null);
  useEffect(() => {
    if (!inert && panel.current) placeFocus(panel.current, placed);
  }, [focusKey, inert]);
  // A step inside the sheet that shows a result moves focus to its marked action.
  useEffect(() => (panel.current ? watchResultAction(panel.current, placed) : undefined), []);
  // A layout effect's cleanup runs before React removes the sheet's nodes; a passive one's, after.
  const slides = useRef(false);
  slides.current = compact && !inert && slideOut;
  const leaves = useRef(false);
  leaves.current = compact && !inert && !covered;
  // The place it took: a development build runs this effect twice, and the second run travels from it too.
  const took = useRef<number | null>(null);
  useLayoutEffect(() => {
    const el = panel.current;
    took.current ??= compact && takesPlaceOf ? takePlace(takesPlaceOf) : null;
    giveWay();
    const endTravel = el && took.current !== null ? morphInto(el, took.current) : undefined;
    const endHold = el && compact ? holdPinKeys(el) : undefined;
    return () => {
      endTravel?.();
      endHold?.();
      if (el) dropSelectionIn(el, el.ownerDocument.getSelection());
      if (el && leaves.current && !appAway()) leavePlace(testId, el);
      // On a phone a copy slides it back down, if it opted in (sheetExit.ts).
      if (el?.parentElement && slides.current) leaveBehind(el.parentElement);
    };
  }, []);
  // The height it was last painted at, read after each layout before its frame is drawn: where a new step travels from.
  const keyed = useRef(stepKey !== undefined).current;
  const travels = compact && !stepped && !inert && keyed;
  const paintedHeight = useRef<number | null>(null);
  useLayoutEffect(() => {
    const el = panel.current;
    if (!el || !travels) return;
    const sized = new ResizeObserver(() => (paintedHeight.current = el.getBoundingClientRect().height));
    sized.observe(el);
    return () => sized.disconnect();
  }, [travels]);
  const steps = useRef<ReturnType<typeof stepTravels> | null>(null);
  const shownKey = useRef(stepKey);
  // Run as the step commits, before the step's own layout effects (`StepEffect`): what travels lets go of the sheet
  // first, so they lay it out at its own height (a Details panel keeping room above it).
  const onStep = () => {
    const el = panel.current;
    if (stepKey === shownKey.current) return;
    shownKey.current = stepKey;
    // No step to travel to: whatever travels ends now, before this frame is drawn.
    if (stepKey === undefined) return steps.current?.end();
    steps.current?.settle();
    const painted = paintedHeight.current;
    if (!el || !travels || painted === null) return;
    // Once what this commit's own layout effects set has been laid out too (a Details panel that keeps room above it
    // renders again before paint): the height the step travels to is its last.
    const key = stepKey;
    queueMicrotask(() => {
      if (shownKey.current === key && el.isConnected) (steps.current ??= stepTravels(el)).step(painted, !!stepHolds);
    });
  };
  useLayoutEffect(() => () => steps.current?.end(), []);

  const onKeyDown = (e: React.KeyboardEvent) => {
    if (e.key === "Escape") {
      e.stopPropagation();
      if (closable) onClose();
      return;
    }
    enterOnResult(e, panel.current);
    enterOnControl(e, panel.current);
    enterRepeatOnPlaced(e, placed.current);
    const own = (e.target as Element).closest('[aria-modal="true"]') === panel.current;
    // A sheet opened from inside this one handles its own Tab: React bubbles it here through the portal.
    if (e.key !== "Tab" || e.defaultPrevented || !panel.current || !own) return;
    // What Tab reaches isn't left behind a form's buttons.
    requestAnimationFrame(() => showAboveActions(document.activeElement));
    const items = [...panel.current.querySelectorAll<HTMLElement>(FOCUSABLE)].filter(tabbable);
    const active = document.activeElement;
    const at = items.indexOf(active as HTMLElement);
    if (at >= 0 && at !== (e.shiftKey ? 0 : items.length - 1)) return;
    e.preventDefault();
    if (items.length === 0) return panel.current.focus();
    if (at >= 0) return void items.at(e.shiftKey ? -1 : 0)?.focus();
    const after = (el: HTMLElement) => active !== null && (active.compareDocumentPosition(el) & Node.DOCUMENT_POSITION_FOLLOWING) !== 0;
    (e.shiftKey ? items.findLast((el) => !after(el)) ?? items.at(-1) : items.find(after) ?? items[0])?.focus();
  };

  const guardedPress = useRef(false);
  const stepIsNew = () => stepKey !== undefined && !!panel.current?.matches("[data-unarmed], [data-step-travel]");
  const sheet = (
    <div
      className="sheet-scrim"
      inert={inert}
      // A press on the dimming closes nothing if it began while a new step held or the sheet travelled, however late its
      // mousedown comes (a touch's comes after it lifts), nor if its mousedown comes while one does: a touch begun on a
      // step at rest and lifted as the next step comes lands where that step is taking its place.
      onPointerDown={() => (guardedPress.current = stepIsNew())}
      onPointerCancel={() => (guardedPress.current = false)}
      onMouseDown={(e) => closable && !inert && e.target === e.currentTarget && performance.now() - openedAt.current > CARRIED_PRESS_MS && !guardedPress.current && !stepIsNew() && onClose()}
    >
      <div
        ref={panel}
        className={`sheet sheet-${width}${stepped ? " sheet-stepped" : ""}`}
        data-covered={covered || undefined}
        role="dialog"
        aria-modal="true"
        aria-labelledby={`${testId}-title`}
        // Android's WebView can hand TalkBack the heading's id instead of its text: the name is said outright too.
        aria-label={typeof title === "string" ? title : undefined}
        tabIndex={-1}
        data-testid={testId}
        onKeyDown={onKeyDown}
        onFocus={(e) => focusMoved(e.target, panel.current, placed)}
        onBlur={(e) => keepFocusIn(e, panel.current, () => inert || covered)}
      >
        <StepEffect stepKey={stepKey} effect={onStep} />
        <header className="sheet-header" data-testid={`${testId}-header`}>
          {/* A phone centres the title between two equal sides. */}
          {compact && <span className="sheet-header-side" />}
          <h2 id={`${testId}-title`} className="sheet-title" aria-label={compact && typeof title === "string" ? title : undefined}>
            {compact && typeof title === "string" ? <PhoneTitle title={title} /> : title}
          </h2>
          <span className="sheet-header-side">
            <button type="button" className="sheet-close" aria-label={t("components.sheet.close")} disabled={!closable} onClick={onClose}>
              <svg viewBox="0 0 20 20" aria-hidden="true">
                <path d="M5 5l10 10M15 5 5 15" />
              </svg>
            </button>
          </span>
        </header>
        <div ref={body} className="sheet-body">
          <SheetClose.Provider value={onClose}>
            <SheetStep.Provider value={setStepClosable}>{children}</SheetStep.Provider>
          </SheetClose.Provider>
          <div ref={slot} className="sheet-credential" />
        </div>
      </div>
    </div>
  );
  return layer ? createPortal(sheet, layer) : sheet;
}

/** Runs `effect` as `stepKey` changes, before the layout effects of what follows it in the sheet: React runs a
 * commit's layout effects in tree order, a parent's after its children's. */
function StepEffect({ stepKey, effect }: { stepKey?: string; effect: () => void }) {
  useLayoutEffect(effect, [stepKey]); // eslint-disable-line react-hooks/exhaustive-deps
  return null;
}

/** A question with Cancel and one confirming button; `onConfirm` runs after the sheet has closed. On a
 * phone the header's × (and the drag) is the Cancel (B-91): the button shows only beside a confirm
 * that cannot be taken back (`destructive`, or one that arms). */
export function QuestionSheet({
  title,
  text,
  confirm,
  back,
  testId,
  confirmTestId,
  onConfirm,
  onClose,
  arm = false,
  destructive = false,
}: {
  title: string;
  text: string;
  confirm: string;
  /** The button that goes back, where Cancel could be taken for `confirm`. */
  back?: string;
  testId: string;
  confirmTestId: string;
  onConfirm: () => void;
  onClose: () => void;
  /** Its confirm asks for a grant: it takes no press while it arms (`DashButton`'s `arm`). */
  arm?: boolean;
  /** Its confirm removes, sends or ends something for good: Cancel stays beside it on a phone too. */
  destructive?: boolean;
}) {
  const t = useT();
  const compact = useCompact();
  const cancelIsClose = !arm && !destructive;
  return (
    <Sheet title={title} width="small" testId={testId} onClose={onClose}>
      <p className="sheet-text">{text}</p>
      <div className="sheet-actions">
        <DashButton variant="tintedGray" data-autofocus={!(compact && cancelIsClose) || undefined} data-dismiss={cancelIsClose || undefined} data-testid={`${testId}-cancel`} onClick={onClose}>
          {back ?? t("common.cancel")}
        </DashButton>
        <DashButton
          variant="filledBlue"
          data-testid={confirmTestId}
          arm={arm}
          onClick={() => {
            onClose();
            onConfirm();
          }}
        >
          {confirm}
        </DashButton>
      </div>
    </Sheet>
  );
}
