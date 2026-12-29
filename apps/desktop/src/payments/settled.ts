// Whether a payment to the wallet can still be taken back: until it is InstantSend-locked, ChainLocked or in a
// block, the payer can double-spend it. Receive's check mark and the "Received" toast wait for that; before,
// the payment is only seen. A payment that can no longer land (conflicted, abandoned, not accepted) is dead:
// nothing waits for it.

import { useQueries } from "@tanstack/react-query";
import type { TxStatusInfo } from "../api/generated/types";
import { keys, useBackend } from "../api/queries";

export const isSettled = (status: Pick<TxStatusInfo, "instantLocked" | "chainLocked" | "confirmations">): boolean =>
  status.instantLocked || status.chainLocked || status.confirmations > 0;

export const isDead = (status: Pick<TxStatusInfo, "kind">): boolean => status.kind === "conflicted" || status.kind === "abandoned" || status.kind === "notAccepted";

export interface SettledReading {
  /** Locked or confirmed. */
  settled: ReadonlySet<string>;
  /** Can no longer land. */
  dead: ReadonlySet<string>;
  /** Read at least once (a txid not in it is still being read). */
  read: ReadonlySet<string>;
}

/** What each of `txids` is, from its transaction's details (read again with every history or balance change).
 * One not read yet is neither settled nor dead. */
export function useSettled(walletId: string, txids: readonly string[]): SettledReading {
  const b = useBackend();
  const unique = [...new Set(txids)];
  const details = useQueries({
    queries: unique.map((txid) => ({ queryKey: keys.txDetail(walletId, txid), queryFn: () => b.txDetail(walletId, txid) })),
  });
  const settled = new Set<string>();
  const dead = new Set<string>();
  const read = new Set<string>();
  unique.forEach((txid, i) => {
    const d = details[i].data;
    if (d === undefined) return;
    read.add(txid);
    if (isDead(d.status)) dead.add(txid);
    else if (isSettled(d.status)) settled.add(txid);
  });
  return { settled, dead, read };
}
