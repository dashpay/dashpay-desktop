// A gift card the Dash wallet can't pay alone, paid with the Shielded balance; a swap's deposit and a
// merchant's payment request are paid the same way. To the buyer it is
// the same payment: the same checkout, the same review, one Send. Underneath, what the Dash wallet
// lacks first moves from Shielded to one of the wallet's own Dash addresses (the wallet's ordinary
// move to its Dash wallet), and the card is then paid from the Dash wallet through the unchanged
// gift card path, so the seller gets an ordinary Dash payment and every pay-once and quote check
// stays as it was. This module wraps a checkout's draft: its estimate counts the Shielded balance
// in, and names the move the confirm sheet runs between its authorization and its signature.
// The two steps leave no small coin behind: one would sit in the Dash wallet until a later payment
// spends it and links the two. What the move brings beyond the payment is its fee (the engine's
// `small_change_to_fee`), and a Dash wallet with no more than a small change in it pays from what the
// move brings alone.

import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useMemo, useRef } from "react";
import type { Backend } from "../../api/backend";
import { hasCode, isAppError } from "../../api/backend";
import type { NetworkInfo, PurchaseIntent, PurchaseMove, ShieldedSpendQuote, ShieldedStatus, TxEstimate, Utxo } from "../../api/generated/types";
import { CREDITS_PER_DUFF, creditsToDuffs, SHIELDED_CODES } from "../../api/pending";
import { keys, useBackend, useShieldedMost, useShieldedStatus, useWalletScanned } from "../../api/queries";
import { readScanned } from "../../api/walletScanned";
import { t } from "../../i18n";
import { moveSpend, outsideShieldedSpend, shieldedErrorText, ShieldedMoveStopped, shieldedSettled } from "../../shielded/flow";
import { waitsForDash } from "../../payments/sendSteps";
import { shieldedSpendsOff } from "../../shielded/spends";
import { failureText, movedNote, notSentOutcome, orderNotSent, orderNotSentOutcome, PayFundingRefused, PayFundingUnread, paysGiftOrder, subtractsFee, type PayFunding } from "../pay/model";
import { asKept, JOINT, movesOf, sharesMoves } from "../pay/paymentMoves";
import { paymentSyncText, stoppedAfterMove, syncStopped, withRestart } from "../pay/paymentSync";
import type { DraftApi, DraftSpec } from "../pay/useDraft";
import { useFormats } from "../ShieldedSheet";
import { shortfall, type Shortfall } from "./model";

/** What the move brings on top of what the payment lacks, in duffs: the payment's fee grows with the
 * coin the move adds, and a refusal that names no fee leaves it out. All of it goes to the fee. */
export const FEE_ROOM = 200_000;

/** The most change, in duffs, a gift card payment, a swap deposit or a payment request gives to its fee (dw-engine `SMALL_CHANGE`). */
export const SMALL_CHANGE = 200_000;

/** The engine's rate, in duffs (dw-engine `RECOMMENDED_FEE_PER_KB`; feeRate.test.ts holds the two together). */
export const FEE_PER_BYTE = 100;

/** A payment's fee at that rate, in duffs: a P2PKH input, an output, and the rest with a swap's memo. */
const INPUT_FEE = 148 * FEE_PER_BYTE;
const OUTPUT_FEE = 34 * FEE_PER_BYTE;
const BASE_FEE = 110 * FEE_PER_BYTE;

/** What a payment of `inputs` coins to `outputs` recipients costs, in duffs, its change included. */
export const feeOf = (inputs: number, outputs: number): number => inputs * INPUT_FEE + (outputs + 1) * OUTPUT_FEE + BASE_FEE;

/** What the memo of a payment costs, in duffs: an output of no value whose script is two bytes longer than the memo,
 * three past 75 bytes. */
export function memoFee(memo: string | undefined): number {
  const bytes = memo ? new TextEncoder().encode(memo).length : 0;
  return bytes === 0 ? 0 : (bytes + (bytes > 75 ? 12 : 11)) * FEE_PER_BYTE;
}

/** What of that is beyond `FEE_ROOM`, in duffs. */
export const feeBeyondRoom = (inputs: number, outputs = 1): number => Math.max(0, feeOf(inputs, outputs) - FEE_ROOM);

/** The most coins one payment spends (dw-engine `MAX_INPUTS`). */
export const MAX_INPUTS = 500;

/** Whether coins of `duffs` pay `amount` to `outputs` recipients, to the duff as the engine plans a payment without
 * change (dw-engine `a_payment_without_change_takes_its_exact_fee`; to a script address it is 200 duffs less). One
 * that brings no more than it costs to spend stays out. `memo`: what the payment's memo costs (`memoFee`). */
export function coinsPay(duffs: number[], amount: number, outputs: number, memo = 0): boolean {
  const worth = duffs.filter(bringsMore).sort((a, b) => b - a);
  return worth.slice(0, MAX_INPUTS).reduce((sum, d) => sum + d - INPUT_FEE, 0) >= amount + outputs * OUTPUT_FEE + memo + 10 * FEE_PER_BYTE;
}

/** Whether a coin of `duffs` brings a payment more than it costs to spend. */
export const bringsMore = (duffs: number): boolean => duffs > INPUT_FEE;

/** How many of coins of `duffs` one payment spends beside `landing` more, and what the rest of them hold: those that
 * bring more than they cost. `null` where that is over the limit. */
