// Private transaction notes from before they moved into the wallet: the web view's own storage held
// them (`dashpay.tx-note.<wallet>.<txid>`), outside the wallet and its backups. They move into the
// wallet's store once (`importLegacyNotes`), and nothing new is written here.
//
// The move never loses a note. A key is removed only after the wallet answered that it holds that
// very note (imported now, or already there). A note the wallet holds another note for (written in
// the app since, or restored from a backup) stays where it was, and so does one whose key is not a
// transaction id, one longer than the wallet takes, and one for a transaction this wallet's history
// does not list (yet, or on this network). Running it again changes nothing.

import type { Backend } from "../api/backend";
import type { TxNoteImportOutcome } from "../api/generated/types";

const PREFIX = "dashpay.tx-note.";

/** The longest note the wallet keeps (dw-engine `MAX_TX_NOTE_CHARS`). */
export const MAX_NOTE_CHARS = 10_000;

const TXID = /^[0-9a-f]{64}$/;

export interface LegacyNote {
  key: string;
  txid: string;
  note: string;
}

function storageKeys(): string[] {
  if (typeof localStorage === "undefined") return [];
  if (typeof localStorage.length === "number" && typeof localStorage.key === "function") {
    const out: string[] = [];
    for (let i = 0; i < localStorage.length; i++) {
      const k = localStorage.key(i);
      if (k !== null) out.push(k);
    }
    return out;
  }
  return Object.keys(localStorage);
}

/** Every note the web view still holds for `walletId`, the unreadable ones left out. */
export function legacyNotes(walletId: string): LegacyNote[] {
  try {
    const prefix = `${PREFIX}${walletId}.`;
    const out: LegacyNote[] = [];
    for (const key of storageKeys()) {
      if (!key.startsWith(prefix)) continue;
      const note = localStorage.getItem(key);
      if (typeof note !== "string") continue;
      out.push({ key, txid: key.slice(prefix.length), note });
    }
    return out.sort((a, b) => (a.key < b.key ? -1 : a.key > b.key ? 1 : 0));
  } catch {
    return [];
  }
}

/** The web view's note for one transaction, `null` when it holds none. */
export function legacyNote(walletId: string, txid: string): string | null {
  try {
    return localStorage.getItem(`${PREFIX}${walletId}.${txid}`);
  } catch {
    return null;
  }
}

/** Whether the wallet takes `note` as it is. */
export function noteFits(note: string): boolean {
  return [...note].length <= MAX_NOTE_CHARS;
}

function forget(key: string) {
  try {
    localStorage.removeItem(key);
  } catch {
    // Restricted storage: the note stays, and the next run finds it the same again.
  }
}

/** Removes the web view's note for one transaction (the user removed it from the details). */
export function forgetLegacyNote(walletId: string, txid: string): void {
  forget(`${PREFIX}${walletId}.${txid}`);
}

/** Removes every saved transaction note belonging to `walletId` (the wallet was removed). */
export function clearWalletTxNotes(walletId: string): void {
  for (const n of legacyNotes(walletId)) forget(n.key);
}

export interface LegacyImport {
  /** Moved in, or already there: the web view no longer holds them. */
  moved: number;
  /** The wallet holds another note for the transaction; the web view's stays. */
  kept: number;
  /** Not for a transaction this wallet lists, or the wallet could not say: tried again later. */
  deferred: number;
  /** Not a transaction id, or too long for the wallet: left as they are. */
  refused: number;
}

/** Moves `walletId`'s web-view notes into the wallet. `listed` says whether the wallet's history
 * on this network has the transaction (a note is imported only into the wallet it belongs to);
 * `only` limits the run to one transaction (the detail sheet that shows it). */
export async function importLegacyNotes(
  b: Pick<Backend, "importTxNotes">,
  walletId: string,
  listed: (txid: string) => Promise<boolean>,
  only?: string,
): Promise<LegacyImport> {
  const out: LegacyImport = { moved: 0, kept: 0, deferred: 0, refused: 0 };
  const candidates: LegacyNote[] = [];
  for (const n of legacyNotes(walletId)) {
    if (only !== undefined && n.txid !== only) continue;
    if (!TXID.test(n.txid) || !noteFits(n.note)) {
      out.refused++;
      continue;
    }
    if (!n.note.trim()) {
      forget(n.key);
      out.moved++;
      continue;
    }
    candidates.push(n);
  }
  const found = await Promise.all(candidates.map((n) => listed(n.txid).catch(() => false)));
  const ready = candidates.filter((_, i) => found[i]);
  out.deferred += candidates.length - ready.length;
  if (ready.length === 0) return out;
  const outcomes: TxNoteImportOutcome[] = await b.importTxNotes(
    walletId,
    ready.map((n) => ({ txid: n.txid, note: n.note })),
  );
  if (outcomes.length !== ready.length) throw new Error("the wallet answered for a different number of notes");
  ready.forEach((n, i) => {
    if (outcomes[i] === "kept") {
      out.kept++;
      return;
    }
    forget(n.key);
    out.moved++;
  });
  return out;
}
