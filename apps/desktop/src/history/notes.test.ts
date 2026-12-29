import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { TxNoteImport, TxNoteImportOutcome } from "../api/generated/types";
import { clearWalletTxNotes, importLegacyNotes, legacyNote, legacyNotes, MAX_NOTE_CHARS } from "./notes";

const A = "a".repeat(64);
const B = "b".repeat(64);
const TX1 = "1".repeat(64);
const TX2 = "2".repeat(64);
const TX3 = "3".repeat(64);
const key = (wallet: string, txid: string) => `dashpay.tx-note.${wallet}.${txid}`;

/** The wallet's store as dw-appdb keeps it: a note goes in only where there is none. */
function walletStore(initial: Record<string, Record<string, string>> = {}) {
  const notes = new Map<string, Map<string, string>>(Object.entries(initial).map(([w, n]) => [w, new Map(Object.entries(n))]));
  const calls: TxNoteImport[][] = [];
  const importTxNotes = vi.fn(async (walletId: string, batch: TxNoteImport[]): Promise<TxNoteImportOutcome[]> => {
    calls.push(batch);
    const held = notes.get(walletId) ?? new Map<string, string>();
    notes.set(walletId, held);
    return batch.map(({ txid, note }) => {
      const now = held.get(txid);
      if (now === undefined) {
        held.set(txid, note);
        return "imported";
      }
      return now === note ? "same" : "kept";
    });
  });
  return { notes, calls, backend: { importTxNotes } };
}

const everyTx = async () => true;

