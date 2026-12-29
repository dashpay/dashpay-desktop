import { describe, expect, it } from "vitest";
import { focusIsLost } from "./sheet";

/** An element that is a sheet panel (`aria-modal`) or not, holding `within`. */
function node(panel: boolean, within: unknown[] = []): Element {
  const el = { matches: (sel: string) => panel && sel === '[aria-modal="true"]', contains: (other: unknown) => other === el || within.includes(other) };
  return el as unknown as Element;
}

describe("focusIsLost", () => {
  const body = node(false);
  const field = node(false);
  const panel = node(true, [field]);
  const otherPanel = node(true);
  const doc = (activeElement: Element | null) => ({ activeElement, body }) as Document;

  it("is lost on nothing and on the page", () => {
    expect(focusIsLost(null, doc(null))).toBe(true);
    expect(focusIsLost(null, doc(body))).toBe(true);
    expect(focusIsLost(field, doc(body))).toBe(true);
  });

  it("is lost for a control when its own sheet's panel holds focus, not another sheet's", () => {
    expect(focusIsLost(field, doc(panel))).toBe(true);
    expect(focusIsLost(field, doc(otherPanel))).toBe(false);
  });

  it("is not lost on a control, nor on a panel when no control asks", () => {
    expect(focusIsLost(field, doc(field))).toBe(false);
    expect(focusIsLost(null, doc(panel))).toBe(false);
  });
});
