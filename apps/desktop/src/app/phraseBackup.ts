// Whether each wallet's recovery phrase was backed up: dw-app records it (src/phrase_backup.rs),
// set only where the phrase was shown and its check answered, or typed in to restore. A phone PIN's
// last attempt destroys nothing while a wallet's phrase is not backed up. This file reads that
// record, adopts the renderer's earlier local flag once per wallet, and keeps Home's row state.
//
// Home shows one quiet row for a wallet whose phrase is pending. On a wallet that holds funds it can
// only be put off for a day; on an empty one it can be dismissed until the wallet holds funds.

import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useSyncExternalStore } from "react";
import type { Backend } from "../api/backend";
import type { PhraseBackup, WalletSummary } from "../api/generated/types";
import { keys, useBackend } from "../api/queries";

const DAY_MS = 86_400_000;
const LEGACY_KEY = "dashwallet.phrase-not-backed-up";
const ROW_KEY = "dashwallet.phrase-backup-row";

type RowState = { snoozedUntil?: number; dismissedEmpty?: boolean };

const listeners = new Set<() => void>();
let rows: Record<string, RowState> | null = null;

function readRows(): Record<string, RowState> {
  if (rows) return rows;
  try {
    const value = typeof localStorage === "undefined" ? null : localStorage.getItem(ROW_KEY);
    const parsed: unknown = value ? JSON.parse(value) : {};
    rows = parsed && typeof parsed === "object" && !Array.isArray(parsed) ? (parsed as Record<string, RowState>) : {};
  } catch {
    rows = {};
  }
  return rows;
}

function writeRows(next: Record<string, RowState>) {
  rows = next;
  try {
    if (Object.keys(next).length > 0) localStorage.setItem(ROW_KEY, JSON.stringify(next));
    else localStorage.removeItem(ROW_KEY);
  } catch {
    // A store that refuses writes: this page still remembers until it closes.
  }
  for (const l of listeners) l();
}

/** The wallets the earlier renderer recorded as made with "Later" (read for the migration only). */
function legacyNotBackedUp(): ReadonlySet<string> {
  try {
    const value = typeof localStorage === "undefined" ? null : localStorage.getItem(LEGACY_KEY);
    const parsed: unknown = value ? JSON.parse(value) : [];
    return new Set(Array.isArray(parsed) ? parsed.filter((x): x is string => typeof x === "string") : []);
  } catch {
    return new Set();
  }
}

function dropLegacy(walletId: string) {
  try {
    const left = [...legacyNotBackedUp()].filter((id) => id !== walletId);
    if (left.length > 0) localStorage.setItem(LEGACY_KEY, JSON.stringify(left));
    else localStorage.removeItem(LEGACY_KEY);
  } catch {
    // Nothing to drop where storage is off.
  }
}

/** A wallet that holds its phrase (not watch-only): the only kind with a backup to make. */
function holdsPhrase(wallet: Pick<WalletSummary, "watchOnly" | "hasMnemonic"> | undefined): boolean {
  return !!wallet && !wallet.watchOnly && wallet.hasMnemonic !== false;
}

/** Each wallet's record, by wallet id: `undefined` until read; a wallet missing from it has none. */
export function usePhraseBackups(): ReadonlyMap<string, PhraseBackup> | undefined {
  const b = useBackend();
  const query = useQuery({
    queryKey: keys.phraseBackups,
    queryFn: async () => new Map((await b.phraseBackups()).map((e) => [e.walletId, e.state] as const)),
    staleTime: 0,
    retry: false,
  });
  return query.data;
}

/** Hands dw-app the earlier renderer's "Later" list once, while a wallet holding its phrase has no
 * record yet: dw-app takes it a single time for the wallets made before it kept the fact, and
 * reads any wallet without a record as pending afterwards. Tried once per run; call once, where
 * the wallets are listed. */
export function usePhraseBackupMigration(wallets: WalletSummary[] | undefined) {
  const b = useBackend();
  const client = useQueryClient();
  const facts = usePhraseBackups();
  useEffect(() => {
    const run = migratePhraseBackups(b, facts, wallets);
    if (run) void run.finally(() => client.invalidateQueries({ queryKey: keys.phraseBackups }));
  }, [b, client, facts, wallets]);
}

let migrationTried = false;

/** The migration's one step: hands over the earlier list when a wallet holding its phrase has no
 * record, at most once per run. The list stays: each network's record takes it once, on its own.
 * Returns the call when one was made. */
export function migratePhraseBackups(
  b: Pick<Backend, "adoptPhraseBackups">,
  facts: ReadonlyMap<string, PhraseBackup> | undefined,
  wallets: WalletSummary[] | undefined,
): Promise<unknown> | null {
  if (migrationTried || !facts || !wallets) return null;
  if (!wallets.some((w) => holdsPhrase(w) && !facts.has(w.walletId))) return null;
  migrationTried = true;
  // A failure leaves every such wallet pending in dw-app; the next run tries again.
  return b.adoptPhraseBackups([...legacyNotBackedUp()]).catch(() => undefined);
}

/** Whether `wallet`'s phrase still waits to be backed up (Security's entry, Home's row). */
export function phraseNotBackedUp(
  facts: ReadonlyMap<string, PhraseBackup> | undefined,
  wallet: Pick<WalletSummary, "walletId" | "watchOnly" | "hasMnemonic"> | undefined,
): boolean {
  return !!wallet && holdsPhrase(wallet) && facts?.get(wallet.walletId) === "pending";
}

/** The wallet whose phrase is still to be written down: `preferred` before any other. */
export function unwrittenPhrase(facts: ReadonlyMap<string, PhraseBackup> | undefined, wallets: readonly WalletSummary[] | undefined, preferred: string | null): string | null {
  const pending = (wallets ?? []).filter((w) => phraseNotBackedUp(facts, w)).map((w) => w.walletId);
  return pending.find((id) => id === preferred) ?? pending[0] ?? null;
}

/** Home's row was put away: a wallet with funds sees it again in a day, an empty one once it holds funds. */
export function putOffPhraseBackupRow(walletId: string, funded: boolean, nowMs: number) {
  writeRows({ ...readRows(), [walletId]: funded ? { snoozedUntil: nowMs + DAY_MS } : { dismissedEmpty: true } });
}

/** Whether Home's row shows for a wallet whose phrase is pending. */
export function phraseBackupRowShown(row: RowState | undefined, funded: boolean, nowMs: number): boolean {
  if (!row) return true;
  if (!funded && row.dismissedEmpty) return false;
  return (row.snoozedUntil ?? 0) <= nowMs;
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  const onStorage = (e: StorageEvent) => {
    if (e.key !== null && e.key !== ROW_KEY) return;
    rows = null;
    listener();
  };
  window.addEventListener("storage", onStorage);
  return () => {
    listeners.delete(listener);
    window.removeEventListener("storage", onStorage);
  };
}

/** Home's row state, kept current (a put-off in another window). */
export function usePhraseBackupRowState(walletId: string | null | undefined): RowState | undefined {
  return useSyncExternalStore(subscribe, () => (walletId ? readRows()[walletId] : undefined), () => undefined);
}

/** The wallet was removed or wiped: its local row state and earlier flag go. */
export function forgetPhraseBackup(walletId: string) {
  dropLegacy(walletId);
  const current = readRows();
  if (!(walletId in current)) return;
  const next = { ...current };
  delete next[walletId];
  writeRows(next);
}

/** Tests: drop this page's copy. */
export function resetPhraseBackupCache() {
  rows = null;
  migrationTried = false;
}
