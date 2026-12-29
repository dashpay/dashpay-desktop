// A covered or off-screen pad takes no hardware key (the in-place credential step): stand-in elements, no DOM.

import { describe, expect, it } from "vitest";
import { elementOnScreen, padCovered, padOnScreen } from "./PinPad";

/** A pad under `inert` (or not) inside `dialog`, with `open` the document's open dialogs in order. */
function pad(inert: boolean, dialog: object | null, open: object[]): HTMLElement {
  return {
    closest: (sel: string) => (sel === "[inert]" ? (inert ? {} : null) : dialog),
    ownerDocument: { querySelectorAll: () => open },
  } as unknown as HTMLElement;
}

function rect(top: number, bottom: number, left = 0, right = 320): DOMRect {
  return { top, bottom, left, right, width: right - left, height: bottom - top, x: left, y: top, toJSON: () => ({}) } as DOMRect;
}

function boxEl(r: DOMRect, opts?: { scroller?: DOMRect; dots?: DOMRect; view?: { width: number; height: number } }): HTMLElement {
  const view = opts?.view ?? { width: 390, height: 700 };
  const docEl = {};
  const win = {
    innerWidth: view.width,
    innerHeight: view.height,
    getComputedStyle: (el: unknown) => (el === parent ? { overflowX: "hidden", overflowY: "auto" } : { overflowX: "visible", overflowY: "visible" }),
  };
  const ownerDocument = { defaultView: win, documentElement: docEl };
  const parent = opts?.scroller
    ? { parentElement: docEl, ownerDocument, getBoundingClientRect: () => opts.scroller! }
    : docEl;
  const dotsEl = opts?.dots
    ? {
        parentElement: parent,
        ownerDocument,
        getClientRects: () => [opts.dots!],
        getBoundingClientRect: () => opts.dots!,
      }
    : null;
  return {
    parentElement: parent,
    ownerDocument,
    getClientRects: () => (r.width > 0 && r.height > 0 ? [r] : []),
    getBoundingClientRect: () => r,
    querySelector: (sel: string) => (sel === ".pin-dots-wrap" ? dotsEl : null),
  } as unknown as HTMLElement;
}

describe("padCovered", () => {
  const review = {};
  const above = {};

  it("is covered in inert content, or in a sheet another sheet is open over", () => {
    expect(padCovered(pad(true, null, []))).toBe(true);
    expect(padCovered(pad(false, review, [review, above]))).toBe(true);
  });

  it("takes keys in the top sheet, on a page, and with no pad drawn", () => {
    expect(padCovered(pad(false, above, [review, above]))).toBe(false);
    expect(padCovered(pad(false, null, [review]))).toBe(false);
    expect(padCovered(null)).toBe(false);
  });
});

describe("padOnScreen (#2486)", () => {
  it("returns false when scrolled below the viewport or scroll container", () => {
    expect(padOnScreen(boxEl(rect(720, 1020)))).toBe(false);
    expect(padOnScreen(boxEl(rect(680, 980)))).toBe(false); // only 20px peeking
    expect(padOnScreen(boxEl(rect(520, 820), { scroller: rect(80, 500) }))).toBe(false);
  });

  it("returns false when the pad's dots are scrolled above the fold", () => {
    expect(padOnScreen(boxEl(rect(40, 340), { scroller: rect(80, 680), dots: rect(40, 70) }))).toBe(false);
  });

  it("returns true when the pad and its dots are visible on screen", () => {
    expect(padOnScreen(boxEl(rect(300, 620), { scroller: rect(60, 680), dots: rect(310, 340) }))).toBe(true);
    expect(elementOnScreen(boxEl(rect(200, 248), { scroller: rect(60, 680) }))).toBe(true);
  });
});
