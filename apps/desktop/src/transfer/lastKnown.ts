// What Transfer shows of a balance that is being read again: the last figure read on this device, as Home shows it. The
// figure is to look at only. What a move can take, its fee and Max are always the engine's own answers, and a balance
// never read here has no figure, which is not zero.

import { useEffect } from "react";
import type { HomePools, ShieldedStatus, ShieldedSyncInfo } from "../api/generated/types";
import { shieldedDuffs } from "../api/queries";
import { appAway } from "../components/sheetExit";
import { shieldedClosedReason } from "../shielded/flow";
import { shieldedSpendsOff } from "../shielded/spends";
import { shieldedSyncing, shieldedWait } from "../shielded/syncing";
import type { Pools } from "./model";

/** Shielded as Transfer shows it. `status` reads the notes, which a sync pass holds while it runs, so it can be long in
 * coming; `info` answers meanwhile, and says whether Shielded can be used at all. `slow`: the status is being read again
 * and takes its time, so what it said before is the last known. `behind`: a sync has been going on for a while, or the
 * last one failed and is made again. */
export function shieldedPool(
  status: { data: ShieldedStatus | null | undefined; isError: boolean; error: unknown },
  info: ShieldedSyncInfo | null | undefined,
  kept: HomePools | undefined,
  { slow = false, behind = false } = {},
): Pools["shielded"] {
  const s = status.data;
  if (s === null || (status.isError && (!info?.active || shieldedClosedReason(status.error) !== null))) return null;
  if (s && !status.isError && (s.ready || !s.active)) return { active: s.active, syncing: false, wait: null, duffs: shieldedDuffs(s), spendsOff: shieldedSpendsOff(s), updating: slow && s.active, behind: behind && s.active };
  const of = s && !status.isError ? s : info;
  if (of === null) return null;
  if (of === undefined) return undefined;
  if (!of.active) return { active: false, syncing: false, wait: null, duffs: null, spendsOff: shieldedSpendsOff(of), updating: false };
  const wait = of === s ? shieldedWait(s) : of.account === "locked" || of.account === "mixingOnly" || of.account === "watchOnly" ? of.account : "syncing";
  const last = wait === "syncing" ? (kept?.shielded ?? null) : null;
  // A last figure of zero may hold Dash by now: it waits for the read, as one that was never read does.
  const usable = last !== null && last > 0;
  return { active: true, syncing: !usable && (of !== s || shieldedSyncing(s)), wait: usable ? null : wait, duffs: last, spendsOff: shieldedSpendsOff(of), updating: wait === "syncing", failed: status.isError };
}

/** The longest pause between two tries of a read that fails. */
const READ_AGAIN_MAX_MS = 30_000;

/** Makes a read that failed again by itself, less often each time. Not while the app is away: its return reads
 * everything again (`readMoneyAgain`). */
export function useReadAgain({ isError, errorUpdateCount, refetch }: { isError: boolean; errorUpdateCount: number; refetch: () => unknown }, wanted = true) {
  useEffect(() => {
    if (!wanted || !isError) return;
    const again = () => void (appAway() || refetch());
    const timer = setTimeout(again, Math.min(READ_AGAIN_MAX_MS, 2_000 * 2 ** Math.max(0, errorUpdateCount - 1)));
    return () => clearTimeout(timer);
  }, [wanted, isError, errorUpdateCount, refetch]);
}
