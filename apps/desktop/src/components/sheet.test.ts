// The shared sheet's Enter on a finished result (issue 1585), without a DOM: the held-Enter hold on an
// EventTarget, and the result focus move with a stand-in MutationObserver and elements.

import { afterEach, describe, expect, it, vi } from "vitest";
import { AUTOFOCUS, dropSelectionIn, keepFocusIn, moreBelow, enterOnControl, enterOnResult, enterRepeatOnPlaced, FOCUSABLE, focusMoved, holdEnterRepeat, notePress, placeFocus, RESULT_ACTION, resultTakesFocus, takePress, watchResultAction, type SheetHost } from "./sheet";

const key = (type: "keydown" | "keyup", k: string, repeat = false) => Object.assign(new Event(type, { cancelable: true }), { key: k, repeat });

/** Dispatches `e` on `on`: whether it was held (default prevented and stopped). */
function held(on: EventTarget, e: Event): boolean {
  const stop = vi.spyOn(e, "stopPropagation");
  on.dispatchEvent(e);
  expect(stop.mock.calls.length > 0).toBe(e.defaultPrevented);
  return e.defaultPrevented;
}

describe("holdEnterRepeat", () => {
  it("holds Enter's repeats until Enter is released, and nothing else", () => {
    const on = new EventTarget();
    holdEnterRepeat(on);
    expect(held(on, key("keydown", "Enter", true))).toBe(true);
    expect(held(on, key("keydown", "a", true))).toBe(false);
    on.dispatchEvent(key("keyup", "a"));
    expect(held(on, key("keydown", "Enter", true))).toBe(true);
    on.dispatchEvent(key("keyup", "Enter"));
    expect(held(on, key("keydown", "Enter", true))).toBe(false);
  });

  it("never holds a fresh Enter, and a fresh one ends a hold whose release was lost", () => {
    const on = new EventTarget();
    holdEnterRepeat(on);
    expect(held(on, key("keydown", "Enter"))).toBe(false);
    expect(held(on, key("keydown", "Enter", true))).toBe(false);
  });

  it("outlasts focus moving inside the window and the window's own blur and focus (an OS prompt); the next fresh Enter presses", () => {
    const on = new EventTarget();
    holdEnterRepeat(on);
    on.dispatchEvent(new Event("blur"));
    on.dispatchEvent(new Event("focus"));
    expect(held(on, key("keydown", "Enter", true))).toBe(true);
    expect(held(on, key("keydown", "Enter"))).toBe(false);
    expect(held(on, key("keydown", "Enter", true))).toBe(false);
  });
});

describe("enterOnResult", () => {
  const panel = {} as Element;
  const target = (marked: boolean, sheet: Element = panel) => ({ closest: (s: string) => (s === '[aria-modal="true"]' ? sheet : null), matches: (s: string) => s === RESULT_ACTION && marked }) as unknown as Element;
  const press = (k: string, repeat: boolean, on: Element) => {
    const preventDefault = vi.fn();
    const window = new EventTarget();
    enterOnResult({ key: k, repeat, target: on, preventDefault }, panel, window);
    return { prevented: preventDefault.mock.calls.length > 0, holds: held(window, key("keydown", "Enter", true)) };
  };

  it("a held Enter does not press the marked action", () => {
    expect(press("Enter", true, target(true))).toEqual({ prevented: true, holds: false });
  });

  it("a fresh Enter presses it and holds its own repeats", () => {
    expect(press("Enter", false, target(true))).toEqual({ prevented: false, holds: true });
  });

  it("leaves Enter alone on an unmarked button, another key, or another sheet's marked action", () => {
    expect(press("Enter", true, target(false))).toEqual({ prevented: false, holds: false });
    expect(press("Enter", false, target(false))).toEqual({ prevented: false, holds: false });
    expect(press(" ", false, target(true))).toEqual({ prevented: false, holds: false });
    expect(press("Enter", true, target(true, {} as Element))).toEqual({ prevented: false, holds: false });
    expect(press("Enter", false, target(true, {} as Element))).toEqual({ prevented: false, holds: false });
  });
});

