// A figure that comes or goes late can move what is under it: a press aimed at where a button was lands on another one,
// or on nothing it was meant for. For a moment a control takes a press only where it was before too. What stays where it
// is takes every press as before. So does a control that a key or a screen reader presses: they go by the control, not by
// where it is.

import { Component } from "react";
import { ARM_MS } from "./arm";

/** What a press does something at once on; a text field takes one wherever it is. */
const CONTROLS = "button, a, label, summary, [role='button'], input[type='checkbox'], input[type='radio']";
/** The longest that changes in a row hold a control back, from the first of them (ms). The next ones do so again once
 * `ARM_MS` passed without any. */
export const LONGEST_MS = 1_200;
/** A finger's click comes this soon after it lifts (ms), or not at all. */
const CLICK_MS = 700;
/** The same for a click that doesn't say whose it is (WebKit's): a screen reader's press takes longer than this to come. */
const UNNAMED_MS = 250;
/** Less than this (px) moves nothing out from under a finger. */
const STILL = 2;
/** A click this near to where a finger lifted (px) can be that finger's. */
const NEAR = 10;

type Place = Pick<DOMRect, "top" | "left" | "right" | "bottom">;
type Lift = { at: number; x: number; y: number };
type Press = { control: Element | null; dropped: boolean; /** The changes there had been as it began. */ changes: number; lifted?: Lift };

const controlOf = (target: EventTarget | null): Element | null => (target as Element | null)?.closest?.(CONTROLS) ?? null;
const placeOf = (e: Element): Place => e.getBoundingClientRect();
const holds = (place: Place, x: number, y: number) => x >= place.left && x < place.right && y >= place.top && y < place.bottom;
const same = (a: Place, b: Place) => (["top", "left", "right", "bottom"] as const).every((side) => Math.abs(a[side] - b[side]) < STILL);
const both = (a: Place, b: Place): Place => ({ top: Math.max(a.top, b.top), left: Math.max(a.left, b.left), right: Math.min(a.right, b.right), bottom: Math.min(a.bottom, b.bottom) });
const allOf = (doc: Document) => [...doc.querySelectorAll(CONTROLS)];

