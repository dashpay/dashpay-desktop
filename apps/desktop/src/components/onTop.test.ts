import { readdirSync, readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const STYLES = new URL("../styles/", import.meta.url);

/** A press goes through these, so asking what is on top (`linesOnTop`, onTop.ts) does not see them. Each is here because it
 * can't hide a sentence: it draws nothing itself, it fades out the very edge of the page
 * under a bar, or it belongs to a screen that says nothing of an earlier payment. A new one needs the same look. */
const SEEN_THROUGH = [
  "app.css .toast-stack: draws nothing itself; its toasts are asked for by name",
  'compact-design.css [data-layout="compact"][data-os="ios"] .tab-bar-scrim: under the tab bar',
];

describe("what lies over a text", () => {
  it("knows every fixed layer that lets presses through", () => {
    const found: string[] = [];
    for (const file of readdirSync(STYLES).filter((f) => f.endsWith(".css"))) {
      const css = readFileSync(new URL(file, STYLES), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
      for (const [, selector, body] of css.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
        if (/pointer-events:\s*none/.test(body) && /position:\s*fixed/.test(body)) found.push(`${file} ${selector.trim().replace(/\s+/g, " ")}`);
      }
    }
    expect(found.sort()).toEqual(SEEN_THROUGH.map((s) => s.slice(0, s.lastIndexOf(": "))).sort());
  });
});