describe("enterOnControl", () => {
  const panel = {} as Element;
  const control = (kind: "button" | "input" | "result" | "repeats", sheet: Element = panel) =>
    ({
      closest: (s: string) => (s === '[aria-modal="true"]' ? sheet : null),
      matches: (s: string) => (s === RESULT_ACTION ? kind === "result" : s === 'button, a[href], [role="button"]' && kind !== "input"),
      hasAttribute: (a: string) => a === "data-enter-repeats" && kind === "repeats",
    }) as unknown as Element;
  const holds = (k: string, repeat: boolean, target: Element) => {
    const window = new EventTarget();
    enterOnControl({ key: k, repeat, target }, panel, window);
    return held(window, key("keydown", "Enter", true));
  };

  it("a fresh Enter on a control in this sheet holds its repeats", () => {
    expect(holds("Enter", false, control("button"))).toBe(true);
  });

  it("leaves a repeat, another key, a field, a control that repeats, another sheet's control and a result action (held by enterOnResult) alone", () => {
    expect(holds("Enter", true, control("button"))).toBe(false);
    expect(holds(" ", false, control("button"))).toBe(false);
    expect(holds("Enter", false, control("input"))).toBe(false);
    expect(holds("Enter", false, control("repeats"))).toBe(false);
    expect(holds("Enter", false, control("button", {} as Element))).toBe(false);
    expect(holds("Enter", false, control("result"))).toBe(false);
  });
});

describe("enterRepeatOnPlaced", () => {
  const control = (selector: string) => ({ matches: (s: string) => s === 'button, a[href], [role="button"]' && selector !== "input", hasAttribute: (a: string) => a === "data-enter-repeats" && selector === "repeats" }) as unknown as Element;
  const press = (k: string, repeat: boolean, target: Element, placed: Element | null) => {
    const preventDefault = vi.fn();
    enterRepeatOnPlaced({ key: k, repeat, target, preventDefault }, placed);
    return preventDefault.mock.calls.length > 0;
  };

  it("a held Enter's repeat presses nothing on the control the sheet put focus on", () => {
    const retry = control("button");
    expect(press("Enter", true, retry, retry)).toBe(true);
  });

  it("leaves a fresh Enter, another key, a control the user moved to, and a field alone", () => {
    const retry = control("button");
    expect(press("Enter", false, retry, retry)).toBe(false);
    expect(press(" ", true, retry, retry)).toBe(false);
    expect(press("Enter", true, retry, null)).toBe(false);
    expect(press("Enter", true, retry, control("button"))).toBe(false);
    const field = control("input");
    expect(press("Enter", true, field, field)).toBe(false);
    const arrow = control("repeats");
    expect(press("Enter", true, arrow, arrow)).toBe(false);
  });
});

type Fake = Element & { focus: () => void };

/** A sheet with a close button, focus on `at`, and `result` as its marked action once `show` runs. */
function sheet() {
  const doc = { body: null as unknown as Element, activeElement: null as Element | null };
  doc.body = { ownerDocument: doc, isConnected: true } as unknown as Element;
  const el = (connected = true) => {
    const e = { ownerDocument: doc, isConnected: connected } as unknown as Fake;
    e.focus = vi.fn(() => void (doc.activeElement = e));
    return e;
  };
  let marked: Fake | null = null;
  const panel = Object.assign(el(), { querySelector: (s: string) => (s === RESULT_ACTION ? marked : null) }) as unknown as HTMLElement & Fake;
  let notify = () => undefined as void;
  const disconnect = vi.fn();
  class Observer {
    constructor(cb: () => void) {
      notify = cb;
    }
    observe() {}
    disconnect = disconnect;
  }
  const placed = { current: null as Element | null };
  const stop = watchResultAction(panel, placed, Observer as unknown as typeof MutationObserver);
  return {
    doc,
    panel,
    placed,
    close: el(),
    result: el(),
    otherSheet: el(),
    removed: el(false),
    /** A commit that marks `action` (or unmarks, with `null`). */
    show(action: Fake | null) {
      marked = action;
      notify();
    },
    stop,
    disconnect,
  };
}

