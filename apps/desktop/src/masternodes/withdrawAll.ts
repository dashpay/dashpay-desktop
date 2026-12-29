// Withdraw all: every evonode whose Platform rewards this wallet can withdraw, in one sheet. Each
// evonode keeps its own withdrawal (its quote, its request, its grant and its record, as Withdraw
// rewards makes them): this file only chooses the key, builds the requests and runs them in turn.

import { hasCode } from "../api/backend";
import type { MasternodeRow, MnWithdrawal, MnWithdrawalKey, MnWithdrawalQuote, MnWithdrawalRequest } from "../api/generated/types";
import { withdrawalRequest, type WithdrawCheckingReason } from "./withdraw";

/** Why an evonode with a key here is left out. */
export type SkipReason = "below_minimum" | "open" | "refused" | "checking" | "p2sh" | "update" | "unverified" | "failed";

export type Entry =
  | { kind: "ready"; row: MasternodeRow; quote: MnWithdrawalQuote; key: MnWithdrawalKey }
  | { kind: "skipped"; row: MasternodeRow; reason: SkipReason };

/** Where the payout keys' withdrawals go: each key's own payout address, or one address for all. An
 * owner key's withdrawal always pays the registered payout address (MG-00 D23). */
export type Destination = { kind: "payout" } | { kind: "address"; address: string };

/** The rows that may have Platform rewards: evonodes, and tracked masternodes the list no longer
 * names (an evonode that left the list keeps its rewards). Shared masternodes have no owner identity. */
export function candidates(rows: readonly MasternodeRow[]): MasternodeRow[] {
  return rows.filter((row) => (row.mine || row.tracked) && row.kind !== "regular" && !row.sharedUnsupported && !row.shares);
}

/** Whether a masternode's pane offers Withdraw rewards: an evonode, or one the list doesn't name (it left the
 * list, or was imported before the list knew it) that holds an owner or payout key, which only Platform checks. */
export const holdsRewards = (row: MasternodeRow): boolean => row.kind === "evonode" || (row.kind === null && (row.roles.attached?.some((key) => key.role !== "voting") ?? false));

/** Whether the page offers Withdraw all rewards beside its summary: two such rows or more. */
export const offersWithdrawAll = (rows: readonly MasternodeRow[]): boolean => candidates(rows).length >= 2;

/** The reasons a destination still checks that the row names; any other reads "checking". */
const NAMED: Partial<Record<WithdrawCheckingReason, SkipReason>> = { owner_payout_p2sh: "p2sh", unknown_protocol: "update", unverified: "unverified" };

const NOT_AN_EVONODE = ["masternodes.no_identity", "masternodes.withdrawal_shared", "masternodes.not_evonode", "masternodes.not_found"] as const;

const destinationOf = (quote: MnWithdrawalQuote, key: MnWithdrawalKey) => (key === "owner" ? quote.ownerDestination : quote.payoutDestination);

/** One evonode's part in the sheet from its quote, or from the error its quote ended with; `null`
 * for one this wallet holds no key for, or that Platform keeps no identity for. */
export function entryOf(row: MasternodeRow, read: { quote: MnWithdrawalQuote } | { error: unknown }): Entry | null {
  if ("error" in read) return NOT_AN_EVONODE.some((code) => hasCode(read.error, code)) ? null : { kind: "skipped", row, reason: "failed" };
  const { quote } = read;
  // The payout key first: it may pay any address. The owner key when only it can sign now.
  const held: MnWithdrawalKey[] = [...(quote.payoutKey ? ["payout" as const] : []), ...(quote.ownerKey ? ["owner" as const] : [])];
  if (held.length === 0) return null;
  // A refused attempt is tried again from that evonode's own Withdraw rewards, which signs it at the same nonce.
  if (quote.open) return { kind: "skipped", row, reason: quote.open.state === "refused" ? "refused" : "open" };
  if (BigInt(quote.claimableCredits) < BigInt(quote.minCredits) || quote.claimableCredits === "0") return { kind: "skipped", row, reason: "below_minimum" };
  const key = held.find((candidate) => destinationOf(quote, candidate)?.kind === "fixed");
  if (!key) {
    const destination = destinationOf(quote, held[0]);
    return { kind: "skipped", row, reason: (destination?.kind === "checking" && NAMED[destination.reason]) || "checking" };
  }
  return { kind: "ready", row, quote, key };
}

export type Ready = Extract<Entry, { kind: "ready" }>;

