// The Pay page's engine draft (U-03 D6, E0-13 D8): made on first use, closed through
// `closeSendDraft` when the page goes (after any payment it started settles), the wallet changes
// or the vault locks. A broadcast of
// this page still running at that moment may reach the network, and DEC-67's line says so; the
// close waits for it, so the draft and its prepared transaction outlive no answer and drop none.
//
// Writing a draft takes several calls (recipients, coins, fee, change), so every write runs on
// one promise chain: an estimate never interleaves with another, and a prepare signs exactly the
// spec it was given, written again right before it.
//
// Closing ends every write queued before it: such a write makes no new draft (it would outlive
// the page, wallet or unlock it was for) and fails with `send.cancelled`, as does a write while
// the vault is locked.

import { useCallback, useEffect, useRef } from "react";
import { hasCode } from "../../api/backend";
import type { OutPoint, BroadcastOutcome, ChangePolicy, CoinSource, FeeMode, PreparedTxHandle, AppError, TxEstimate } from "../../api/generated/types";
import { closeSendDraft } from "../../api/send";
import { subscribeWalletGate, walletGateClosed } from "../../api/lockGate";
import { ui } from "../../app/ui";
import { useBackend } from "../../api/queries";
import { showToast } from "../../components/toast";
import type { KnownPayee, Recipient } from "../../api/generated/types";
import { knownContact } from "../../dashpay/tips";
import { isContact, type DirectPayment, type PayFunding, type PayRecipient } from "./model";
import type { RequestFacts } from "./paymentRequest";

export interface DraftSpec {
  /** An address, or a DashPay contact (DP3-06 D8). */
  recipient: PayRecipient;
  /** Whom `recipient` is, where it is known: an earlier payment to them may be in the way of this one. `null`: an
   * address and no more. */
  payee: KnownPayee | null;
  /** The earlier payments to them that the user was warned of (txids). */
  acceptEarlier?: string[];
  /** The abandoned payments to them that this one can't go through beside, by its estimate (txids): for the check before it.
   * The draft looks at its own coins. */
  spared?: string[];
  /** Address recipients after the first (Add Recipient); always empty for a contact. */
  more: Recipient[];
  source: CoinSource;
  fee: FeeMode;
  change: ChangePolicy;
  /** The memo a swap's deposit carries, for what it costs: the swap's own draft writes it, `useDraft`'s writes none. */
  memo?: string;
}

export interface UnsignedPayment {
  psbt: string;
  broadcast(signed: string): Promise<string>;
}

export interface DraftApi {
  /** Pays a gift card order without its `giftOrderId`: by its payment request (`paysGiftOrder`). */
  giftOrder?: boolean;
  giftOrderId?: string;
  giftProvider?: "piggy" | "ctx" | "bitrefill" | "cardsrelay";
  /** True for Dash DEX sell swaps (hides Create Unsigned PSBT on ConfirmSheet). */
  dexSwap?: boolean;
  /** The DEX quote's expiry (UNIX seconds); ConfirmSheet refuses once it has passed. */
  dexExpiresAt?: number | null;
  /** A payment request's (BIP70): ConfirmSheet shows who asks, its message and expiry, offers no
   * Create Unsigned, and refuses once it expired. */
  paymentRequest?: RequestFacts;
  /** What else a sent payment says (the merchant's answer to a payment request), by its prepared
   * handle, once `broadcast` returned. */
  sentNote?: (prepared: number) => { note: string; memo?: string } | undefined;
  /** Writes `spec` into the draft and estimates it. */
  estimate(spec: DraftSpec): Promise<TxEstimate>;
  /** What `estimate` (this draft's, of `spec`) counted on from another balance, to be moved before the
   * payment is signed (a gift card paid with the Shielded balance); `null`: the Dash wallet pays alone. */
  funding?(estimate: TxEstimate, spec: DraftSpec): PayFunding | null;
  /** How this draft's payment, estimated as `estimate`, is sent where no transaction is signed here. */
  direct?(estimate: TxEstimate): DirectPayment | null;
  /** What pays `estimate`, in words, where the payment chose its balance (payFunds.ts); else the coins say it. */
  paidFrom?(estimate: TxEstimate): string;
  /** The balances that pay `estimate`, for a review to name; `duffs`: each one's part, where both do. Unset where the user
   * picked the Dash wallet, or it is the only one. */
  paidParts?(estimate: TxEstimate): readonly { source: "shielded" | "core" | "mixed"; label: string; duffs: number | null }[];
  /** Holds the payment to exactly `coins`; `null` gives it any again. */
  spendOnly?(coins: OutPoint[] | null): Promise<void>;
  /** Writes `spec` into the draft and returns its handle: what the payment's approval names. */
  open(spec: DraftSpec): Promise<number>;
  /** Writes `spec` into the draft and signs it with `grantId` (nothing is sent). */
  prepare(spec: DraftSpec, grantId: string): Promise<{ draft: number; prepared: PreparedTxHandle }>;
  /** Writes `spec` into the draft and returns it as an unsigned PSBT, base64 (Create Unsigned,
   * QT-077): nothing is signed or reserved. */
  createUnsigned(spec: DraftSpec): Promise<UnsignedPayment>;
  /** `draftBroadcast`, counted as running until it settles (DEC-67's line on close). */
  broadcast(draft: number, prepared: number): Promise<BroadcastOutcome>;
  /** Releases a prepared transaction that will not be sent. */
  abandon(draft: number, prepared: number): Promise<void>;
  /** Closes the draft (if any); the next write makes a new one. */
  close(): Promise<void>;
  /** Keeps the draft for a payment from Send until it settles: a page that goes meanwhile closes it
   * when the returned release runs, not before. A lock or another wallet shown still closes it at once,
   * whether or not the page is still there. */
  own?(): () => void;
  /** Its page, or a lock, ended it for good: a payment still waiting for its Dash can't be signed with it. */
  ended?(): boolean;
}

