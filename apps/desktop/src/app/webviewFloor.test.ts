import { parse } from "acorn";
import { readFileSync } from "node:fs";
import { createContext, runInContext } from "node:vm";
import { describe, expect, it } from "vitest";

// public/webview-floor.js runs before the bundle (index.html), on web views too old for it: it must
// itself be ES5, and it shows its line only on a phone whose web view lacks what the bundle needs.
// public/webview-floor-syntax.js, just before it, parses only where the bundle's syntax does. Both
// run under the app's CSP, which allows no eval: so do these tests (`codeGeneration`).

const source = readFileSync(new URL("../../public/webview-floor.js", import.meta.url), "utf8");
const probe = readFileSync(new URL("../../public/webview-floor-syntax.js", import.meta.url), "utf8");
const ANDROID = "Mozilla/5.0 (Linux; Android 11; sdk_gphone_x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Version/4.0 Chrome/83.0.4103.106 Mobile Safari/537.36";
const IPHONE = "Mozilla/5.0 (iPhone; CPU iPhone OS 15_8 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Mobile/15E148";
const DESKTOP = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/605.1.15 (KHTML, like Gecko)";

interface FakeElement {
  tag: string;
  style: Record<string, string>;
  attributes: Record<string, string>;
  children: (FakeElement | string)[];
  type?: string;
  onclick?: () => void;
  setAttribute(name: string, value: string): void;
  appendChild(child: FakeElement | string): void;
}

function element(tag: string): FakeElement {
  return {
    tag,
    style: {},
    attributes: {},
    children: [],
    setAttribute(name, value) {
      this.attributes[name] = value;
    },
    appendChild(child) {
      this.children.push(child);
    },
  };
}

const text = (e: FakeElement): string => e.children.map((c) => (typeof c === "string" ? c : text(c))).join("");

/** Runs the script in a fresh context: `ua`, and what the engine lacks. `frame()` draws the next
 * animation frame; `timers` holds the fallback callbacks and delays. */
function run({ ua, syntax = true, toSorted = true, colorMix = true, dark = false, frames = true, languages = ["en-US"] }: { ua: string; languages?: string[]; syntax?: boolean; toSorted?: boolean; colorMix?: boolean; dark?: boolean; frames?: boolean }) {
  const body = element("body");
  const invoked: [string, unknown][] = [];
  let queued: (() => void)[] = [];
  const timers: [() => void, number][] = [];
  const window: Record<string, unknown> = {
    CSS: { supports: (_: string, value: string) => colorMix || !value.startsWith("color-mix(") },
    matchMedia: (query: string) => ({ matches: dark && query === "(prefers-color-scheme: dark)" }),
    __TAURI_INTERNALS__: { invoke: (cmd: string, args: unknown) => (invoked.push([cmd, args]), Promise.resolve(null)) },
    setTimeout: (callback: () => void, ms: number) => timers.push([callback, ms]),
    ...(frames && { requestAnimationFrame: (callback: () => void) => queued.push(callback) }),
  };
  const frame = () => {
    const now = queued;
    queued = [];
    now.forEach((callback) => callback());
  };
  const context = createContext(
    {
      window,
      navigator: { userAgent: ua, languages },
      document: { body, createElement: element, createTextNode: (s: string) => s, addEventListener: () => {} },
    },
    { codeGeneration: { strings: false } },
  );
  if (!toSorted) runInContext("delete Array.prototype.toSorted", context);
  // An engine without the syntax cannot parse the probe: it never runs.
  if (syntax) runInContext(probe, context);
  runInContext(source, context);
  const page = body.children.find((c): c is FakeElement => typeof c !== "string" && c.attributes["data-testid"] === "webview-floor");
  const button = page?.children.find((c): c is FakeElement => typeof c !== "string" && c.tag === "button");
  return { flagged: window.__dwOldWebView === true, page, button, invoked, frame, timers };
}