function spends(duffs: number[], landing: number): { coins: number; left: number } | null {
  const worth = duffs.filter(bringsMore);
  const total = (of: number[]) => of.reduce((sum, d) => sum + d, 0);
  return worth.length + landing <= MAX_INPUTS ? { coins: worth.length, left: total(duffs) - total(worth) } : null;
}

/** How many quotes size the move: a flat fee on the way is covered by the second. */
const QUOTE_ROUNDS = 4;

/** How often an order's moves are read again because one landed while the Dash wallet was read. */
export const MOVE_ROUNDS = 3;

/** How often the Dash wallet is asked whether the moved Dash is there. */
export const ARRIVAL_POLL_MS = 2_000;

/** The longest a payment waits for it, whatever its quote allows. */
export const ARRIVAL_LIMIT_MS = 10 * 60_000;

/** A payment's shortfall, from the engine's refusal of its estimate: `duffs` the Dash wallet can't
 * pay, with the network fee when the refusal names one. `null` for any other error. */
export function paymentShortfall(error: unknown, duffs: number): Shortfall | null {
  if (!isAppError(error)) return null;
  const data = error.data;
  if (error.code === "send.amount_exceeds_balance" && data?.kind === "duffs") return shortfall(data.needed ?? duffs, data.available, true);
  if (error.code === "send.amount_with_fee_exceeds_balance" && data?.kind === "fee" && data.available !== null) return shortfall(duffs + data.fee, data.available, true);
  return null;
}

/** The move a funded estimate counts on. Plain data: it rides on the estimate through the query cache. */
export interface FundingPlan {
  /** What the move takes out of Shielded as its amount, in credits (its fee comes on top). `null`: Dash
   * an earlier payment moved is still on its way and pays this one, so nothing moves again. */
  credits: string | null;
  /** What the move brings to the Dash wallet, in duffs. */
  arrives: number;
  /** What the move costs: what leaves Shielded beyond what reaches the Dash wallet, in duffs. */
  cost: number;
  grant: { maxDuffs: number; maxCredits: string } | null;
  /** What the moves already made for the order bring in all, arrived or not, in duffs; not said of a payment
   * Shielded makes alone. */
  made?: number;
  /** With `made`: what the review counted on, in duffs: what the Dash wallet could spend and what was on its way. */
  counts?: number;
  /** The payment spends what the move brings alone, nothing of the Dash wallet's (pay/shieldedAlone.ts). */
  alone?: true;
  /** With `alone` and a move: what earlier moves left pays too, in duffs. */
  left?: number;
  /** Dash an earlier payment moved pays too and is still on its way: this payment waits for it first. */
  waits?: true;
}

/** Dash a move sent to the Dash wallet that no payment has seen arrive yet, by `payer`: `duffs` on their
 * way to a Dash wallet that could spend `had` when they were counted. What the wallet can spend beyond
 * `had` has arrived. A payment that comes meanwhile waits for the rest instead of moving the same Dash
 * a second time. `unknown`: it is not known whether all of it was moved. Only what this session's moves sent; what
 * the engine keeps of them (`madeFor`) is what the next payment goes by, after a restart too. */
const onTheWay = new Map<string, { duffs: number; had: bigint; unknown: boolean }>();

/** Whose Dash on the way it is: a gift card order's is its own, never another payment's. The payments with no
 * order of a wallet share theirs (paymentMoves.ts). */
const payer = (walletId: string, purchase: PurchaseIntent): string => JSON.stringify([walletId, purchase.provider, purchase.order]);

/** What is still on `who`'s way to a Dash wallet that can spend `available` now, in duffs. */
function arriving(who: string, available: bigint): number {
  const move = onTheWay.get(who);
  if (!move) return 0;
  const rest = move.had + BigInt(move.duffs) - available;
  return rest > 0n ? Number(rest < BigInt(move.duffs) ? rest : BigInt(move.duffs)) : 0;
}

/** `duffs` more are on `who`'s way to a Dash wallet that can spend `available` now. */
function sent(who: string, duffs: number, available: bigint, unknown: boolean) {
  const before = arriving(who, available);
  onTheWay.set(who, { duffs: before + duffs, had: available, unknown: unknown || (before > 0 && onTheWay.get(who)!.unknown) });
}

export type OrderApi = Pick<Backend, "purchaseMoves" | "stopPurchaseMoves">;

/** The wallet is locked or closed, or its Shielded data is: any read says so, whatever the wallet holds. */
const CLOSED = ["vault.locked", "network_not_open", "shielded.store_closed"] as const;

/** Refusals that say themselves what to do, where trying again would not help. A missing signer is about the wallet's
 * keys, not a closed wallet: where the status can't be read either, a payment's own refusal stands. */
const OWN_WORDS = [...CLOSED, "platform.signer_unavailable"] as const;

/** The earlier moves of `purchase` could not be read or given up, before this payment moved or paid anything. */
export function unchecked(e: unknown, purchase: Pick<PurchaseIntent, "provider">): never {
  if (OWN_WORDS.some((c) => hasCode(e, c))) throw e;
  throw new PayFundingUnread(t(sharesMoves(purchase) ? "pay.funds.unchecked" : "giftCards.funding.unchecked"), false, isAppError(e) ? e.code : undefined);
}

