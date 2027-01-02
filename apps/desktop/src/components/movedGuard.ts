// A figure that comes or goes late can move what is under it, and a press aimed at where a button was lands on another
// one, or on nothing it was meant for. What stays where it is takes every press as before.

import { Component } from "react";
import { ARM_MS } from "./arm";

const CONTROLS = "button, a, input, label, summary, [role='button']";
/** A press's click comes within this of its release, or not at all. */
const CLICK_MS = 1_000;
/** Less than this (px) moves nothing out from under a finger. */
const STILL = 2;

type Places = Map<Element, DOMRect>;
const places = (): Places => new Map([...document.querySelectorAll(CONTROLS)].map((e) => [e, e.getBoundingClientRect()]));

/** For `ARM_MS` no press counts on a control that is not where it was in `before`, one that is new included. Keys go to
 * what has the focus, wherever it is. */
function holdMoved(before: Places): () => void {
  let dropped = false;
  let forget: number | undefined;
  const down = (e: PointerEvent) => {
    dropped = false;
    const control = e.target instanceof Element ? e.target.closest(CONTROLS) : null;
    if (!control) return;
    const [was, is] = [before.get(control), control.getBoundingClientRect()];
    if (was && Math.abs(is.top - was.top) < STILL && Math.abs(is.left - was.left) < STILL) return;
    dropped = true;
    e.preventDefault();
    e.stopPropagation();
  };
  const click = (e: MouseEvent) => {
    if (!dropped || e.detail === 0) return;
    dropped = false;
    e.preventDefault();
    e.stopPropagation();
  };
  const over = window.setTimeout(() => {
    document.removeEventListener("pointerdown", down, true);
    forget = window.setTimeout(() => document.removeEventListener("click", click, true), CLICK_MS);
  }, ARM_MS);
  document.addEventListener("pointerdown", down, true);
  document.addEventListener("click", click, true);
  return () => {
    window.clearTimeout(over);
    window.clearTimeout(forget);
    document.removeEventListener("pointerdown", down, true);
    document.removeEventListener("click", click, true);
  };
}

/** Holds the presses on what moves as `said` changes. Drawn with what says it, so that it reads where everything was before
 * that is drawn: only a class is told then. */
export class MovedGuard extends Component<{ said: number | string | null }> {
  private stop: (() => void) | null = null;
  override getSnapshotBeforeUpdate(last: Readonly<{ said: number | string | null }>): Places | null {
    return last.said === this.props.said ? null : places();
  }
  override componentDidUpdate(_props: unknown, _state: unknown, before: Places | null) {
    if (!before) return;
    this.stop?.();
    this.stop = holdMoved(before);
  }
  override componentWillUnmount() {
    this.stop?.();
  }
  override render() {
    return null;
  }
}
