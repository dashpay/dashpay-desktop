// What a PIN step approves, said on the step itself. The review a PIN authorises marks the element
// that draws it with `summaryMark` (the action with its amount, and to whom or on what), built from
// the same values the review draws. The press that asks for the PIN reads it once (components/sheet.tsx
// `noteLines`) and the step shows it frozen above its dots: the amount whole on the first line, a
// name or an address on the second, cut in the middle. While the step shows, the review stays in
// the DOM under it; if what it says changes (a quote read again, a status), the step closes back to
// the review rather than keep saying what was pressed.

import { useEffect, useLayoutEffect, useRef } from "react";
import { useCompact } from "../app/layout";
import { stepLine } from "./sheet";

/** `head`: the action with its amount or choice ("Send 0.10 tDASH", "Vote Yes"), never cut; `tail`:
 * to whom or on what ("to Bob Builder", "on dash-incubator-nov"), one line cut in the middle;
 * `amount`: when defined, the exact engine-formatted amount within `head` (or `""` for none),
 * skipping regex detection so untrusted text in `head` is never highlighted as an amount. */
export type StepSummary = { head: string; tail: string; amount?: string };
export const NO_SUMMARY: StepSummary = { head: "", tail: "" };

/** The attributes that mark a review's summary, on the element that draws it. `cap`: the most its
 * PIN approves, as the review formats it, for a review whose own total is not that figure: the
 * step's line says it ("Total, up to …"). `amount`: when defined, the exact engine-formatted
 * amount within `head` (or `""` when `head` contains no engine amount). */
export function summaryMark(
  head: string,
  tail = "",
  cap?: string,
  amount?: string,
): { "data-step-summary": string; "data-step-summary-tail": string; "data-step-cap"?: string; "data-step-summary-amount"?: string } {
  return {
    "data-step-summary": head,
    "data-step-summary-tail": tail,
    ...(cap ? { "data-step-cap": cap } : {}),
    ...(amount !== undefined ? { "data-step-summary-amount": amount } : {}),
  };
}

/** The element that marks `panel`'s summary: the marked row a press `at` is in (one of a list's),
 * else the panel's one mark; `null` for none, or more than one. */
export function markAt(panel: Element | null, at?: Element): HTMLElement | null {
  const near = at?.closest<HTMLElement>("[data-step-summary]");
  if (near && panel?.contains(near)) return near;
  const marks = panel ? [...panel.querySelectorAll<HTMLElement>("[data-step-summary]")] : [];
  return marks.length === 1 ? marks[0] : null;
}

/** What a mark says now; nothing once it is gone. */
export const markSays = (mark: HTMLElement | null): StepSummary => {
  if (!mark?.isConnected) return NO_SUMMARY;
  const amount = mark.dataset.stepSummaryAmount;
  return {
    head: mark.dataset.stepSummary ?? "",
    tail: mark.dataset.stepSummaryTail ?? "",
    ...(amount !== undefined ? { amount } : {}),
  };
};

/** `panel`'s summary as it reads now (`markAt`). */
export const readSummary = (panel: Element | null, at?: Element): StepSummary => markSays(markAt(panel, at));

export const summaryText = (s: StepSummary) => [s.head, s.tail].filter(Boolean).join(" ");

/** A fixture build records each PIN step that opens saying nothing of what it approves
 * (`window.__dwUnnamedSteps`, `who`: its request's purpose and where it opened): the phone specs
 * fail on any that is not on their allow list (e2e/mobile/unnamed.ts), so a path that loses its
 * words fails the day it appears. Such a step is drawn as on main. */
export function useNoteUnnamed(summary: StepSummary, who: string, pin: boolean) {
  const noted = useRef(false);
  useEffect(() => {
    if (import.meta.env.MODE !== "fixture" || !pin || summary.head || noted.current) return;
    noted.current = true;
    const w = globalThis as { __dwUnnamedSteps?: string[]; __dwNoteUnnamed?: (who: string) => void };
    (w.__dwUnnamedSteps ??= []).push(who);
    w.__dwNoteUnnamed?.(who);
  });
}

/** A name or an address on one line: whole where it fits, else cut in the middle (its start and its
 * last characters stay), never broken into chunks. */
export function MiddleCut({ text, className }: { text: string; className?: string }) {
  // By grapheme, so an emoji (and its modifiers) is never split.
  const chars = typeof Intl.Segmenter === "function" ? Array.from(new Intl.Segmenter(undefined, { granularity: "grapheme" }).segment(text), (s) => s.segment) : Array.from(text);
  const keep = Math.min(8, Math.floor(chars.length / 2));
  const cut = chars.length - keep;
  return (
    <bdi className={className ? `middle-cut ${className}` : "middle-cut"} title={text}>
      <span className="middle-cut-start">{chars.slice(0, cut).join("")}</span>
      <span className="middle-cut-end">{chars.slice(cut).join("")}</span>
    </bdi>
  );
}

