// What a figure that comes late moves takes no press for a moment (movedGuard.ts), without a DOM.

import { describe, expect, it } from "vitest";
import { ARM_MS } from "./arm";
import { guards, LONGEST_MS, movedGuard } from "./movedGuard";

class Control {
  constructor(public top: number, public left = 0, public height = 16) {}
  closest() {
    return this;
  }
  getBoundingClientRect() {
    return { top: this.top, left: this.left, right: this.left + 100, bottom: this.top + this.height };
  }
}

function screen(...controls: Control[]) {
  const heard = new Map<string, (e: unknown) => void>();
  let at = 0;
  const doc = {
    querySelectorAll: () => [...controls],
    addEventListener: (type: string, run: (e: unknown) => void) => void heard.set(type, run),
    removeEventListener: (type: string) => void heard.delete(type),
  };
  const guard = movedGuard(doc as unknown as Document, () => at);
  /** Whether the event gets through. */
  const fire = (type: string, target: Control | null, over: object = {}) => {
    let through = true;
    heard.get(type)?.({ target, pointerId: 1, detail: 1, clientX: 50, clientY: target ? target.top + target.height / 2 : 0, preventDefault: () => (through = false), stopPropagation: () => undefined, ...over });
    return through;
  };
  return {
    guard, heard, controls, fire,
    wait: (ms: number) => void (at += ms),
    change(run: () => void) {
      const before = guard.before();
      run();
      guard.changed(before);
    },
    down: (c: Control, pointerId = 1) => fire("pointerdown", c, { pointerId }),
    /** Lifts where `c` is now, and clicks there. */
    lift: (c: Control, pointerId = 1) => (fire("pointerup", c, { pointerId }), fire("click", c, { pointerId })),
    press(c: Control, pointerId = 1) {
      const down = this.down(c, pointerId);
      return this.lift(c, pointerId) && down;
    },
  };
}