describe("a result that shows takes focus only from focus the user did not move", () => {
  it("takes it from nothing, the page, the dialog itself or a removed node", () => {
    for (const lost of ["none", "body", "dialog", "removed"] as const) {
      const s = sheet();
      s.doc.activeElement = lost === "none" ? null : lost === "body" ? s.doc.body : lost === "dialog" ? s.panel : s.removed;
      s.show(s.result);
      expect(s.doc.activeElement, lost).toBe(s.result);
      expect(s.placed.current).toBe(s.result);
    }
  });

  it("takes it from where the sheet put focus", () => {
    const s = sheet();
    s.placed.current = s.close;
    s.doc.activeElement = s.close;
    s.show(s.result);
    expect(s.doc.activeElement).toBe(s.result);
  });

  it("leaves it on a control the user moved to in the sheet, as when Resend resolves after a Tab to the close button", () => {
    const s = sheet();
    s.doc.activeElement = s.close;
    s.show(s.result);
    expect(s.result.focus).not.toHaveBeenCalled();
    expect(s.doc.activeElement).toBe(s.close);
  });

  it("leaves it in another sheet, even while this one still holds its own placement", () => {
    const s = sheet();
    s.placed.current = s.close;
    s.doc.activeElement = s.otherSheet;
    s.show(s.result);
    expect(s.result.focus).not.toHaveBeenCalled();
  });

  it("moves it once per result shown, not on every commit", () => {
    const s = sheet();
    s.doc.activeElement = s.doc.body;
    s.show(s.result);
    s.doc.activeElement = s.doc.body;
    s.show(s.result);
    expect(s.result.focus).toHaveBeenCalledTimes(1);
    s.show(null);
    s.show(s.result);
    expect(s.result.focus).toHaveBeenCalledTimes(2);
  });

  it("stops watching on unmount", () => {
    const s = sheet();
    s.stop();
    expect(s.disconnect).toHaveBeenCalledTimes(1);
  });
});

describe("resultTakesFocus", () => {
  const doc = { body: null as unknown as Element };
  const at = (isConnected = true) => ({ ownerDocument: doc, isConnected }) as unknown as Element;
  doc.body = at();
  const panel = at();

  it("only from lost focus or where the sheet put it", () => {
    const placed = at();
    expect(resultTakesFocus(null, panel, null)).toBe(true);
    expect(resultTakesFocus(doc.body, panel, null)).toBe(true);
    expect(resultTakesFocus(panel, panel, null)).toBe(true);
    expect(resultTakesFocus(at(false), panel, null)).toBe(true);
    expect(resultTakesFocus(placed, panel, placed)).toBe(true);
    expect(resultTakesFocus(at(), panel, placed)).toBe(false);
    expect(resultTakesFocus(at(), panel, null)).toBe(false);
  });
});

describe("where the sheet put focus", () => {
  const fake = (sheet: object | null) => ({ focus: vi.fn(), closest: (s: string) => (s === '[aria-modal="true"]' ? sheet : null) }) as unknown as HTMLElement & { focus: ReturnType<typeof vi.fn> };

  it("placeFocus focuses the start and remembers it", () => {
    const close = fake(null);
    const panel = { querySelector: (s: string) => (s === FOCUSABLE ? close : s === RESULT_ACTION || s === AUTOFOCUS ? null : null) } as unknown as HTMLElement;
    const placed = { current: null as Element | null };
    placeFocus(panel, placed);
    expect(close.focus).toHaveBeenCalledTimes(1);
    expect(placed.current).toBe(close);
  });

  it("focusMoved forgets it once focus goes elsewhere in this sheet, not for its own placement or another sheet", () => {
    const panel = {} as Element;
    const close = fake(panel);
    const placed = { current: close as Element | null };
    focusMoved(close, panel, placed);
    expect(placed.current).toBe(close);
    focusMoved(fake({}), panel, placed);
    expect(placed.current).toBe(close);
    focusMoved(fake(panel), panel, placed);
    expect(placed.current).toBe(null);
  });
});

