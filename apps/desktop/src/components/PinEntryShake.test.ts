// A refused PIN's dots shake filled, then go: the entry itself is empty from the refusal on (no
// digit kept, `count` 0); only a number of dots to draw (`kept`) outlives it, until the next key,
// the shake's end, `reset`, a fallback, or the app being left. The shake itself (`shaking`) runs from
// the refusal to its end, so a pad drawn later does not replay it. Under reduced motion neither.

import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("../app/device", () => ({ device: { haptic: () => {}, info: { os: "ios", mobile: true } } }));

import type { PinLength } from "../app/pin";
import { usePinEntry, type PinEntry } from "./PinPad";
import { appBack, appLeft } from "./sheetExit";

let entry: PinEntry;
const submitted: string[] = [];
let accept = false;
/** Set: the check waits for `answer` (and the caller disables the pad meanwhile, as most do). */
let pending = false;
let answer: (ok: boolean) => void = () => {};
let disabled = false;
let length: PinLength = 6;
function Probe() {
  entry = usePinEntry({
    length,
    active: false,
    disabled,
    onComplete: (pin) => {
      submitted.push(pin);
      return pending ? new Promise<boolean>((r) => (answer = r)) : accept;
    },
  });
  return null;
}
const draw = () => act(async () => root.render(createElement(Probe)));
/** Types a whole PIN whose check stays open, disabling the pad as the check runs. */
const checking = async (digits: string) => {
  pending = true;
  await type(digits);
  disabled = true;
  await draw();
};
const answered = async (ok: boolean) => {
  disabled = false;
  await draw();
  await act(async () => answer(ok));
  await turn();
};

let root: Root;
let reduced = false;
/** Every `window.setTimeout` the pad sets: its delay and whether it was cleared. */
const timers: { ms: number; run: () => void; cleared: boolean }[] = [];
const docListeners = new Map<string, () => void>();
const turn = () => act(async () => new Promise((r) => setTimeout(r, 0)));
const type = async (digits: string) => {
  for (const d of digits) await act(async () => entry.press(d));
  await turn();
};

