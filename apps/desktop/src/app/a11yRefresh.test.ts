import { describe, expect, it } from "vitest";
import { inertLifted, refreshSubtree } from "./a11yRefresh";

function element(attrs: Record<string, string> = {}) {
  const a = new Map(Object.entries(attrs));
  return {
    nodeType: 1,
    hasAttribute: (k: string) => a.has(k),
    getAttribute: (k: string) => a.get(k) ?? null,
    setAttribute: (k: string, v: string) => void a.set(k, v),
    removeAttribute: (k: string) => void a.delete(k),
  } as unknown as Element;
}

describe("a11y refresh (Android WebView)", () => {
  it("names only the elements whose inert came off and stayed off", () => {
    const lifted = element();
    const relocked = element({ inert: "" });
    const added = element({ inert: "" });
    const records = [
      { oldValue: "", target: lifted },
      { oldValue: "", target: relocked },
      { oldValue: null, target: added },
      { oldValue: "", target: { nodeType: 3 } as unknown as Node },
    ];
    expect(inertLifted(records)).toEqual([lifted]);
  });

  it("gives the element another role for two frames, then its own again", () => {
    const frames: (() => void)[] = [];
    const frame = (run: () => void) => void frames.push(run);
    const plain = element();
    refreshSubtree(plain, frame);
    expect(plain.getAttribute("role")).toBe("none");
    refreshSubtree(plain, frame);
    expect(frames).toHaveLength(1);
    frames.shift()!();
    expect(plain.getAttribute("role")).toBe("none");
    frames.shift()!();
    expect(plain.hasAttribute("role")).toBe(false);
    expect(plain.hasAttribute("aria-hidden")).toBe(false);

    const dialog = element({ role: "dialog" });
    refreshSubtree(dialog, frame);
    expect(dialog.getAttribute("role")).toBe("generic");
    frames.shift()!();
    frames.shift()!();
    expect(dialog.getAttribute("role")).toBe("dialog");
  });
});
