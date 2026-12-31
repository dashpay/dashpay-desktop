// Rows the user removed leave by collapsing on a phone: the row fades as its height (and the gap after it)
// goes to nothing over 200 ms, the rows below moving up with it. Only a removal the user asked for does
// this: the surface marks the row as its removal starts (`markRemoved`) and unmarks it if the removal fails,
// so a row that goes while marked (its removal went through, and the list re-read) collapses, and one that
// goes for any other reason (a refresh, a sync, another device) goes in one frame, as before. A mark is used
// up when its row leaves the data, whichever way it leaves. One notice marks itself, as it goes when the sync it
// speaks of ends (screens/KeepOnScreenNotice.tsx).
//
// The row stays mounted in its place for its exit (`useClosing`): inert and hidden from assistive tech from
// its first closing frame, ended at once by lock, leaving the app and a sheet opening (`giveWay`), and not
// started under reduced motion, while a secret view is up, or while a page change slides.

import { useEffect, useLayoutEffect, useRef, useState, type ReactNode, type Ref } from "react";
import { useCompact } from "../app/layout";
import { useClosing } from "./sheetExit";

/** How long a mark waits for its row to leave: a removal's re-read lands well within it. */
const MARK_MS = 10_000;

const marks = new Map<string, number>();
const id = (list: string, key: string) => `${list}\u0000${key}`;

/** The user asked to remove `key` from `list`: should it leave the list while marked, it collapses. */
export function markRemoved(list: string, key: string): void {
  marks.set(id(list, key), Date.now() + MARK_MS);
}

/** The removal of `key` did not go through: the row stays as it is, and a later leaving is not the user's. */
export function unmarkRemoved(list: string, key: string): void {
  marks.delete(id(list, key));
}

/** Whether `key` is marked as removed from `list`. */
export function isMarkedRemoved(list: string, key: string): boolean {
  const until = marks.get(id(list, key));
  if (until === undefined) return false;
  if (until >= Date.now()) return true;
  marks.delete(id(list, key));
  return false;
}

/** A mark: the list and the key in it. */
export type Mark = readonly [list: string, key: string];

export interface Shown<T> {
  row: T;
  /** The React key: the row's key, renewed when a row that was leaving comes back. */
  key: string;
  /** Gone from the data, the user's removal: it collapses, then goes. */
  leaving: boolean;
}

interface Kept<T> {
  row: T;
  key: string;
  /** The row it stands after, or `null` at the start. */
  after: string | null;
}

/** How a row that leaves the data counts as the user's removal. */
export interface LeavingOptions<T> {
  /** The marks the row stands for (default: its own key in the list): it is the user's removal when it has
   * some and all are marked, and they are used up as it leaves. A group stands for its rows. */
  marks?: (row: T, key: string) => readonly Mark[];
  /** Besides its marks, whether it may collapse at all. */
  when?: (row: T) => boolean;
}

const RENEWED = "\u0002";

/** What the rows hold between draws: the rows leaving, the keys drawn anew, and the marks used up last. */
export interface Seen<T> {
  sig: string;
  kept: Kept<T>[];
  renewed: Record<string, number>;
  used: Mark[];
}

/** The rows that are gone since `last` (the rows, and the order of all shown, as last drawn), each one the user
 * removed kept in its place; a row back while it was leaving is drawn anew. */
export function nextSeen<T>(seen: Seen<T>, last: { rows: readonly T[]; order: readonly string[] }, keys: readonly string[], keyOf: (row: T) => string, marksOf: (row: T, key: string) => readonly Mark[], may: (row: T) => boolean): Seen<T> {
  const now = new Set(keys);
  const renewed = { ...seen.renewed };
  for (const k of seen.kept) if (now.has(k.key)) renewed[k.key] = (renewed[k.key] ?? 0) + 1;
  const kept = seen.kept.filter((k) => !now.has(k.key));
  const used: Mark[] = [];
  for (const row of last.rows) {
    const key = keyOf(row);
    if (now.has(key) || kept.some((k) => k.key === key)) continue;
    const its = marksOf(row, key);
    used.push(...its);
    if (its.length > 0 && its.every(([l, k]) => isMarkedRemoved(l, k)) && may(row)) kept.push({ row, key, after: null });
  }
  // Each stands after the last row drawn before it that is still there (or first), so it keeps its place,
  // whatever comes or goes after it.
  const there = new Set([...now, ...kept.map((k) => k.key)]);
  for (const k of kept) k.after = last.order.slice(0, last.order.indexOf(k.key)).findLast((o) => there.has(o)) ?? null;
  kept.sort((a, b) => last.order.indexOf(a.key) - last.order.indexOf(b.key));
  return { sig: keys.join("\u0001"), kept, renewed, used };
}

