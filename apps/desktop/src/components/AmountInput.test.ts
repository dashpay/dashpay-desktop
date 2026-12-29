import { describe, expect, it } from "vitest";
import { AMOUNT_FIT_FLOOR, AMOUNT_SCALE_PASSES, digitWidths, fittedPx, fittedSize, keyed, onRoom, overflowOf, scalable, scaleDown, stepDown } from "./AmountInput";

describe("the amount keypad", () => {
  it("types digits and one decimal point", () => {
    expect(keyed("", "5", false)).toBe("5");
    expect(keyed("12", "3", false)).toBe("123");
    expect(keyed("", ".", false)).toBe("0.");
    expect(keyed("1.", ".", false)).toBe("1.");
    expect(keyed("1.2", ".", false)).toBe("1.2");
  });

  it("drops a lone leading zero", () => {
    expect(keyed("0", "5", false)).toBe("5");
    expect(keyed("0.", "5", false)).toBe("0.5");
  });

  it("deletes the last character, or a whole selection", () => {
    expect(keyed("1.25", "delete", false)).toBe("1.2");
    expect(keyed("", "delete", false)).toBe("");
    expect(keyed("1.25", "delete", true)).toBe("");
  });

  it("replaces a whole selection with the key", () => {
    expect(keyed("1.25", "7", true)).toBe("7");
    expect(keyed("1.25", ".", true)).toBe("0.");
  });
});

describe("an amount that runs past its room after the unit", () => {
  const fits = { scrollWidth: 80, clientWidth: 100 };
  const over = { scrollWidth: 120, clientWidth: 100 };
  it("takes the next size, and the one after, never past the smallest", () => {
    expect(stepDown("l", over, fits)).toBe("s");
    expect(stepDown("s", over, fits)).toBe("xs");
    expect(stepDown("xs", over, over)).toBeNull();
    expect(stepDown("l", fits, fits)).toBeNull();
  });

  it("takes a step for a cut placeholder, which only the sizer's copy reports", () => {
    expect(stepDown("s", fits, { scrollWidth: 101, clientWidth: 100 })).toBe("xs");
    expect(stepDown("s", fits, { scrollWidth: 100.5, clientWidth: 100 })).toBeNull();
  });

  it("keeps a step for its own text and unit only: a new text or unit starts from its count's size", () => {
    const fit = { text: "3019698287", unit: "tduffs", size: "xs", room: 200, over: 8 } as const;
    expect(fittedSize("s", fit, "3019698287", "tduffs", 200)).toBe("xs");
    expect(fittedSize("s", fit, "301969828", "tduffs", 200)).toBe("s");
    expect(fittedSize("s", fit, "3019698287", "mtDASH", 200)).toBe("s");
    expect(fittedSize("xs", { ...fit, size: "s" }, "3019698287", "tduffs", 200)).toBe("xs");
    expect(fittedSize("l", null, "12", null, 200)).toBe("l");
  });

  it("keeps a step while its box is narrower than it was by the text's overflow; past that, the count's size again", () => {
    const fit = { text: "123456", unit: null, size: "s", room: 208, over: 7.75 } as const;
    // Narrower, the same, or wider by less than the overflow: the step holds (no flapping at the edge).
    for (const room of [180, 208, 215.5]) expect(fittedSize("l", fit, "123456", null, room), `${room}`).toBe("s");
    // Wider by the overflow or more: the text fits at its count's size again.
    for (const room of [215.75, 216]) expect(fittedSize("l", fit, "123456", null, room), `${room}`).toBe("l");
  });

  it("measures the overflow from the field's text or the sizer's copy, whichever runs further", () => {
    expect(overflowOf({ scrollWidth: 182, clientWidth: 182 }, { scrollWidth: 182, clientWidth: 174 })).toBe(8);
    expect(overflowOf({ scrollWidth: 120, clientWidth: 100 }, { scrollWidth: 100, clientWidth: 100 })).toBe(20);
  });

  it("ignores input caret overflow while the shrink-wrapped sizer still has room in its track", () => {
    const [fieldW, sizerW] = digitWidths({ scrollWidth: 171, clientWidth: 169 }, { scrollWidth: 169, clientWidth: 169 }, 226.4);
    expect(stepDown("s", fieldW, sizerW)).toBeNull();
    expect(scaleDown(22, fieldW, sizerW)).toBeNull();

    const [clampedField, clampedSizer] = digitWidths({ scrollWidth: 230, clientWidth: 226 }, { scrollWidth: 230, clientWidth: 226 }, 226.4);
    expect(stepDown("s", clampedField, clampedSizer)).toBe("xs");
    expect(scaleDown(22, clampedField, clampedSizer)).toBeLessThan(22);
  });
});

