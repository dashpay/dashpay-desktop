// A swap's deposit or a merchant's payment request paid from the Shielded balance alone. All it takes moves
// from Shielded to one of the wallet's own Dash addresses, and the payment is signed with the coins that
// landed there and no other: nothing of the Dash wallet's is spent with them, or linked to them.
// Dash moved for a payment that has not spent it is the next one's, which moves only what it lacks: the engine keeps
// each move and its address, which no other move pays (paymentMoves.ts), and the coins there say what is left of it.
// Only which payment waits for which Dash is this session's.

import type { Backend } from "../../api/backend";
import { hasCode } from "../../api/backend";
import type { AppError, OutPoint, PurchaseMove, TxEstimate, Utxo } from "../../api/generated/types";
import { creditsToDuffs } from "../../api/pending";
import { onWalletRemoved } from "../../api/walletRemoved";
import { t } from "../../i18n";
import { waitsForDash } from "../../payments/sendSteps";
import { moveSpend, outsideShieldedSpend, ShieldedMoveStopped, shieldedSettled } from "../../shielded/flow";
import {
  ARRIVAL_LIMIT_MS, ARRIVAL_POLL_MS, bringsMore, coinsPay, FEE_ROOM, feeBeyondRoom, fundableAmount, fundedEstimate, isFinal, MAX_INPUTS, memoFee, MOVE_ROUNDS, moveRefusal, paymentShortfall, refuseUnscanned, sizeLanding, spendsFrom, unchecked,
  type FundedEstimate, type FundingApi, type FundingPlan, type FundingWords, type OrderApi,
} from "../giftCards/funding";
import { movedNote, PayFundingRefused } from "./model";
import { ALONE, movesOf } from "./paymentMoves";
import { stoppedAfterMove, syncStopped, withRestart } from "./paymentSync";
import type { DraftSpec } from "./useDraft";

/** The payment that waits for Dash at an address, or is about to sign with it: no other one counts on it, unless a
 * lock cut that payment short. */
interface Holder {
  cut(): boolean;
}
/** A move that has not answered: its address is one not in `known`. `lost`: where its Dash is, for the payment after
 * one a lock cut short. */
interface Moving {
  known: ReadonlySet<string>;
  holder: Holder;
  lost: string;
}
/** What a payment cut short is refused with before anything moved for it. */
export const CUT: AppError = { code: "send.cancelled", message: "The payment ended.", data: null };

const holders = new Map<string, Map<string, Holder>>();
const moving = new Map<string, Set<Moving>>();
/** The addresses all of whose Dash is known to have been moved. */
const whole = new Set<string>();
const heldOf = (walletId: string) => holders.get(walletId) ?? holders.set(walletId, new Map()).get(walletId)!;
const movingOf = (walletId: string) => moving.get(walletId) ?? moving.set(walletId, new Set()).get(walletId)!;

/** Another payment waits for the Dash at `address`, or its move may be the one that pays it. */
export function isHeld(walletId: string, address: string): boolean {
  const holder = heldOf(walletId).get(address);
  return holder ? !holder.cut() : [...movingOf(walletId)].some((m) => !m.holder.cut() && !m.known.has(address));
}

/** The wallet was removed: one added again with its id begins anew. */
export const forgetAsides = (walletId: string) => void [holders, moving].forEach((of) => of.delete(walletId));
onWalletRemoved(forgetAsides);

/** Tests: no payment waits for anything (a fresh app). */
export const resetAsides = () => void [holders, moving, whole].forEach((of) => of.clear());

/** What a payout costs at most, in duffs (dw-engine `UNLOCK_FEE`): a coin may bring that much more than its move says. */
const PAYOUT_FEE = 190;

const ALL = { includeLocked: true, fullyMixedOnly: false, minConfirmations: null } as const;
const sum = (coins: readonly Utxo[]) => coins.reduce((n, c) => n + c.amount, 0);

/** What a move brought to `address` so far: not a coin someone else sent there that could still go. */
const brought = (coins: readonly Utxo[], address: string) => coins.filter((c) => c.address === address && !c.receivedUnconfirmed);

type LeftApi = Pick<Backend, "purchaseMoves" | "utxos" | "spendUnconfirmedChange">;
type AloneApi = FundingApi & OrderApi;

/** Dash an earlier move left at the address it paid. */
export interface Left {
  address: string;
  /** The coins there a payment may spend, and each part still to come, in duffs; none that brings less than it costs. */
  duffs: number[];
  /** What of it is still on its way, in duffs. */
  coming: number;
  /** Those of `duffs` a payment may spend now: in, and final where the wallet spends nothing before. */
  ready: number[];
  /** The payment it was moved for may have been sent. */
  maybePaid: boolean;
}

