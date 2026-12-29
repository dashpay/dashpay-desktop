import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { PhraseBackup, WalletSummary } from "../api/generated/types";
import { forgetPhraseBackup, migratePhraseBackups, phraseBackupRowShown, phraseNotBackedUp, putOffPhraseBackupRow, resetPhraseBackupCache, unwrittenPhrase } from "./phraseBackup";
import { forgetWalletLocalState } from "./walletLocalState";

const A = "a1".repeat(32);
const B = "b2".repeat(32);
const NOW = 1_800_000_000_000;
const DAY = 86_400_000;
const ROW_KEY = "dashwallet.phrase-backup-row";

function memoryStorage(): Storage {
  const data = new Map<string, string>();
  return {
    get length() {
      return data.size;
    },
    key: (i) => [...data.keys()][i] ?? null,
    getItem: (k) => data.get(k) ?? null,
    setItem: (k, v) => void data.set(k, String(v)),
    removeItem: (k) => void data.delete(k),
    clear: () => data.clear(),
  };
}

const wallet = (walletId: string, extra: Partial<WalletSummary> = {}) =>
  ({ walletId, watchOnly: false, hasMnemonic: true, ...extra }) as Pick<WalletSummary, "walletId" | "watchOnly" | "hasMnemonic">;
const facts = (entries: [string, PhraseBackup][]) => new Map(entries);

function rowFor(walletId: string) {
  resetPhraseBackupCache();
  return (JSON.parse(localStorage.getItem(ROW_KEY) ?? "{}") as Record<string, { snoozedUntil?: number; dismissedEmpty?: boolean }>)[walletId];
}

describe("a wallet's phrase not yet backed up (dw-app's record)", () => {
  it("still to be written down: the window's wallet first, never one without a phrase", () => {
    const summaries = [wallet(A, { hasMnemonic: false }), wallet(B)] as WalletSummary[];
    const both = facts([[A, "pending"], [B, "pending"]]);
    // A holds only imported keys: it reads as pending for good, and there is nothing to show of it.
    expect(unwrittenPhrase(both, summaries, A)).toBe(B);
    expect(unwrittenPhrase(both, [wallet(A), wallet(B)] as WalletSummary[], B)).toBe(B);
    expect(unwrittenPhrase(both, [wallet(A), wallet(B)] as WalletSummary[], null)).toBe(A);
    expect(unwrittenPhrase(facts([[A, "pending"], [B, "verified"]]), summaries, A)).toBeNull();
    expect(unwrittenPhrase(undefined, summaries, B)).toBeNull();
  });

  it("is only a pending wallet that holds its phrase", () => {
    const record = facts([[A, "pending"], [B, "verified"]]);
    expect(phraseNotBackedUp(record, wallet(A))).toBe(true);
    expect(phraseNotBackedUp(record, wallet(B))).toBe(false);
    expect(phraseNotBackedUp(record, wallet(A, { watchOnly: true }))).toBe(false);
    expect(phraseNotBackedUp(record, wallet(A, { hasMnemonic: false }))).toBe(false);
    expect(phraseNotBackedUp(record, undefined)).toBe(false);
    expect(phraseNotBackedUp(undefined, wallet(A))).toBe(false);
    expect(phraseNotBackedUp(facts([]), wallet(A))).toBe(false);
  });
});

