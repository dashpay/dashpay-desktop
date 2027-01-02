// Which balance pays a swap's deposit, a merchant's payment request or a payment from Send. The user picks the
// Shielded balance or the Dash wallet, or leaves it to the wallet: one balance that pays all of it, Shielded first,
// and both only where neither does. (Send first tries the ways that pay from Shielded without this: sendFunds.ts.)

import { useMemo, useRef } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { hasCode, type Backend } from "../../api/backend";
import type { NetworkInfo, Recipient, TxEstimate } from "../../api/generated/types";
import { subscribeWalletGate, walletGateClosed } from "../../api/lockGate";
import { keys, PENDING_MOVE_REFETCH_MS, useBackend, useShieldedMost, useShieldedStatus } from "../../api/queries";
import { t } from "../../i18n";
import { creditsToDuffs } from "../../api/pending";
import { pendingShortfall } from "../../format/spendable";
import { listed } from "../../network/choice";
import { shieldedSpendsOff } from "../../shielded/spends";
import { useFormats } from "../ShieldedSheet";
import {
  comingCovers, comingForBoth, FEE_ROOM, fundableAmount, fundingWords, paymentShortfall, SMALL_CHANGE, useShieldedFunding, useShieldedLimits, useShieldedReach, useShieldedWaiting, ShieldedWaits,
  shieldedAdds, spendsFrom, type FundedEstimate, type FundingWords, type ShieldedLimits,
} from "../giftCards/funding";
import { sourceLabel, type FromRow } from "./fromBalance";
import { PayFundingRefused, subtractsFee, type PayFunding } from "./model";
import { comesBack, comesWait, paysAll, refuseAtStart, refuseWhileBack, saysNo, ShieldedComes, shieldedWaitWords, useAskAgain, useShieldedComing } from "./shieldedComes";
import { asideCovers, CUT, estimateAlone, leftOf, runAlone, type Left } from "./shieldedAlone";
import type { DraftApi, DraftSpec } from "./useDraft";

export type FundsChoice = "auto" | "shielded" | "core";
export type PaidFrom = "shielded" | "core" | "both";

export interface PayFunds {
  choice: FundsChoice;
  /** Each balance, in duffs: the Dash wallet's, `undefined` while unread; what Shielded brings, `undefined` while
   * unread, `null` where it can't pay. */
  own: number | undefined;
  reach: number | null | undefined;
  /** What Shielded pays of a payment at most, its fee left out; `undefined` while unread. */
  limits: ShieldedLimits | undefined;
  /** What Shielded holds, in duffs, while it can't pay only because the wallet's first scan is not done; else 0. */
  waiting?: number;
  /** What the chosen balance pays at most: Shielded's part with its fee left out, the Dash wallet's before the
   * fee; `undefined` while a balance it needs is unread, or Shielded, picked, waits (`waiting`). */
  available: number | undefined;
  /** What the choice left to the wallet would pay at most. */
  any: number | undefined;
  /** The balance whose Max is the choice's: where both together pay less than one, that one. */
  maxFrom: FundsChoice;
  /** Both balances may pay together. */
  joined: boolean;
  /** Dash an earlier payment moved from Shielded is still there or on its way, or that can't be read: the next payment
   * takes it before anything more moves. `undefined` while it is being read. */
  left?: boolean;
  /** This wallet can spend from Shielded: there is a choice to offer. */
  offered: boolean;
  /** Changes with what is still to come to Shielded: an estimate made before says nothing after. */
  comes?: string;
  /** Why a payment of `duffs` left to the wallet waits for Shielded, in words; `null` where it doesn't. */
  starts?(duffs: number): string | null;
  /** What is known of the balances without Shielded's turn. */
  asRead?: PayFunds;
  /** Whether `duffs` is more than the choice pays. Never while Shielded is still being read, or while Dash an
   * earlier move brought covers it. */
  short(duffs: number): boolean;
  /** What pays `duffs`; `null` where nothing does, or while unread. */
  from(duffs: number): PaidFrom | null;
  /** What would, were the choice left to the wallet. */
  fromAny(duffs: number): PaidFrom | null;
}