describe("an amount that runs past its room at the smallest size", () => {
  it("scales its digits' type to the room, to a quarter px, always smaller", () => {
    expect(scaleDown(19, { scrollWidth: 191, clientWidth: 167 }, { scrollWidth: 191, clientWidth: 167 })).toBe(16.5);
    expect(scaleDown(19, { scrollWidth: 168, clientWidth: 167 }, { scrollWidth: 168, clientWidth: 167 })).toBe(18.75);
  });

  it("goes no lower than the floor, and leaves a text that fits alone", () => {
    expect(scaleDown(19, { scrollWidth: 400, clientWidth: 100 }, { scrollWidth: 400, clientWidth: 100 })).toBe(AMOUNT_FIT_FLOOR);
    expect(scaleDown(AMOUNT_FIT_FLOOR, { scrollWidth: 400, clientWidth: 100 }, { scrollWidth: 400, clientWidth: 100 })).toBeNull();
    expect(scaleDown(19, { scrollWidth: 100, clientWidth: 100 }, { scrollWidth: 100, clientWidth: 100 })).toBeNull();
  });

  it("after its passes goes to the floor at once, never stopping midway", () => {
    expect(scaleDown(18.75, { scrollWidth: 168, clientWidth: 167 }, { scrollWidth: 168, clientWidth: 167 }, AMOUNT_SCALE_PASSES)).toBe(AMOUNT_FIT_FLOOR);
    expect(scaleDown(18.75, { scrollWidth: 168, clientWidth: 167 }, { scrollWidth: 168, clientWidth: 167 }, AMOUNT_SCALE_PASSES - 1)).toBe(18.5);
  });

  it("keeps the scaled type for its own text and unit, in its box only", () => {
    const fit = { text: "2099999999999999", unit: "tduffs", size: "xs", px: 16.5, room: 208, over: 24 } as const;
    expect(fittedPx(fit, "2099999999999999", "tduffs", 208)).toBe(16.5);
    expect(fittedPx(fit, "209999999999999", "tduffs", 208)).toBeNull();
    expect(fittedPx(fit, "2099999999999999", "mtDASH", 208)).toBeNull();
    expect(fittedPx(fit, "2099999999999999", "tduffs", 232)).toBeNull();
    expect(fittedPx(null, "1", null, 208)).toBeNull();
  });
});

describe("which texts scale past the smallest size", () => {
  it("every valid amount (16 digits), whatever its locale's separators; never a text with more digits", () => {
    for (const text of ["20999999.99999999", "20999999999.99999", "20999999999999.99", "2099999999999999", "20 999 999 999.99999", "20.999.999.999,99999", "20,999,999.99999999", "20'999'999.99999999"])
      expect(scalable(text), text).toBe(true);
    expect(scalable("123456789012345678901234")).toBe(false);
    expect(scalable("209999999.99999999")).toBe(false);
  });
});

describe("the amount's box changing size", () => {
  it("re-fits on a new width only: the first notification and a change of height draw nothing", () => {
    let width = 240;
    const last = { current: 240 };
    const applied: number[] = [];
    const notify = onRoom(() => width, last, (w) => applied.push(w));
    notify();
    expect(applied, "the first notification, the width the field was fitted in").toEqual([]);
    width = 228.25;
    notify();
    notify();
    expect(applied, "a narrower box, once").toEqual([228.25]);
    width = 240;
    notify();
    expect(applied, "the box grown back").toEqual([228.25, 240]);
    expect(last.current).toBe(240);
  });
});