/** The moves made for `purchase`, as the engine keeps them: one an earlier run of the app made is found by
 * its order and amount, and one for a payment with no order of its own by the wallet. Unread, it throws
 * (`unchecked`), and nothing moves. */
async function madeFor(api: Pick<Backend, "purchaseMoves">, walletId: string, purchase: PurchaseIntent): Promise<PurchaseMove[]> {
  const moves = await api.purchaseMoves(walletId, purchase.provider, purchase.order).catch((e: unknown) => unchecked(e, purchase));
  return sharesMoves(purchase) ? asKept(moves) : moves.filter((m) => m.duffs === purchase.duffs);
}

const brings = (moves: PurchaseMove[]): number => moves.reduce((sum, m) => sum + m.brings, 0);

/** What of `moves` is still on its way, in duffs. */
const coming = (moves: PurchaseMove[]): number => brings(moves.filter((m) => m.arriving));

/** What the Dash wallet answers, and the moves made for `purchase` as of that moment: one that lands or is made
 * between the two reads has both read again. Moves that never settle are the earlier ones: Dash that lands
 * is then counted twice, never missed. Throws where the Dash wallet can't pay and the moves can't be read. */
async function withMoves<T extends object>(api: Pick<Backend, "purchaseMoves">, walletId: string, purchase: PurchaseIntent, ask: () => Promise<T>): Promise<{ answer: T; made: PurchaseMove[] }> {
  for (let round = 1; ; round++) {
    const read = await madeFor(api, walletId, purchase).then((made) => ({ made }), (unread: unknown) => ({ unread }));
    const answer = await ask();
    if ("paid" in answer) return { answer, made: [] };
    if ("unread" in read) throw read.unread;
    const { made } = read;
    if (round === MOVE_ROUNDS) return { answer, made };
    const now = await madeFor(api, walletId, purchase);
    if (coming(now) === coming(made) && brings(now) === brings(made)) return { answer, made };
  }
}

/** Tests: no move is on its way (a fresh app). */
export function resetFunding() {
  onTheWay.clear();
}

/** What of the Dash wallet's own a funded payment counts on, in duffs: a small change in all is left
 * alone, and the engine, which takes the largest coins first, pays without it. */
const counted = (short: Shortfall): bigint => (short.available > BigInt(SMALL_CHANGE) ? short.available : 0n);

/** Whether coins of the Dash wallet's own may pay beside `landing` coins still to come. */
const holds = (short: Shortfall, landing: number): boolean => counted(short) > 0n || (landing > 0 && short.available > 0n);

/** What the Dash wallet lacks to pay `short`, with the room for the payment's fee, in duffs. */
const lacks = (short: Shortfall): bigint => short.needed - counted(short) + BigInt(FEE_ROOM);

/** The least change, in duffs, a payment makes: less goes to its fee. */
const DUST = 5_460;

/** A payment whose change comes back to the Dash wallet however small it is, as Send's does: the coins it spends at
 * most, and its recipients. */
export interface KeepsChange {
  inputs: number;
  outputs: number;
}

/** `short` once `landing` coins more are in, each an input of the payment. `held`, the Dash wallet's own coins in duffs,
 * are inputs too: what they cost counts where the refusal names no fee for them. */
function shortWith(short: Shortfall, amount: number, outputs: number, held: number[], landing: number): Shortfall {
  const own = counted(short) > 0n;
  const spent = own ? spends(held, landing) : null;
  const coins = own && short.needed === BigInt(amount) ? (spent?.coins ?? held.length) : 0;
  const available = short.available - BigInt(spent?.left ?? 0);
  return { ...short, available: available > 0n ? available : 0n, needed: short.needed + BigInt(feeBeyondRoom(coins + landing, outputs)) };
}

/** Whether the coins the Dash wallet holds (`held`; `null`: unread) and the `parts` of its moves still to land pay `amount`
 * to `outputs` recipients with a memo that costs `memo`. A part that landed since the wallet said what is `available` is in both lists: all there was
 * then has to pay too. */
function comingPays(held: number[] | null, parts: number[], available: bigint, amount: number, outputs: number, memo: number): boolean {
  const all = Number(available) + parts.reduce((sum, d) => sum + d, 0);
  return parts.length > 0 && coinsPay([...(held ?? []), ...parts], amount, outputs, memo) && coinsPay([all], amount, outputs, memo);
}

/** `reviewed`: the payment as it is reviewed and signed, where that is not the one asked for: the fee came out of an
 * amount, `feeFrom`'s (its place among the recipients), who is paid the rest, `lessBy` less. */
export type FundedEstimate = TxEstimate & { fundedBy?: FundingPlan; reviewed?: DraftSpec; feeFrom?: number; lessBy?: number };

export interface SizedMove {
  duffs: number;
  quote: ShieldedSpendQuote;
}

/** The Shielded → Dash wallet move after which `need` duffs have reached the Dash wallet: each round
 * asks for what the last one fell short by, and a move below the least one is raised to it. Throws
 * the quote's refusal when Shielded can't make it. */
