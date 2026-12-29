import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { needsItsKeys } from "./needsItsKeys";
import { forgetKeepFileRead, keepFileWasRead, noteKeepFileRead, resetKeepFileCache } from "./keepFile";
import { forgetWalletLocalState } from "./walletLocalState";

const A = "a1".repeat(32);
const B = "b2".repeat(32);
const KEY = "dashwallet.keep-file-read";
const times = () => JSON.parse(localStorage.getItem(KEY) ?? "{}") as Record<string, number>;
const stored = () => Object.keys(times());
const wasRead = (createdAt: number | null) => keepFileWasRead(times(), { walletId: A, createdAt });

beforeEach(() => {
  const data = new Map<string, string>();
  vi.stubGlobal("localStorage", {
    get length() {
      return data.size;
    },
    key: (i: number) => [...data.keys()][i] ?? null,
    getItem: (k: string) => data.get(k) ?? null,
    setItem: (k: string, v: string) => void data.set(k, v),
    removeItem: (k: string) => void data.delete(k),
  });
  resetKeepFileCache();
});
afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

describe("the wallets whose keep-the-file line was read", () => {
  it("are kept across a restart until the wallet goes", () => {
    noteKeepFileRead([A, B]);
    noteKeepFileRead([A]);
    expect(stored()).toEqual([A, B]);
    resetKeepFileCache();
    forgetKeepFileRead(A);
    expect(stored()).toEqual([B]);
    forgetWalletLocalState(B);
    expect(localStorage.getItem(KEY)).toBeNull();
  });

  it("count no more for a wallet added again since, though nothing noticed that the first one went", () => {
    vi.useFakeTimers({ now: 1_000_900 });
    expect(wasRead(null)).toBe(false);
    noteKeepFileRead([A]);
    expect([null, 900, 1000].map(wasRead)).toEqual([true, true, true]);
    expect(wasRead(1001)).toBe(false);
    // Closed while the clock says a time before the wallet was added.
    noteKeepFileRead([A], 1001);
    expect(wasRead(1001)).toBe(true);
  });

  it("a damaged entry reads as none", () => {
    localStorage.setItem(KEY, "{");
    noteKeepFileRead([A]);
    expect(stored()).toEqual([A]);
  });

  it("only a wallet its phrase does not bring back whole needs its file", () => {
    const wallet = { watchOnly: false, hasMnemonic: true, legacyIssued: false };
    expect(needsItsKeys(wallet)).toBe(false);
    expect(needsItsKeys({ ...wallet, hasMnemonic: false })).toBe(true);
    expect(needsItsKeys({ ...wallet, legacyIssued: true })).toBe(true);
    expect(needsItsKeys({ watchOnly: true, hasMnemonic: false, legacyIssued: false })).toBe(false);
  });
});