/** `joined`: both balances may pay together (not while CoinJoin holds the Dash wallet to a budget). */
export function payFunds(
  { choice, own, reach, limits, offered, waiting = 0, joined = true }: Pick<PayFunds, "choice" | "own" | "reach" | "limits" | "offered" | "waiting"> & { joined?: boolean },
  /** Dash an earlier move from Shielded brought covers `duffs`: with nothing else, or with the Dash wallet's own. */
  covered: { alone(duffs: number): boolean; joined(duffs: number): boolean } = { alone: () => false, joined: () => false },
): PayFunds {
  const { alone, joint } = limits ?? { alone: 0, joint: 0 };
  // A small change in the Dash wallet is left out of a payment Shielded funds (funding.ts `counted`).
  const both = own !== undefined && joined && own > SMALL_CHANGE ? own + joint : 0;
  // What Shielded adds is still being read: the Dash wallet's figure alone would say too little.
  const any = own === undefined || (offered && limits === undefined) ? undefined : Math.max(own, alone, both);
  const most = choice === "core" ? own : choice === "shielded" ? (limits === undefined ? undefined : alone) : any;
  const available = waiting > 0 && choice === "shielded" ? undefined : most;
  const pays = (by: FundsChoice) => (duffs: number): PaidFrom | null => {
    if (by !== "core" && (alone >= duffs || covered.alone(duffs))) return "shielded";
    if (by === "shielded" || own === undefined || (by === "auto" && limits === undefined)) return null;
    if (own >= duffs) return "core";
    return by === "auto" && (both >= duffs || covered.joined(duffs)) ? "both" : null;
  };
  return {
    choice, own, reach, limits, available, any, offered, waiting, joined,
    maxFrom: choice !== "auto" ? choice : alone > Math.max(own ?? 0, both) ? "shielded" : joined ? "auto" : "core",
    short: (duffs) => most !== undefined && duffs > most && (choice === "core" || (limits !== undefined && !covered.alone(duffs) && (choice === "shielded" || !covered.joined(duffs)))),
    from: pays(choice),
    fromAny: pays("auto"),
  };
}

/** The picked balance's own tile says why it can't pay: the form does not say it again. */
export const tileSays = (funds: PayFunds, problem: string | null): boolean => !!funds.waiting && funds.choice === "shielded" && problem === t("errors.stillSyncing");

/** Why the choice does not pay `duffs` (`short`), in words where they are not the form's own: Shielded, which holds
 * enough, waits for the wallet's first scan; or what is still confirming in the Dash wallet (`pending`) would do. */
export function fundsRefusal(funds: PayFunds, duffs: number, pending: number, format: (duffs: number) => string): { why: "syncing" | "confirming"; text: string } | { why: "short"; text: null } {
  const starts = funds.starts?.(duffs) ?? null;
  if (starts !== null) return { why: "syncing", text: starts };
  if (funds.asRead) return fundsRefusal(funds.asRead, duffs, pending, format);
  const { choice, joined, waiting = 0, own = 0 } = funds;
  const held = choice === "core" ? 0 : choice === "shielded" ? waiting : joined ? own + waiting : waiting;
  if (waiting > 0 && duffs <= held) return { why: "syncing", text: t("errors.stillSyncing") };
  const confirming = choice === "shielded" ? null : pendingShortfall(duffs, funds.available ?? 0, pending, format);
  return confirming === null ? { why: "short", text: null } : { why: "confirming", text: confirming };
}

/** What earlier moves from Shielded left for a payment: `alone` for one Shielded makes, `coming` for both balances'. */
function useMoved(walletId: string, wanted: boolean): { alone: Left[]; coming: number; left?: boolean } {
  const b = useBackend();
  const { data: moved, isError } = useQuery({
    queryKey: [...keys.paymentMoves(walletId), "form"],
    queryFn: async () => {
      const [alone, coming] = await Promise.all([leftOf(b, walletId), comingForBoth(b, walletId)]);
      return { alone, coming };
    },
    enabled: wanted,
    refetchInterval: ({ state: { data, status } }) => (status === "error" || (data && (data.coming > 0 || data.alone.some((l) => l.coming > 0))) ? PENDING_MOVE_REFETCH_MS : false),
    retry: false,
  });
  return moved ? { ...moved, left: isError || moved.coming > 0 || moved.alone.some((l) => l.duffs.length > 0) } : isError ? { ...NOTHING_MOVED, left: true } : NOTHING_MOVED;
}
const NOTHING_MOVED = { alone: [], coming: 0 };

