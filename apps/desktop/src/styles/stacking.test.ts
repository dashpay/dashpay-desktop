import { readdirSync, readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";

const SRC = resolve(import.meta.dirname, "..");
const STYLESHEET = readFileSync(resolve(import.meta.dirname, "app.css"), "utf8");

function cssFiles(dir: string): string[] {
  return readdirSync(dir, { withFileTypes: true }).flatMap((e) =>
    e.isDirectory() ? cssFiles(resolve(dir, e.name)) : e.name.endsWith(".css") && !e.name.endsWith(".generated.css") ? [resolve(dir, e.name)] : [],
  );
}

/** Every innermost rule's selector and declarations, comments dropped: a rule inside `@media` is
 * found on its own, the at-rule around it is not. */
function rules(css: string): { selector: string; body: string }[] {
  const plain = css.replace(/\/\*[\s\S]*?\*\//g, "");
  return [...plain.matchAll(/([^{}]+)\{([^{}]*)\}/g)].map((m) => ({ selector: m[1].trim(), body: m[2] }));
}

const declared = (body: string, property: string) =>
  [...body.matchAll(new RegExp(`(?:^|;)\\s*${property}:\\s*([^;]+)`, "g"))].map((m) => m[1].trim());

const ALL_RULES = cssFiles(SRC).flatMap((file) => rules(readFileSync(file, "utf8")).map((r) => ({ ...r, file: file.slice(SRC.length + 1) })));

function zIndex(selector: string): string[] {
  return rules(STYLESHEET)
    .filter((r) => r.selector === selector)
    .flatMap((r) => declared(r.body, "z-index"));
}

const scale = Object.fromEntries([...STYLESHEET.matchAll(/(--z-[a-z]+):\s*(\d+);/g)].map((m) => [m[1], Number(m[2])]));

describe("the stacking scale", () => {
  it("orders the page's layers under the overlays, and toasts over them", () => {
    expect(scale).toEqual({ "--z-raised": 1, "--z-sticky": 2, "--z-popover": 10, "--z-menu": 20, "--z-overlay": 100, "--z-toast": 200 });
  });

  it("is where every z-index in the renderer's stylesheets comes from", () => {
    const off = ALL_RULES.flatMap((r) =>
      declared(r.body, "z-index")
        .filter((v) => !Object.hasOwn(scale, v.match(/^var\((--z-[a-z]+)\)$/)?.[1] ?? ""))
        .map((v) => `${r.file}: ${r.selector} { z-index: ${v} }`),
    );
    expect(off).toEqual([]);
  });

  it("puts the sheet scrim, onboarding and the lock screen over the page, and toasts over sheets", () => {
    expect(zIndex(".sheet-scrim")).toEqual(["var(--z-overlay)"]);
    expect(zIndex(".onboarding")).toEqual(["var(--z-overlay)"]);
    expect(zIndex(".lock-screen")).toEqual(["var(--z-overlay)"]);
    expect(zIndex(".toast-stack")).toEqual(["var(--z-toast)"]);
  });

  it("draws a dropdown's list on the menu level, over the sheet's own content", () => {
    expect(zIndex(".dropdown-menu")).toEqual(["var(--z-menu)"]);
  });

  it("keeps Pay's sticky footer on the page's level, under a sheet", () => {
    expect(zIndex(".pay-panel > .pay-footer")).toEqual(["var(--z-sticky)"]);
  });

  it("gives fixed layers their level in the stacking scale", () => {
    const fixed = ALL_RULES.filter((r) => declared(r.body, "position").includes("fixed"));
    expect(fixed.map((r) => [r.selector, declared(r.body, "z-index")]).sort()).toEqual([
      [".lock-screen", ["var(--z-overlay)"]],
      [".onboarding", ["var(--z-overlay)"]],
      [".scan-screen", ["var(--z-overlay)"]],
      [".sheet-scrim", ["var(--z-overlay)"]],
      [".sidebar-tooltip", ["var(--z-popover)"]],
      [".toast-stack", ["var(--z-toast)"]],
      ['[data-layout="compact"] .action-bar', ["var(--z-sticky)"]],
      ['[data-layout="compact"] .amount-keypad', ["var(--z-overlay)"]],
      ['[data-layout="compact"] .compact-topbar .wallet-menu', ["var(--z-menu)"]],
      ['[data-layout="compact"] .pushed-pane', ["var(--z-sticky)"]],
      ['[data-layout="compact"] .wallet-menu-scrim', ["var(--z-menu)"]],
      ['[data-layout="compact"]:is([style*="--keyboard-inset"], [data-keyboard]) .phrase-suggestions', ["var(--z-popover)"]],
      ['[data-layout="compact"][data-os="ios"] .tab-bar', ["var(--z-sticky)"]],
      ['[data-layout="compact"][data-os="ios"] .tab-bar-scrim', ["var(--z-sticky)"]],
    ]);
  });
});