const total = (duffs: readonly number[]) => duffs.reduce((n, d) => n + d, 0);
const arriving = (moves: readonly PurchaseMove[]) => moves.filter((m) => m.arriving).map((m) => m.brings);

/** `parts` still to come less those whose coins (`waits`) are there and not to be spent yet. */
function yetToCome(parts: number[], waits: number[]): number[] {
  const rest = parts.sort((a, b) => a - b);
  // A part brings at least what the engine says, the fee of its payout more at most.
  for (const coin of waits.sort((a, b) => b - a)) rest.splice(Math.max(0, rest.findLastIndex((d) => d <= coin)), 1);
  return rest;
}

/** The moves made for the payments of `of`, and what is left of them, as of one moment. */
async function readLeft(api: LeftApi, walletId: string, of: Parameters<typeof movesOf>[2]): Promise<{ left: Left[]; moves: PurchaseMove[] }> {
  for (let round = 1; ; round++) {
    const moves = await movesOf(api, walletId, of).catch((e: unknown) => unchecked(e, of));
    if (moves.length === 0) return { left: [], moves };
    const [coins, anyOwn] = await Promise.all([api.utxos(walletId, ALL), api.spendUnconfirmedChange().catch(() => false)]);
    // One that lands between the two reads is in both: read again, or in the end counted twice, never missed.
    if (round < MOVE_ROUNDS && total(arriving(await movesOf(api, walletId, of).catch((e: unknown) => unchecked(e, of)))) !== total(arriving(moves))) continue;
    const left = [...new Set(moves.map((m) => m.address))].map((address) => {
      const parts = moves.filter((m) => m.address === address);
      const there = brought(coins, address);
      const usable = (c: Utxo) => anyOwn || isFinal(c);
      const waits = there.filter((c) => !usable(c)).map((c) => c.amount);
      const coming = yetToCome(arriving(parts), waits);
      // A coin there and not usable is a payment's already, being signed or sent.
      const duffs = [...there.filter((c) => c.spendable).map((c) => c.amount), ...coming].filter(bringsMore);
      const ready = there.filter((c) => c.spendable && usable(c)).map((c) => c.amount).filter(bringsMore);
      return { address, duffs, coming: total(coming), ready, maybePaid: parts.some((m) => m.maybePaid) };
    });
    return { left, moves };
  }
}

/** What is left of the moves made for the payments of `of`. */
export const leftOf = (api: LeftApi, walletId: string, of: Parameters<typeof movesOf>[2] = ALONE): Promise<Left[]> => readLeft(api, walletId, of).then(({ left }) => left);

/** What a payment of `amount` to `outputs` recipients, with a memo that costs `memo`, takes of `left`, none of it another payment's: one move's Dash
 * where that pays it, one that is all in first, else all there is, whether or not (`pays`) that is enough. `waits`: what can be spent of it now is not, and more comes. */
function takes(walletId: string, left: readonly Left[], amount: number, outputs: number, memo = 0): { addresses: string[]; duffs: number[]; pays: boolean; waits: boolean } {
  const free = left.filter((l) => l.duffs.length > 0 && !isHeld(walletId, l.address));
  const enough = free.filter((l) => coinsPay(l.duffs, amount, outputs, memo));
  const one = enough.find((l) => l.coming === 0) ?? enough[0];
  const taken = one ? [one] : free;
  const duffs = taken.flatMap((l) => l.duffs);
  const ready = taken.flatMap((l) => l.ready);
  return { addresses: taken.map((l) => l.address), duffs, pays: coinsPay(duffs, amount, outputs, memo), waits: ready.length < duffs.length && !coinsPay(ready, amount, outputs, memo) };
}

/** Whether Dash earlier moves left (`left`) pays `duffs`, with what a move from Shielded can add (`more`) or without. */
export function asideCovers(walletId: string, left: readonly Left[], duffs: number, more = 0): boolean {
  const { addresses, pays } = takes(walletId, left, Math.max(0, duffs - more), 1);
  return addresses.length > 0 && pays;
}

/** What `spec` takes of earlier moves (`takes`), and those moves. Throws where that can't be known: unread, or not enough
 * while a move a lock cut short has not answered and may still bring more. */
