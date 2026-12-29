import { describe, expect, it } from "vitest";
import { cssHex, paintedUnder, pressAnswers } from "./PasteButton";

describe("cssHex", () => {
  it("reads a computed colour as #rrggbb, with alpha when not opaque", () => {
    expect(cssHex("rgb(0, 141, 228)")).toBe("#008de4");
    expect(cssHex("rgba(255, 255, 255, 0.5)")).toBe("#ffffff80");
    expect(cssHex("rgb(10 20 30 / 50%)")).toBe("#0a141e80");
  });
  it("leaves a transparent or unknown colour to the system", () => {
    expect(cssHex("rgba(0, 0, 0, 0)")).toBeUndefined();
    expect(cssHex("transparent")).toBeUndefined();
    expect(cssHex("color(display-p3 1 0 0)")).toBeUndefined();
  });
});

describe("cssHex for a color-mix()", () => {
  it("reads WebKit's color(srgb …) as hex", () => {
    expect(cssHex("color(srgb 1 1 1 / 0.18)")).toBe("#ffffff2e");
    expect(cssHex("color(srgb 0 0.5 1)")).toBe("#0080ff");
    expect(cssHex("color(srgb 1 1 1 / 0)")).toBeUndefined();
  });
});

describe("paintedUnder", () => {
  type Node = { parentElement: Node | null; bg: string };
  const chain = (...bgs: string[]) => bgs.reduceRight<Node | null>((parent, bg) => ({ parentElement: parent, bg }), null);
  const read = (n: Node) => n.bg;
  it("takes the field's colour under a see-through button, not the system's blue", () => {
    expect(paintedUnder(chain("rgba(0, 0, 0, 0)", "transparent", "rgb(255, 255, 255)", "rgb(0, 0, 0)"), read)).toBe("#ffffff");
  });
  it("lays a tinted button over what is under it, as one opaque colour", () => {
    expect(paintedUnder(chain("color(srgb 1 1 1 / 0.5)", "rgb(0, 0, 0)"), read)).toBe("#808080");
    expect(paintedUnder(chain("rgba(0, 141, 228, 0.1)", "transparent", "rgb(255, 255, 255)"), read)).toBe("#e6f4fc");
  });
  it("keeps a see-through colour when nothing under it is opaque, and nothing when nothing paints", () => {
    expect(paintedUnder(chain("rgba(255, 255, 255, 0.5)", "transparent"), read)).toBe("#ffffff80");
    expect(paintedUnder(chain("transparent", "rgba(0, 0, 0, 0)"), read)).toBeUndefined();
  });
});

describe("pressAnswers", () => {
  it("takes a press's answer while the button is mounted and nothing newer was pressed", () => {
    const a = pressAnswers();
    const taken: string[] = [];
    a.press()(() => taken.push("first"));
    expect(taken).toEqual(["first"]);
  });

  it("drops an answer that arrives after the button unmounted", () => {
    const a = pressAnswers();
    const answer = a.press();
    a.unmount();
    let taken = false;
    answer(() => (taken = true));
    expect(taken).toBe(false);
  });

  it("drops an older press's answer once a newer press was made, and takes the newer one", () => {
    const a = pressAnswers();
    const older = a.press();
    const newer = a.press();
    const taken: string[] = [];
    older(() => taken.push("older"));
    newer(() => taken.push("newer"));
    expect(taken).toEqual(["newer"]);
  });

  it("takes answers again after a remount", () => {
    const a = pressAnswers();
    a.unmount();
    a.mount();
    let taken = false;
    a.press()(() => (taken = true));
    expect(taken).toBe(true);
  });
});