export async function sizeMove(api: Pick<Backend, "shieldedMoveQuote">, walletId: string, need: bigint): Promise<SizedMove> {
  let duffs = need;
  let refusal: unknown = new Error("the move could not be sized");
  for (let round = 0; round < QUOTE_ROUNDS; round++) {
    let quote: ShieldedSpendQuote;
    try {
      quote = await api.shieldedMoveQuote(walletId, "core", String(duffs * CREDITS_PER_DUFF));
    } catch (e) {
      const least = isAppError(e) && e.code === SHIELDED_CODES.belowMinimum && e.data?.kind === "number" ? (BigInt(e.data.value) + CREDITS_PER_DUFF - 1n) / CREDITS_PER_DUFF : null;
      if (least === null || least <= duffs) throw e;
      refusal = e;
      duffs = least;
      continue;
    }
    const arrives = BigInt(quote.expectedDuffs ?? Number(duffs));
    if (arrives >= need) return { duffs: Number(duffs), quote };
    duffs += need - arrives;
  }
  throw refusal;
}

/** The move for a payment that needs `need(landing)` duffs when it lands as `landing` coins, each an input
 * whose fee it brings too: a larger move can take another transition. `null` where Shielded can't make it, which is
 * `refused`'s to say of a quote that failed. */
export async function sizeLanding(api: Pick<Backend, "shieldedMoveQuote">, walletId: string, need: (landing: number) => bigint, refused: (e: unknown) => null = () => null): Promise<SizedMove | null> {
  let landing = 1;
  let duffs = need(landing);
  let move = await sizeMove(api, walletId, duffs).catch(refused);
  while (move && move.quote.transitions > landing) {
    landing = move.quote.transitions;
    const more = need(landing);
    if (more > duffs) move = await sizeMove(api, walletId, (duffs = more)).catch(refused);
  }
  return move;
}

/** What a payment of `amount` the Shielded balance funds shows in its review: the same amount, and as
 * its fee what `move` costs (nothing for Dash already on its way: `null`), the payment's own fee and what
 * is left beyond it. `coming`: what is on its way already, in duffs. More left than a small change (a card
 * that costs less than the one the Dash was moved for) comes back as change, less at most a small change:
 * which coins pay is the engine's choice, and the fee shown is the most any of them makes. With `change`, all that is left
 * comes back, and the fee is the payment's own. `mixed`: the Dash wallet holds fully mixed coins, which a payment that takes all it
 * can spend also spends. `order`: `FundingPlan`'s `made`, `counts` and `waits`. The signed payment never costs more, and spends nothing the review did not say. */
export function fundedEstimate(amount: number, short: Shortfall, move: SizedMove | null, mixed: boolean, coming = 0, order: Pick<FundingPlan, "made" | "counts" | "waits"> = {}, change?: KeepsChange): FundedEstimate {
  const arrives = move ? (move.quote.expectedDuffs ?? move.duffs) : 0;
  const cost = move ? Number((BigInt(move.quote.totalCredits) + CREDITS_PER_DUFF - 1n) / CREDITS_PER_DUFF) - arrives : 0;
  // Dash that lands as several coins may be spent with the small one the Dash wallet holds.
  const landsWhole = coming === 0 && move?.quote.transitions === 1;
  const held = landsWhole ? counted(short) : short.available;
  const beyond = Number(held - short.needed) + coming + arrives;
  const named = Number(short.needed) - amount;
  const most = named + Math.min(beyond, SMALL_CHANGE + FEE_ROOM);
  return {
    fee: cost + (change ? Math.min(most, Math.max(named, feeOf(change.inputs, change.outputs)) + DUST) : most),
    sizeBytes: 0,
    inputCount: 1,
    change: null,
    totalSent: amount,
    leftOver: 0,
    earlier: [],
    waitsForIncoming: false,
    spendsFullyMixed: mixed,
    fundedBy: move ? { credits: move.quote.credits, arrives, cost, ...order, grant: move.quote.grant } : { credits: null, arrives, cost, ...order, grant: null },
  };
}

/** What `spec` pays in all, when the Shielded balance may fund it: a contact, or address recipients, each paid in
 * full. `null`: a fee taken out of an amount. */
export function fundableAmount(spec: DraftSpec): number | null {
  const all = [spec.recipient, ...spec.more];
  return all.some(subtractsFee) ? null : all.reduce((sum, r) => sum + r.amount, 0);
}

export const spendsFrom = (status: ShieldedStatus | null): status is ShieldedStatus => !!status?.active && status.ready && !shieldedSpendsOff(status);

export type FundingApi = Pick<Backend, "shieldedStatus" | "shieldedMoveQuote" | "shieldedMove" | "coinjoinStatus" | "utxos" | "spendUnconfirmedChange" | "paymentSync" | "syncStatus" | "walletScanHeight">;

export const isFinal = (c: Utxo) => c.confirmations > 0 || c.instantLocked || c.chainLocked;

/** Shielded could pay, but this wallet's first scan is not done: nothing moved. */
export class ShieldedWaits extends PayFundingRefused {
  constructor() {
    super(t("errors.stillSyncing"));
  }
}

/** Throws while the wallet's first scan is not done. */
export const refuseUnscanned = async (api: Pick<Backend, "syncStatus" | "walletScanHeight">, walletId: string): Promise<void> => {
  if (!(await readScanned(api, walletId))) throw new ShieldedWaits();
};

