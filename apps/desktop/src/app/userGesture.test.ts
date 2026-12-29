import { describe, expect, it } from "vitest";
import { scriptFocus } from "./userGesture";

const el = (text: boolean, inputmode: string | null = null) => ({ matches: () => text, getAttribute: (name: string) => (name === "inputmode" ? inputmode : null) }) as unknown as Element;

describe("scriptFocus", () => {
  const field = el(true);
  const button = el(false);
  const panel = el(false);

  it("keeps a text field on iOS from a script's focus when no tap is being handled", () => {
    expect(scriptFocus(field, panel, "ios", false)).toBe(panel);
  });

  it("focuses it within a tap on iOS, and anywhere else", () => {
    expect(scriptFocus(field, panel, "ios", true)).toBe(field);
    expect(scriptFocus(field, panel, "android", false)).toBe(field);
    expect(scriptFocus(field, panel, "macos", false)).toBe(field);
  });

  it("focuses a field typed on the app's own keypad on iOS without a tap: its keys never come from iOS", () => {
    expect(scriptFocus(el(true, "none"), panel, "ios", false)).not.toBe(panel);
  });

  it("leaves a control that takes no text where it is", () => {
    expect(scriptFocus(button, panel, "ios", false)).toBe(button);
  });
});