/** `own`: what the Dash wallet can put into the payment. `wanted`: one is being entered. `first` as in `useShieldedComing`. */
export function usePayFunds(walletId: string, choice: FundsChoice, own: number | undefined, wanted: boolean, joined = true, first = false): PayFunds {
  const status = useShieldedStatus(walletId, false, wanted).data;
  const coming = useShieldedComing(walletId, wanted, { first });
  // Nothing is known of it before its first look: neither what it holds nor that it holds nothing.
  const read = useShieldedReach(walletId, wanted);
  // Nor while what it pays at most couldn't be read: the Dash wallet's figure alone would say too little.
  const known = !coming?.start;
  const most = useShieldedMost(walletId, "core", wanted && known && spendsFrom(status ?? null));
  useAskAgain(most, wanted && known);
  const unread = most.isError;
  const reach = unread ? undefined : read;
  const limits = useShieldedLimits(walletId, reach, own);
  const waiting = useShieldedWaiting(walletId, wanted);
  const moved = useMoved(walletId, wanted);
  const offered = wanted && (!known || (!!status?.active && !shieldedSpendsOff(status)));
  const comes = JSON.stringify(coming ?? null);
  const covered = {
    alone: (duffs: number) => asideCovers(walletId, moved.alone, duffs, limits?.alone),
    joined: (duffs: number) => comingCovers(moved.coming, { needed: BigInt(duffs), available: BigInt(own ?? 0), quoted: false }),
  };
  // A choice made while Shielded was offered does not outlive it.
  const given = { choice: offered ? choice : "auto", own, offered, waiting, joined } as const;
  const asRead = { ...payFunds({ ...given, reach, limits }, covered), left: moved.left, comes };
  if (known) {
    // Short only until Dash that is still to come to Shielded is there.
    const all = comesBack(status ?? null) === 0 || given.choice === "core" ? 0 : creditsToDuffs(status!.balance) + comesBack(status!) + (given.choice === "auto" && joined ? (own ?? 0) : 0);
    const wait = comesWait(status);
    return all === 0 ? asRead : { ...asRead, starts: (duffs) => (duffs <= all && asRead.short(duffs) ? shieldedWaitWords(wait === "back" ? "backLong" : wait) : null) };
  }
  const unknown = { ...payFunds({ ...given, reach: undefined, limits: undefined }, covered), left: moved.left, comes };
  const start = coming!.start as "start" | "unread";
  // Before the wallet's own scan is done, what Shielded holds is known, and so is what is too much for it.
  const turn = (duffs: number) => !status?.ready || paysAll(status, duffs);
  const after = status?.ready ? asRead : unknown;
  return {
    ...unknown,
    ...(status?.ready && { asRead }),
    starts: (duffs) => (given.choice === "auto" && duffs > 0 && turn(duffs) ? shieldedWaitWords(start) : null),
    short: (duffs) => (given.choice === "auto" && duffs > 0 && turn(duffs)) || after.short(duffs),
    from: (duffs) => (given.choice === "auto" && turn(duffs) ? null : after.from(duffs)),
    fromAny: (duffs) => (turn(duffs) ? null : after.fromAny(duffs)),
  };
}

const FROM_TEXT: Record<PaidFrom, () => string> = {
  shielded: () => t("pay.funds.shielded"),
  core: () => t("pay.funds.core"),
  both: () => t("pay.funds.both"),
};

/** What pays, as said beside a choice left to the wallet. */
export const paidByText = (from: PaidFrom | null): { detail?: string } => (from === null ? {} : { detail: FROM_TEXT[from]() });

/** The same on a phone, whose row has room for the names alone. */
export const payerNames = (from: PaidFrom | null): Pick<FromRow, "detail" | "wraps"> =>
  (from === null ? {} : { detail: (from === "both" ? (["shielded", "core"] as const) : [from]).map(sourceLabel).join(" + "), wraps: true });

/** From's tiles: the choice, Shielded and the Dash wallet (`core`, as the form shows it), or that row alone where
 * Shielded is not offered. `duffs`: the payment, once known: the choice left to the wallet says what pays it. */
