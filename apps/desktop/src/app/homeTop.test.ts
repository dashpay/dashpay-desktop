import { describe, expect, it } from "vitest";
import { homeTopNow, ownTop, setHomeMini, setHomeTotal } from "./homeTop";

describe("the bar's total belongs to the wallet whose Home wrote it", () => {
  it("shows nothing of another wallet's total until that wallet's Home writes its own", () => {
    setHomeTotal("30.39", "tDASH", "wallet-a");
    setHomeMini(true);
    expect(ownTop(homeTopNow(), "wallet-a")).toMatchObject({ text: "30.39", mini: true });
    // The first render after a switch to wallet-b, before its Home has written anything.
    expect(ownTop(homeTopNow(), "wallet-b")).toEqual({ text: "", unit: "", wallet: "", mini: false });
    setHomeTotal("12.00", "tDASH", "wallet-b");
    expect(ownTop(homeTopNow(), "wallet-b")).toMatchObject({ text: "12.00", mini: true });
    expect(ownTop(homeTopNow(), "wallet-a").text).toBe("");
    setHomeTotal("", "", "wallet-b");
    setHomeMini(false);
  });
});