/** `shown` with each kept row in its place. */
export function withKept<T>(shown: Shown<T>[], kept: readonly Kept<T>[]): Shown<T>[] {
  const all = [...shown];
  // In order: a row that went after another still leaving stands after it.
  for (const k of kept) {
    const at = k.after === null ? 0 : all.findIndex((s) => s.key === k.after) + 1;
    all.splice(at > 0 || k.after === null ? at : all.length, 0, { row: k.row, key: k.key, leaving: true });
  }
  return all;
}

/** `rows` as shown: each row the user removed stays in its place, `leaving`, until its collapse ends (`done`). */
export function useLeavingRows<T>(list: string, rows: readonly T[], keyOf: (row: T) => string, options: LeavingOptions<T> = {}): { shown: Shown<T>[]; done: (key: string) => void } {
  const compact = useCompact();
  const keys = rows.map(keyOf);
  const sig = keys.join("\u0001");
  // The rows, and the order of all shown, as last drawn: a row that is gone now leaves from there, as it was.
  const last = useRef({ rows, order: keys });
  const [seen, setSeen] = useState<Seen<T>>({ sig, kept: [], renewed: {}, used: [] });
  if (seen.sig !== sig)
    setSeen(nextSeen(seen, last.current, keys, keyOf, (row, key) => options.marks?.(row, key) ?? [[list, key]], (row) => compact && (options.when?.(row) ?? true)));
  // Marks are used up once their rows have left: here, not while drawing (a draw may run twice).
  useEffect(() => {
    for (const [l, k] of seen.used) unmarkRemoved(l, k);
  }, [seen.used]);
  // And when the list goes with its rows (its owner shows something else): no mark outlives what it marked.
  const marksOf = useRef((row: T, key: string) => options.marks?.(row, key) ?? [[list, key] as const]);
  marksOf.current = (row, key) => options.marks?.(row, key) ?? [[list, key] as const];
  useEffect(
    () => () => {
      for (const row of last.current.rows) for (const [l, k] of marksOf.current(row, keyOf(row))) unmarkRemoved(l, k);
    },
    [],
  );
  const shown = withKept(
    rows.map((row, i) => ({ row, key: keys[i], leaving: false })),
    seen.kept,
  );
  const order = shown.map((s) => s.key);
  useEffect(() => {
    last.current = { rows, order };
  });
  const done = (shownKey: string) => {
    const key = shownKey.split(RENEWED)[0];
    setSeen((s) => {
      const gone = s.kept.find((k) => k.key === key);
      if (!gone) return s;
      return { ...s, kept: s.kept.filter((k) => k !== gone).map((k) => (k.after === key ? { ...k, after: gone.after } : k)) };
    });
  };
  return { shown: shown.map((s) => (seen.renewed[s.key] ? { ...s, key: `${s.key}${RENEWED}${seen.renewed[s.key]}` } : s)), done };
}

/** What a row's root element takes to leave: its ref, the closing mark and inertness. */
export interface LeavingProps {
  ref: Ref<HTMLElement & HTMLLIElement & HTMLDivElement>;
  "data-collapsing"?: true;
  inert?: boolean;
  "aria-hidden"?: true;
  onAnimationEnd?: (e: React.AnimationEvent) => void;
}

/** Each box from `el` up that is scrolled, with where it stands. */
function scrolled(el: Element): [Element, number, number][] {
  const all: [Element, number, number][] = [];
  for (let s: Element | null = el; s; s = s.parentElement) if (s.scrollTop !== 0 || s.scrollLeft !== 0) all.push([s, s.scrollTop, s.scrollLeft]);
  return all;
}

/** One row of `useLeavingRows`: while `leaving` it is drawn collapsing (`children` gets the props for its root
 * element), and once its exit ends (or none plays) it is gone and `onGone` runs. */
