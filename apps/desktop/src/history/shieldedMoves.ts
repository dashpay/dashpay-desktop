// A move out of Shielded of several transitions (dw-engine `shielded_move`) is one transfer to the
// user: its transitions' rows read as one, pending while any part of it has not gone through. A row is
// the move's only when the move recorded it as one of its own transitions (`activities`), never by its
// address or amount: a later transfer to the same address of the same amount stays its own row.

import type { ShieldedActivity, ShieldedMoveView } from "../api/generated/types";

/** One transition of a folded move: its activity row and, to the Dash wallet, the payout's Core txid. */
export interface MoveLeg {
  id: string;
  coreTxid: string | null;
}

/** A Shielded record, a move's folded one carrying its transitions. */
export type FoldedShieldedActivity = ShieldedActivity & { moveLegs?: readonly MoveLeg[] };

/** `records` with each move of several transitions as one record: its first transition's, carrying
 * the move's amount and fees. While a part has not gone through it is pending, with the whole amount;
 * once it stopped, it shows what moved. */
export function withShieldedMoves(records: readonly ShieldedActivity[], moves: readonly ShieldedMoveView[] | null | undefined): FoldedShieldedActivity[] {
  const grouped = (moves ?? []).filter((m) => m.id !== null && m.transitions > 1 && m.activities.length > 0);
  if (grouped.length === 0) return [...records];
  const taken = new Set<string>();
  const merged = new Map<string, FoldedShieldedActivity>();
  for (const m of grouped) {
    const own = new Set(m.activities);
    // Oldest first: the move's transitions ran in order. A refused transition left nothing.
    const legs = [...records].reverse().filter((a) => own.has(a.id) && !taken.has(a.id) && a.status !== "failed");
    if (legs.length === 0) continue;
    for (const a of legs) taken.add(a.id);
    const open = m.state === "pending" || m.state === "unfinished";
    const sum = (f: (a: ShieldedActivity) => string | null) => legs.reduce((n, a) => n + BigInt(f(a) ?? "0"), 0n);
    const first = legs[0];
    merged.set(first.id, {
      ...first,
      credits: open ? m.credits : String(sum((a) => a.credits)),
      feeCredits: open ? m.feeCredits : String(sum((a) => a.feeCredits)),
      status: open || legs.some((a) => a.status !== "confirmed") ? "pending" : "confirmed",
      blockHeight: open ? null : first.blockHeight,
      moveLegs: legs.map((a) => ({ id: a.id, coreTxid: a.coreTxid ?? null })),
    });
  }
  return records.flatMap((a) => (merged.has(a.id) ? [merged.get(a.id)!] : taken.has(a.id) ? [] : [a]));
}

/** What a folded move's transitions left elsewhere, which its one row stands for: each payout's Core txid
 * (a move to the Dash wallet) and each receipt's Platform activity id (to a Platform address, the engine's
 * `from-shielded-<activity id>`). */
export function moveLegRows(records: readonly FoldedShieldedActivity[] | null | undefined): { coreTxids: Set<string>; receipts: Set<string> } {
  const coreTxids = new Set<string>();
  const receipts = new Set<string>();
  for (const r of records ?? [])
    for (const leg of r.moveLegs ?? []) {
      if (leg.coreTxid) coreTxids.add(leg.coreTxid);
      receipts.add(`from-shielded-${leg.id}`);
    }
  return { coreTxids, receipts };
}

/** `rows` (Core) without the payouts of a folded move's transitions: the move's one row stands for them. */
export function withoutMovePayouts<T extends { txid: string }>(rows: T[], records: readonly FoldedShieldedActivity[] | null | undefined): T[] {
  const { coreTxids } = moveLegRows(records);
  return coreTxids.size === 0 ? rows : rows.filter((r) => !coreTxids.has(r.txid));
}