/** The coins the engine may pick for a payment now, in duffs: for a swap with a memo (`swap`), none of the CoinJoin account's. */
const spendableCoins = async (api: Pick<Backend, "utxos" | "spendUnconfirmedChange">, walletId: string, swap = false): Promise<number[]> => {
  const anyOwn = await api.spendUnconfirmedChange().catch(() => true);
  return (await api.utxos(walletId, { includeLocked: false, fullyMixedOnly: false, minConfirmations: null })).filter((c) => c.spendable && !c.receivedUnconfirmed && !(swap && c.coinjoinAccount) && (anyOwn || isFinal(c))).map((c) => c.amount);
};

/** The estimate of a payment the Dash wallet refused as short (`refusal`) and the Shielded balance
 * covers, with what is already on its way counted in; `null` where it does not, or the refusal is another.
 * Throws where Dash would have to move and the wallet's first scan is not done. `made`: the moves already made for the payment as of the refusal. `keepsChange`: what is left comes back (`KeepsChange`). */
export async function estimateFunded(api: FundingApi, walletId: string, spec: DraftSpec, refusal: unknown, made: PurchaseMove[] = [], keepsChange = false): Promise<FundedEstimate | null> {
  const amount = fundableAmount(spec);
  const named = amount === null ? null : paymentShortfall(refusal, amount);
  if (amount === null || named === null) return null;
  const parts = made.filter((m) => m.arriving).map((m) => m.brings);
  const landing = parts.length;
  const own = counted(named) > 0n;
  const held = holds(named, landing) ? await spendableCoins(api, walletId, !!spec.memo).catch(() => null) : [];
  if (own && named.needed === BigInt(amount) && held === null) return null;
  /** The shortfall when the move lands as `landing` coins. */
  const shortOnce = (landing: number) => shortWith(named, amount, 1 + spec.more.length, held ?? [], landing);
  let short = shortOnce(Math.max(landing, 1));
  // A Dash wallet with nothing to spend has no mixed coin to spend; one whose coins can't be read is not funded.
  const mixed = short.available === 0n ? false : await api.coinjoinStatus(walletId).then((cj) => cj.balances.fullyMixed > 0, () => null);
  if (mixed === null) return null;
  const onWay = coming(made);
  const ofOrder = { made: brings(made), counts: Number(named.available) + onWay, ...(onWay > 0 && { waits: true as const }) };
  const rest = () => lacks(short) - BigInt(onWay);
  const change = (landing: number): KeepsChange | undefined => (keepsChange ? { inputs: (held?.length ?? 0) + landing, outputs: 1 + spec.more.length } : undefined);
  // The room was moved with the order's own move: what is left of it need not be whole, only pay the fee.
  if (comingPays(held, parts, named.available, amount, 1 + spec.more.length, memoFee(spec.memo)) || rest() <= 0n) return fundedEstimate(amount, short, null, mixed, onWay, ofOrder, change(landing));
  // What it holds may pay with it: nothing more moves on a guess.
  if (held === null) return null;
  const status = await api.shieldedStatus(walletId).catch(() => null);
  if (!spendsFrom(status) || BigInt(status.balance) < rest() * CREDITS_PER_DUFF) return null;
  const move = await sizeLanding(api, walletId, (more) => {
    short = shortOnce(landing + more);
    return rest();
  });
  // Refused before anything moves: the payment could not spend that many coins.
  if (!move || !spends(own ? held : [], landing + move.quote.transitions)) return null;
  await refuseUnscanned(api, walletId);
  return fundedEstimate(amount, short, move, mixed, onWay, ofOrder, change(landing + move.quote.transitions));
}

/** What a read of the wallet's Shielded status fails with when its records can't be read: whether a move is on its way
 * is not known then. With Platform off, or on a network without Shielded, it answers that it is not active instead. */
const PASSING = ["storage", "internal", "platform.unavailable"] as const;

/** `estimate`'s answer, or where the Dash wallet falls short and Shielded covers it, the payment as the review
 * shows it (`estimateFunded`). `purchase`: the payment, whose moves count. Where they can't be read, a Dash wallet
 * that falls short may still have Dash of theirs on its way: that is said, not the shortfall, unless
 * Shielded is not active. A wallet that locked or closed at either read says so. */
export async function estimateWithShielded(api: FundingApi & OrderApi, walletId: string, estimate: (spec: DraftSpec) => Promise<TxEstimate>, spec: DraftSpec, purchase: PurchaseIntent = ofBoth(spec), keepsChange = false): Promise<FundedEstimate> {
  let refusal: unknown;
  const ask = async (): Promise<{ paid: TxEstimate } | { refused: true }> => {
    try {
      return { paid: await estimate(spec) };
    } catch (e) {
      refusal = e;
      return { refused: true };
    }
  };
  const read = await withMoves(api, walletId, purchase, ask).catch(async (unread: unknown) => {
    const amount = fundableAmount(spec);
    if (amount === null || paymentShortfall(refusal, amount) === null) return null;
    const active = await api.shieldedStatus(walletId).then(
      (s) => s?.active === true,
      (e: unknown) => {
        const closed = [unread, e].find((read) => CLOSED.some((c) => hasCode(read, c)));
        if (closed) throw closed;
        return PASSING.some((c) => hasCode(e, c));
      },
    );
    if (active) throw unread;
    return null;
  });
  if (read && "paid" in read.answer) return read.answer.paid;
  const funded = read && (await estimateFunded(api, walletId, spec, refusal, read.made, keepsChange));
  if (!funded) throw refusal;
  return funded;
}

