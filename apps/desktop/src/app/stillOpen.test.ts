import { act, createElement, StrictMode, useEffect, type RefObject } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { useStillOpen } from "./stillOpen";

/** A root that renders nothing into the page: the least of a document React needs to mount. */
function nodeRoot() {
  const doc = { nodeType: 9, addEventListener() {}, removeEventListener() {} };
  vi.stubGlobal("window", { event: undefined, document: doc, HTMLIFrameElement: class {}, addEventListener() {}, removeEventListener() {} });
  vi.stubGlobal("document", doc);
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  return createRoot({ nodeType: 1, nodeName: "DIV", tagName: "DIV", ownerDocument: doc, addEventListener() {}, removeEventListener() {} } as unknown as Element);
}

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("useStillOpen", () => {
  it("is true once StrictMode has mounted it twice, and false once it is unmounted", async () => {
    let open: RefObject<boolean> | null = null;
    const seen: boolean[] = [];
    function Sheet() {
      const o = useStillOpen();
      open = o;
      useEffect(() => {
        seen.push(o.current);
      });
      return null;
    }
    const root = nodeRoot();
    await act(async () => root.render(createElement(StrictMode, null, createElement(Sheet))));
    expect(seen.length).toBeGreaterThan(0);
    expect(seen.every(Boolean)).toBe(true);
    expect(open!.current).toBe(true);
    await act(async () => root.unmount());
    expect(open!.current).toBe(false);
  });
});
