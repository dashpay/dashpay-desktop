import { describe, expect, it } from "vitest";
import { lastSheetOpened, sheetCovered, sheetOpened } from "./sheetOrder";

/** A sheet's panel, drawn inside `parent` when given. */
function panel(parent?: Element): Element {
  const within: unknown[] = [];
  const el = { within, contains: (other: unknown): boolean => other === el || within.some((w) => (w as Element).contains(other as Element)) };
  if (parent) (parent as unknown as { within: unknown[] }).within.push(el);
  return el as unknown as Element;
}

function open(at: Element) {
  const close = sheetOpened(at);
  return { id: lastSheetOpened(), close };
}

describe("sheetCovered", () => {
  it("a sheet opened over another covers it, until it closes", () => {
    const a = panel();
    const b = panel();
    const first = open(a);
    const second = open(b);
    expect(sheetCovered(first.id, a)).toBe(true);
    expect(sheetCovered(second.id, b)).toBe(false);
    second.close();
    expect(sheetCovered(first.id, a)).toBe(false);
    first.close();
  });

  it("a sheet drawn inside another covers it, though opened in the same render and numbered first", () => {
    const outer = panel();
    const inner = panel(outer);
    const child = open(inner);
    const parent = open(outer);
    expect(child.id).toBeLessThan(parent.id);
    expect(sheetCovered(child.id, inner)).toBe(false);
    expect(sheetCovered(parent.id, outer)).toBe(true);
    child.close();
    parent.close();
  });

  it("a sheet not yet numbered is not covered", () => {
    const a = open(panel());
    expect(sheetCovered(0, panel())).toBe(false);
    a.close();
  });
});