/** A refusal in words: of the move, or `ofPayment`, of the payment that waits for its Dash. */
export type FundingWords = (e: unknown, ofPayment?: boolean) => string;
export const fundingWords = ({ shown, mask }: Pick<ReturnType<typeof useFormats>, "shown" | "mask">, giftOrder = false): FundingWords => (e, ofPayment) =>
  ofPayment ? (giftOrder ? orderNotSentOutcome(e, shown.chain, shown.amountUnit) : notSentOutcome(e, () => failureText(e, shown.chain, shown.amountUnit))).text : shieldedErrorText(e, (c) => shown.withUnit(creditsToDuffs(c)), shown.withUnit, "out", false, false, false, false, { balance: mask, needed: mask });

/** A refusal whose words are read when they are shown: they follow the switch that hides balances. */
export function moveRefusal(read: () => string, moved = false) {
  return Object.defineProperty(new PayFundingRefused(read(), moved), "text", { get: read });
}

/** Runs `plan`'s move under `grantId`, then waits until the Dash wallet can pay `spec` (its own
 * estimate passes) or `until` (ms) comes: the estimate to sign against, and what a move made here cost.
 * Nothing moves where the Dash wallet can pay by now, or Dash on its way covers what it lacks. `said`: a
 * refusal of the move in words. Once Dash moved, a failure says where it is (`moved`). `purchase`: the payment, which
 * its move is kept with. */
export async function runFunding(
  api: FundingApi & OrderApi,
  walletId: string,
  estimate: (spec: DraftSpec) => Promise<TxEstimate>,
  spec: DraftSpec,
  plan: FundingPlan,
  grantId: string | null,
  until: number,
  said: FundingWords,
  wait: (ms: number) => Promise<void> = (ms) => new Promise((done) => setTimeout(done, ms)),
  moved: string = t("giftCards.funding.moved"),
  purchase: PurchaseIntent = ofBoth(spec),
  progressId?: number,
): Promise<{ estimate: TxEstimate; cost: number }> {
  const amount = fundableAmount(spec) ?? 0;
  const who = payer(walletId, purchase);
  const card = !sharesMoves(purchase);
  /** The Dash wallet's estimate once it can pay, or what it lacks. Throws any other refusal. */
  const ask = async (): Promise<{ paid: TxEstimate } | { short: Shortfall }> => {
    try {
      const paid = await estimate(spec);
      onTheWay.delete(who);
      return { paid };
    } catch (e) {
      const short = paymentShortfall(e, amount);
      if (short === null) throw e;
      return { short };
    }
  };
  const scanned = plan.credits === null || (await readScanned(api, walletId));
  const { answer, made } = await withMoves(api, walletId, purchase, ask);
  if ("paid" in answer) return { estimate: answer.paid, cost: 0 };
  const { available } = answer.short;
  // As the review counted it: each part still to land is a coin of the payment, and so are those the wallet holds.
  const parts = made.filter((m) => m.arriving).map((m) => m.brings);
  const held = holds(answer.short, parts.length) ? await spendableCoins(api, walletId, !!spec.memo).catch(() => null) : [];
  if (held === null && plan.credits !== null) throw new PayFundingRefused(t("pay.error.changed"));
  const outputs = 1 + spec.more.length;
  const short = shortWith(answer.short, amount, outputs, held ?? [], parts.length);
  // An order's own moves are the engine's to count: one an earlier payment made goes on, one refused since does not.
  const own = coming(made);
  // Whether a move went, the engine's list leaves open: known only of one this session saw through.
  const seen = onTheWay.get(who);
  onTheWay.delete(who);
  if (own > 0) sent(who, own, available, !seen || seen.unknown || own > seen.duffs);
  /** The payment pays with what is still coming, by the review's own rule (`estimateFunded`). */
  const covered = comingPays(held, parts, available, amount, outputs, memoFee(spec.memo)) || BigInt(arriving(who, available)) >= lacks(short);
  // The Dash the review counted on is not all coming any more: Platform refused a move since. Coins that can't be read may still pay.
  if (plan.credits === null && (!onTheWay.has(who) || (held !== null && !covered))) throw new PayFundingRefused(t("pay.error.changed"));
  let cost = 0;
  if (plan.credits !== null && grantId !== null && !covered) {
    const credits = plan.credits;
    if (!scanned) throw new ShieldedWaits();
    // The Dash wallet can spend less than the review saw, as after a rescan: the reviewed move would not pay.
    if (BigInt(arriving(who, available) + plan.arrives + FEE_ROOM) < lacks(short)) throw new PayFundingRefused(t("pay.error.changed"));
    // Asked before anything is given up or moved for the payment: the move itself is refused then too.
    const sync = api.paymentSync ? await api.paymentSync(walletId).catch(() => null) : "ready";
    const notReady = sync === null ? t("pay.sync.unread") : paymentSyncText(sync);
    if (notReady !== null) throw new PayFundingRefused(notReady);
    // Dash the review did not count on is in, as of a move an earlier version made for this card: all of
    // the reviewed move would be too much.
    const counts = Number(available) + arriving(who, available);
    if (plan.counts !== undefined && counts > plan.counts + FEE_ROOM) throw new PayFundingRefused(t("pay.error.changed"));
    // A move cut off part way is finished on its own once the app is open again: this payment moves what is
    // left of it, so that finish is given up first. One that ran since was not in the review, whether or
    // not the Dash of either is in by now.
    await api.stopPurchaseMoves(walletId, purchase.provider, purchase.order).catch((e: unknown) => unchecked(e, purchase));
    if (brings(await madeFor(api, walletId, purchase)) !== (plan.made ?? 0)) throw new PayFundingRefused(t("pay.error.changed"));
    let unknown = false;
    try {
      const outcome = await outsideShieldedSpend(walletId, () => api.shieldedMove(walletId, "core", credits, grantId, false, progressId, purchase, "payment"));
      unknown = moveSpend(outcome).state === "pending";
    } catch (e) {
      // Part of it went, or all of it may have (a hand-off with no answer): that Dash counts as on its
      // way, and this payment does not wait for what may be less than it needs.
      const went = e instanceof ShieldedMoveStopped ? creditsToDuffs(e.moved) : hasCode(e, "platform.broadcast_unknown") ? plan.arrives : 0;
      if (went === 0) throw moveRefusal(() => said(e));
      const lost = !(e instanceof ShieldedMoveStopped);
      sent(who, went, available, lost);
      const off = await syncStopped(api, walletId);
      if (!off) throw moveRefusal(() => `${said(e)} ${moved}`, true);
      // A part went: the refusal says how much, and what is still in Shielded.
      if (lost) throw new PayFundingRefused(stoppedAfterMove(true, card, off), true);
      throw moveRefusal(() => withRestart(said(e), off), true);
    } finally {
      shieldedSettled();
    }
    sent(who, plan.arrives, available, unknown);
    cost = plan.cost;
  }
  const end = Math.min(until, Date.now() + ARRIVAL_LIMIT_MS);
  for (;;) {
    const now = await ask().catch((e: unknown) => {
      const words = said(e, true);
      const note = movedNote(e, moved, words);
      throw moveRefusal(() => `${said(e, true)}${note}`, note !== "" || words.endsWith(orderNotSent()));
    });
    if ("paid" in now) return { estimate: now.paid, cost };
    // All of it is in and the Dash wallet is still short (a fee above the room moved for it): the next payment brings the rest.
    if (onTheWay.has(who) && arriving(who, now.short.available) === 0) throw new PayFundingRefused(t("pay.confirm.fundedAgain"), true);
    const off = await syncStopped(api, walletId);
    if (off) throw new PayFundingRefused(stoppedAfterMove(onTheWay.get(who)?.unknown ?? true, card, off), true);
    if (Date.now() + ARRIVAL_POLL_MS >= end) throw new PayFundingRefused(`${t("giftCards.funding.late")} ${moved}`, true);
    waitsForDash(progressId);
    await wait(ARRIVAL_POLL_MS);
  }
}

