// What the shielded and Platform-address screens share that the generated bindings do not carry: the
// credit/duff conversion, the shielded error codes by name (typed against the generated `ShieldedCode`)
// and the "this dw-app has no such command" test the optional reads use. The commands themselves are
// dw-app's (`generated/commands.ts`): lane E2's network choice and Platform addresses (contract
// m4-dashpay-engine §2.12, §8) and lane E1's shielded funds (§2.13), integrated at m4 v47.

import { heldText, Said } from "./errorText";
import type { Backend } from "./backend";
import type { EarlierPayment, ErrorData, FundAmount, SendRouteView, ShieldPayee, ShieldedActivity, ShieldedCode } from "./generated/types";
import { t } from "../i18n";

/** Platform's credits per duff (dpp's `CREDITS_PER_DUFF`): what `PlatformAddressBalance.duffs` and
 * the shielded pool's figures use. */
export const CREDITS_PER_DUFF = 1000n;

/** A two-step payment (`SendRouteView`) still to finish or cancel. */
export const routeOpen = (v: Pick<SendRouteView, "state">): boolean => v.state.kind === "moving" || v.state.kind === "ready";

/** A Shielded payment's activity id as the earlier payments name it: written as a txid is, its bytes the other way round. */
export const activityTxid = (id: string): string => (id.match(/../g) ?? []).reverse().join("");

/** How long Send waits for `earlierPayments`: the engine's look takes 30 seconds at most, but starts only once another
 * Shielded payment of the wallet has ended. */
export const EARLIER_LOOK_MS = 45_000;

/** The wallet's earlier payments to the person at `to`, or to `payee` alone; rejects where that takes longer than [`EARLIER_LOOK_MS`]. */
export async function earlierPaymentsInTime(api: Pick<Backend, "earlierPayments">, walletId: string, to: string | null, payee: ShieldPayee | null): Promise<EarlierPayment[]> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const late = new Promise<never>((_, reject) => {
    timer = setTimeout(() => reject(new Error("the earlier payments were not read in time")), EARLIER_LOOK_MS);
  });
  return Promise.race([api.earlierPayments(walletId, to, payee), late]).finally(() => clearTimeout(timer));
}

/** A shield's or a fund's amount: `duffs` with the fee on top, or, for a Core Max (`all`), everything
 * in the Dash wallet's account 0 with the fee out of it. */
export function fundAmount(r: { duffs: number; all?: boolean }, coinSet?: string): FundAmount {
  if (!r.all) return { kind: "duffs", duffs: r.duffs };
  return coinSet ? { kind: "quotedAll", coinSet } : { kind: "all" };
}

export interface RefusalMasks {
  chain?: import("../format/amount").Chain;
  balance?: string;
  needed?: string;
}

/** The refusals only a Core Max meets (`shielded.*` or `credits.*`): mixing, another move of the coins,
 * coins changed since the quote. With `max` (the request was a Core Max) also its own words for a
 * locked coin, for more than 50 coins and for a lock below the smallest amount (`duffs` formats its
 * figures). `null`: another refusal. */
export function coreMaxRefusal(e: unknown, max: boolean, duffs: (d: number) => string, mask?: string): string | null {
  if (typeof e !== "object" || e === null || !("code" in e) || typeof e.code !== "string") return null;
  // A Max's grant is exactly its quote's total: coins that grew since then exceed it.
  if (max && e.code === "platform.grant_exceeded") return t("transfer.maxChanged");
  const [domain, code] = e.code.split(".");
  if (domain !== "shielded" && domain !== "credits") return null;
  const data = "data" in e ? (e.data as ErrorData | null) : null;
  switch (code) {
    case "mixing_active":
      return t("transfer.maxMixing");
    case "move_running":
      return t("transfer.maxMoveRunning");
    case "coins_changed":
      return t("transfer.maxChanged");
    case "coins_locked":
      if (!max || data?.kind !== "reason") return null;
      switch (data.reason) {
        case "userLocked":
          return t("transfer.maxLocked");
        case "reserved":
          return t("transfer.maxReserved");
        case "denomination":
          return t("transfer.maxDenomination");
        default:
          return t("transfer.maxUnavailable");
      }
    case "too_many_inputs":
      return max && data?.kind === "number" ? t("transfer.maxTooMany", { count: String(data.value) }) : null;
    case "below_minimum": {
      if (!max || data?.kind !== "maxMinimum") return null;
      const short = maxShortKey(data);
      // Nothing else there: the held Dash is all there is to say.
      if (short === "transfer.maxEmpty" && data.heldDuffs > 0) return maxHeldText(data, (d) => mask ?? duffs(d));
      const said = t(short, { amount: mask ?? duffs(data.duffs), min: duffs(data.min), arriving: mask ?? duffs(data.arrivingDuffs || data.otherArrivingDuffs) });
      return [said, heldText(data.heldDuffs, data.heldReason, duffs, mask)].filter(Boolean).join(" ");
    }
    default:
      return null;
  }
}