export function fundsRows(funds: PayFunds, core: Omit<FromRow, "source">, amount: (duffs: number) => string | null, duffs: number | null): FromRow<FundsChoice>[] {
  const own: FromRow<FundsChoice> = { ...core, source: "core" };
  if (!funds.offered) return [own];
  const from = duffs === null || duffs <= 0 ? null : funds.fromAny(duffs);
  return [
    { source: "auto", label: t("pay.funds.any"), balance: funds.any === undefined ? null : amount(funds.any), reason: null, ...paidByText(from) },
    { source: "shielded", label: sourceLabel("shielded"), ...(funds.waiting ? { balance: null, reason: t("errors.stillSyncing") } : { balance: funds.reach === undefined ? null : amount(funds.reach ?? 0), reason: funds.reach === undefined || (funds.reach ?? 0) > 0 ? null : t("pay.contact.from.empty") }) },
    own,
  ];
}

/** The Dash wallet's coins can't make this payment, though another balance may: too few of them, or too many for one payment, or too long a chain of unconfirmed ones. */
const coinsRefused = (e: unknown, amount: number) => paymentShortfall(e, amount) !== null || hasCode(e, "send.tx_too_large") || hasCode(e, "send.too_long_mempool_chain");

const sumOf = (spec: DraftSpec) => [spec.recipient, ...spec.more].reduce((sum, r) => sum + r.amount, 0);

/** Dash Core's dust limit for an ordinary payment: less is not relayed, which must show before anything moves. */
const LEAST = 546;

/** `spec` paying `total` in all, the difference out of recipient `at`'s amount, and no fee out of any; `null` where
 * nothing is left for that one. `subtract` keeps the fee out of it still. */
function totalling(spec: DraftSpec, at: number, total: number, subtract = false): DraftSpec | null {
  const amount = [spec.recipient, ...spec.more][at].amount - (sumOf(spec) - total);
  if (amount < LEAST) return null;
  const recipient = "contact" in spec.recipient
    ? { ...spec.recipient, amount, subtractFee: subtract }
    : at === 0 ? { ...spec.recipient, amount, subtractFeeFromAmount: subtract } : spec.recipient;
  return { ...spec, recipient, more: spec.more.map((r, i): Recipient => (i + 1 === at ? { ...r, amount, subtractFeeFromAmount: subtract } : r)) };
}

/** How many estimates find what is left once the fee is out of the amount. */
const LESS_FEE_ROUNDS = 5;

/** `spec`, which has its fee taken out of an amount, as `estimate` pays it: that recipient gets the rest, so no more
 * leaves in all than was asked. `most`: what `estimate` pays at most, asked for only where all of it is too much; it
 * leaves the room for a fee out, and by no more than that may a payment stay under what was asked. `null` where
 * `estimate` can't. */
export async function lessFee(spec: DraftSpec, estimate: (spec: DraftSpec) => Promise<FundedEstimate | null>, most: () => Promise<number>): Promise<FundedEstimate | null> {
  const at = [spec.recipient, ...spec.more].findIndex(subtractsFee);
  const asked = sumOf(spec);
  let total = asked;
  let bounded = false;
  for (let round = 0; round < LESS_FEE_ROUNDS; round++) {
    const paid = totalling(spec, at, total);
    if (paid === null) return null;
    const e = await estimate(paid);
    if (e === null) {
      if (bounded) return null;
      bounded = true;
      total = Math.min(total - 1, await most());
    } else if (total + e.fee > asked) total = asked - e.fee;
    else return asked - total - e.fee <= FEE_ROOM ? { ...e, reviewed: paid, feeFrom: at, lessBy: asked - total } : null;
  }
  return null;
}

/** Each balance's part of a payment both make, in duffs, as its review shows them: together they are its Total. `null`
 * where one pays alone. */
export function paidParts(shown: FundedEstimate): { shielded: number; core: number } | null {
  const plan = shown.fundedBy;
  if (!plan || plan.alone || plan.credits === null) return null;
  const total = shown.totalSent + shown.fee;
  const shielded = Math.min(total, plan.arrives + plan.cost);
  return { shielded, core: total - shielded };
}

/** Whether a payment beginning now was cut short since: the wallet locked, whether or not it is unlocked again, or
 * its draft ended. `end` stops the watch. */
function watchCut(draft: DraftApi): { cut: () => boolean; end: () => void } {
  let over = walletGateClosed();
  const end = subscribeWalletGate(() => void (over ||= walletGateClosed()));
  return { cut: () => (over ||= draft.ended?.() ?? false), end };
}

/** The payments of both balances waiting for their Dash, by wallet. One cut short stays until its move answered:
 * till then what it moved is counted nowhere. */