export function Leaving({ leaving, onGone, children }: { leaving: boolean; onGone: () => void; children: (props: LeavingProps) => ReactNode }) {
  const compact = useCompact();
  const ref = useRef<HTMLElement & HTMLLIElement & HTMLDivElement>(null);
  const exit = useClosing(!leaving, compact);
  const gone = leaving && !exit.shown;
  useEffect(() => {
    if (gone) onGone();
  }, [gone]);
  // Its height as it was; and how far what follows it moves once it is truly gone, beyond the collapse itself: a
  // gap, or a margin kept between siblings, goes with it, so the collapse takes that up too and nothing jumps at
  // its end. It is no longer one of the list's rows: focus leaves it (as it would leave a row that went), and
  // nothing finds it by its test ids. Those come off its own elements only: it is drawn from the row as it was
  // when it left, which no longer changes, so nothing sets them again; should the row come back, it is drawn anew.
  useLayoutEffect(() => {
    const el = ref.current;
    const parent = el?.parentElement;
    if (!el || !parent || !exit.closing) return;
    if (el.contains(document.activeElement)) (document.activeElement as HTMLElement).blur();
    for (const named of [el, ...el.querySelectorAll("[data-testid]")]) named.removeAttribute("data-testid");
    const height = el.getBoundingClientRect().height;
    const next = el.nextElementSibling;
    // Against the parent's own content: a page pulled back as the row comes out moves both alike, and the parent's
    // padding (room that comes and goes with its rows, which the parent takes up itself) is no gap of the row's.
    const edge = () => {
      const box = parent.getBoundingClientRect();
      const style = getComputedStyle(parent);
      const top = box.top + parseFloat(style.borderTopWidth) + parseFloat(style.paddingTop);
      const bottom = box.bottom - parseFloat(style.borderBottomWidth) - parseFloat(style.paddingBottom);
      return (next ? next.getBoundingClientRect().top : bottom) - top;
    };
    const style = el.getAttribute("style");
    // Taking the row out to measure may pull a scrolled page back: it is put back as it was, before any paint.
    const at = scrolled(parent);
    // What else is moving in its holder (another row leaving, the holder's own room) holds still for both reads: a
    // browser may step animations between them, which would count another row's collapse as this one's gap. Held by
    // their own style, so each stays a CSS animation and still ends with its `animationend`. An engine without
    // `getAnimations` measures as before.
    const moving = [
      ...new Set(
        (parent.getAnimations?.({ subtree: true }) ?? [])
          .filter((a) => a.playState === "running")
          .map((a) => (a.effect as KeyframeEffect | null)?.target)
          .filter((t): t is HTMLElement => t instanceof HTMLElement && !el.contains(t)),
      ),
    ].map((t) => [t, t.style.animationPlayState] as const);
    for (const [t] of moving) t.style.animationPlayState = "paused";
    let collapsed: number;
    let away: number;
    try {
      // As the collapse ends (its animation, which outranks these, off for the measure).
      Object.assign(el.style, { animation: "none", boxSizing: "border-box", height: "0", minHeight: "0", paddingBlock: "0", borderBlockWidth: "0", marginBlock: "0", overflow: "hidden" });
      collapsed = edge();
      parent.removeChild(el);
      away = edge();
    } finally {
      if (!el.isConnected) parent.insertBefore(el, next);
      if (style === null) el.removeAttribute("style");
      else el.setAttribute("style", style);
      for (const [t, state] of moving) t.style.animationPlayState = state;
    }
    for (const [s, top, left] of at) s.scrollTo({ top, left, behavior: "instant" });
    el.style.setProperty("--leave-height", `${height}px`);
    el.style.setProperty("--leave-gap", `${collapsed - away}px`);
  }, [exit.closing]);
  // Hidden while it collapses (the join offer, once a notice puts it away), it has nothing left to show: it ends
  // there, and is never drawn again to collapse anew.
  useEffect(() => {
    const el = ref.current;
    if (!el || !exit.closing || typeof ResizeObserver === "undefined") return;
    const hidden = new ResizeObserver(() => {
      if (el.getClientRects().length === 0) exit.end();
    });
    hidden.observe(el);
    return () => hidden.disconnect();
  }, [exit.closing]);
  if (gone) return null;
  if (!exit.closing) return children({ ref });
  return children({
    ref,
    "data-collapsing": true,
    inert: true,
    "aria-hidden": true,
    onAnimationEnd: (e) => e.target === e.currentTarget && exit.end(),
  });
}
