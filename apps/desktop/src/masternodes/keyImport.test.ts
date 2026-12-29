import { describe, expect, it } from "vitest";
import type { KeyImportLine } from "../api/generated/types";
import { importSummary, keyLines } from "./keyImport";
import { blankLined } from "./keyPaste";

const A = "a1".repeat(32);
const B = "b2".repeat(32);
const row = (line: number, proTxHash: string | null, result: KeyImportLine["result"], roles: KeyImportLine["roles"] = [], tracked = false): KeyImportLine => ({ line, proTxHash, result, roles, tracked });

describe("an import's summary", () => {
  it("counts masternodes, not keys, and offers a withdrawal only for an owner or payout key", () => {
    const summary = importSummary([row(1, A, "added", ["owner"], true), row(2, A, "added", ["payout"]), row(3, B, "added", ["voting"], true), row(4, B, "already_added", ["owner"])]);
    expect(summary).toMatchObject({ added: 2, already: 1, problems: [], canWithdraw: true, first: A });
    expect(importSummary([row(1, B, "added", ["voting"], true)]).canWithdraw).toBe(false);
    expect(importSummary([row(1, B, "already_added", ["owner"])])).toMatchObject({ added: 0, already: 1, canWithdraw: false, first: null });
  });

  it("names each line that was not imported by its number, never by its text", () => {
    const { problems } = importSummary([
      row(2, null, "invalid"),
      row(3, null, "not_found"),
      row(4, null, "unknown_masternode"),
      row(5, A, "no_role"),
      row(6, A, "unavailable"),
      row(7, A, "key_exists", ["payout"]),
      row(8, A, "failed"),
    ]);
    expect(problems).toEqual([
      "Line 2: not a private key for this network.",
      "Line 3: no masternode found for this key. Add its ProTx hash after the key.",
      "Line 4: no masternode found with this ProTx hash. For a masternode that left the masternode list, write the line as WIF key:ProTx hash and tick “Include masternodes that left the masternode list”.",
      "Line 5: not an active owner, voting or payout key of this masternode.",
      "Line 6: couldn't check this key yet. Try again once the wallet has synced and Platform answers.",
      "Line 7: another key is already added for this masternode. Remove it first.",
      "Line 8: the key couldn't be saved. Try again.",
    ]);
  });
});

describe("the keys in a pasted text", () => {
  it("counts lines that are neither empty nor a comment", () => {
    expect(keyLines("")).toBe(0);
    expect(keyLines("# a\n\n  \n")).toBe(0);
    expect(keyLines("k1\r\n# c\r\n  k2:hash  \n\nk3")).toBe(3);
  });
});

describe("a pasted list", () => {
  it("is put in by the app only where it has blank lines, with plain line ends", () => {
    for (const text of ["", "k1", "k1\nk2", "k1\r\nk2\r\n", "k1\n \nk2"]) expect(blankLined(text), JSON.stringify(text)).toBeNull();
    expect(blankLined("k1\r\n\r\nk2\r\n")).toBe("k1\n\nk2\n");
    expect(blankLined("\rk1")).toBe("\nk1");
    expect(blankLined("k1\n\n")).toBe("k1\n\n");
  });
});