const joining = new Map<string, Set<() => boolean>>();
/** The payments of both balances that are not signed or given up yet, by wallet. */
const jointClaims = new Map<string, Set<object>>();
/** A payment of both balances waits for its Dash, or is about to be signed with it. */
export const jointWaits = (walletId: string): boolean => (jointClaims.get(walletId)?.size ?? 0) > 0;

/** A payment's draft that pays from `choice`: its estimate is the review's for that balance, and `funding` the
 * move from Shielded the confirm sheet runs before it signs. `joined` as for `payFunds`; the rest as `useShieldedFunding`.
 * `keepsChange`: the draft makes change however small (`KeepsChange`). `first`: nothing pays, the Dash wallet neither,
 * before the first look at Shielded (`refuseAtStart`). */
export function useChosenFunds<T extends DraftApi>(walletId: string, draft: T, network: NetworkInfo, expiresAt: number, moved: string, choice: FundsChoice, joined = true, keepsChange = false, first = false): T & Required<Pick<DraftApi, "paidFrom">> {
  const b: Backend = useBackend();
  const client = useQueryClient();
  const fmt = useFormats(network);
  /** The payment waiting for its Dash was cut short: its draft answers nothing more. */
  const cut = useRef<(() => boolean) | null>(null);
  const waiting = useMemo(() => {
    const uncut = () => {
      if (cut.current?.()) throw CUT;
    };
    return {
      ...draft,
      estimate: async (spec: DraftSpec): Promise<TxEstimate> => {
        uncut();
        // Asked again whatever the answer: one that says "short" starts the move.
        return draft.estimate(spec).finally(uncut);
      },
    };
  }, [draft]);
  const both = useShieldedFunding(walletId, waiting, network, expiresAt, { moved, keepsChange });
  const live = useRef({ draft, both, expiresAt, fmt, moved });
  live.current = { draft, both, expiresAt, fmt, moved };
  /** The draft holds to the coins of a move until its next estimate. */
  const held = useRef(false);
  /** What this payment waited for, no other payment's until it is signed or given up, whether its page still shows or not. */
  const claim = useRef<{ release(): void } | null>(null);
  const { estimate, prepare } = draft;
  const chosen = useMemo(() => {
    /** What earlier moves left changed: the form and Home read it again. */
    const movesChanged = () => void client.invalidateQueries({ queryKey: keys.paymentMoves(walletId) });
    const said: FundingWords = (e, ofPayment) => fundingWords(live.current.fmt)(e, ofPayment);
    const anyCoins = async () => {
      claim.current?.release();
      claim.current = null;
      if (!held.current) return;
      await live.current.draft.spendOnly?.(null);
      held.current = false;
    };
    return {
      estimate: async (spec: DraftSpec): Promise<TxEstimate> => {
        await anyCoins();
        // The draft's own answer first: a payment refused for anything but the Dash wallet's coins is refused whatever pays it.
        const own = await estimate(spec).catch((e: unknown) => {
          if (choice === "core" || !coinsRefused(e, sumOf(spec))) throw e;
          return { refusal: e };
        });
        const had = choice === "auto" || (choice === "core" && first) ? await refuseAtStart(b, walletId, sumOf(spec), first) : null;
        if (choice === "core") return own as TxEstimate;
        const subtracts = fundableAmount(spec) === null;
        const byShielded = (s: DraftSpec) => estimateAlone(b, walletId, s, keepsChange, had !== null ? saysNo : undefined);
        const alone = await (subtracts ? lessFee(spec, byShielded, () => shieldedAdds(b, walletId, true)) : byShielded(spec)).catch((e: unknown) => {
          // What an earlier move left is unknown: nothing more moves until it is. The Dash wallet still pays what it can.
          // One that waits for the wallet's scan leaves the rest to both: Dash on its way to them may pay.
          if (had !== null) throw e instanceof ShieldedWaits ? new ShieldedComes("start") : e;
          if (choice === "shielded" || ("refusal" in own && !(joined && e instanceof ShieldedWaits))) throw e;
          return null;
        });
        if (alone) return alone;
        if (choice === "shielded") {
          await refuseWhileBack(b, walletId, sumOf(spec), null);
          const reach = await b.shieldedMost(walletId, "core").then((m) => Number(BigInt(m.whole) / 1000n), () => 0);
          throw { code: "send.amount_exceeds_balance", message: "the Shielded balance does not cover the payment", data: { kind: "duffs", needed: null, available: reach } };
        }
        await refuseWhileBack(b, walletId, sumOf(spec), had);
        if (!("refusal" in own)) return own;
        if (!joined) throw own.refusal;
        if ([...(joining.get(walletId) ?? [])].some((cutShort) => cutShort())) throw new PayFundingRefused(live.current.moved, true);
        const { both } = live.current;
        const available = paymentShortfall(own.refusal, sumOf(spec))?.available ?? 0n;
        if (!subtracts) {
          return both.estimate(spec).catch(async (e: unknown) => {
            if (coinsRefused(e, sumOf(spec))) await refuseWhileBack(b, walletId, sumOf(spec), had, Number(available));
            throw e;
          });
        }
        const joint = await lessFee(
          spec,
          (s) => both.estimate(s).catch((e: unknown) => (coinsRefused(e, sumOf(s)) ? null : Promise.reject(e))),
          async () => Number(available) + (await shieldedAdds(b, walletId)),
        );
        if (joint?.fundedBy) return joint;
        // The Dash wallet pays what is left by itself: it pays all it holds then, which is more.
        const whole = joint && totalling(spec, joint.feeFrom!, Number(available), true);
        if (!whole) throw own.refusal;
        const all: FundedEstimate = { ...(await estimate(whole)), reviewed: whole };
        return all;
      },
      funding: (shown: FundedEstimate, spec: DraftSpec): PayFunding | null => {
        const plan = shown.fundedBy;
        if (!plan?.alone) {
          const joint = live.current.both.funding?.(shown, spec);
          if (!joint) return null;
          return {
            ...joint,
            giveUp: () => claim.current?.release(),
            run: async (grantId, progressId) => {
              claim.current?.release();
              const claims = jointClaims.get(walletId) ?? new Set();
              const mine = {};
              jointClaims.set(walletId, claims.add(mine));
              const release = () => {
                if (claims.delete(mine)) movesChanged();
              };
              const watch = watchCut(live.current.draft);
              cut.current = watch.cut;
              const all = joining.get(walletId) ?? new Set();
              joining.set(walletId, all.add(watch.cut));
              try {
                const ran = await joint.run(grantId, progressId);
                claim.current = { release };
                return ran;
              } catch (e) {
                release();
                throw watch.cut() && e instanceof PayFundingRefused && e.moved ? new PayFundingRefused(joint.moved, true) : e;
              } finally {
                cut.current = null;
                all.delete(watch.cut);
                watch.end();
              }
            },
          };
        }
        const until = live.current.expiresAt > 0 ? live.current.expiresAt * 1000 : Infinity;
        return {
          grant: plan.grant,
          cost: plan.cost,
          moved: live.current.moved,
          giveUp: () => claim.current?.release(),
          run: (grantId, progressId) => {
            claim.current?.release();
            const watch = watchCut(live.current.draft);
            return runAlone(
              b, walletId,
              {
                spendOnly: async (coins) => {
                  held.current = true;
                  await live.current.draft.spendOnly!(coins);
                },
                estimate: (s) => live.current.draft.estimate(s),
                cut: watch.cut,
              },
              spec, plan, grantId, until, said, live.current.moved, undefined, progressId,
            ).then((ran) => {
              claim.current = {
                release: () => {
                  watch.end();
                  ran.release();
                  movesChanged();
                },
              };
              return ran;
            }, (e: unknown) => {
              watch.end();
              void client.invalidateQueries({ queryKey: keys.coinsAll(walletId) });
              movesChanged();
              throw e;
            });
          },
        };
      },
      prepare: async (spec: DraftSpec, grantId: string) => {
        try {
          return await prepare(spec, grantId);
        } finally {
          claim.current?.release();
        }
      },
      /** The confirm sheet's Using. */
      paidFrom: (shown: FundedEstimate): string => {
        const plan = shown.fundedBy;
        return plan?.alone ? sourceLabel("shielded") : plan ? listed([sourceLabel("core"), sourceLabel("shielded")]) : sourceLabel("core");
      },
    };
  }, [b, client, walletId, estimate, prepare, choice, joined, keepsChange, first]);
  return useMemo(() => ({ ...draft, ...chosen }), [draft, chosen]);
}