describe("a press as something late moves the screen", () => {
  it("counts on what stayed, and not on what moved, until a moment later", () => {
    const [max, key] = [new Control(100), new Control(500)];
    const s = screen(max, key);
    expect(s.press(max)).toBe(true);
    s.change(() => (max.top += 18));
    expect(s.press(max)).toBe(false);
    expect(s.press(key)).toBe(true);
    s.wait(ARM_MS - 1);
    expect(s.press(max)).toBe(false);
    s.wait(1);
    expect(s.press(max)).toBe(true);
  });

  it("counts where the change moves nothing, or moves it back", () => {
    const max = new Control(100);
    const s = screen(max);
    s.change(() => undefined);
    expect(s.press(max)).toBe(true);
    s.change(() => (max.top += 1));
    expect(s.press(max)).toBe(true);
  });

  it("doesn't count on a control that came with the change, and does on one that the user opens then", () => {
    const s = screen(new Control(100));
    const [any, key] = [new Control(300), new Control(500)];
    s.change(() => void s.controls.push(any));
    expect(s.press(any)).toBe(false);
    s.controls.push(key);
    expect(s.press(key)).toBe(true);
  });

  it("goes on through a second change", () => {
    const max = new Control(100);
    const s = screen(max);
    s.change(() => (max.top += 18));
    expect(s.down(max)).toBe(false);
    s.wait(50);
    s.change(() => undefined);
    expect(s.lift(max), "the press dropped before it").toBe(false);
    expect(s.press(max)).toBe(false);
  });

  it("that began before the change counts on its own control alone", () => {
    const [max, other] = [new Control(100), new Control(118)];
    const s = screen(max, other);
    s.down(max);
    s.change(() => void ([max.top, other.top] = [118, 136]));
    expect(s.lift(max)).toBe(true);
    s.down(max);
    s.change(() => void ([max.top, other.top] = [136, 154]));
    expect(s.lift(other)).toBe(false);
  });

  it("that was held through the moment stays dropped", () => {
    const max = new Control(100);
    const s = screen(max);
    s.change(() => (max.top += 18));
    expect(s.down(max)).toBe(false);
    s.wait(5_000);
    expect(s.lift(max)).toBe(false);
    expect(s.press(max)).toBe(true);
  });

  it("leaves the next press alone after a drag, and another finger's", () => {
    const [max, key] = [new Control(100), new Control(500)];
    const s = screen(max, key);
    s.change(() => (max.top += 18));
    s.down(max, 1);
    s.fire("pointercancel", max);
    expect(s.press(key)).toBe(true);
    s.down(max, 1);
    expect(s.press(key, 2)).toBe(true);
    expect(s.lift(max, 1)).toBe(false);
  });

  it("counts again once the user scrolls", () => {
    for (const scroll of ["wheel", "touchmove"]) {
      const max = new Control(100);
      const s = screen(max);
      s.change(() => (max.top += 18));
      s.fire(scroll, max);
      expect(s.press(max), scroll).toBe(true);
    }
  });

  it("by key counts wherever the focus is", () => {
    const max = new Control(100);
    const s = screen(max);
    s.change(() => (max.top += 18));
    expect(s.fire("click", max, { detail: 0 })).toBe(true);
  });

  it("goes by the finger lifted last where a click doesn't say whose it is", () => {
    const max = new Control(100);
    const s = screen(max);
    s.change(() => (max.top += 18));
    s.down(max, 7);
    s.fire("pointerup", max, { pointerId: 7 });
    expect(s.fire("click", max, { pointerId: undefined })).toBe(false);
  });

  it("is held back for a moment at most by changes in a row, and again by a later one", () => {
    const max = new Control(100);
    const s = screen(max);
    let swallowed = 0;
    for (let at = 0; at < 5_000; at += 100) {
      s.change(() => (max.top += 18));
      if (!s.press(max)) swallowed = at;
      s.wait(100);
    }
    expect(swallowed).toBeLessThan(LONGEST_MS);
    s.wait(ARM_MS);
    s.change(() => (max.top += 18));
    expect(s.press(max)).toBe(false);
  });

  it("counts only where the control was before too: as one grows down, and pushes the next", () => {
    const [from, options] = [new Control(100, 0, 40), new Control(140, 0, 40)];
    const s = screen(from, options);
    s.change(() => ((from.height += 18), (options.top += 18)));
    expect(s.fire("pointerdown", from, { clientY: 145 }), "where Options was").toBe(false);
    expect(s.fire("pointerdown", from, { clientY: 139 })).toBe(true);
    expect(s.fire("pointerdown", options, { clientY: 190 }), "what it gained").toBe(false);
    expect(s.fire("pointerdown", options, { clientY: 165 }), "its own before and now").toBe(true);
    s.wait(ARM_MS);
    expect(s.fire("pointerdown", from, { clientY: 145 })).toBe(true);
  });

  it("counts only where the control was before too: as one grows up, and sideways", () => {
    const row = new Control(100, 20, 40);
    const s = screen(row);
    s.change(() => ((row.top -= 18), (row.height += 18), (row.left -= 10)));
    expect(s.fire("pointerdown", row, { clientY: 90 })).toBe(false);
    expect(s.fire("pointerdown", row, { clientY: 120, clientX: 15 })).toBe(false);
    expect(s.fire("pointerdown", row, { clientY: 120 })).toBe(true);
  });

  it("counts after changes in a row only where the control was through all of them, and not on one that went and came", () => {
    const [row, gone] = [new Control(100, 0, 40), new Control(300)];
    const s = screen(row, gone);
    s.change(() => ((row.top += 30), s.controls.pop()));
    s.change(() => ((row.top -= 30), s.controls.push(gone)));
    expect(s.fire("pointerdown", row, { clientY: 105 }), "it was away from here").toBe(false);
    expect(s.fire("pointerdown", row, { clientY: 135 })).toBe(true);
    expect(s.press(gone)).toBe(false);
  });

  it("just beside a control that stayed counts as before: the browser chose it", () => {
    const [max, key] = [new Control(100), new Control(300)];
    const s = screen(max, key);
    s.change(() => (max.top += 18));
    expect(s.fire("pointerdown", key, { clientY: 320 })).toBe(true);
  });

  describe("by a screen reader, right after a finger's that was dropped and made no click", () => {
    const dropped = () => {
      const [max, other] = [new Control(100), new Control(300)];
      const s = screen(max, other);
      s.change(() => (max.top += 18));
      s.down(max);
      s.fire("pointerup", max);
      s.wait(100);
      return { s, max, other };
    };
    const unnamed = { pointerId: undefined };

    it("counts on another control", () => {
      const { s, other } = dropped();
      expect(s.fire("click", other, unnamed)).toBe(true);
    });
    it("counts where the finger lifted once the browser says that no pointer made it", () => {
      const { s, max } = dropped();
      expect(s.fire("click", max, { ...unnamed, pointerType: "" })).toBe(true);
      expect(s.fire("click", max, { pointerType: "touch" }), "the finger's own, late").toBe(false);
    });
    it("counts where the finger lifted once it is later than a finger's", () => {
      const { s, max } = dropped();
      s.wait(200);
      expect(s.fire("click", max, unnamed)).toBe(true);
    });
  });

  it("by a screen reader counts, also after a finger's that was dropped and made no click", () => {
    const max = new Control(100);
    const s = screen(max);
    s.change(() => (max.top += 18));
    expect(s.fire("click", max, { pointerId: undefined }), "it comes without a finger").toBe(true);
    s.down(max);
    s.fire("pointerup", max);
    s.wait(1_000);
    s.change(() => (max.top += 18));
    expect(s.fire("click", max, { pointerId: undefined })).toBe(true);
  });

  it("is heard no more once it ends", () => {
    const s = screen(new Control(100));
    s.guard.end();
    expect(s.heard.size).toBe(0);
  });
});

describe("what is guarded", () => {
  const at = (figure: number | null, words: string | null = "") => ({ figure, words });
  it("is a change of the figure, and not its first reading", () => {
    expect(guards(at(null), at(0), Infinity)).toBeNull();
    expect(guards(at(null), at(75, "0.75 held"), Infinity)).toBeNull();
    expect(guards(at(75, "0.75 held"), at(null), Infinity)).toBeNull();
    expect(guards(at(0), at(75, "0.75 held"), Infinity)).toBe("figure");
    expect(guards(at(75, "0.75 held"), at(0), Infinity)).toBe("figure");
  });

  it("is a change of the words soon after it, and none that comes by itself or from the user's choice", () => {
    expect(guards(at(0, "0.75 not available now"), at(0, ""), 1_000)).toBe("words");
    expect(guards(at(0, "0.20 pending"), at(0, ""), 60_000)).toBeNull();
    expect(guards(at(0, "0.20 pending"), at(0, null), 1_000)).toBeNull();
    expect(guards(at(0, null), at(0, "0.20 pending"), 1_000)).toBeNull();
    expect(guards(at(0), at(0), 1_000)).toBeNull();
  });
});