describe("public/webview-floor.js", () => {
  it("is ES5 a too-old engine can run", () => {
    expect(() => parse(source, { ecmaVersion: 5, sourceType: "script" })).not.toThrow();
    // The control: a strict ES5 parse refuses what came after.
    expect(() => parse("let a = () => 1;", { ecmaVersion: 5, sourceType: "script" })).toThrow();
  });

  it("its syntax probe is the bundle's newest syntax: WebView 83 (ES2020) cannot parse it, ES2022 can", () => {
    expect(() => parse(probe, { ecmaVersion: 2020, sourceType: "script" })).toThrow();
    expect(() => parse(probe, { ecmaVersion: 2022, sourceType: "script" })).not.toThrow();
  });

  it("on a capable Android web view: nothing shows and the app starts", () => {
    const r = run({ ua: ANDROID });
    expect(r.page).toBeUndefined();
    expect(r.flagged).toBe(false);
  });

  for (const [name, lacks] of [
    ["the bundle's syntax (WebView 83)", { syntax: false }],
    ["Array.prototype.toSorted (WebView 109)", { toSorted: false }],
    ["CSS color-mix()", { colorMix: false }],
  ] as const) {
    it(`an Android web view without ${name}: the update line and button, and no app`, () => {
      const r = run({ ua: ANDROID, ...lacks });
      expect(r.flagged).toBe(true);
      expect(r.page).toBeDefined();
      expect(text(r.page!)).toBe("Update Android System WebViewUpdate");
      expect(text(r.button!)).toBe("Update");
      expect(r.page!.style.position).toBe("fixed");
    });
  }

  it("speaks the phone's first language it has, English where it has none", () => {
    const shown = (...languages: string[]) => run({ ua: IPHONE, toSorted: false, languages }).page!;
    expect(shown("de-AT", "en").attributes.lang).toBe("de");
    expect(shown("pt-PT").attributes.lang).toBe("pt-BR");
    expect(shown("zh-CN").attributes.lang).toBe("zh-Hans");
    expect(shown("zh-TW", "ja-JP").attributes.lang).toBe("ja");
    expect(shown("ar-EG").attributes).toMatchObject({ lang: "ar", dir: "rtl" });
    expect(text(shown("sw"))).toBe("Update iOS");
  });

  it("the button opens the WebView's Play Store page through dw-app", () => {
    const r = run({ ua: ANDROID, toSorted: false });
    r.button!.onclick!();
    expect(r.invoked.at(-1)).toEqual(["open_project_link", { link: "webViewUpdate" }]);
  });

  it("sets the system bars' icons to match the page", () => {
    expect(run({ ua: ANDROID, syntax: false }).invoked).toEqual([["device_set_status_bar", { style: "dark" }]]);
    expect(run({ ua: ANDROID, syntax: false, dark: true }).invoked).toEqual([["device_set_status_bar", { style: "light" }]]);
    expect(run({ ua: IPHONE, toSorted: false }).invoked).toEqual([["device_set_status_bar", { style: "dark" }]]);
    expect(run({ ua: ANDROID }).invoked).toEqual([]);
  });

  it("marks itself ready two frames after it is drawn, as the app's own frames (iOS lifts its launch cover)", () => {
    const ready = ["startup_mark", { mark: "ready" }];
    for (const ua of [ANDROID, IPHONE]) {
      const r = run({ ua, toSorted: false });
      r.frame();
      expect(r.invoked.map(([cmd]) => cmd)).not.toContain("startup_mark");
      r.frame();
      expect(r.invoked.filter(([cmd]) => cmd === "startup_mark")).toEqual([ready]);
      r.frame();
      expect(r.invoked.filter(([cmd]) => cmd === "startup_mark")).toEqual([ready]);
    }
    const capable = run({ ua: ANDROID });
    capable.frame();
    capable.frame();
    expect(capable.invoked).toEqual([]);
  });

  it.each([0, 1, 2])("marks ready once when the timer runs after %i frames", (frames) => {
    const r = run({ ua: IPHONE, syntax: false });
    const marks = () => r.invoked.filter(([cmd]) => cmd === "startup_mark");
    for (let i = 0; i < frames; i++) r.frame();
    expect(marks()).toHaveLength(frames === 2 ? 1 : 0);
    expect(r.timers).toHaveLength(1);
    r.timers[0][0]();
    expect(marks()).toEqual([["startup_mark", { mark: "ready" }]]);
    r.frame();
    r.frame();
    expect(marks()).toHaveLength(1);
  });

  it("an engine without requestAnimationFrame marks it ready on a timer", () => {
    const r = run({ ua: IPHONE, toSorted: false, frames: false });
    expect(r.invoked.map(([cmd]) => cmd)).not.toContain("startup_mark");
    expect(r.timers).toHaveLength(1);
    r.timers[0][0]();
    expect(r.invoked.at(-1)).toEqual(["startup_mark", { mark: "ready" }]);
  });

  it("follows the phone's dark mode", () => {
    expect(run({ ua: ANDROID, syntax: false }).page!.style.background).toBe("#F7F7F7");
    expect(run({ ua: ANDROID, syntax: false, dark: true }).page!.style.background).toBe("#0D0D0F");
  });

  it("an old iOS web view: one line, no button", () => {
    const r = run({ ua: IPHONE, toSorted: false });
    expect(text(r.page!)).toBe("Update iOS");
    expect(r.button).toBeUndefined();
  });

  it("a desktop never shows it, whatever its engine", () => {
    const r = run({ ua: DESKTOP, syntax: false, toSorted: false, colorMix: false });
    expect(r.page).toBeUndefined();
    expect(r.flagged).toBe(false);
  });
});