/** What a move brings from Shielded to the Dash wallet at most, in duffs: `undefined` while it is being
 * read, `null` where the wallet can't spend from Shielded, or its first scan is not done. Read only while `wanted` (a card the Dash
 * wallet is short for). */
export function useShieldedReach(walletId: string, wanted: boolean): number | null | undefined {
  const status = useShieldedStatus(walletId, false, wanted);
  const scanned = useWalletScanned(walletId, wanted);
  const usable = spendsFrom(status.data ?? null) && scanned !== false;
  const most = useShieldedMost(walletId, "core", wanted && usable);
  if (!wanted) return null;
  if (status.isPending || (usable && scanned === undefined) || (usable && most.isPending)) return undefined;
  return usable && most.data ? creditsToDuffs(most.data.whole) : null;
}

/** Whether the Shielded balance (`reach`, `useShieldedReach`) pays what `short` says the Dash wallet lacks. */
export function coveredWith(short: Shortfall, reach: number | null | undefined): boolean {
  return reach != null && BigInt(reach) >= lacks(short);
}

/** Whether `onWay` duffs on their way to the Dash wallet, moved for a payment of both balances, pay what `short` says it lacks. */
export const comingCovers = (onWay: number, short: Shortfall): boolean => BigInt(onWay) >= lacks(short);

/** What is on its way to the Dash wallet for a payment of both balances, in duffs. */
export const comingForBoth = async (api: Pick<Backend, "purchaseMoves">, walletId: string): Promise<number> => coming(await movesOf(api, walletId, JOINT));

/** A payment of `spec` by both balances, as its moves are kept. */
const ofBoth = (spec: DraftSpec): PurchaseIntent => ({ ...JOINT, duffs: fundableAmount(spec) ?? 0 });

/** What Shielded holds, in duffs, while it waits only for the wallet's first scan; else 0. */
export function useShieldedWaiting(walletId: string, wanted: boolean): number {
  const status = useShieldedStatus(walletId, false, wanted).data ?? null;
  return useWalletScanned(walletId, wanted) === false && spendsFrom(status) ? creditsToDuffs(status.balance) : 0;
}

type AddsApi = Pick<Backend, "syncStatus" | "walletScanHeight" | "shieldedStatus" | "shieldedMost" | "shieldedMoveQuote" | "utxos" | "spendUnconfirmedChange">;

