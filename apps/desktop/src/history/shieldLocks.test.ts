import { describe, expect, it } from "vitest";
import type { TxRow } from "../api/generated/types";
import { shieldLockSet, unlinkedAdds } from "./shieldLocks";

const lock = { txid: "l1" } as TxRow;
const named = (rows: TxRow[]) => rows.map((row) => ({ ...row, purpose: { kind: "shield" } }) as TxRow);
const read = (nextCursor: string | null) => ({ data: { rows: [lock], nextCursor, totalMatching: null }, isError: false });

describe("the wallet's Shield locks", () => {
  it("are read only while a confirmed Shielded add names no lock", () => {
    expect(unlinkedAdds(undefined)).toBe(false);
    expect(unlinkedAdds([{ kind: "shieldFromCore", status: "confirmed", coreTxid: "l1" }] as never)).toBe(false);
    expect(unlinkedAdds([{ kind: "shieldFromCore", status: "confirmed", coreTxid: null }] as never)).toBe(true);
  });

  it("let an unlinked add pair only once the read answered with every lock", () => {
    expect(shieldLockSet(false, { isError: false }, named)).toEqual({ locks: [], pairUnlinked: true, pending: false });
    expect(shieldLockSet(true, { isError: false }, named)).toEqual({ locks: [], pairUnlinked: false, pending: true });
    expect(shieldLockSet(true, { isError: true }, named)).toEqual({ locks: [], pairUnlinked: false, pending: false });
    expect(shieldLockSet(true, read("next"), named)).toEqual({ locks: [], pairUnlinked: false, pending: false });
    expect(shieldLockSet(true, read(null), named)).toEqual({ locks: [{ txid: "l1", purpose: { kind: "shield" } }], pairUnlinked: true, pending: false });
    // A later read that fails keeps the set the last one gave.
    expect(shieldLockSet(true, { ...read(null), isError: true }, named)).toEqual({ locks: [{ txid: "l1", purpose: { kind: "shield" } }], pairUnlinked: true, pending: false });
  });
});
