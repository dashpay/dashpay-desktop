// What Transfer shows of a balance that is being read again: the last figure read on this device, as Home shows it. The
// figure is to look at only. What a move can take, its fee and Max are always the engine's own answers, and a balance
// never read here has no figure, which is not zero.

import type { HomePools, ShieldedStatus, ShieldedSyncInfo } from "../api/generated/types";
import { shieldedDuffs } from "../api/queries";
import { shieldedClosedReason } from "../shielded/flow";
import { shieldedSpendsOff } from "../shielded/spends";
import { shieldedSyncing, shieldedWait } from "../shielded/syncing";
import type { Pools } from "./model";

/** Shielded as Transfer shows it. `status` reads the notes, which a sync pass holds while it runs, so it can be long in
 * coming; `info` answers meanwhile, and says whether Shielded can be used at all. */
export function shieldedPool(
  status: { data: ShieldedStatus | null | undefined; isError: boolean; error: unknown },
  info: ShieldedSyncInfo | null | undefined,
  kept: HomePools | undefined,
): Pools["shielded"] {
  const s = status.data;
  if (s === null || (status.isError && (!info?.active || shieldedClosedReason(status.error) !== null))) return null;
  if (s && !status.isError && (s.ready || !s.active)) return { active: s.active, syncing: false, wait: null, duffs: shieldedDuffs(s), spendsOff: shieldedSpendsOff(s), updating: false };
  const of = s && !status.isError ? s : info;
  if (of === null) return null;
  if (of === undefined) return undefined;
  if (!of.active) return { active: false, syncing: false, wait: null, duffs: null, spendsOff: shieldedSpendsOff(of), updating: false };
  const wait = of === s ? shieldedWait(s) : of.account === "locked" || of.account === "mixingOnly" || of.account === "watchOnly" ? of.account : "syncing";
  const last = wait === "syncing" ? (kept?.shielded ?? null) : null;
  return { active: true, syncing: last === null && (of !== s || shieldedSyncing(s)), wait: last === null ? wait : null, duffs: last, spendsOff: shieldedSpendsOff(of), updating: wait === "syncing", failed: status.isError };
}