/** A PIN step's summary above its total line: what the PIN approves, at most two lines. */
/** An amount with its unit, as the app writes one in every language. */
const AMOUNT = /\d[\d.,\u00a0\u2009\u202f\u066b\u066c]*\s?(?:[mμ]?t?DASH|t?duffs)/u;

/** The head with its amount held on one line, wherever the words around it break. */
function Head({ text, amount }: { text: string; amount?: string }) {
  let start = -1;
  let len = 0;
  if (amount !== undefined) {
    if (amount !== "") {
      start = text.lastIndexOf(amount);
      len = amount.length;
    }
  } else {
    const at = AMOUNT.exec(text);
    if (at) {
      start = at.index;
      len = at[0].length;
    }
  }
  if (start < 0 || len === 0) return <span className="pin-step-summary-head">{text}</span>;
  return (
    <span className="pin-step-summary-head">
      {text.slice(0, start)}
      <span className="pin-step-summary-amount">{text.slice(start, start + len)}</span>
      {text.slice(start + len)}
    </span>
  );
}

export function PinStepSummary({ summary, testId }: { summary: StepSummary; testId: string }) {
  if (!summary.head) return null;
  return (
    <p className="pin-step-summary" data-testid={testId}>
      <Head text={summary.head} amount={summary.amount} />
      {summary.tail && <MiddleCut className="pin-step-summary-tail" text={summary.tail} />}
    </p>
  );
}

/** What a review said at its action: `mark`, the element that said it (a pressed row of several), is
 * the one held to it. */
type Held = { summary: StepSummary; total: string; mark?: HTMLElement | null };

/** Whether a review now says something other than at the press. A summary or total that is gone
 * (a quote being read again) is not a change: what comes back is compared. */
export function reviewChanged(now: Held, pressed: Held): boolean {
  const summary =
    now.summary.head !== "" &&
    (now.summary.head !== pressed.summary.head ||
      now.summary.tail !== pressed.summary.tail ||
      now.summary.amount !== pressed.summary.amount);
  return summary || (now.total !== "" && now.total !== pressed.total);
}

/** Whether `panel`'s review still says what it said at its action (`held`); a review never drawn,
 * or gone for a moment, still holds. */
export function reviewHolds(panel: HTMLElement | null, held: Held | null): boolean {
  if (!panel || !held || (!held.summary.head && !held.total)) return true;
  return !reviewChanged({ summary: held.mark ? markSays(held.mark) : readSummary(panel), total: stepLine(panel).text }, held);
}

/** While a PIN step shows over `panel`'s review, what it said at the press (its summary and its
 * total line) must still be what the review says: on a change, `leave` (the step closes back to the
 * review). A summary or total that is gone for a moment (a quote being read again) is not a change;
 * what comes back is compared. While `busy` (a PIN or biometric check), leaving waits for its end.
 * A step that does not `close` where it is drawn (a grant step in a window, under its review as on
 * main) only notes a change, and leaves once it is drawn where it closes. */
export function useReviewHeld(panel: HTMLElement | null, held: Held | null, leave: () => void, busy: boolean, closes = true): void {
  const leaving = useRef(leave);
  leaving.current = leave;
  const compact = useCompact();
  // Per request: what the review is compared with, in the words of the layout it is drawn in, and
  // whether it has said something else since the press.
  const watch = useRef<{ held: Held | null; base: Held | null; layout: boolean; changed: boolean }>({ held: null, base: null, layout: compact, changed: false });
  if (watch.current.held !== held) watch.current = { held, base: held, layout: compact, changed: false };
  // Another layout draws the same review in its own words (a phone's total row is not a window's),
  // which is no change of what it approves: read once as the new base when the layout changes.
  useLayoutEffect(() => {
    const w = watch.current;
    if (w.layout === compact) return;
    w.layout = compact;
    if (panel && held && !w.changed) w.base = { summary: held.mark ? markSays(held.mark) : readSummary(panel), total: stepLine(panel).text, mark: held.mark };
  }, [compact, panel, held]);
  useEffect(() => {
    // A review that said nothing at the press has nothing to be held to.
    if (!panel || !held || busy || (!held.summary.head && !held.total)) return;
    const w = watch.current;
    const says = () => ({ summary: held.mark ? markSays(held.mark) : readSummary(panel), total: stepLine(panel).text });
    // True once the step has left.
    const check = () => {
      if (!w.changed && w.base && reviewChanged(says(), w.base)) w.changed = true;
      if (!w.changed || !closes) return false;
      leaving.current();
      return true;
    };
    if (check()) return;
    const observer = new MutationObserver(() => {
      if (check()) observer.disconnect();
    });
    observer.observe(panel, { subtree: true, childList: true, characterData: true, attributes: true, attributeFilter: ["data-step-summary", "data-step-summary-tail", "data-step-summary-amount", "class"] });
    return () => observer.disconnect();
  }, [panel, held, busy, closes]);
}
