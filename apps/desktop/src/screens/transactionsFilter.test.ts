import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";
import { buildRows } from "../fixture/wallet";

const SOURCE = readFileSync(resolve(import.meta.dirname, "./Transactions.tsx"), "utf8");

describe("Activity Sent filter", () => {
  it("includes self-sends (internalTransfer) under the Sent category", () => {
    const match = SOURCE.match(/\{\s*id:\s*"sent",[\s\S]*?categories:\s*\[([^\]]*)\]\s*\}/);
    expect(match).not.toBeNull();
    const categories = [...match![1].matchAll(/"([^"]+)"/g)].map((m) => m[1]);
    expect(categories).toEqual(expect.arrayContaining(["sent", "internalTransfer"]));

    const rows = buildRows("default", true);
    const selfSends = rows.filter((r) => r.txType === "sendToSelf");
    expect(selfSends.length).toBeGreaterThan(0);
    expect(selfSends.every((r) => categories.includes(r.category))).toBe(true);
  });
});
