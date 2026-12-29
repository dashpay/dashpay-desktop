import { useEffect, useRef, useState } from "react";
import { rawSync, watchSync } from "../api/syncDisplay";

const SYNCING_AFTER_MS = 1_000;

/** That the chip showed a wallet's syncing form and its sync has not ended since: a bare flag, for the
 * Home an unlock draws again, which then shows the form at once instead of waiting a second. Nothing of
 * the wallet is kept. The engine's readings, which come while the wallet is locked too, clear it when
 * the sync stops, or when the network sync it was showing for reaches the tip; Home clears it once it
 * shows no sync, and another wallet's Home clears it. */
let carried: { owner: object; walletId: string; stop: () => void } | null = null;

function forget() {
  carried?.stop();
  carried = null;
}

/** Whether a Home of `walletId` shows the syncing form at once. */
export const carriedFor = (owner: object, walletId: string) => carried !== null && carried.owner === owner && carried.walletId === walletId;

/** The chip has shown `walletId`'s syncing form. */
export function noteSyncingShown(owner: object, walletId: string) {
  if (carriedFor(owner, walletId)) return;
  forget();
  let behind = rawSync(owner)?.caughtUp === false;
  const stop = watchSync(owner, () => {
    const raw = rawSync(owner);
    if (!raw) return;
    if (!raw.running || (behind && raw.caughtUp)) forget();
    else if (!raw.caughtUp) behind = true;
  });
  carried = { owner, walletId, stop };
}

/** A Home of `walletId` whose line is `syncing` or not: another wallet's flag goes, and so does this
 * one's once its line shows no sync. */
export function noteLine(owner: object, walletId: string, syncing: boolean) {
  if (carried && (carried.owner !== owner || carried.walletId !== walletId)) forget();
  if (!syncing && carriedFor(owner, walletId)) forget();
}

/** Home's sync line for its chip: while `syncing` (the line is a syncing one), it shows once syncing
 * has lasted a second (from the chip's start too), the line before it staying meanwhile; any other
 * line shows at once. A Home drawn again while the same sync goes on (an unlock) shows it at once. */
export function useLateSyncing(line: string, syncing: boolean, owner: object, walletId: string): string {
  const before = useRef(syncing ? "" : line);
  if (!syncing) before.current = line;
  // The wallet whose syncing form shows: another wallet's Home, drawn in the same place, waits its own.
  const [lateFor, setLateFor] = useState<string | null>(() => (syncing && carriedFor(owner, walletId) ? walletId : null));
  useEffect(() => {
    noteLine(owner, walletId, syncing);
    if (!syncing || carriedFor(owner, walletId)) {
      setLateFor(syncing ? walletId : null);
      return;
    }
    setLateFor(null);
    const t = window.setTimeout(() => {
      setLateFor(walletId);
      noteSyncingShown(owner, walletId);
    }, SYNCING_AFTER_MS);
    return () => window.clearTimeout(t);
  }, [syncing, owner, walletId]);
  return !syncing || lateFor === walletId ? line : before.current;
}

/** Tests: forget the flag. */
export function resetLateSyncing() {
  forget();
}
