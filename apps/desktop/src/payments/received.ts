// Payments that arrived while the app was open (DEC-1058 #6). The engine says so with
// `newTransactions` (live, not a sync catch-up) and `tx_notices` names the rows; this keeps those
// rows for the bell (an entry and its unread badge), the app-wide "Received X DASH" toast and
// Receive's received state. Nothing here is persisted: the history is Activity's, and what was
// missed while the app was closed is not announced again.

import { useSyncExternalStore } from "react";
import type { Backend } from "../api/backend";
import type { TxNoticeRow } from "../api/generated/types";
import { refusedWhileLocked } from "../api/lockGate";

export interface ReceivedPayment {
  /** `txid:recordIndex`. */
  id: string;
  walletId: string;
  txid: string;
  duffs: number;
  /** The address it paid, when the engine names one. */
  address: string | null;
  /** When the app learned of it (ms). */
  at: number;
  read: boolean;
}

/** Most kept per app run: an old payment is in Activity. */
const MAX_KEPT = 50;

/** Most payments whose read state a lock keeps: the newest. */
export const MAX_SEALED = 2 * MAX_KEPT;

/** Record types that are a payment to the wallet: dash-qt's "Incoming transaction" popups. Mixing,
 * dust and rewards are not announced. */
const INCOMING_TYPES: ReadonlySet<string> = new Set(["recvWithAddress", "recvFromOther"]);

/** Whether a notice row is money somebody paid the wallet. */
export const isReceivedPayment = (row: TxNoticeRow): boolean => row.amount > 0 && !row.coinjoinInternal && INCOMING_TYPES.has(row.txType);

let list: readonly ReceivedPayment[] = [];
/** Bumped by each lock (`sealReceived`): a lookup begun before it records nothing. */
let generation = 0;
/** What the bell knew of a payment when the vault locked, by `walletId:id`: not its amount or
 * address, which a lookup after the unlock reads again. */
const sealed = new Map<string, { read: boolean; at: number }>();
const listeners = new Set<() => void>();
const announced = new Set<(batch: ReceivedPayment[]) => void>();

const changed = () => listeners.forEach((l) => l());

/** Keeps the payments among `rows` that are new, newest first, and tells `onReceived` listeners
 * unless `announce` is false (payments that came while the wallet was locked). */
export function recordReceived(walletId: string, rows: readonly TxNoticeRow[], now: number = Date.now(), announce = true): ReceivedPayment[] {
  const fresh = rows
    .filter(isReceivedPayment)
    .map((r): ReceivedPayment => {
      const id = `${r.txid}:${r.recordIndex}`;
      const before = sealed.get(`${walletId}:${id}`);
      return { id, walletId, txid: r.txid, duffs: r.amount, address: r.address, at: before?.at ?? now, read: before?.read ?? false };
    })
    .filter((p) => !list.some((q) => q.walletId === walletId && q.id === p.id));
  for (const p of fresh) sealed.delete(`${walletId}:${p.id}`);
  if (fresh.length === 0) return [];
  list = [...fresh, ...list].slice(0, MAX_KEPT);
  changed();
  if (announce) for (const f of announced) f(fresh);
  return fresh;
}

/** How long a notice lookup holds Receive's rotation back before the page stops waiting for it. */
export const LOOKUP_TIMEOUT_MS = 10_000;

const lookups = new Map<string, number>();
const lookupListeners = new Set<() => void>();

const setLookups = (walletId: string, by: 1 | -1) => {
  const n = (lookups.get(walletId) ?? 0) + by;
  if (n > 0) lookups.set(walletId, n);
  else lookups.delete(walletId);
  lookupListeners.forEach((l) => l());
};

/** Whether a notice lookup of `walletId` is outstanding (and not past `LOOKUP_TIMEOUT_MS`). */
export const lookupPending = (walletId: string): boolean => lookups.has(walletId);

/** Asks the engine what `txids` are and records the payments among them. While it asks, `lookupPending`
 * says so, so a screen does not take the lack of a payment for proof (Receive's rotation). A failed read
 * says nothing: Activity still shows the payment. A lookup slower than `timeoutMs` stops being waited
 * for, and is recorded all the same if it answers later, unless the vault locked since it began:
 * then nothing is recorded and it says `stale`, or `refused` when the engine answers that it is
 * locked, so the caller asks again after the next unlock. */
export async function announceReceived(
  backend: Pick<Backend, "txNotices">,
  walletId: string,
  txids: string[],
  timeoutMs: number = LOOKUP_TIMEOUT_MS,
  announce = true,
): Promise<"recorded" | "stale" | "refused" | "failed"> {
  const began = generation;
  let open = true;
  const end = () => {
    if (!open) return;
    open = false;
    setLookups(walletId, -1);
  };
  setLookups(walletId, 1);
  const timer = setTimeout(end, timeoutMs);
  try {
    const rows = await backend.txNotices(walletId, txids);
    if (began !== generation) return "stale";
    recordReceived(walletId, rows, Date.now(), announce);
    return "recorded";
  } catch (e) {
    if (began !== generation) return "stale";
    if (refusedWhileLocked(e)) return "refused";
    console.warn("could not read the notices of new transactions", e);
    return "failed";
  } finally {
    clearTimeout(timer);
    end();
  }
}

const showing = new Set<{ walletId: string; address: string; el: () => Element | null }>();

/** A screen says payments to `address` itself while `el` is on screen (a phone's Receive): the shell's
 * toast leaves those out. Returns the undo. */
