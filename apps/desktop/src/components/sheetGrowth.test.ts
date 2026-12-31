// How a step makes its sheet taller (`growWithStep`), with a stand-in sheet: its height, its animations by the
// clock and by what is drawn, and the observers' callbacks.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { growWithStep } from "./sheet";

const GROWS_MS = 200;
let now = 0;
let reduced = false;
let changed: (() => void)[] = [];
let resized: (() => void)[] = [];
let frames = new Map<number, () => void>();
let nextFrame = 1;

class Growth {
  private readonly from: number;
  private readonly to: number;
  private readonly start = now;
  /** Drawn frames follow the clock of the last frame, not the clock. */
  drawn = 0;
  cancelled = false;
  constructor(frames: { height: string }[]) {
    [this.from, this.to] = frames.map((f) => parseFloat(f.height));
  }
  get says() {
    return `${this.from} to ${this.to}`;
  }
  get playState() {
    return this.cancelled ? "idle" : now - this.start >= GROWS_MS ? "finished" : "running";
  }
  get height() {
    return this.cancelled || this.drawn >= GROWS_MS ? null : this.from + ((this.to - this.from) * this.drawn) / GROWS_MS;
  }
  effect = { getKeyframes: () => [{ height: "0px" }, { height: "0px" }] };
  draw() {
    this.drawn = now - this.start;
  }
  cancel() {
    this.cancelled = true;
  }
}

function sheet(natural: number) {
  const grown: Growth[] = [];
  const panel = {
    natural,
    grown,
    animate: (frames: { height: string }[]) => {
      grown.push(new Growth(frames));
      return grown.at(-1);
    },
    // As a browser's: not those that are over.
    getAnimations: () => grown.filter((g) => g.playState === "running"),
    getBoundingClientRect: () => ({ height: grown.reduce((h, g) => g.height ?? h, panel.natural) }),
  };
  return panel;
}
type Sheet = ReturnType<typeof sheet>;
const grow = (panel: Sheet, from: number | null) => growWithStep(panel as unknown as HTMLElement, from);
const height = (panel: Sheet) => panel.getBoundingClientRect().height;
const said = (panel: Sheet) => panel.grown.map((g) => g.says);

/** Something in the sheet changes, and it is `natural` tall by itself now. */
function change(panel: Sheet, natural = panel.natural) {
  panel.natural = natural;
  for (const f of changed) f();
}
/** The next frame: the animations move on, then its callbacks and the resize observers run, `first` before the
 * growth's own (a sheet's other observers mark its footer, a change in it). */
function frame(panel: Sheet, after = 16, first?: () => void) {
  now += after;
  const before = height(panel);
  for (const g of panel.grown) g.draw();
  const due = [...frames.values()];
  frames = new Map();
  for (const f of due) f();
  if (height(panel) === before) return;
  first?.();
  for (const f of resized) f();
}
const play = (panel: Sheet) => {
  for (let i = 0; i < 20; i++) frame(panel);
};

beforeEach(() => {
  now = 0;
  reduced = false;
  changed = [];
  resized = [];
  frames = new Map();
  const observer = (list: () => (() => void)[]) =>
    class {
      constructor(private readonly f: () => void) {}
      observe() {
        list().push(this.f);
      }
      disconnect() {
        const at = list().indexOf(this.f);
        if (at >= 0) list().splice(at, 1);
      }
    };
  vi.stubGlobal("MutationObserver", observer(() => changed));
  vi.stubGlobal("ResizeObserver", observer(() => resized));
  vi.stubGlobal("matchMedia", () => ({ matches: reduced }));
  vi.stubGlobal("getComputedStyle", () => ({ getPropertyValue: () => "" }));
  vi.stubGlobal("requestAnimationFrame", (f: () => void) => (frames.set(nextFrame, f), nextFrame++));
  vi.stubGlobal("cancelAnimationFrame", (id: number) => void frames.delete(id));
});
afterEach(() => vi.unstubAllGlobals());

