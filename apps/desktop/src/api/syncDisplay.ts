// What the status bar shows of the sync (DEC-1058 #5), kept apart from the sync itself. The raw
// status is the engine's, in the query cache (`keys.sync`) and in `sync` events; `settleSync` smooths
// the one-block flap of a new block for display only, and its hold ends on a timer of its own, not
// on whichever reading comes next. A reading is ordered by when it was asked for (`readTicket`) or,
// for an engine event, by when it came: an older reply never replaces a newer reading, and never
// clears the timer of the hold the newer one started. `announceable` is the same machine, kept for
// notifications: it decides whether a payment found "while catching up" is a new block's.

import { useEffect, useState, useSyncExternalStore } from "react";
import { isSyncing, LONG_CATCH_UP_MS, longCatchUp, NEWS_MS, NOT_SETTLED, SETTLE_BLOCKS, SETTLE_MS, settleSync, syncPercent, type Settled, type ShownSync } from "../format/sync";
import type { SyncStatus } from "./generated/types";

interface Entry {
  raw: SyncStatus | null;
  /** What `settleSync` remembers for the display. */
  settled: Settled;
  /** The same machine for notifications (`announceable`): it never feeds what is shown. */
  news: Settled;
  /** Tickets handed out (requests started, events arrived) and the newest one applied. */
  issued: number;
  applied: number;
  shown: ShownSync | null;
  peak: number | null;
  /** Since when a long catch-up runs (ms): one that was long is so to its end, however little is left. */
  longSince: number | null;
  walletId?: string;
  timer: ReturnType<typeof setTimeout> | undefined;
  listeners: Set<() => void>;
}

/** One entry per backend. */
const entries = new WeakMap<object, Entry>();

function entry(owner: object): Entry {
  let e = entries.get(owner);
  if (!e) {
    e = { raw: null, settled: NOT_SETTLED, news: NOT_SETTLED, issued: 0, applied: 0, shown: null, peak: null, longSince: null, timer: undefined, listeners: new Set() };
    entries.set(owner, e);
  }
  return e;
}

/** Works the shown status out of the last raw one, and arms the end of a hold. */
function recompute(e: Entry, now: number) {
  clearTimeout(e.timer);
  e.timer = undefined;
  if (!e.raw) return;
  const { status, settled } = settleSync(e.settled, e.raw, now);
  e.settled = settled;
  let shown: ShownSync = status;
  if (isSyncing(status)) {
    const percent = syncPercent(status);
    if (e.peak !== null && (percent === null || percent < e.peak)) shown = { ...status, heldPercent: e.peak };
    else e.peak = percent;
  } else {
    e.peak = null;
  }
  const changed = shown !== e.shown;
  e.shown = shown;
  // A hold ends at its deadline whatever the engine says or does not say.
  if (settled.heldSince !== null) {
    e.timer = setTimeout(() => {
      recompute(e, Date.now());
      e.listeners.forEach((l) => l());
    }, Math.max(0, settled.heldSince + SETTLE_MS - now));
  }
  if (changed) e.listeners.forEach((l) => l());
}

/** A restart or rescan can happen between readings. Discard outstanding reads from the old run. */
export function resetSyncProgress(owner: object) {
  const e = entry(owner);
  e.applied = e.issued;
  e.peak = null;
  if (e.shown?.heldPercent !== undefined) {
    e.shown = e.raw;
    e.listeners.forEach((l) => l());
  }
}

/** The session closed or SPV stopped: no check of the stored blocks goes on, though no reading says so. */
export function endSync(owner: object) {
  const e = entry(owner);
  if (e.longSince !== null) {
    e.longSince = null;
    e.listeners.forEach((l) => l());
  }
  if (e.raw?.checking) {
    e.raw = { ...e.raw, checking: null };
    recompute(e, Date.now());
  }
  resetSyncProgress(owner);
}

export function showSyncForWallet(owner: object, walletId: string) {
  const e = entry(owner);
  if (e.walletId !== undefined && e.walletId !== walletId) {
    resetSyncProgress(owner);
    if (e.shown && isSyncing(e.shown)) e.peak = syncPercent(e.shown);
  }
  e.walletId = walletId;
}

const filters = (s: SyncStatus | null) => s?.phases?.find((p) => p.phase === "filters");

/** A reading that is no part of the sync the percentage was counting. The filters' height falls only when
 * the scan restarts lower: a rescan, a new birth height, or a wallet added or given keys behind the scan.
 * A target that jumps is the first peer's: until then the wallet's own last block stood in for it. */
