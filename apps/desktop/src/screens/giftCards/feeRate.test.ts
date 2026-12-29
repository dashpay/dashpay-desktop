// The page sizes a move from Shielded before the engine can estimate the payment it is for, so it holds the engine's
// fee rate itself. A rate changed on one side alone would move too little, and the payment would stop after the move.

import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import * as fixture from "../../fixture/send";
import { ROUTE_STEP2_FEE } from "../../fixture/sendRoute";
import { FEE_PER_BYTE, FEE_ROOM, feeBeyondRoom, MAX_INPUTS, SMALL_CHANGE } from "./funding";

const rust = (file: string, name: string): number => {
  const source = readFileSync(fileURLToPath(new URL(`../../../../../rust/crates/${file}`, import.meta.url)), "utf8");
  const found = [...source.matchAll(new RegExp(`^(?:pub(?:\\([a-z]+\\))? )?const ${name}: (?:u64|usize) = ([\\d_]+);`, "gm"))];
  expect(found, `${name} in ${file}`).toHaveLength(1);
  return Number(found[0][1].replaceAll("_", ""));
};

describe("the network fee the page counts with", () => {
  const rate = rust("dw-engine/src/send/mod.rs", "RECOMMENDED_FEE_PER_KB");
  const smallChange = rust("dw-engine/src/send/mod.rs", "SMALL_CHANGE");

  it("is the engine's", () => {
    expect(FEE_PER_BYTE * 1_000).toBe(rate);
    expect(SMALL_CHANGE).toBe(smallChange);
    expect(rust("dw-app/src/api/gift_cards/mod.rs", "SHIELDED_FEE_ROOM")).toBe(FEE_ROOM);
  });

  it("is counted for no more coins than the engine spends", () => {
    expect(MAX_INPUTS).toBe(rust("dw-engine/src/send/plan.rs", "MAX_INPUTS"));
  });

  it("is the test backend's too", () => {
    expect(fixture.RECOMMENDED_FEE_PER_KB).toBe(rate);
    expect(fixture.SMALL_CHANGE).toBe(smallChange);
    expect(ROUTE_STEP2_FEE).toBe((rate * rust("dw-engine/src/send/route.rs", "ROUTE_STEP2_FEE_BYTES")) / 1_000);
  });

  it("leaves room for a payment of a few coins, and no change of it comes back", () => {
    expect(feeBeyondRoom(1)).toBe(0);
    expect(FEE_ROOM).toBeGreaterThanOrEqual((2 * (148 + 34) + 110) * FEE_PER_BYTE);
    expect(FEE_ROOM).toBeLessThanOrEqual(SMALL_CHANGE);
  });
});