describe("growWithStep", () => {
  it("grows from the sheet's height before the step to its own, once", () => {
    const panel = sheet(500);
    grow(panel, 300);
    expect(height(panel)).toBe(300);
    play(panel);
    change(panel);
    play(panel);
    expect(said(panel)).toEqual(["300 to 500"]);
    expect(height(panel)).toBe(500);
  });

  it("does not grow again from a height in between that a busy page still shows", () => {
    const panel = sheet(500);
    grow(panel, 300);
    frame(panel, 150);
    expect(height(panel)).toBe(450);
    now += 250;
    change(panel);
    frame(panel, 16, () => change(panel));
    play(panel);
    expect(said(panel)).toEqual(["300 to 500"]);
    expect(height(panel)).toBe(500);
  });

  it("grows again after such a stall, and after an ordinary growth", () => {
    for (const stall of [0, 250]) {
      const panel = sheet(500);
      const stop = grow(panel, 300);
      frame(panel, 150);
      now += stall;
      if (stall) change(panel);
      frame(panel, 60, () => change(panel));
      play(panel);
      change(panel, 560);
      play(panel);
      change(panel, 600);
      play(panel);
      expect(said(panel), `stalled ${stall} ms`).toEqual(["300 to 500", "500 to 560", "560 to 600"]);
      expect(height(panel)).toBe(600);
      stop();
    }
  });

  it("a second growth is not ended by the one before", () => {
    const panel = sheet(500);
    grow(panel, 300);
    frame(panel, 150);
    now += 60;
    change(panel, 560);
    expect(said(panel)).toEqual(["300 to 500", "500 to 560"]);
    frame(panel);
    change(panel);
    expect(panel.grown.map((g) => g.playState)).toEqual(["idle", "running"]);
    play(panel);
    expect(height(panel)).toBe(560);
  });

  it("content that gets taller while it grows: the sheet ends at its new height, and grows on from there", () => {
    const panel = sheet(500);
    grow(panel, 300);
    frame(panel, 100);
    change(panel, 540);
    expect(said(panel)).toEqual(["300 to 500"]);
    play(panel);
    expect(height(panel)).toBe(540);
    change(panel, 580);
    expect(said(panel)).toEqual(["300 to 500", "540 to 580"]);
    play(panel);
    expect(height(panel)).toBe(580);
  });

  it("a step that ends while its sheet grows, or as it stalls: the next one grows from its own height", () => {
    for (const stall of [0, 250]) {
      const panel = sheet(500);
      grow(panel, 300)();
      frame(panel, 150);
      now += stall;
      const stop = grow(panel, 500);
      play(panel);
      change(panel, 530);
      play(panel);
      expect(said(panel), `stalled ${stall} ms`).toEqual(["300 to 500", "500 to 530"]);
      expect(height(panel)).toBe(530);
      stop();
    }
  });

  it("once stopped, nothing in the sheet or its frames grows it", () => {
    const panel = sheet(500);
    const stop = grow(panel, 300);
    play(panel);
    stop();
    change(panel, 700);
    play(panel);
    expect(said(panel)).toEqual(["300 to 500"]);
    expect([changed, resized, [...frames]]).toEqual([[], [], []]);
  });

  it("under reduced motion it is at its height at once, and grows as ever once motion is back", () => {
    reduced = true;
    const panel = sheet(500);
    grow(panel, 300);
    expect([said(panel), height(panel)]).toEqual([[], 500]);
    change(panel, 520);
    expect([said(panel), height(panel)]).toEqual([[], 520]);
    reduced = false;
    change(panel, 560);
    expect(said(panel)).toEqual(["520 to 560"]);
  });

  it("an app away while its sheet grows comes back to a sheet that still grows", () => {
    const panel = sheet(500);
    grow(panel, 300);
    frame(panel, 60);
    now += 60_000;
    change(panel, 520);
    play(panel);
    change(panel, 560);
    play(panel);
    expect(said(panel)).toEqual(["300 to 500", "500 to 520", "520 to 560"]);
    expect(height(panel)).toBe(560);
  });
});