async function leftFor(api: LeftApi, walletId: string, amount: number, spec: DraftSpec) {
  const { left, moves } = await readLeft(api, walletId, ALONE);
  const taken = takes(walletId, left, amount, 1 + spec.more.length, memoFee(spec.memo));
  const open = [...movingOf(walletId)].find((m) => m.holder.cut());
  if (!taken.pays && open) throw new PayFundingRefused(open.lost, true);
  return { ...taken, moves };
}

/** `spec` as Shielded pays it alone, as the review shows it; `null` where it can't. Throws where Dash an earlier
 * move left can't be read: a review that moved it again would be wrong; and where Dash would have to move and the
 * wallet's first scan is not done. `keepsChange`: what is left comes back (`KeepsChange`). `refused`: whether a read
 * that failed says that Shielded can't. */
export async function estimateAlone(api: AloneApi, walletId: string, spec: DraftSpec, keepsChange = false, refused: (e: unknown) => null = () => null): Promise<FundedEstimate | null> {
  const amount = fundableAmount(spec);
  if (amount === null) return null;
  const { duffs, pays, waits } = await leftFor(api, walletId, amount, spec);
  const own = total(duffs);
  /** The payment as it spends what earlier moves left and `landing` coins more. */
  const short = (landing: number) => ({ needed: BigInt(amount + feeBeyondRoom(duffs.length + landing, 1 + spec.more.length)), available: 0n, quoted: true });
  const alone = (e: FundedEstimate): FundedEstimate => ({ ...e, fundedBy: { ...e.fundedBy!, alone: true, ...(!pays && own > 0 && { left: own }), ...(waits && { waits }) } });
  const change = (landing: number) => (keepsChange ? { inputs: duffs.length + landing, outputs: 1 + spec.more.length } : undefined);
  if (pays) return alone(fundedEstimate(amount, short(0), null, false, own, {}, change(0)));
  const status = await api.shieldedStatus(walletId).catch(refused);
  // More than it holds takes no quote, which is read from the network.
  if (!spendsFrom(status) || BigInt(status.balance) < (short(1).needed - BigInt(own)) * 1000n) return null;
  const move = await sizeLanding(api, walletId, (landing) => short(landing).needed + BigInt(FEE_ROOM - own), refused);
  if (!move) return null;
  await refuseUnscanned(api, walletId);
  return alone(fundedEstimate(amount, short(move.quote.transitions), move, false, own, {}, change(move.quote.transitions)));
}

/** Moves `plan`'s Dash for the payment that asked: the address it goes to. Another payment does not count on it, from
 * before the move, and one a lock cut short leaves word that Dash is on its way. `before`: the moves as that payment
 * counted them. */
async function moveAside(api: AloneApi, walletId: string, amount: number, plan: FundingPlan, before: PurchaseMove[], grantId: string, holder: Holder, said: FundingWords, moved: string, progressId?: number): Promise<string> {
  await refuseUnscanned(api, walletId);
  const known = new Set(before.map((m) => m.address));
  if (before.length > 0) {
    // The wallet finishes a move cut off part way on its own: this payment moves all it lacks, so that rest stays.
    await api.stopPurchaseMoves(walletId, ALONE.provider, ALONE.order).catch((e: unknown) => unchecked(e, ALONE));
    // One it finished since: that Dash may be enough.
    const now = await movesOf(api, walletId, ALONE).catch((e: unknown) => unchecked(e, ALONE));
    if (now.filter((m) => known.has(m.address)).length !== before.length) throw new PayFundingRefused(t("pay.error.changed"));
  }
  if (holder.cut()) throw CUT;
  const mine: Moving = { known, holder, lost: moved };
  movingOf(walletId).add(mine);
  try {
    const outcome = await outsideShieldedSpend(walletId, () => api.shieldedMove(walletId, "core", plan.credits!, grantId, false, progressId, { ...ALONE, duffs: amount }, "payment"));
    const { address } = outcome.view;
    if (moveSpend(outcome).state !== "pending") whole.add(address);
    // Cut short, its Dash may be the next one's already.
    if (!holder.cut()) heldOf(walletId).set(address, holder);
    return address;
  } catch (e) {
    // Only what went, or may have, counts: a refused move brings nothing.
    const went = e instanceof ShieldedMoveStopped ? creditsToDuffs(e.moved) : hasCode(e, "platform.broadcast_unknown") ? plan.arrives : 0;
    if (went === 0) throw e;
    const off = await syncStopped(api, walletId);
    if (!off) throw moveRefusal(() => `${said(e)} ${moved}`, true);
    // A part went: the refusal says how much, and what is still in Shielded.
    if (e instanceof ShieldedMoveStopped) throw moveRefusal(() => withRestart(said(e), off), true);
    throw new PayFundingRefused(stoppedAfterMove(true, false, off), true);
  } finally {
    movingOf(walletId).delete(mine);
    shieldedSettled();
  }
}