function newSync(prev: SyncStatus | null, next: SyncStatus): boolean {
  const [before, after] = [filters(prev), filters(next)];
  if (before?.currentHeight != null && after?.currentHeight != null && after.currentHeight < before.currentHeight) return true;
  if (before?.targetHeight != null && after?.targetHeight != null && after.targetHeight - before.targetHeight > SETTLE_BLOCKS) return true;
  return next.scan != null && next.scan.fromHeight !== (prev?.scan ?? next.scan).fromHeight;
}

/** Starts a read of `sync_status`: its reply is a reading as of now, and is dropped if an event or a
 * newer read was applied meanwhile. */
export function readTicket(owner: object): number {
  return ++entry(owner).issued;
}

/** A raw reading from the engine. A `sync` event (no `ticket`) is the newest thing there is when it
 * arrives. A read's reply passes the `ticket` it started with and is refused when something newer was
 * applied since (the reply is as old as the request); returns whether it was applied. */
export function feedSync(owner: object, raw: SyncStatus, now: number = Date.now(), ticket?: number): boolean {
  const e = entry(owner);
  const mine = ticket ?? ++e.issued;
  if (mine <= e.applied) return false;
  e.applied = mine;
  if (newSync(e.raw, raw)) e.peak = null;
  e.raw = raw;
  e.longSince = isSyncing(raw) ? (e.longSince ?? (longCatchUp(raw) ? now : null)) : null;
  e.news = settleSync(e.news, raw, now, NEWS_MS).settled;
  recompute(e, now);
  // The raw reading has its own subscribers, and can change while the shown one holds.
  e.listeners.forEach((l) => l());
  return true;
}

/** Whether a payment the engine calls catch-up is a new block's, to announce: the raw reading is
 * caught up, or has been at most a few blocks short of a caught-up one for less than `NEWS_MS` (longer
 * than the display's hold: a slow block's payment is still news after the bar stopped holding).
 * Without a caught-up reading first (a wallet that starts near the tip), it is history. */
export function announceable(owner: object, now: number = Date.now()): boolean {
  const e = entries.get(owner);
  if (!e?.raw) return false;
  if (e.raw.running && e.raw.caughtUp) return true;
  return e.news.synced && e.news.heldSince !== null && now - e.news.heldSince < NEWS_MS;
}

/** The status to show: the last reading, smoothed; `undefined` before the first. */
export function shownSync(owner: object): ShownSync | undefined {
  return entries.get(owner)?.shown ?? undefined;
}

/** The raw status, for what decides rather than shows. */
export function rawSync(owner: object): SyncStatus | undefined {
  return entries.get(owner)?.raw ?? undefined;
}

/** Tests: forget the readings of `owner`. */
export function resetSync(owner: object) {
  const e = entries.get(owner);
  if (e) clearTimeout(e.timer);
  entries.delete(owner);
}

/** Calls `listener` whenever the raw or the shown status of `owner` may have changed; returns the
 * way to stop. */
export function watchSync(owner: object, listener: () => void): () => void {
  const e = entry(owner);
  e.listeners.add(listener);
  return () => void e.listeners.delete(listener);
}

/** The raw status as it changes: an event's reading at once, before any read that follows it. */
export function useRawSync(owner: object): SyncStatus | undefined {
  const e = entry(owner);
  return useSyncExternalStore(
    (l) => watchSync(owner, l),
    () => e.raw ?? undefined,
  );
}

export function useShownSync(owner: object): ShownSync | undefined {
  const e = entry(owner);
  return useSyncExternalStore(
    (l) => watchSync(owner, l),
    () => e.shown ?? undefined,
  );
}

/** Whether a long catch-up has run for `LONG_CATCH_UP_MS`. */
export function useLongCatchUp(owner: object): boolean {
  const e = entry(owner);
  const since = useSyncExternalStore(
    (l) => watchSync(owner, l),
    () => e.longSince,
    () => e.longSince,
  );
  const [, wake] = useState(0);
  const wait = since === null ? 0 : since + LONG_CATCH_UP_MS - Date.now();
  useEffect(() => {
    if (wait <= 0) return;
    const timer = setTimeout(() => wake((n) => n + 1), wait + 1);
    return () => clearTimeout(timer);
  }, [since]);
  return since !== null && wait <= 0;
}