export function showingPaymentsTo(walletId: string, address: string, el: () => Element | null): () => void {
  const entry = { walletId, address, el };
  showing.add(entry);
  return () => void showing.delete(entry);
}

/** Whether `el` is in the visible part of the window now, not scrolled away. */
function inView(el: Element): boolean {
  const r = el.getBoundingClientRect();
  return r.bottom > 0 && r.right > 0 && r.top < window.innerHeight && r.left < window.innerWidth;
}

/** Whether every payment in `batch` is said by a screen on show now, where someone can see it. */
export function saidOnScreen(batch: readonly ReceivedPayment[]): boolean {
  return (
    batch.length > 0 &&
    batch.every((p) =>
      [...showing].some((s) => {
        const el = s.el();
        return s.walletId === p.walletId && s.address === p.address && el !== null && exposedNow(el) && inView(el);
      }),
    )
  );
}

/** Calls `f` with each batch of payments as it is recorded. Returns the unsubscribe. */
export function onReceived(f: (batch: ReceivedPayment[]) => void): () => void {
  announced.add(f);
  return () => announced.delete(f);
}

/** Marks the payments `ids` of `walletId` as seen: the rows a view showed, not the ones it left out. */
/** Whether `el` is on screen for someone right now: connected, with no `inert` ancestor (the shell is
 * inert behind a sheet, a dialog, onboarding; a lock unmounts it). Read from the DOM at the moment of
 * asking, never from a state an observer updates later: a row and a covering sheet can commit in one
 * React batch, before the observer has run. */
export function exposedNow(el: Pick<Element, "isConnected" | "closest"> | null): boolean {
  return el !== null && el.isConnected && el.closest("[inert]") === null;
}

export function markReceivedRead(walletId: string, ids: readonly string[]) {
  const mark = new Set(ids);
  if (!list.some((p) => p.walletId === walletId && !p.read && mark.has(p.id))) return;
  list = list.map((p) => (p.walletId === walletId && mark.has(p.id) ? { ...p, read: true } : p));
  changed();
}

/** The vault locked: the payments' amounts and addresses go, and a lookup under way records
 * nothing. Returns their txids, oldest first, to look up again after the unlock; whether the bell
 * showed each one is kept with its id. */
export function sealReceived(): { walletId: string; txid: string }[] {
  generation++;
  const again: { walletId: string; txid: string }[] = [];
  for (const p of [...list].reverse()) {
    sealed.set(`${p.walletId}:${p.id}`, { read: p.read, at: p.at });
    if (!again.some((a) => a.walletId === p.walletId && a.txid === p.txid)) again.push({ walletId: p.walletId, txid: p.txid });
  }
  const over = sealed.size - MAX_SEALED;
  if (over > 0) for (const [k] of [...sealed].sort(([, a], [, b]) => a.at - b.at).slice(0, over)) sealed.delete(k);
  byWallet.clear();
  if (list.length > 0) {
    list = [];
    changed();
  }
  return again;
}

/** A wallet removed, or every wallet (a network switch, a wipe): its payments go, and what a lock
 * kept of them. */
export function forgetReceived(walletId?: string) {
  for (const k of [...sealed.keys()]) if (walletId === undefined || k.startsWith(`${walletId}:`)) sealed.delete(k);
  if (walletId === undefined) {
    byWallet.clear();
    // A lookup under way records nothing.
    generation++;
  } else byWallet.delete(walletId);
  const kept = walletId === undefined ? [] : list.filter((p) => p.walletId !== walletId);
  if (kept.length !== list.length) {
    list = kept;
    changed();
  }
}

/** Tests: how many payments' read state a lock keeps, and how many wallets' rows are memoized. */
export const receivedKept = () => ({ sealed: sealed.size, memoized: byWallet.size });

/** Every payment kept, newest first. */
export const receivedNow = (): readonly ReceivedPayment[] => list;

/** Tests: forget everything (a fresh app). */
export function resetReceived() {
  list = [];
  lookups.clear();
  sealed.clear();
  byWallet.clear();
  generation++;
  changed();
}

const subscribe = (l: () => void) => {
  listeners.add(l);
  return () => void listeners.delete(l);
};

const EMPTY: readonly ReceivedPayment[] = [];
const byWallet = new Map<string, { source: readonly ReceivedPayment[]; value: readonly ReceivedPayment[] }>();

/** `walletId`'s payments, newest first; the same array until they change. */
export function receivedOf(walletId: string | undefined): readonly ReceivedPayment[] {
  if (!walletId) return EMPTY;
  const hit = byWallet.get(walletId);
  if (hit?.source === list) return hit.value;
  const value = list.filter((p) => p.walletId === walletId);
  byWallet.set(walletId, { source: list, value });
  return value;
}

export const useReceived = (walletId: string | undefined): readonly ReceivedPayment[] => useSyncExternalStore(subscribe, () => receivedOf(walletId));

/** Whether a notice lookup of `walletId` is outstanding; a screen re-renders when that changes. */
export function useLookupPending(walletId: string | undefined): boolean {
  return useSyncExternalStore(
    (l) => {
      lookupListeners.add(l);
      return () => void lookupListeners.delete(l);
    },
    () => !!walletId && lookupPending(walletId),
  );
}

/** How many of `walletId`'s payments the bell has not shown yet. */
export const unreadReceived = (payments: readonly ReceivedPayment[]): number => payments.filter((p) => !p.read).length;