/** Runs `plan`'s move under `grantId`, or takes Dash earlier ones left, and waits for its coins until `until`
 * (ms): `spendOnly` holds the payment to them. The answer is its estimate then, what a move made here cost, and
 * `release`, for when the payment is signed (its coins are the engine's to hold then) or given up. `said`: a refusal
 * in words; `moved`: where the Dash is once it moved and the payment was not sent. `draft.cut`: a lock ended the
 * payment, and its Dash is the next one's. */
export async function runAlone(
  api: AloneApi,
  walletId: string,
  draft: { spendOnly(coins: OutPoint[]): Promise<void>; estimate(spec: DraftSpec): Promise<TxEstimate>; cut?(): boolean },
  spec: DraftSpec,
  plan: FundingPlan,
  grantId: string | null,
  until: number,
  said: FundingWords,
  moved: string,
  wait: (ms: number) => Promise<void> = (ms) => new Promise((done) => setTimeout(done, ms)),
  progressId?: number,
): Promise<{ estimate: TxEstimate; cost: number; release: () => void }> {
  const amount = fundableAmount(spec) ?? 0;
  const refuse = (e: unknown): never => {
    throw e instanceof PayFundingRefused ? e : moveRefusal(() => said(e));
  };
  const found = await leftFor(api, walletId, amount, spec).catch(refuse);
  const moves = !found.pays;
  const addresses = [...found.addresses];
  const left = total(found.duffs);
  /** What earlier moves left beyond what the review counted: at most the payouts' fees. */
  const more = left - (plan.left ?? 0);
  const asReviewed = more >= 0 && more <= PAYOUT_FEE * found.duffs.length;
  // Another payment took it, or it went or grew since the review.
  if (addresses.some((a) => isHeld(walletId, a)) || (moves && (plan.credits === null || grantId === null || !asReviewed))) throw new PayFundingRefused(t("pay.error.changed"));
  const holder: Holder = { cut: () => draft.cut?.() ?? false };
  for (const a of addresses) heldOf(walletId).set(a, holder);
  // Once another payment took it, this one's end is none of its business.
  const release = () => {
    for (const [a, by] of heldOf(walletId)) if (by === holder) heldOf(walletId).delete(a);
  };
  const uncut = () => {
    if (holder.cut()) throw new PayFundingRefused(moved, true);
  };
  try {
    if (moves) addresses.push(await moveAside(api, walletId, amount, plan, found.moves, grantId!, holder, said, moved, progressId).catch(refuse));
    uncut();
    const expected = left + (moves ? plan.arrives : 0);
    const anyOwn = await api.spendUnconfirmedChange().catch(() => false);
    const end = Math.min(until, Date.now() + ARRIVAL_LIMIT_MS);
    for (let landed = 0; ; ) {
      const all = await api.utxos(walletId, ALL).catch((e: unknown) => {
        if (hasCode(e, "vault.locked")) throw new PayFundingRefused(moved, true);
        return [];
      });
      uncut();
      const there = addresses.flatMap((a) => brought(all, a));
      landed = Math.max(landed, sum(there));
      // With "Spend unconfirmed funds" off, the wallet spends no coin before it is final: coins named one by one skip the engine's own rule.
      const coins = there.filter((c) => c.spendable && (anyOwn || isFinal(c)) && bringsMore(c.amount)).sort((a, b) => b.amount - a.amount).slice(0, MAX_INPUTS);
      if (sum(coins) >= amount) {
        try {
          await draft.spendOnly(coins.map((c) => c.outpoint));
          const estimate = await draft.estimate(spec);
          uncut();
          return { estimate, cost: moves ? plan.cost : 0, release };
        } catch (e) {
          uncut();
          // Short of the fee: a later transition's coin is still to land.
          if (paymentShortfall(e, amount) === null) {
            const note = movedNote(e, moved);
            throw moveRefusal(() => `${said(e, true)}${note}`, note !== "");
          }
        }
      }
      const off = await syncStopped(api, walletId);
      if (off) throw new PayFundingRefused(stoppedAfterMove(!addresses.every((a) => whole.has(a)) && landed < expected, false, off), true);
      if (Date.now() + ARRIVAL_POLL_MS >= end) throw new PayFundingRefused(`${t("giftCards.funding.late")} ${moved}`, true);
      waitsForDash(progressId);
      await wait(ARRIVAL_POLL_MS);
    }
  } catch (e) {
    release();
    throw e;
  }
}
