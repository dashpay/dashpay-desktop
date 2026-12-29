// Which balance pays a swap's deposit or a merchant's payment request. The user picks the Shielded balance or
// the Dash wallet, or leaves it to the wallet: one balance that pays all of it, Shielded first, and both only
// where neither does.

import { useMemo, useRef } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { hasCode, type Backend } from "../../api/backend";
import type { NetworkInfo, TxEstimate } from "../../api/generated/types";
import { subscribeWalletGate, walletGateClosed } from "../../api/lockGate";
import { keys, PENDING_MOVE_REFETCH_MS, useBackend, useShieldedStatus } from "../../api/queries";
import { t } from "../../i18n";
import { pendingShortfall } from "../../format/spendable";
import { listed } from "../../network/choice";
import { shieldedSpendsOff } from "../../shielded/spends";
import { useFormats } from "../ShieldedSheet";
import {
  comingCovers, comingForBoth, fundableAmount, fundingWords, paymentShortfall, SMALL_CHANGE, useShieldedFunding, useShieldedLimits, useShieldedReach, useShieldedWaiting, ShieldedWaits,
  type FundedEstimate, type FundingWords, type ShieldedLimits,
} from "../giftCards/funding";
import { sourceLabel, type FromRow } from "./fromBalance";
import { PayFundingRefused, type PayFunding } from "./model";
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
  /** This wallet can spend from Shielded: there is a choice to offer. */
  offered: boolean;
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
  const any = own === undefined ? undefined : Math.max(own, alone, both);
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
  const { choice, joined, waiting = 0, own = 0 } = funds;
  const held = choice === "core" ? 0 : choice === "shielded" ? waiting : joined ? own + waiting : waiting;
  if (waiting > 0 && duffs <= held) return { why: "syncing", text: t("errors.stillSyncing") };
  const confirming = choice === "shielded" ? null : pendingShortfall(duffs, funds.available ?? 0, pending, format);
  return confirming === null ? { why: "short", text: null } : { why: "confirming", text: confirming };
}

/** What earlier moves from Shielded left for a payment: `alone` for one Shielded makes, `coming` for both balances'. */
function useMoved(walletId: string, wanted: boolean): { alone: Left[]; coming: number } {
  const b = useBackend();
  const moved = useQuery({
    queryKey: [...keys.paymentMoves(walletId), "form"],
    queryFn: async () => {
      const [alone, coming] = await Promise.all([leftOf(b, walletId), comingForBoth(b, walletId)]);
      return { alone, coming };
    },
    enabled: wanted,
    refetchInterval: ({ state: { data, status } }) => (status === "error" || (data && (data.coming > 0 || data.alone.some((l) => l.coming > 0))) ? PENDING_MOVE_REFETCH_MS : false),
    retry: false,
  }).data;
  return moved ?? NOTHING_MOVED;
}
const NOTHING_MOVED = { alone: [], coming: 0 };

/** `own`: what the Dash wallet can put into the payment. `wanted`: one is being entered. */
export function usePayFunds(walletId: string, choice: FundsChoice, own: number | undefined, wanted: boolean, joined = true): PayFunds {
  const status = useShieldedStatus(walletId, false, wanted).data;
  const reach = useShieldedReach(walletId, wanted);
  const limits = useShieldedLimits(walletId, reach, own);
  const waiting = useShieldedWaiting(walletId, wanted);
  const moved = useMoved(walletId, wanted);
  const offered = wanted && !!status?.active && !shieldedSpendsOff(status);
  return payFunds(
    // A choice made while Shielded was offered does not outlive it.
    { choice: offered ? choice : "auto", own, reach, limits, offered, waiting, joined },
    {
      alone: (duffs) => asideCovers(walletId, moved.alone, duffs, limits?.alone),
      joined: (duffs) => comingCovers(moved.coming, { needed: BigInt(duffs), available: BigInt(own ?? 0), quoted: false }),
    },
  );
}

const FROM_TEXT: Record<PaidFrom, () => string> = {
  shielded: () => t("pay.funds.shielded"),
  core: () => t("pay.funds.core"),
  both: () => t("pay.funds.both"),
};

/** From's tiles: the choice, Shielded and the Dash wallet (`core`, as the form shows it), or that row alone where
 * Shielded is not offered. `duffs`: the payment, once known: the choice left to the wallet says what pays it. */
export function fundsRows(funds: PayFunds, core: Omit<FromRow, "source">, amount: (duffs: number) => string | null, duffs: number | null): FromRow<FundsChoice>[] {
  const own: FromRow<FundsChoice> = { ...core, source: "core" };
  if (!funds.offered) return [own];
  const from = duffs === null || duffs <= 0 ? null : funds.fromAny(duffs);
  return [
    { source: "auto", label: t("pay.funds.any"), balance: funds.any === undefined ? null : amount(funds.any), reason: null, ...(from && { detail: FROM_TEXT[from]() }) },
    { source: "shielded", label: sourceLabel("shielded"), ...(funds.waiting ? { balance: null, reason: t("errors.stillSyncing") } : { balance: funds.reach === undefined ? null : amount(funds.reach ?? 0), reason: funds.reach === undefined || (funds.reach ?? 0) > 0 ? null : t("pay.contact.from.empty") }) },
    own,
  ];
}

/** The Dash wallet's coins can't make this payment, though another balance may: too few of them, or too many for one payment, or too long a chain of unconfirmed ones. */
const coinsRefused = (e: unknown, amount: number) => paymentShortfall(e, amount) !== null || hasCode(e, "send.tx_too_large") || hasCode(e, "send.too_long_mempool_chain");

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
 * move from Shielded the confirm sheet runs before it signs. `joined` as for `payFunds`; the rest as `useShieldedFunding`. */
export function useChosenFunds<T extends DraftApi>(walletId: string, draft: T, network: NetworkInfo, expiresAt: number, moved: string, choice: FundsChoice, joined = true): T & Required<Pick<DraftApi, "paidFrom">> {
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
  const both = useShieldedFunding(walletId, waiting, network, expiresAt, { moved });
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
          if (choice === "core" || !coinsRefused(e, fundableAmount(spec) ?? 0)) throw e;
          return { refusal: e };
        });
        if (choice === "core") return own as TxEstimate;
        const alone = await estimateAlone(b, walletId, spec).catch((e: unknown) => {
          // What an earlier move left is unknown: nothing more moves until it is. The Dash wallet still pays what it can.
          // One that waits for the wallet's scan leaves the rest to both: Dash on its way to them may pay.
          if (choice === "shielded" || ("refusal" in own && !(joined && e instanceof ShieldedWaits))) throw e;
          return null;
        });
        if (alone) return alone;
        if (choice === "shielded") {
          const reach = await b.shieldedMost(walletId, "core").then((m) => Number(BigInt(m.whole) / 1000n), () => 0);
          throw { code: "send.amount_exceeds_balance", message: "the Shielded balance does not cover the payment", data: { kind: "duffs", needed: null, available: reach } };
        }
        if (!("refusal" in own)) return own;
        if (!joined) throw own.refusal;
        if ([...(joining.get(walletId) ?? [])].some((cutShort) => cutShort())) throw new PayFundingRefused(live.current.moved, true);
        return live.current.both.estimate(spec);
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
  }, [b, client, walletId, estimate, prepare, choice, joined]);
  return useMemo(() => ({ ...draft, ...chosen }), [draft, chosen]);
}