describe("a refused PIN's kept dots", () => {
  beforeEach(async () => {
    const noop = () => {};
    timers.length = 0;
    vi.stubGlobal("window", {
      HTMLIFrameElement: class {},
      addEventListener: noop,
      removeEventListener: noop,
      setTimeout: (run: () => void, ms: number) => timers.push({ ms, run, cleared: false }),
      clearTimeout: (id: number) => void (timers[id - 1] && (timers[id - 1].cleared = true)),
    });
    vi.stubGlobal("document", {
      addEventListener: (type: string, fn: () => void) => docListeners.set(type, fn),
      removeEventListener: (type: string) => docListeners.delete(type),
      visibilityState: "visible",
    });
    vi.stubGlobal("matchMedia", () => ({ matches: reduced }));
    vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
    reduced = false;
    accept = false;
    pending = false;
    disabled = false;
    length = 6;
    submitted.length = 0;
    docListeners.clear();
    root = createRoot({ nodeType: 1, tagName: "DIV", textContent: "", ownerDocument: { addEventListener: noop, removeEventListener: noop }, addEventListener: noop, removeEventListener: noop } as unknown as Element);
    await act(async () => root.render(createElement(Probe)));
  });
  afterEach(async () => {
    await act(async () => root.unmount());
    vi.unstubAllGlobals();
  });

  it("keep six dots to draw while the entry itself is empty", async () => {
    await type("135791");
    expect(submitted).toHaveLength(1);
    expect(entry.shake).toBe(1);
    expect(entry.refused).toBe(true);
    expect(entry.count).toBe(0);
    expect(entry.kept).toBe(6);
    expect(entry.shaking).toBe(true);
  });

  it("give way to the next digit, which starts a new entry of its own", async () => {
    await type("135791");
    await type("2");
    expect(entry.kept).toBe(0);
    expect(entry.count).toBe(1);
    // The shake goes on to its end, as before, over the new entry's dot.
    expect(entry.shaking).toBe(true);
    // Nothing of the refused entry is in the next one: six new digits make the whole PIN.
    accept = true;
    await type("46802");
    expect(submitted[1]).toBe("246802");
  });

  it("go at the shake's end", async () => {
    await type("135791");
    await act(async () => entry.settle());
    expect(entry.kept).toBe(0);
    expect(entry.shaking).toBe(false);
    expect(entry.count).toBe(0);
  });

  it("go by a 400 ms fallback, past the 360 ms shake, when its end never comes", async () => {
    await type("135791");
    const live = timers.filter((t) => !t.cleared);
    expect(live.map((t) => t.ms)).toEqual([400]);
    await act(async () => live[0].run());
    expect(entry.kept).toBe(0);
    expect(entry.shaking).toBe(false);
  });

  it("a second refusal starts its own fallback", async () => {
    await type("135791");
    const first = timers.find((t) => t.ms === 400)!;
    await type("135791");
    expect(entry.shake).toBe(2);
    expect(first.cleared).toBe(true);
    expect(timers.filter((t) => !t.cleared).map((t) => t.ms)).toEqual([400]);
    expect(entry.kept).toBe(6);
  });

  it("a pad drawn after the shake has ended draws no shake for it", async () => {
    await type("135791");
    await act(async () => entry.settle());
    expect(entry.shake).toBe(1);
    expect(entry.shaking).toBe(false);
  });

  it("go with a reset (the biometric key, a scan's answer)", async () => {
    await type("135791");
    await act(async () => entry.reset());
    expect(entry.kept).toBe(0);
    expect(entry.shaking).toBe(true);
    expect(entry.refused).toBe(false);
  });

  it("go at once when the app is left", async () => {
    await type("135791");
    expect(entry.kept).toBe(6);
    await act(async () => appLeft());
    expect(entry.kept).toBe(0);
    appBack();
  });

  it("stay drawn from the sixth digit while it is checked, though the pad is disabled and the entry empty", async () => {
    await checking("135791");
    expect(entry.busy).toBe(true);
    expect(entry.count).toBe(0);
    expect(entry.kept).toBe(6);
    await answered(false);
    expect(entry.kept).toBe(6);
    expect(entry.shaking).toBe(true);
    expect(entry.count).toBe(0);
  });

  it("go with the check's yes: nothing stale is drawn after it", async () => {
    await checking("135791");
    await answered(true);
    expect(entry.kept).toBe(0);
    expect(entry.shaking).toBe(false);
    expect(entry.count).toBe(0);
  });

  it("dropped while it was checked (the app left), the refusal shakes them empty", async () => {
    await checking("135791");
    await act(async () => appLeft());
    appBack();
    expect(entry.kept).toBe(0);
    await answered(false);
    expect(entry.kept).toBe(0);
    expect(entry.shaking).toBe(true);
  });

  it("under reduced motion: six while it is checked, none at the refusal", async () => {
    reduced = true;
    await checking("135791");
    expect(entry.kept).toBe(6);
    await answered(false);
    expect(entry.kept).toBe(0);
    expect(entry.shaking).toBe(false);
  });

  it("are never kept under reduced motion: the dots clear as before", async () => {
    reduced = true;
    await type("135791");
    expect(entry.shake).toBe(1);
    expect(entry.kept).toBe(0);
    expect(entry.shaking).toBe(false);
    expect(entry.count).toBe(0);
    expect(timers.filter((t) => !t.cleared)).toEqual([]);
  });

  it("a four-digit PIN completes at its fourth digit, and four dots shake", async () => {
    length = 4;
    await draw();
    expect(entry.length).toBe(4);
    await type("13579");
    // The fifth digit starts the next entry: the fourth submitted.
    expect(submitted).toEqual(["1357"]);
    expect(entry.count).toBe(1);
    await act(async () => entry.reset());
    await type("2468");
    expect(submitted).toEqual(["1357", "2468"]);
    expect(entry.kept).toBe(4);
  });

  it("digits typed toward one length are dropped when it changes", async () => {
    await type("123");
    expect(entry.count).toBe(3);
    length = 4;
    await draw();
    expect(entry.count).toBe(0);
    await type("5678");
    expect(submitted).toEqual(["5678"]);
  });
});