/** Hears the presses in `doc` until `end`. `before` is called ahead of a change being drawn, `changed` right after. */
export function movedGuard(doc: Document, now = () => performance.now()) {
  /** What each control covered before the change, and through the ones before it in a row; `null`: it came with one. */
  const was = new Map<Element, Place | null>();
  const presses = new Map<number, Press>();
  let lifted: number | null = null;
  let until = -Infinity;
  let began = -Infinity;
  let last = -Infinity;
  let changes = 0;

  /** Whether the change brought `control` under a finger at `x`, `y`. */
  const moved = (control: Element, x: number, y: number): boolean => {
    if (now() >= until || !was.has(control)) return false;
    const from = was.get(control)!;
    return from === null || !(same(from, placeOf(control)) || holds(from, x, y));
  };
  const drop = (e: Event) => {
    e.preventDefault();
    e.stopPropagation();
  };
  const down = (e: PointerEvent) => {
    const control = controlOf(e.target);
    const dropped = control !== null && moved(control, e.clientX, e.clientY);
    presses.set(e.pointerId, { control, dropped, changes });
    if (dropped) drop(e);
  };
  const up = (e: PointerEvent) => {
    lifted = e.pointerId;
    const press = presses.get(e.pointerId);
    if (press) press.lifted = { at: now(), x: e.clientX, y: e.clientY };
  };
  const cancel = (e: PointerEvent) => void presses.delete(e.pointerId);
  const click = (e: MouseEvent) => {
    if (e.detail === 0) return;
    const { pointerId, pointerType } = e as Partial<PointerEvent>;
    // The browser says that no pointer made it: a screen reader's.
    if (pointerType === "") return;
    const named = pointerId !== undefined && presses.has(pointerId);
    const id = named ? pointerId : lifted;
    const press = id === null ? undefined : presses.get(id);
    if (!press) return;
    // A finger's click that never came (a drag): this one is no finger's. Nor is one that doesn't say whose it is and
    // comes later than a finger's or elsewhere than it lifted. In doubt the press counts.
    const { at, x, y } = press.lifted ?? { at: now(), x: e.clientX, y: e.clientY };
    if (now() - at > (named ? CLICK_MS : UNNAMED_MS) || (!named && Math.hypot(e.clientX - x, e.clientY - y) > NEAR)) return;
    presses.delete(id!);
    // It began before the change and ends on another control: the one that came under it.
    if (press.dropped || (press.changes !== changes && controlOf(e.target) !== press.control)) drop(e);
  };
  // Who scrolls sees where things are.
  const scrolls = () => {
    until = -Infinity;
    was.clear();
  };

  doc.addEventListener("pointerdown", down, true);
  doc.addEventListener("pointerup", up, true);
  doc.addEventListener("pointercancel", cancel, true);
  doc.addEventListener("click", click, true);
  doc.addEventListener("wheel", scrolls, { capture: true, passive: true });
  doc.addEventListener("touchmove", scrolls, { capture: true, passive: true });
  return {
    before(): Map<Element, Place> {
      return new Map(allOf(doc).map((e) => [e, placeOf(e)]));
    },
    changed(before: Map<Element, Place>) {
      // A change soon after another one goes on from where things were before the first.
      const at = now();
      if (at - last >= ARM_MS) {
        began = at;
        was.clear();
      }
      last = at;
      for (const e of was.keys()) if (!before.has(e)) was.set(e, null);
      for (const [e, place] of before) {
        const from = was.get(e);
        if (from !== null) was.set(e, from === undefined ? place : both(from, place));
      }
      for (const e of allOf(doc)) if (!was.has(e)) was.set(e, null);
      until = Math.min(at + ARM_MS, began + LONGEST_MS);
      changes += 1;
    },
    end() {
      doc.removeEventListener("pointerdown", down, true);
      doc.removeEventListener("pointerup", up, true);
      doc.removeEventListener("pointercancel", cancel, true);
      doc.removeEventListener("click", click, true);
      doc.removeEventListener("wheel", scrolls, true);
      doc.removeEventListener("touchmove", scrolls, true);
    },
  };
}

/** What a change brings comes from more than one read: the words can change again this soon after it. */
const FOLLOWS_MS = 5_000;

interface Said {
  /** The figure that comes and goes; `null` until it is read: what is drawn with its first reading is the screen opening. */
  figure: number | null;
  /** The words it is in; `null` while the user's own choice decides them. */
  words: string | null;
}

/** Whether `next` is a change to guard: of the figure, or of the words soon after one (`since`, ms). */
export function guards(last: Said, next: Said, since: number): "figure" | "words" | null {
  if (last.figure === null || next.figure === null) return null;
  if (last.figure !== next.figure) return "figure";
  return last.words !== next.words && last.words !== null && next.words !== null && since < FOLLOWS_MS ? "words" : null;
}

/** Guards what moves as a figure that comes late changes. Drawn with the words it is in, as it reads where everything is just
 * before they are drawn: only a class is told then. */
export class MovedGuard extends Component<Said> {
  private guard: ReturnType<typeof movedGuard> | null = null;
  private at = -Infinity;
  override componentDidMount() {
    this.guard = movedGuard(document);
  }
  override getSnapshotBeforeUpdate(last: Readonly<Said>) {
    const change = guards(last, this.props, performance.now() - this.at);
    if (change === "figure") this.at = performance.now();
    return change === null ? null : (this.guard?.before() ?? null);
  }
  override componentDidUpdate(_props: unknown, _state: unknown, before: Map<Element, Place> | null) {
    if (before) this.guard?.changed(before);
  }
  override componentWillUnmount() {
    this.guard?.end();
    this.guard = null;
  }
  override render() {
    return null;
  }
}
