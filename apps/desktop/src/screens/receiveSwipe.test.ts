import { describe, expect, it } from "vitest";
import { FLICK_MIN_PX, FLICK_VELOCITY, SWIPE_FRACTION, swiped, swipeOffset, swipeOpacity, swipeTarget } from "./receiveSwipe";

describe("Receive horizontal swipe", () => {
  const all = ["dash", "shielded", "platform"] as const;

  it("picks the next enabled address type in LTR and flips direction in RTL", () => {
    expect(swipeTarget(all, "dash", -40, false)).toBe("shielded");
    expect(swipeTarget(all, "shielded", -40, false)).toBe("platform");
    expect(swipeTarget(all, "platform", -40, false)).toBeNull();
    expect(swipeTarget(all, "platform", 40, false)).toBe("shielded");
    expect(swipeTarget(all, "shielded", 40, false)).toBe("dash");
    expect(swipeTarget(all, "dash", 40, false)).toBeNull();

    expect(swipeTarget(all, "dash", 40, true)).toBe("shielded");
    expect(swipeTarget(all, "shielded", 40, true)).toBe("platform");
    expect(swipeTarget(all, "platform", 40, true)).toBeNull();
    expect(swipeTarget(all, "platform", -40, true)).toBe("shielded");
    expect(swipeTarget(all, "dash", -40, true)).toBeNull();
    expect(swipeTarget(all, "dash", 0, false)).toBeNull();
  });

  it("skips disabled kinds by moving only among enabled kinds", () => {
    const partial = ["dash", "platform"] as const;
    expect(swipeTarget(partial, "dash", -50, false)).toBe("platform");
    expect(swipeTarget(partial, "platform", 50, false)).toBe("dash");
    expect(swipeTarget(["dash"], "dash", -50, false)).toBeNull();
  });

  it("tracks the finger 1:1 toward an available kind and resists at an edge", () => {
    expect(swipeOffset(-120, true)).toBe(-120);
    expect(swipeOffset(80, true)).toBe(80);
    expect(swipeOffset(0, false)).toBe(0);
    expect(swipeOffset(100, false)).toBeGreaterThan(0);
    expect(swipeOffset(100, false)).toBeLessThan(40);
    expect(swipeOffset(-100, false)).toBeLessThan(0);
    expect(swipeOffset(-100, false)).toBeGreaterThan(-40);
  });

  it("commits past the fraction threshold or on a directional flick, and cancels on reverse flick", () => {
    const width = 360;
    expect(swiped(-(width * SWIPE_FRACTION + 1), 0, width)).toBe(true);
    expect(swiped(width * SWIPE_FRACTION + 1, 0, width)).toBe(true);
    expect(swiped(-40, 0, width)).toBe(false);
    expect(swiped(-(FLICK_MIN_PX + 10), -(FLICK_VELOCITY + 0.1), width)).toBe(true);
    expect(swiped(FLICK_MIN_PX + 10, FLICK_VELOCITY + 0.1, width)).toBe(true);
    expect(swiped(-(FLICK_MIN_PX - 4), -2, width)).toBe(false);
    expect(swiped(-120, FLICK_VELOCITY + 0.2, width)).toBe(false);
    expect(swiped(120, -(FLICK_VELOCITY + 0.2), width)).toBe(false);
    expect(swiped(0, -1, width)).toBe(false);
  });

  it("dims slightly when dragging toward a neighbor and stays opaque at an edge", () => {
    expect(swipeOpacity(0, 360, true)).toBe(1);
    expect(swipeOpacity(-120, 360, false)).toBe(1);
    expect(swipeOpacity(-120, 360, true)).toBeLessThan(1);
    expect(swipeOpacity(-120, 360, true)).toBeGreaterThanOrEqual(0.65);
    expect(swipeOpacity(-1000, 360, true)).toBe(0.65);
  });
});