describe("dropSelectionIn (issue 1635)", () => {
  const inside = {} as Node;
  const outside = {} as Node;
  const panel = { contains: (n: Node | null) => n === inside } as unknown as Node;
  const selection = (anchorNode: Node | null, focusNode: Node | null = anchorNode, rangeCount = 1) =>
    ({ anchorNode, focusNode, rangeCount, removeAllRanges: vi.fn() }) as unknown as Selection & { removeAllRanges: ReturnType<typeof vi.fn> };

  it("clears a caret or a selection that starts or ends in the sheet", () => {
    for (const s of [selection(inside), selection(inside, outside), selection(outside, inside)]) {
      dropSelectionIn(panel, s);
      expect(s.removeAllRanges).toHaveBeenCalledTimes(1);
    }
  });

  it("leaves a selection elsewhere in the page, or none, alone", () => {
    for (const s of [selection(outside), selection(null, null, 0)]) {
      dropSelectionIn(panel, s);
      expect(s.removeAllRanges).not.toHaveBeenCalled();
    }
    expect(() => dropSelectionIn(panel, null)).not.toThrow();
  });
});

describe("takePress", () => {
  const inside = { closest: () => null } as unknown as Element;
  const inStep = { closest: () => ({}) } as unknown as Element;
  const outside = { closest: () => null } as unknown as Element;
  const host = (openedAt: number): SheetHost => ({ panel: { contains: (el: Element) => el === inside || el === inStep } as HTMLElement, slot: {} as HTMLElement, openedAt, grants: [] });
  const at = (ms: number) => vi.spyOn(performance, "now").mockReturnValue(ms);
  afterEach(() => vi.restoreAllMocks());

  it("lets the press in the review ask once: a second grant from the same tap does not ask by itself", () => {
    at(10_000);
    notePress(inside, 9_000);
    const review = host(1_000);
    expect(takePress(review)).toBe(true);
    expect(takePress(review)).toBe(false);
  });

  it("takes no press from elsewhere, unless that press just opened the review", () => {
    at(10_000);
    notePress(outside, 9_000);
    expect(takePress(host(1_000))).toBe(false);
    expect(takePress(host(20_000))).toBe(false);
    expect(takePress(host(9_400))).toBe(true);
  });

  it("takes no press in a credential step (a PIN key, its Cancel), nor one that opened the review from there", () => {
    at(10_000);
    notePress(inStep, 9_000);
    expect(takePress(host(1_000))).toBe(false);
    expect(takePress(host(9_400))).toBe(false);
  });

  it("takes no press from long ago", () => {
    at(100_000);
    notePress(inside, 60_000);
    expect(takePress(host(1_000))).toBe(false);
  });
});

describe("a pinned footer over content (A-56)", () => {
  it("knows content runs on under the body's end, to within a pixel", () => {
    expect(moreBelow({ scrollHeight: 900, scrollTop: 0, clientHeight: 600 })).toBe(true);
    expect(moreBelow({ scrollHeight: 900, scrollTop: 299.5, clientHeight: 600 })).toBe(false);
    expect(moreBelow({ scrollHeight: 600, scrollTop: 0, clientHeight: 600 })).toBe(false);
  });
});

describe("focus that leaves a sheet for nothing comes back to it", () => {
  function world(active: "body" | "other") {
    const body = { id: "body" };
    const doc = { body, activeElement: active === "body" ? body : { id: "other" } };
    const panel = { ownerDocument: doc, isConnected: true, closest: () => null, focus: vi.fn() };
    const inside = { closest: () => panel };
    return { panel, inside, doc };
  }
  const now = (run: () => void) => run();
  it("puts focus on the panel when a control inside it lost focus to nothing", () => {
    const { panel, inside } = world("body");
    keepFocusIn({ relatedTarget: null, target: inside as never }, panel as never, () => false, now);
    expect(panel.focus).toHaveBeenCalledWith({ preventScroll: true });
  });
  it("leaves focus that went somewhere, a covered sheet, and a window that lost focus", () => {
    const a = world("body");
    keepFocusIn({ relatedTarget: {} as never, target: a.inside as never }, a.panel as never, () => false, now);
    keepFocusIn({ relatedTarget: null, target: a.inside as never }, a.panel as never, () => true, now);
    const b = world("other");
    keepFocusIn({ relatedTarget: null, target: b.inside as never }, b.panel as never, () => false, now);
    expect(a.panel.focus).not.toHaveBeenCalled();
    expect(b.panel.focus).not.toHaveBeenCalled();
  });
});
