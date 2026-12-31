import { describe, expect, it } from "vitest";
import { snapshotText } from "./upgrade-snapshot.ts";

describe("the text of an upgrade fixture's expected.json", () => {
  const addresses = [
    { address: "yA", label: "one, \"two\"\n$& \\u00001", index: 0, path: [1, 2] },
    { address: "yB", label: null, index: 1, path: [] },
  ];
  const expected = {
    version: "v1.0.0",
    calls: [
      { cmd: "addresses", args: { chain: null }, result: addresses },
      { cmd: "balance", args: {}, result: { total: 1, rows: addresses } },
      { cmd: "receive_requests", args: {}, result: [] },
    ],
    pending: { walletId: "ab", calls: [{ cmd: "utxos", args: {}, result: ["x", 2, null, [3]] }] },
  };

  it("reads back as the same JSON", () => {
    expect(JSON.stringify(JSON.parse(snapshotText(expected)))).toBe(JSON.stringify(expected));
  });

  it("has each element of an array answer on its own line", () => {
    const lines = snapshotText(expected).split("\n").map((l) => l.trim().replace(/,$/, ""));
    for (const e of [...addresses, "x", 2, null, [3]]) expect(lines).toContain(JSON.stringify(e));
  });
});
