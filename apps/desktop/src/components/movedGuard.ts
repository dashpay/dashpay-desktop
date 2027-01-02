// A figure that comes or goes late can move what is under it: a press aimed at where a button was lands on another one,
// or on nothing it was meant for. For a moment what moved takes no press. What stays where it is takes every press as
// before, and so does the keyboard, which goes by the focus.

import { Component } from "react";
import { ARM_MS } from "./arm";

/** What a press does something at once on; a text field takes one wherever it is. */
const CONTROLS = "button, a, label, summary, [role='button'], input[type='checkbox'], input[type='radio']";
/** Less than this (px) moves nothing out from under a finger. */
const STILL = 2;

type Place = Pick<DOMRect, "top" | "left">;
type Press = { control: Element | null; dropped: boolean; /** The changes there had been as it began. */ changes: number };

const controlOf = (target: EventTarget | null): Element | null => (target as Element | null)?.closest?.(CONTROLS) ?? null;
const placeOf = (e: Element): Place => e.getBoundingClientRect();
const allOf = (doc: Document) => [...doc.querySelectorAll(CONTROLS)];

/** Hears the presses in `doc` until `end`. `before` is called ahead of a change being drawn, `changed` right after. */
export function movedGuard(doc: Document, now = () => performance.now()) {
  /** Where each control was before the change; `null`: it came with it. */
  const was = new Map<Element, Place | null>();
  const presses = new Map<number, Press>();
  let lifted: number | null = null;
  let until = -Infinity;
  let changes = 0;

  const moved = (control: Element): boolean => {
    if (now() >= until || !was.has(control)) return false;
    const from = was.get(control)!;
    const at = placeOf(control);
    return from === null || Math.abs(at.top - from.top) >= STILL || Math.abs(at.left - from.left) >= STILL;
  };
  const drop = (e: Event) => {
    e.preventDefault();
    e.stopPropagation();
  };
  const down = (e: PointerEvent) => {
    const control = controlOf(e.target);
    const dropped = control !== null && moved(control);
    presses.set(e.pointerId, { control, dropped, changes });
    if (dropped) drop(e);
  };
  const up = (e: PointerEvent) => void (lifted = e.pointerId);
  const cancel = (e: PointerEvent) => void presses.delete(e.pointerId);
  const click = (e: MouseEvent) => {
    if (e.detail === 0) return;
    const id = presses.has((e as PointerEvent).pointerId) ? (e as PointerEvent).pointerId : lifted;
    const press = id === null ? undefined : presses.get(id);
    if (!press) return;
    presses.delete(id!);
    // It began before the change and ends on another control: the one that came under it.
    if (press.dropped || (press.changes !== changes && controlOf(e.target) !== press.control)) drop(e);
  };
  // Who scrolls sees where things are.
  const scrolls = () => void (until = -Infinity);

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
      if (now() >= until) was.clear();
      for (const [e, place] of before) if (!was.has(e)) was.set(e, place);
      for (const e of allOf(doc)) if (!was.has(e)) was.set(e, null);
      until = now() + ARM_MS;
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

/** Guards what moves as `said` changes: the words that came or went, `null` while the user's own choice decides them.
 * Drawn with those words, as it reads where everything is just before they are drawn: only a class is told then. */
export class MovedGuard extends Component<{ said: string | null }> {
  private guard: ReturnType<typeof movedGuard> | null = null;
  override componentDidMount() {
    this.guard = movedGuard(document);
  }
  override getSnapshotBeforeUpdate(last: Readonly<{ said: string | null }>) {
    const { said } = this.props;
    return last.said === said || last.said === null || said === null ? null : (this.guard?.before() ?? null);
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