/** `shieldedAdds`; throws where it can't be read. */
async function readAdds(api: AddsApi, walletId: string, alone: boolean): Promise<number> {
  if (!spendsFrom(await api.shieldedStatus(walletId)) || !(await readScanned(api, walletId))) return 0;
  const most = BigInt((await api.shieldedMost(walletId, "core")).whole) / CREDITS_PER_DUFF;
  if (most <= 0n) return 0;
  const { expectedDuffs, transitions } = await api.shieldedMoveQuote(walletId, "core", String(most * CREDITS_PER_DUFF));
  const spent = spends(alone ? [] : await spendableCoins(api, walletId), transitions);
  if (!spent) return 0;
  // Each transition's arrival is rounded down to a duff on its own, so a move sized for the same Dash can need a duff more for each.
  return Math.max(0, (expectedDuffs ?? 0) - transitions - FEE_ROOM - feeBeyondRoom(spent.coins + transitions) - spent.left);
}

/** What Shielded can put into one payment at most, in duffs, on top of all the Dash wallet holds or `alone`: what
 * the largest move brings, less the room for the payment's fee. 0 where the wallet can't spend from Shielded, its
 * first scan is not done, or it can't be read. */
export const shieldedAdds = (api: AddsApi, walletId: string, alone = false): Promise<number> => readAdds(api, walletId, alone).catch(() => 0);

/** What Shielded pays of one payment at most, in duffs (`shieldedAdds`): all of it, or beside the Dash wallet. */
export interface ShieldedLimits {
  alone: number;
  joint: number;
}

/** Max's limits, for a form to refuse at. `undefined` while being read. `reach`: `useShieldedReach`'s, `own`: what the Dash wallet can spend; read again as either changes. */
export function useShieldedLimits(walletId: string, reach: number | null | undefined, own: number | undefined): ShieldedLimits | undefined {
  const b = useBackend();
  const limits = useQuery({
    queryKey: [...keys.shieldedMost(walletId, "core"), "limits", reach, own],
    queryFn: async (): Promise<ShieldedLimits> => {
      const [alone, joint] = await Promise.all([readAdds(b, walletId, true), readAdds(b, walletId, false)]);
      return { alone, joint };
    },
    enabled: !!reach,
    retry: false,
    // The last limits stay while a new block or coin has them read again.
    placeholderData: (last, query) => (query?.queryKey[3] === walletId ? last : undefined),
  });
  if (reach === undefined) return undefined;
  if (!reach) return { alone: 0, joint: 0 };
  // Unread, the balance less the room for the fee: the review reads it again.
  const most = Math.max(0, reach - FEE_ROOM);
  return limits.isError ? { alone: most, joint: most } : limits.data;
}

/** A checkout's draft that also pays with the Shielded balance: where the Dash wallet falls short and
 * Shielded covers it, `estimate` answers with the payment as the review shows it (`fundedEstimate`), and
 * `funding` names the move the confirm sheet runs before it signs. `expiresAt`: when the order's quote
 * closes (UNIX seconds, 0 for never); nothing waits for the Dash past it. `moved`: where the Dash is, and what
 * to do, once it moved and the payment was not sent; a gift card's words by default. `purchase`: the gift card
 * order paid, which its move is kept with; without one, a payment of both balances. `keepsChange`: `estimateFunded`'s. */
export function useShieldedFunding<T extends DraftApi>(walletId: string, draft: T, network: NetworkInfo, expiresAt: number, { moved, purchase, keepsChange = false }: { moved?: string; purchase?: PurchaseIntent; keepsChange?: boolean } = {}): T {
  const b = useBackend();
  const client = useQueryClient();
  const fmt = useFormats(network);
  const live = useRef({ draft, expiresAt, fmt, moved, purchase });
  live.current = { draft, expiresAt, fmt, moved, purchase };
  // A payment refused for the wallet's first scan is estimated again once that is done.
  const scanned = useWalletScanned(walletId);
  const waited = useRef<string | null>(null);
  useEffect(() => {
    if (scanned === false) waited.current = walletId;
    else if (scanned && waited.current === walletId) {
      waited.current = null;
      void client.invalidateQueries({ queryKey: keys.coinsAll(walletId) });
    }
  }, [client, scanned, walletId]);
  const { estimate } = draft;
  const funded = useMemo(() => {
    const said: FundingWords = (e, ofPayment) => fundingWords(live.current.fmt, paysGiftOrder(live.current.draft))(e, ofPayment);
    return {
      estimate: (spec: DraftSpec): Promise<TxEstimate> => estimateWithShielded(b, walletId, estimate, spec, live.current.purchase, keepsChange),
      funding: (shown: FundedEstimate, spec: DraftSpec): PayFunding | null => {
        const plan = shown.fundedBy;
        if (!plan) return null;
        // A quote with no end of its own waits as long as any payment may.
        const until = () => (live.current.expiresAt > 0 ? live.current.expiresAt * 1000 : Infinity);
        return {
          grant: plan.grant,
          cost: plan.cost,
          moved: live.current.moved ?? t("giftCards.funding.moved"),
          // A payment that was not sent is estimated anew: what moved changes what the next one needs.
          run: (grantId, progressId) =>
            runFunding(b, walletId, (s) => live.current.draft.estimate(s), spec, plan, grantId, until(), said, undefined, live.current.moved, live.current.purchase, progressId).catch((e: unknown) => {
              void client.invalidateQueries({ queryKey: keys.coinsAll(walletId) });
              throw e;
            }),
        };
      },
    };
  }, [b, client, walletId, estimate, keepsChange]);
  return useMemo(() => ({ ...draft, ...funded }), [draft, funded]);
}