/** Where `entry`'s withdrawal pays under `to`. */
export function paysTo(entry: Ready, to: Destination): string {
  const fixed = destinationOf(entry.quote, entry.key);
  const own = fixed?.kind === "fixed" ? fixed.address : "";
  return entry.key === "owner" || to.kind === "payout" ? own : to.address.trim();
}

/** `entry`'s whole claimable amount as Withdraw rewards would request it; `null` when its quote no
 * longer allows it. */
export function requestOf(entry: Ready, to: Destination): MnWithdrawalRequest | null {
  return withdrawalRequest(entry.quote, entry.key, entry.quote.claimableCredits, paysTo(entry, to));
}

export interface Totals {
  count: number;
  credits: bigint;
  feeCredits: bigint;
  expectedDuffs: number;
}

export function totals(entries: readonly Ready[]): Totals {
  return entries.reduce<Totals>(
    (sum, { quote }) => ({
      count: sum.count + 1,
      credits: sum.credits + BigInt(quote.claimableCredits),
      feeCredits: sum.feeCredits + BigInt(quote.feeCredits),
      expectedDuffs: sum.expectedDuffs + (quote.expectedDuffs ?? 0),
    }),
    { count: 0, credits: 0n, feeCredits: 0n, expectedDuffs: 0 },
  );
}

/** Whether a run's row ended with a withdrawal Platform took: sent, and not refused. */
export const wasSent = (status: RunStatus | undefined): boolean => status?.kind === "record" && status.record.state !== "refused";

/** What a quote says that a withdrawal was reviewed against: a change of any of it between the review
 * and the send leaves that evonode out (Withdraw rewards' own rule). */
export const snapshotOf = (quote: MnWithdrawalQuote): string => JSON.stringify(quote);

export type RunStatus =
  | { kind: "waiting" }
  | { kind: "sending" }
  | { kind: "record"; record: MnWithdrawal }
  | { kind: "changed" }
  | { kind: "expired" }
  | { kind: "stopped" }
  | { kind: "failed"; error: unknown };

export interface RunItem {
  proTxHash: string;
  request: MnWithdrawalRequest;
  snapshot: string;
  grantId: string;
}

export interface RunApi {
  quote: (proTxHash: string) => Promise<MnWithdrawalQuote>;
  withdraw: (request: MnWithdrawalRequest, grantId: string) => Promise<MnWithdrawal>;
  revoke: (grantId: string) => Promise<unknown>;
}

const GRANT_GONE = ["platform.grant_invalid", "vault.grant_invalid", "masternode.grant_invalid"] as const;

/** Sends `items` in order, `atOnce` evonodes at a time, each under its own grant, telling `report` how
 * each ends. An evonode whose quote changed since the review is not sent; one failure never stops the
 * rest. Once `stopped()` answers true nothing more is started. Every grant is revoked when its turn
 * ends. Each evonode's withdrawal is its own: the engine holds one identity's lock per withdrawal. */
export async function runWithdrawals(api: RunApi, items: readonly RunItem[], report: (proTxHash: string, status: RunStatus) => void, stopped: () => boolean, atOnce = 1): Promise<void> {
  await pooled(items, atOnce, async (item) => {
    const end = (status: RunStatus) => report(item.proTxHash, status);
    try {
      if (stopped()) return end({ kind: "stopped" });
      end({ kind: "sending" });
      const fresh = await api.quote(item.proTxHash);
      if (stopped()) end({ kind: "stopped" });
      else if (snapshotOf(fresh) !== item.snapshot) end({ kind: "changed" });
      else end({ kind: "record", record: await api.withdraw(item.request, item.grantId) });
    } catch (error) {
      end(GRANT_GONE.some((code) => hasCode(error, code)) ? { kind: "expired" } : { kind: "failed", error });
    } finally {
      void api.revoke(item.grantId).catch(() => null);
    }
  });
}

/** Whether a run ended its row with no withdrawal record, so "Continue with the rest" reads that evonode
 * again: one that was not sent, and one the engine refused (its next quote says whether anything is open). */
export const unfinished = (status: RunStatus): boolean => status.kind !== "record" && status.kind !== "waiting" && status.kind !== "sending";

/** Runs `job` over `inputs`, `limit` at a time, keeping the inputs' order in the answers. */
export async function pooled<T, R>(inputs: readonly T[], limit: number, job: (input: T) => Promise<R>): Promise<R[]> {
  const out = new Array<R>(inputs.length);
  let next = 0;
  const worker = async () => {
    while (next < inputs.length) {
      const index = next++;
      out[index] = await job(inputs[index]);
    }
  };
  await Promise.all(Array.from({ length: Math.min(limit, inputs.length) }, worker));
  return out;
}