const CLOSED: AppError = { code: "send.cancelled", message: "The payment form was closed.", data: null };

export function useDraft(walletId: string, locked: boolean, giftOrderId?: string, giftProvider?: "piggy" | "ctx" | "bitrefill" | "cardsrelay"): DraftApi {
  const b = useBackend();
  const draft = useRef<Promise<number> | null>(null);
  const chain = useRef<Promise<unknown>>(Promise.resolve());
  const broadcasts = useRef(new Set<Promise<unknown>>());
  /** Bumped by `close`: a write queued under an older generation is cancelled. */
  const generation = useRef(0);
  /** The hook's page is gone or hidden (between the cleanup and a remount or a show, as StrictMode
   * and a kept page do). */
  const disposed = useRef(false);
  /** Payments started from this draft that have not settled (`own`). */
  const owners = useRef(0);
  /** A lock or another wallet came while a gone page's payment was under way: nothing more is written for it. */
  const voided = useRef(false);
  /** The coins every write holds the payment to, whatever its own source says; `null`: that source. */
  const only = useRef<OutPoint[] | null>(null);
  /** Ends the watch for a lock or another wallet kept while a gone page's payment settles. */
  const unwatch = useRef<(() => void) | null>(null);
  /** A locked vault signs nothing: no draft is made for it either. */
  const lockedNow = useRef(locked);
  lockedNow.current = locked;

  /** Runs `job` after every write queued before it. */
  const serial = useCallback(<T,>(job: () => Promise<T>): Promise<T> => {
    const run = chain.current.then(job, job);
    chain.current = run.catch(() => undefined);
    return run;
  }, []);

  const close = useCallback(async () => {
    generation.current++;
    const pending = draft.current;
    draft.current = null;
    const handle = await pending?.catch(() => null);
    if (handle === null || handle === undefined) return;
    const running = [...broadcasts.current];
    await Promise.allSettled(running);
    try {
      const { warning } = await closeSendDraft(handle, running.length > 0);
      if (warning) showToast(warning);
    } catch {
      // A handle a network switch already dropped: nothing left to close.
    }
  }, []);

  /** Writes `spec` into the open draft (a new one if none), then runs `then` on it, unless the
   * draft was closed since generation `gen`. With `replace`, a draft a network switch dropped
   * (`app.unknown_handle`) is replaced once. */
  const write = useCallback(
    async <T,>(gen: number, spec: DraftSpec, then: (d: number) => Promise<T>, replace: boolean): Promise<T> => {
      for (let attempt = 0; ; attempt++) {
        if (generation.current !== gen || lockedNow.current || voided.current) throw CLOSED;
        if (!draft.current) draft.current = giftOrderId
          ? (giftProvider === "ctx"
            ? b.ctxGiftCardDraft(walletId, giftOrderId)
            : giftProvider === "bitrefill"
              ? b.bitrefillGiftCardDraft(walletId, giftOrderId)
              : giftProvider === "cardsrelay"
                ? b.cardsrelayGiftCardDraft(walletId, giftOrderId)
                : b.giftCardDraft(walletId, giftOrderId))
          : b.newTxDraft(walletId);
        const made = draft.current;
        let d: number;
        try {
          d = await made;
        } catch (e) {
          if (draft.current === made) draft.current = null;
          throw e;
        }
        try {
          const r = spec.recipient;
          // An order's address is its own.
          const accept = spec.acceptEarlier ?? [];
          await (isContact(r) ? b.draftSetContactRecipient(d, r, spec.payee ?? knownContact(r.contact), accept) : b.draftSetRecipients(d, [r, ...spec.more], spec.payee, giftOrderId === undefined ? accept : null));
          await b.draftSetSource(d, only.current ? { kind: "outpoints", outpoints: only.current } : spec.source);
          await b.draftSetFee(d, spec.fee);
          await b.draftSetChange(d, spec.change);
          return await then(d);
        } catch (e) {
          if (replace && attempt === 0 && hasCode(e, "app.unknown_handle")) {
            if (draft.current === made) draft.current = null;
            continue;
          }
          throw e;
        }
      }
    },
    [b, giftOrderId, giftProvider, walletId],
  );

  // An estimate cancelled by a close while the page lives on (a lock, a wallet change, StrictMode's
  // remount) is asked again under the new generation; the query shows its answer.
  const estimate = useCallback(
    (spec: DraftSpec) => {
      const run = (gen: number) => serial(() => write(gen, spec, (d) => b.draftEstimate(d), true));
      const gen = generation.current;
      return run(gen).catch((e) => {
        if (e === CLOSED && generation.current !== gen && !disposed.current && !lockedNow.current) return run(generation.current);
        throw e;
      });
    },
    [b, serial, write],
  );

  const open = useCallback(
    (spec: DraftSpec) => {
      const gen = generation.current;
      return serial(() => write(gen, spec, (d) => Promise.resolve(d), false));
    },
    [serial, write],
  );

  // A signature is never retried on another draft: the confirm sheet showed this one's estimate.
  const prepare = useCallback(
    (spec: DraftSpec, grantId: string) => {
      const gen = generation.current;
      return serial(() => write(gen, spec, async (d) => ({ draft: d, prepared: await b.draftPrepare(d, grantId) }), false));
    },
    [b, serial, write],
  );

  const trackBroadcast = useCallback(<T,>(run: Promise<T>) => {
    broadcasts.current.add(run);
    void run.catch(() => undefined).finally(() => broadcasts.current.delete(run));
    return run;
  }, []);

  const createUnsigned = useCallback(
    (spec: DraftSpec) => {
      const gen = generation.current;
      return serial(() => write(gen, spec, async (d): Promise<UnsignedPayment> => ({
        psbt: await b.draftCreateUnsigned(d),
        broadcast: (signed) => trackBroadcast(b.broadcastPsbt(signed, d)),
      }), false));
    },
    [b, serial, trackBroadcast, write],
  );

  const broadcast = useCallback(
    (d: number, prepared: number) => {
      const run = giftOrderId
        ? (giftProvider === "ctx"
          ? b.ctxGiftCardBroadcast(giftOrderId, d, prepared)
          : giftProvider === "bitrefill"
            ? b.bitrefillGiftCardBroadcast(giftOrderId, d, prepared)
            : giftProvider === "cardsrelay"
              ? b.cardsrelayGiftCardBroadcast(giftOrderId, d, prepared)
              : b.giftCardBroadcast(giftOrderId, d, prepared))
        : b.draftBroadcast(d, prepared);
      return trackBroadcast(run);
    },
    [b, giftOrderId, giftProvider, trackBroadcast],
  );

  const abandon = useCallback(async (d: number, prepared: number) => void (await b.draftAbandon(d, prepared).catch(() => null)), [b]);

  const spendOnly = useCallback((coins: OutPoint[] | null) => serial(async () => void (only.current = coins)), [serial]);
  const ended = useCallback(() => voided.current || lockedNow.current, []);

  const own = useCallback(() => {
    owners.current++;
    let released = false;
    return () => {
      if (released) return;
      released = true;
      owners.current--;
      if (owners.current === 0 && disposed.current) {
        unwatch.current?.();
        void close();
      }
    };
  }, [close]);

  // The page goes: its draft goes too, once no payment it started is still settling. A lock or
  // another wallet (which take the page down too) closes it at once.
  useEffect(() => {
    disposed.current = false;
    voided.current = false;
    unwatch.current?.();
    return () => {
      disposed.current = true;
      const invalidated = () => {
        const shown = ui.get().walletId;
        return walletGateClosed() || (shown !== null && shown !== walletId);
      };
      if (invalidated()) voided.current = true;
      if (owners.current === 0 || voided.current) return void close();
      const check = () => {
        if (!invalidated()) return;
        voided.current = true;
        unwatch.current?.();
        void close();
      };
      const stops = [subscribeWalletGate(check), ui.subscribe(check)];
      unwatch.current = () => {
        stops.forEach((stop) => stop());
        unwatch.current = null;
      };
    };
  }, [close, walletId]);
  // Another wallet: the draft goes at once.
  const shownWallet = useRef(walletId);
  useEffect(() => {
    if (shownWallet.current === walletId) return;
    shownWallet.current = walletId;
    void close();
  }, [close, walletId]);
  // A lock stops new signatures; a new draft is made after the unlock.
  useEffect(() => {
    if (locked) void close();
  }, [close, locked]);

  return { giftOrderId, giftProvider, estimate, open, prepare, createUnsigned, broadcast, abandon, close, own, spendOnly, ended };
}