describe("Home's backup row", () => {
  beforeEach(() => {
    vi.stubGlobal("localStorage", memoryStorage());
    resetPhraseBackupCache();
  });
  afterEach(() => {
    vi.unstubAllGlobals();
    resetPhraseBackupCache();
  });

  it("on a wallet with funds is only put off: it returns a day later, across a restart", () => {
    putOffPhraseBackupRow(A, true, NOW);
    const row = rowFor(A);
    expect(phraseBackupRowShown(row, true, NOW)).toBe(false);
    expect(phraseBackupRowShown(row, true, NOW + DAY - 1)).toBe(false);
    expect(phraseBackupRowShown(row, true, NOW + DAY)).toBe(true);
  });

  it("on an empty wallet is dismissed until the wallet holds funds", () => {
    putOffPhraseBackupRow(A, false, NOW);
    const row = rowFor(A);
    expect(phraseBackupRowShown(row, false, NOW + 365 * DAY)).toBe(false);
    expect(phraseBackupRowShown(row, true, NOW)).toBe(true);
  });

  it("shows when never put away", () => {
    expect(phraseBackupRowShown(undefined, true, NOW)).toBe(true);
    expect(phraseBackupRowShown(undefined, false, NOW)).toBe(true);
  });

  it("goes with the wallet when it is removed, with the earlier renderer's flag", () => {
    localStorage.setItem("dashwallet.phrase-not-backed-up", JSON.stringify([A, B]));
    putOffPhraseBackupRow(A, true, NOW);
    putOffPhraseBackupRow(B, true, NOW);
    forgetWalletLocalState(A);
    expect(rowFor(A)).toBeUndefined();
    expect(rowFor(B)).toBeDefined();
    expect(JSON.parse(localStorage.getItem("dashwallet.phrase-not-backed-up")!)).toEqual([B]);
    forgetPhraseBackup(B);
    expect(localStorage.length).toBe(0);
  });

  it("a store that refuses writes still puts the row off for this run", () => {
    vi.stubGlobal("localStorage", { ...memoryStorage(), getItem: () => null, setItem: () => { throw new Error("quota"); } });
    resetPhraseBackupCache();
    putOffPhraseBackupRow(A, true, NOW);
    expect(phraseBackupRowShown({ snoozedUntil: NOW + DAY }, true, NOW)).toBe(false);
  });

  it("a damaged entry reads as none, never as a crash", () => {
    localStorage.setItem(ROW_KEY, "{not json");
    expect(() => putOffPhraseBackupRow(B, false, NOW)).not.toThrow();
    putOffPhraseBackupRow(A, true, NOW);
    expect(rowFor(A)).toEqual({ snoozedUntil: NOW + DAY });
    expect(rowFor(B)).toEqual({ dismissedEmpty: true });
  });
});

describe("the earlier renderer's Later list", () => {
  beforeEach(() => {
    vi.stubGlobal("localStorage", memoryStorage());
    resetPhraseBackupCache();
  });
  afterEach(() => {
    vi.unstubAllGlobals();
    resetPhraseBackupCache();
  });
  const summaries = (...ids: string[]) => ids.map((id) => wallet(id) as WalletSummary);

  it("goes to dw-app once per run, only while a wallet with its phrase has no record, and stays for the other network", async () => {
    localStorage.setItem("dashwallet.phrase-not-backed-up", JSON.stringify([B]));
    const adoptPhraseBackups = vi.fn(async () => []);
    // Every wallet has its record: nothing to hand over.
    expect(migratePhraseBackups({ adoptPhraseBackups }, facts([[A, "verified"]]), summaries(A))).toBeNull();
    // Not read yet: nothing either.
    expect(migratePhraseBackups({ adoptPhraseBackups }, undefined, summaries(A, B))).toBeNull();
    const run = migratePhraseBackups({ adoptPhraseBackups }, facts([[A, "verified"]]), summaries(A, B));
    expect(run).not.toBeNull();
    await run;
    expect(adoptPhraseBackups).toHaveBeenCalledWith([B]);
    // Once per run; the list is kept for a network that has not taken it.
    expect(migratePhraseBackups({ adoptPhraseBackups }, facts([[A, "verified"]]), summaries(A, B))).toBeNull();
    expect(adoptPhraseBackups).toHaveBeenCalledTimes(1);
    expect(JSON.parse(localStorage.getItem("dashwallet.phrase-not-backed-up")!)).toEqual([B]);
  });

  it("a watch-only wallet asks nothing, and a refused call is tried again next run", async () => {
    const adoptPhraseBackups = vi.fn(async () => {
      throw new Error("refused");
    });
    expect(migratePhraseBackups({ adoptPhraseBackups }, facts([]), [wallet(A, { watchOnly: true }) as WalletSummary])).toBeNull();
    await migratePhraseBackups({ adoptPhraseBackups }, facts([]), summaries(A));
    expect(adoptPhraseBackups).toHaveBeenCalledWith([]);
    resetPhraseBackupCache();
    await migratePhraseBackups({ adoptPhraseBackups }, facts([]), summaries(A));
    expect(adoptPhraseBackups).toHaveBeenCalledTimes(2);
  });
});
