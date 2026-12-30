// A random recovery phrase can hold the same word twice, and end in a word the app does not suggest early.

import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { BIP39_ENGLISH } from "../src/onboarding/bip39English";
import { suggestions } from "../src/onboarding/words";
import type { freeButton as FreeButton, WebDriver as Driver } from "./driver.ts";
import { suggestedEarly } from "./phrase.ts";

const button = (textContent: string, disabled = false) => ({ textContent, disabled });

describe("the button a flow presses", () => {
  let freeButton: typeof FreeButton;
  let WebDriver: typeof Driver;
  const saved = { ...process.env };
  beforeAll(async () => {
    Object.assign(process.env, { DW_APP: "/nonexistent/app", DWCLI: "/nonexistent/dwcli" });
    ({ freeButton, WebDriver } = await import("./driver.ts"));
  });
  afterAll(() => {
    process.env = { ...saved };
  });

  /** A driver on a page of `buttons`; `pressed` gets the place of each one clicked. */
  const on = (buttons: ReturnType<typeof button>[]) => {
    const wd = new WebDriver("http://127.0.0.1:1", "/nonexistent");
    const pressed: number[] = [];
    wd.script = (async (_: string, args: unknown[]) => freeButton(buttons, args[1] as string)) as typeof wd.script;
    wd.findAll = async () => buttons.map((_, i) => String(i));
    wd.click = async (el) => (pressed.push(Number(el)), null);
    return { wd, pressed };
  };

  it("is the one still free when a word comes twice", async () => {
    const { wd, pressed } = on([button("apple", true), button("river"), button(" apple ")]);
    await wd.pressFree(".chip", "apple", "word 2 of 4");
    expect(pressed).toEqual([2]);
  });

  it("is the first when none was used", async () => {
    const { wd, pressed } = on([button("river"), button("apple"), button("apple")]);
    await wd.pressFree(".chip", "apple", "word 1 of 4");
    expect(pressed).toEqual([1]);
  });

  it("stops without a free one and names no word", async () => {
    const { wd, pressed } = on([button("apple", true), button("river")]);
    const error = await wd.pressFree(".chip", "apple", "word 2 of 4").then(
      () => "",
      (e: Error) => e.message,
    );
    expect(error).toBe("no free button for word 2 of 4");
    expect(pressed).toEqual([]);
  });

  it("is picked by code that runs in the page on its own", () => {
    const inPage = new Function("buttons", "text", `return (${freeButton.toString()})(buttons, text)`);
    expect(inPage([button("apple", true), button("apple")], "apple")).toBe(1);
  });
});

it("knows for every word whether the app suggests it before its last letter", () => {
  // Without its last letter each of these is a word too, which may already end a valid phrase: typed in full.
  const inFull = "army busy card feed feel gasp kite lawn seat skin tent used wine wing wink".split(" ");
  const differs = BIP39_ENGLISH.filter((w) => suggestedEarly(w) !== suggestions(w.slice(0, -1)).includes(w));
  expect(differs).toEqual(inFull);
  expect(inFull.filter(suggestedEarly)).toEqual([]);
  expect(suggestedEarly("art")).toBe(false);
  expect(suggestedEarly("river")).toBe(true);
});
