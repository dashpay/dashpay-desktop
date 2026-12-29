// A closed phone sheet's place (sheetMorph.ts) without a DOM: only a sheet that opens in it as it closes takes
// it, once; a lock, leaving the app, any other sheet opening, or a moment's wait drops it.

import { afterEach, describe, expect, it, vi } from "vitest";
import { appBack, appLeft, giveWay } from "./sheetExit";
import { leavePlace, PLACE_MS, takePlace } from "./sheetMorph";

const panel = (top: number, isConnected = true) => ({ isConnected, getBoundingClientRect: () => ({ top }) }) as unknown as HTMLElement;

afterEach(() => {
  vi.useRealTimers();
  takePlace([]);
  appBack();
});

describe("a closed sheet's place", () => {
  it("goes to a sheet that takes the place of that one, once", () => {
    leavePlace("pay-confirm", panel(186));
    expect(takePlace(["pay-confirm", "pay-sending"])).toBe(186);
    expect(takePlace(["pay-confirm", "pay-sending"])).toBeNull();
  });

  it("goes to no sheet that takes another's place, and no later sheet inherits it", () => {
    leavePlace("pay-confirm", panel(186));
    expect(takePlace("pay-sending")).toBeNull();
    expect(takePlace("pay-confirm")).toBeNull();
  });

  it("is the last sheet's to close", () => {
    leavePlace("pay-confirm", panel(186));
    leavePlace("contact-offer", panel(300));
    expect(takePlace("pay-confirm")).toBeNull();
  });

  it("is not kept for a sheet already out of the document", () => {
    leavePlace("pay-confirm", panel(186, false));
    expect(takePlace("pay-confirm")).toBeNull();
  });

  it("is dropped after a moment", () => {
    vi.useFakeTimers();
    leavePlace("pay-confirm", panel(186));
    vi.advanceTimersByTime(PLACE_MS);
    expect(takePlace("pay-confirm")).toBeNull();
  });

  it("is dropped by a lock or another sheet opening (giveWay)", () => {
    leavePlace("pay-confirm", panel(186));
    giveWay();
    expect(takePlace("pay-confirm")).toBeNull();
  });

  it("is dropped when the app is left", () => {
    leavePlace("pay-confirm", panel(186));
    appLeft();
    expect(takePlace("pay-confirm")).toBeNull();
  });
});