describe("moving web-view notes into the wallet", () => {
  const store = new Map<string, string>();
  beforeEach(() => {
    store.clear();
    vi.stubGlobal("localStorage", {
      get length() {
        return store.size;
      },
      key: (i: number) => [...store.keys()][i] ?? null,
      getItem: (k: string) => store.get(k) ?? null,
      setItem: (k: string, v: string) => void store.set(k, v),
      removeItem: (k: string) => void store.delete(k),
    });
  });
  afterEach(() => vi.unstubAllGlobals());

  it("does nothing and asks the wallet nothing when the web view holds no notes", async () => {
    const w = walletStore();
    expect(await importLegacyNotes(w.backend, A, everyTx)).toEqual({ moved: 0, kept: 0, deferred: 0, refused: 0 });
    expect(w.backend.importTxNotes).not.toHaveBeenCalled();
  });

  it("moves every note, removes each key only once the wallet holds it, and a second run changes nothing", async () => {
    store.set(key(A, TX1), "Lunch");
    store.set(key(A, TX2), "Rent");
    const w = walletStore();
    expect(await importLegacyNotes(w.backend, A, everyTx)).toEqual({ moved: 2, kept: 0, deferred: 0, refused: 0 });
    expect(Object.fromEntries(w.notes.get(A)!)).toEqual({ [TX1]: "Lunch", [TX2]: "Rent" });
    expect(legacyNotes(A)).toEqual([]);
    expect(await importLegacyNotes(w.backend, A, everyTx)).toEqual({ moved: 0, kept: 0, deferred: 0, refused: 0 });
    expect(w.calls).toHaveLength(1);
  });

  it("finishes a partial move: notes already in the wallet count as moved and lose their web-view copy", async () => {
    store.set(key(A, TX1), "Lunch");
    store.set(key(A, TX2), "Rent");
    const w = walletStore({ [A]: { [TX1]: "Lunch" } });
    expect(await importLegacyNotes(w.backend, A, everyTx)).toEqual({ moved: 2, kept: 0, deferred: 0, refused: 0 });
    expect(Object.fromEntries(w.notes.get(A)!)).toEqual({ [TX1]: "Lunch", [TX2]: "Rent" });
    expect(store.size).toBe(0);
  });

  it("keeps both when the wallet already holds a different, newer note for the transaction", async () => {
    store.set(key(A, TX1), "Old web-view note");
    const w = walletStore({ [A]: { [TX1]: "Written in the app since" } });
    expect(await importLegacyNotes(w.backend, A, everyTx)).toEqual({ moved: 0, kept: 1, deferred: 0, refused: 0 });
    expect(w.notes.get(A)!.get(TX1)).toBe("Written in the app since");
    expect(legacyNote(A, TX1)).toBe("Old web-view note");
    expect(await importLegacyNotes(w.backend, A, everyTx)).toEqual({ moved: 0, kept: 1, deferred: 0, refused: 0 });
    expect(w.notes.get(A)!.get(TX1)).toBe("Written in the app since");
  });

  it("leaves a corrupted entry where it is and moves the rest", async () => {
    store.set(key(A, "not-a-txid"), "Mystery");
    store.set(key(A, TX1.toUpperCase().replace(/1/g, "A")), "Upper case id");
    store.set(key(A, TX2), "x".repeat(MAX_NOTE_CHARS + 1));
    store.set(key(A, TX3), "Fine");
    const w = walletStore();
    expect(await importLegacyNotes(w.backend, A, everyTx)).toEqual({ moved: 1, kept: 0, deferred: 0, refused: 3 });
    expect(Object.fromEntries(w.notes.get(A)!)).toEqual({ [TX3]: "Fine" });
    expect(store.has(key(A, "not-a-txid"))).toBe(true);
    expect(store.get(key(A, TX2))).toHaveLength(MAX_NOTE_CHARS + 1);
  });

  it("counts a note longer than the limit in characters, not UTF-16 units", async () => {
    store.set(key(A, TX1), "🙂".repeat(MAX_NOTE_CHARS));
    const w = walletStore();
    expect(await importLegacyNotes(w.backend, A, everyTx)).toEqual({ moved: 1, kept: 0, deferred: 0, refused: 0 });
  });

  it("drops a blank note without asking the wallet", async () => {
    store.set(key(A, TX1), "   ");
    const w = walletStore();
    expect(await importLegacyNotes(w.backend, A, everyTx)).toEqual({ moved: 1, kept: 0, deferred: 0, refused: 0 });
    expect(w.backend.importTxNotes).not.toHaveBeenCalled();
    expect(store.size).toBe(0);
  });

  it("defers a note for a transaction this wallet does not list, and keeps it if the check fails", async () => {
    store.set(key(A, TX1), "Here");
    store.set(key(A, TX2), "On another network");
    store.set(key(A, TX3), "Check failed");
    const w = walletStore();
    const listed = async (txid: string) => {
      if (txid === TX3) throw new Error("no answer");
      return txid === TX1;
    };
    expect(await importLegacyNotes(w.backend, A, listed)).toEqual({ moved: 1, kept: 0, deferred: 2, refused: 0 });
    expect(legacyNote(A, TX2)).toBe("On another network");
    expect(legacyNote(A, TX3)).toBe("Check failed");
  });

  it("keeps each wallet's notes in its own wallet", async () => {
    store.set(key(A, TX1), "A's note");
    store.set(key(B, TX1), "B's note");
    const w = walletStore();
    await importLegacyNotes(w.backend, A, everyTx);
    expect(Object.fromEntries(w.notes.get(A)!)).toEqual({ [TX1]: "A's note" });
    expect(w.notes.has(B)).toBe(false);
    expect(legacyNote(B, TX1)).toBe("B's note");
    await importLegacyNotes(w.backend, B, everyTx);
    expect(w.notes.get(B)!.get(TX1)).toBe("B's note");
    expect(w.notes.get(A)!.get(TX1)).toBe("A's note");
  });

  it("moves one transaction's note alone when asked to", async () => {
    store.set(key(A, TX1), "One");
    store.set(key(A, TX2), "Two");
    const w = walletStore();
    expect(await importLegacyNotes(w.backend, A, everyTx, TX2)).toEqual({ moved: 1, kept: 0, deferred: 0, refused: 0 });
    expect(legacyNote(A, TX1)).toBe("One");
    expect(legacyNote(A, TX2)).toBeNull();
  });

  it("after a restore from backup, a restored note wins and the web view's differing copy stays", async () => {
    // The backup carried the wallet's notes (dw-appdb tx_notes); the web view still holds an older copy.
    store.set(key(A, TX1), "Before backup");
    store.set(key(A, TX2), "Same as backup");
    store.set(key(A, TX3), "Only in the web view");
    const w = walletStore({ [A]: { [TX1]: "From the backup", [TX2]: "Same as backup" } });
    expect(await importLegacyNotes(w.backend, A, everyTx)).toEqual({ moved: 2, kept: 1, deferred: 0, refused: 0 });
    expect(Object.fromEntries(w.notes.get(A)!)).toEqual({ [TX1]: "From the backup", [TX2]: "Same as backup", [TX3]: "Only in the web view" });
    expect(legacyNote(A, TX1)).toBe("Before backup");
  });

  it("removes nothing when the wallet refuses the batch or answers for the wrong number of notes", async () => {
    store.set(key(A, TX1), "One");
    const refusing = { importTxNotes: vi.fn(async () => Promise.reject(new Error("locked"))) };
    await expect(importLegacyNotes(refusing, A, everyTx)).rejects.toThrow("locked");
    expect(legacyNote(A, TX1)).toBe("One");
    const short = { importTxNotes: vi.fn(async (): Promise<TxNoteImportOutcome[]> => []) };
    await expect(importLegacyNotes(short, A, everyTx)).rejects.toThrow();
    expect(legacyNote(A, TX1)).toBe("One");
  });

  it("reads nothing, and fails nothing, when storage is unavailable", async () => {
    vi.stubGlobal("localStorage", {
      get length(): number {
        throw new Error("denied");
      },
    });
    expect(legacyNotes(A)).toEqual([]);
    const w = walletStore();
    expect(await importLegacyNotes(w.backend, A, everyTx)).toEqual({ moved: 0, kept: 0, deferred: 0, refused: 0 });
  });

  it("clears every web-view note of a removed wallet without touching another's", () => {
    store.set(key(A, TX1), "Coffee");
    store.set(key(A, TX2), "Rent");
    store.set(key(B, TX1), "Keep me");
    clearWalletTxNotes(A);
    expect(legacyNotes(A)).toEqual([]);
    expect(legacyNote(B, TX1)).toBe("Keep me");
  });
});