/** What a Max below the smallest amount would move, or why it moves nothing. */
function maxShortKey(data: ErrorData & { kind: "maxMinimum" }) {
  if (data.duffs > 0) return "transfer.maxBelowMinimum";
  if (data.arrivingBlock === "held") return "transfer.maxArrivingHeld";
  if (data.arrivingDuffs > 0) return data.arrivingClears ? "transfer.maxAllArriving" : data.arrivingBlock === "inputCap" ? "transfer.maxArrivingCantMove" : "transfer.maxArrivingTooSmall";
  if (data.otherArrivingDuffs > 0) return "transfer.maxArrivingCantMove";
  return data.leftDuffs > 0 ? "transfer.maxNothing" : "transfer.maxEmpty";
}

/** What Max leaves in the Dash wallet because it's locked or held, with the way to unlock what the person locked. */
export function maxHeldText(max: { heldDuffs: number; heldReason?: string }, amount: (d: number) => string): string {
  const stays = t("transfer.maxHeld", { amount: amount(max.heldDuffs) });
  return max.heldReason === "userLocked" ? `${stays} ${t("transfer.maxHeldUnlock")}` : stays;
}

/** Whole duffs in `credits` (a decimal string). */
export const creditsToDuffs = (credits: string): number => Number(BigInt(credits) / CREDITS_PER_DUFF);

/** Credits as duffs, rounded up: an "about" amount or a least amount never undersells. */
export const creditsToDuffsUp = (credits: bigint | string): number => Number((BigInt(credits) + CREDITS_PER_DUFF - 1n) / CREDITS_PER_DUFF);

/** The `ShieldedCode`s by name, one place for the screens' copy and the fixture. Every value is the
 * generated `ShieldedCode`, so a code the engine adds or renames is a type error here. */
export const SHIELDED_CODES = {
  notActive: "shielded.not_active",
  notSynced: "shielded.not_synced",
  invalidAddress: "shielded.invalid_address",
  insufficientFunds: "shielded.insufficient_funds",
  fundingInsufficient: "shielded.funding_insufficient",
  belowMinimum: "shielded.below_minimum",
  coinsLocked: "shielded.coins_locked",
  shieldPending: "shielded.shield_pending",
  earlierStep: "shielded.earlier_step",
  poolTooSmall: "shielded.pool_too_small",
  tooManyInputs: "shielded.too_many_inputs",
  tooManyNotes: "shielded.too_many_notes",
  mixingActive: "shielded.mixing_active",
  nothingToMove: "shielded.nothing_to_move",
  coinsUnconfirmed: "shielded.coins_unconfirmed",
  moveRunning: "shielded.move_running",
  coinsChanged: "shielded.coins_changed",
  unrecordedSpend: "shielded.unrecorded_spend",
  tipPending: "shielded.tip_pending",
  earlierOpen: "shielded.earlier_open",
  earlierUnconfirmed: "shielded.earlier_unconfirmed",
  earlierArrived: "shielded.earlier_arrived",
  earlierUnchecked: "shielded.earlier_unchecked",
  paidSince: "shielded.paid_since",
  paidSinceUnread: "shielded.paid_since_unread",
  spendPending: "shielded.spend_pending",
  spendRefused: "shielded.spend_refused",
  storeClosed: "shielded.store_closed",
} as const satisfies Record<string, ShieldedCode>;

/** Whether `e` says the command does not exist in this dw-app. dw-app's ACL manifest lists every
 * command it has, so Tauri answers an unknown one from the ACL check: "Command x not allowed by
 * ACL" in a release build, "x not allowed. Command not found" in a debug build; "Command x not
 * found" is the handler lookup's. A command that exists but has no capability is absent the same. */
export function commandAbsent(e: unknown): boolean {
  if (typeof e === "string") return /^command .* (not found|not allowed by acl)/i.test(e) || /not allowed\. command not found/i.test(e);
  return typeof e === "object" && e !== null && "code" in e && (e as { code: unknown }).code === "platform.not_implemented";
}

/** `call`'s answer, or `null` when dw-app has no such command (the screen then shows its
 * "unavailable" state). Any other failure is thrown. */
export async function orAbsent<T>(call: Promise<T>): Promise<T | null> {
  try {
    return await call;
  } catch (e) {
    if (commandAbsent(e)) return null;
    throw e;
  }
}

/** `call`'s answer; against a dw-app without the command, an error the screen shows (a save, a move of
 * funds: the call means nothing without it). */
export async function orUnavailable<T>(call: Promise<T>): Promise<T> {
  const got = await orAbsent(call);
  if (got === null) throw new Said(t("app.unavailableInBuild"));
  return got;
}

/** `call`'s answer, `null` included; against a dw-app without the command, the same error as
 * `orUnavailable`. For a command whose success is `null` (quit, restart). */
export async function absentAsUnavailable<T>(call: Promise<T>): Promise<T> {
  try {
    return await call;
  } catch (e) {
    if (commandAbsent(e)) throw new Said(t("app.unavailableInBuild"));
    throw e;
  }
}

/** A Shielded history row as the engine shows it while the wallet's private details are locked: no memo, no recipient but a
 * withdrawal's, and no username a payment from Shielded was sent to. */
export const withoutPrivateDetails = (a: ShieldedActivity): ShieldedActivity => {
  const { contact, ...row } = a;
  const named = contact && (a.kind !== "sent" || a.paidFromCore);
  return { ...row, counterparty: a.kind === "withdrawal" ? a.counterparty : null, memo: null, ...(named && { contact }) };
};
