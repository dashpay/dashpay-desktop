// The Pay form (U-03; DP3-06 D8): a labelled field, the amount as typed and as the
// engine parses it, the live estimate of the draft and the refusal it brings, Max, and the footer
// with the fee line and Review.

import { useCallback, useEffect, useId, useLayoutEffect, useRef, useState, useSyncExternalStore, type ReactNode, type Ref } from "react";
import { flushSync } from "react-dom";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { errorMessage } from "../../api/errorText";
import { keys, useBackend, usePaymentPending } from "../../api/queries";
import { useShownSync } from "../../api/syncDisplay";
import { device } from "../../app/device";
import { openActivity, ui, useUi } from "../../app/ui";
import { useFiat } from "../../fiat/rates";
import { useDebounced } from "../../app/useDebounced";
import { AmountInput, useKeepsKeypad } from "../../components/AmountInput";
import { AmountText, DashButton, Glyph, drawsGlyph } from "../../components/basics";
import { InfoTip } from "../../components/InfoTip";
import { SwitchInput } from "../../components/adaptive";
import { fiatErrorLine, FiatSecondary, FiatToggle, useFiatEntry } from "../../fiat/entry";
import { fieldAmount, type useDisplay } from "../../format/display";
import { pendingShortfall } from "../../format/spendable";
import { heldText } from "../../payments/coreGap";
import { useT, t } from "../../i18n";
import { askAgainMs, availableLabel, changePolicy, coinSource, DEFAULT_ADVANCED, DEFAULT_TARGET_BLOCKS, estimateRefusal, feeMode, incompleteText, isContact, mixedFeeText, outpointOf, PayFundingUnread, pendingLine, pendingRefusal, sendErrorText, withSubtractFee, type Advanced, type AmountLine, type CoinChoice, type Confirmed, type Outcome, type PayForm, type PayNotice, type PayRecipient, type Sending } from "./model";
import type { KnownPayee, Recipient } from "../../api/generated/types";
import { unsentKeeper, type Unsent } from "./unsent";
import type { DraftApi, DraftSpec } from "./useDraft";

/** How long a field stays unchanged before it is checked and the draft estimated (U-03 D5). */
export const SETTLE_MS = 300;

type Shown = ReturnType<typeof useDisplay>;

/** Where a form is: editing, confirming, sending (the payment outlived the confirm sheet), or
 * showing the result. */
export type Phase =
  | { kind: "editing" }
  | { kind: "confirm"; confirmed: Confirmed; spec: DraftSpec; unsigned: boolean }
  | { kind: "sending"; sending: Sending; dismissed: boolean }
  | { kind: "result"; outcome: Outcome; retrying: boolean; dismissed: boolean };

/** One press of Send, from before its first call until its result sheet closes: signing
 * (`preparing`), handed to the broadcast (`sending`), then its result, with a Try again of it
 * running (`retrying`), or a notice on the form in place of a result, kept until it is dismissed. */
type Kept =
  | { kind: "preparing" | "sending"; attempt: number; sending: Sending; dismissed: boolean }
  | { kind: "result"; attempt: number; outcome: Outcome; retrying: boolean; dismissed: boolean }
  | { kind: "notice"; attempt: number; notice: PayNotice };

/** Each form's payment by `payFormKey`: a lock takes the page down at once, and the unlock shows
 * the same payment, not a form that looks unsent. Only the attempt kept under a key may change
 * it, so an older payment's late answer never replaces a newer one's. */
const kept = new Map<string, Kept>();
const keptListeners = new Set<() => void>();
const subscribeKept = (l: () => void) => {
  keptListeners.add(l);
  return () => void keptListeners.delete(l);
};

function paymentInProgress(payment: Kept | undefined): boolean {
  return payment?.kind === "preparing" || payment?.kind === "sending" || (payment?.kind === "result" && payment.retrying);
}

function keep(key: string, k: Kept | null) {
  if (k) kept.set(key, k);
  else kept.delete(key);
  keptListeners.forEach((l) => l());
}
let attempts = 0;

/** Tests: what the form under `key` keeps. */
export const keptPayment = (key: string): Kept | null => kept.get(key) ?? null;

/** Tests: nothing kept. */
export const resetKeptPayments = () => kept.clear();

export const payFormKey = (walletId: string, contact?: string) => (contact === undefined ? `${walletId}:address` : `${walletId}:contact:${contact}`);

/** What an outcome says once its draft closed: it has no retry. */
export const outliving = (o: Outcome): Outcome => (o.kind === "unknown" && o.retry ? { ...o, retry: false } : o);

const movedUnsent = (o: Outcome): o is Unsent => o.kind === "failed" && o.moved === true;

/** A payment's own way to report, ignored once another payment took its form's place. */
export type PayAttempt = {
  finish?: () => void;
  /** Handed to the broadcast: it may reach the network from here. */
  broadcasting: (sending: Sending) => void;
  outcome: (o: Outcome) => void;
  /** Refused before anything was signed (the passphrase): the confirm sheet stays. */
  release: () => void;
  /** Refused before anything was signed, said by a notice on the form: the confirm sheet goes. */
  notice: (n: PayNotice) => void;
};

/** `attempt`'s handle on the payment kept under `key`. `live()`: its draft is still the page's
 * own, so an unknown result keeps its retry. */
export function payAttempt(key: string, attempt: number, live: () => boolean, onSettled: (o: Outcome | null) => void = () => {}): PayAttempt {
  const mine = () => kept.get(key)?.attempt === attempt;
  return {
    broadcasting: (sending) => {
      const current = kept.get(key);
      if (current?.attempt === attempt && (current.kind === "preparing" || current.kind === "sending")) {
        keep(key, { ...current, kind: "sending", sending });
      }
    },
    outcome: (o) => {
      const current = kept.get(key);
      if (current?.attempt !== attempt || current.kind === "notice") return;
      onSettled(o);
      keep(key, { kind: "result", attempt, outcome: live() ? o : outliving(o), retrying: false, dismissed: current.dismissed });
    },
    release: () => {
      if (mine() && kept.get(key)?.kind === "preparing") keep(key, null);
    },
    notice: (notice) => {
      if (!mine() || kept.get(key)?.kind !== "preparing") return;
      onSettled(null);
      keep(key, { kind: "notice", attempt, notice });
    },
  };
}

/** The notice kept under `key` was read: gone, as a new payment would replace it. */
export function dismissNotice(key: string) {
  if (kept.get(key)?.kind === "notice") keep(key, null);
}

/** Starts a payment under `key`, in place of whatever was kept there. */
export function beginPayment(key: string, sending: Sending): number {
  const attempt = ++attempts;
  keep(key, { kind: "preparing", attempt, sending, dismissed: false });
  return attempt;
}

/** Starts a Try again of the unknown result kept under `key`: its attempt, or `null` for none. */
export function beginRetry(key: string): number | null {
  const k = kept.get(key);
  if (k?.kind !== "result" || k.retrying || k.outcome.kind !== "unknown" || !k.outcome.retry) return null;
  keep(key, { ...k, retrying: true });
  return k.attempt;
}

/** The draft under `key` closed: an unknown result kept there loses its retry. */
export function draftClosed(key: string) {
  const k = kept.get(key);
  if (k?.kind === "result" && k.outcome.kind === "unknown" && k.outcome.retry) keep(key, { ...k, outcome: outliving(k.outcome) });
}

/** The result sheet closed on `attempt`'s result: what it was, or `null` when it is not kept (or
 * its Try again still runs). */
export function acknowledge(key: string, attempt: number): Outcome | null {
  const k = kept.get(key);
  if (k?.kind !== "result" || k.attempt !== attempt || k.retrying) return null;
  keep(key, null);
  return k.outcome;
}

/** A Pay form's sheets (U-03): Review's confirm, then the result. While either is up the form
 * estimates nothing (`held`), so the payment's own events re-check nothing behind them. A payment
 * that went, or may have, ends the form at once (`clear`); its draft stays open until the result
 * sheet closes, as unknown's Try again rebroadcasts through it. A failed one leaves the form as it was.
 * From Send the payment is kept under `key` (`payFormKey`), so a remounted form shows it.
 * A visit-scoped key is discarded on retirement; Swap tracks deposits separately. A payment request's (`opened`)
 * lasts as long as the request fetched: a lock drops it, and the next fetch has another. A payment of either, or of
 * Send's (`send`, else as `remount`), that was not sent after Dash moved for it, with its page gone, is the window's to
 * say (`unsent.ts`).
 * `filledBy: "link"`, the form Pay's prefill and coins fill, which the broadcast spends. */
export function usePaySheets(key: string, walletId: string, draft: DraftApi, clear: () => void, filledBy: "link" | null = null, retention: "remount" | "send" | "opened" | "visit" = "remount") {
  const client = useQueryClient();
  const [confirm, setConfirm] = useState<Extract<Phase, { kind: "confirm" }> | null>(null);
  const stored = useSyncExternalStore(subscribeKept, () => kept.get(key) ?? null);
  const keepUnsent = useRef<((o: Unsent) => void) | null>(null);
  const clearRef = useRef(clear);
  clearRef.current = clear;
  const scope = useRef(0);
  const mounted = useRef(true);
  const clearOnDone = useRef(false);
  const lastKey = useRef(key);
  if (lastKey.current !== key) {
    lastKey.current = key;
    scope.current += 1;
  }
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      scope.current += 1;
      const k = kept.get(key);
      if (k?.kind === "result" && movedUnsent(k.outcome) && keepUnsent.current) {
        keep(key, null);
        keepUnsent.current(k.outcome);
      } else if (retention !== "visit") draftClosed(key);
      else if (k) keep(key, null);
    };
  }, [key, retention]);
  const scoped = () => {
    const started = scope.current;
    const live = () => mounted.current && scope.current === started;
    // `null`: a notice, which leaves the form as it was.
    const settled = (o: Outcome | null) => {
      if (!live()) return;
      // A phone keeps the form as it was behind the sent sheet until that sheet is dismissed.
      if (o && o.kind !== "failed") {
        if (o.kind === "sent" && device.info.mobile) clearOnDone.current = true;
        else clearRef.current();
      }
      setConfirm(null);
    };
    return { live, settled };
  };
  const cancel = useCallback(() => {
    const current = kept.get(key);
    setConfirm(null);
    if (current?.kind !== "preparing" && current?.kind !== "sending") return false;
    keep(key, { ...current, dismissed: true });
    return true;
  }, [key]);
  const phase: Phase =
    stored?.kind === "result"
      ? { kind: "result", outcome: stored.outcome, retrying: stored.retrying, dismissed: stored.dismissed }
      : (confirm ?? (stored && stored.kind !== "notice" ? { kind: "sending", sending: stored.sending, dismissed: stored.dismissed } : { kind: "editing" }));
  return {
    phase,
    /** Whether a payment attempt is actively running (`preparing` or `sending`), even while `ConfirmSheet` is still open. */
    inFlight: stored?.kind === "preparing" || stored?.kind === "sending",
    /** What the last payment's refusal says on the form, until `dismissNotice` or another payment. */
    notice: stored?.kind === "notice" ? stored.notice : null,
    dismissNotice: () => dismissNotice(key),
    held: phase.kind === "confirm" || phase.kind === "sending" || (phase.kind === "result" && phase.outcome.kind !== "failed"),
    review: (confirmed: Confirmed, spec: DraftSpec, unsigned = false) => setConfirm({ kind: "confirm", confirmed, spec, unsigned }),
    cancel,
    /** Send was pressed, `sending` the payment as the review showed it. */
    begin: (sending: Sending): PayAttempt | null => {
      if (paymentInProgress(kept.get(key))) return null;
      const { live, settled } = scoped();
      const id = beginPayment(key, sending);
      const attempt = payAttempt(key, id, live, settled);
      const leave = (keepUnsent.current = retention === "remount" ? null : unsentKeeper(walletId));
      return {
        ...attempt,
        outcome: (o) => {
          if (!leave || live() || !movedUnsent(o)) return attempt.outcome(o);
          if (kept.get(key)?.attempt === id) keep(key, null);
          leave(o);
        },
        // From here the payment may reach the network: the link or the coins that filled the form
        // are spent on it, so a form mounted again (after a lock) starts empty rather than offering it again.
        broadcasting: (s) => {
          attempt.broadcasting(s);
          if (filledBy === "link" && live()) ui.set({ payPrefill: null, payCoins: null });
        },
      };
    },
    /** A result that is no payment's (Create Unsigned's "changed"). */
    outcome: (o: Outcome) => {
      if (retention === "visit" && (!mounted.current || lastKey.current !== key)) return;
      const { live, settled } = scoped();
      payAttempt(key, beginPayment(key, { amount: 0, fee: 0 }), live, settled).outcome(o);
    },
    retry: (): ((o: Outcome) => void) | null => {
      const attempt = beginRetry(key);
      if (attempt === null) return null;
      const { live } = scoped();
      return payAttempt(key, attempt, live).outcome;
    },
    done: (show: boolean) => {
      if (stored?.kind !== "result") return;
      const o = acknowledge(key, stored.attempt);
      if (!o) return;
      if (clearOnDone.current) {
        clearOnDone.current = false;
        clearRef.current();
      }
      if (o.kind !== "failed") {
        void draft.close();
        void client.invalidateQueries({ queryKey: keys.coinsAll(walletId) });
      }
      if (show && o.kind === "sent") openActivity({ detail: o.txid });
    },
  };
}

export function FormField({
  label,
  error,
  hint,
  aside,
  kept = false,
  children,
}: {
  label: string;
  error?: string | null;
  hint?: ReactNode;
  /** A small control on the line under the field, beside the error or hint (the amount's "Subtract fee"). */
  aside?: ReactNode;
  /** Keeps that line's room while the field has nothing to say, so what follows it does not move. */
  kept?: boolean;
  children: (props: { id: string; "aria-invalid": boolean; "aria-describedby": string | undefined }) => ReactNode;
}) {
  const id = useId();
  const described = error ? `${id}-error` : hint ? `${id}-hint` : undefined;
  const said = error ? (
    <span id={`${id}-error`} className="field-error">
      {error}
    </span>
  ) : (
    hint && (
      <span id={`${id}-hint`} className="field-hint">
        {hint}
      </span>
    )
  );
  return (
    <div className="form-field">
      <label htmlFor={id}>{label}</label>
      {children({ id, "aria-invalid": !!error, "aria-describedby": described })}
      {aside || kept ? (
        <div className="form-field-foot">
          <span className="form-field-said">{said}</span>
          {aside}
        </div>
      ) : (
        said
      )}
    </div>
  );
}

/** The draft paying `recipient` (and the added `more`) with the Advanced choices; `null` while
 * any is incomplete (`more` is `null` while an added recipient is). */
/** `payee`: whom `recipient` is, where the page knows it (`DraftSpec`). */
export function draftSpec(recipient: PayRecipient | null, payee: KnownPayee | null, a: Advanced, more: Recipient[] | null = []): DraftSpec | null {
  const fee = feeMode(a);
  const change = changePolicy(a);
  const noCoins = a.coins === "selected" && a.selected.length === 0;
  return recipient && more && fee && change && !noCoins ? { recipient, payee, more, source: coinSource(a), fee, change } : null;
}

/** The amount field: the text, and once it settled the engine's parse of it (`undefined` while
 * empty or unread, `null` when it is not an amount). */
export function useAmountField(shown: Shown, initial: string) {
  const b = useBackend();
  const [text, setText] = useState(initial);
  const typed = text.trim();
  const checked = useDebounced(typed, SETTLE_MS);
  const parsed = useQuery({
    queryKey: ["parseAmount", shown.unit, checked],
    queryFn: () => b.parseAmount(checked, shown.unit),
    enabled: checked !== "",
    staleTime: Infinity,
  });
  const duffs = checked !== "" ? parsed.data : undefined;
  return { text, setText, duffs, error: amountFieldError(duffs, shown.invalidAmount, checked), settled: checked === typed };
}

/** Zeros and at most one separator ("0", "0.", "0.0"): an amount still being typed on its way to
 * "0.01", not a zero amount to refuse. Review stays off until the amount is above 0. */
const UNFINISHED_ZERO = /^(0+[.,]?0*|[.,]0+)$/;

/** The engine parses a sign as dash-qt does, so "-1" is a negative amount: refused as zero is. */
export function amountFieldError(duffs: number | null | undefined, invalid: string, text = ""): string | null {
  if (duffs === null) return invalid;
  if (duffs === 0 && UNFINISHED_ZERO.test(text.trim())) return null;
  return duffs !== undefined && duffs <= 0 ? t("pay.error.invalidAmount") : null;
}

/** `amountFieldError`'s line on a phone's amount row. */
export function amountFieldLine(duffs: number | null | undefined, unit: string, text = ""): string | null {
  if (amountFieldError(duffs, "", text) === null) return null;
  return duffs === null ? t("pay.amountLine.enterInUnit", { unit }) : t("pay.amountLine.enterMoreThanZero");
}

/** What a phone's amount row says of a refused amount, in the order the row checks them (the fiat entry,
 * the field, the estimate, Max): one line, its hint under Options. */
export function amountLineOf(shown: Shown, amount: ReturnType<typeof usePayAmount>, estimate: AmountLine | null, max: { error: string | null; line: AmountLine | null }): AmountLine | null {
  const { fiat } = amount;
  if (fiat.error) return { line: fiatErrorLine(fiat)! };
  const field = amount.error ? amountFieldLine(amount.duffs, shown.name, amount.text) : null;
  if (field) return { line: field };
  if (amount.error) return { line: amount.error };
  return estimate ?? (max.error ? (max.line ?? { line: max.error }) : null);
}

export function useMaxOrigin(shown: Shown, initial = false) {
  const [fromMax, setFromMax] = useState(initial);
  const balance = useUi((s) => s.discreet) ? shown.masked() : undefined;
  return { fromMax, setFromMax, balance, mask: fromMax ? balance : undefined };
}

/** Pay's amount field with its fiat entry (MP-01): the form reads `fiat.error` too, so Review is
 * never open while the field shows one. */
export function usePayAmount(shown: Shown, initial: string) {
  const amount = useAmountField(shown, initial);
  return { ...amount, fiat: useFiatEntry(shown, amount) };
}

/** What the chosen coin source can spend (the engine's `maxSpendable`), for "Available"; `undefined`
 * while it loads or when "Selected coins" has none yet. Under the coin keys, so coin events refresh it,
 * except while `hold` (a sheet is up). */
export function useAvailable(walletId: string, advanced: Advanced, hold: boolean): number | undefined {
  return useAvailableRead(walletId, advanced, hold).duffs;
}

/** The chosen coins (`keys`) a payment takes, summed up by the engine as in the coin list. The fee and who is
 * paid change neither their number nor their amount. */
export function useChosenSummary(walletId: string, keys: readonly string[], on = true) {
  const b = useBackend();
  return useQuery({
    queryKey: ["coins", walletId, "chosen", keys] as const,
    queryFn: () => b.coinSelectionSummary(walletId, keys.map(outpointOf), true, [], null, { kind: "recommended", targetBlocks: DEFAULT_TARGET_BLOCKS }),
    enabled: on && keys.length > 0,
    retry: false,
  });
}

/** `useAvailable`, and whether its read failed. Zero is a figure (chosen coins none of which can pay); `undefined`:
 * none yet, or none at all. Chosen coins one of which the payment refuses have no most to send: the figure is then
 * what the others hold, as in the coin list. Not for a payment to a Shielded address (`toShielded`), which takes
 * other coins than that list counts. */
export function useAvailableRead(walletId: string, advanced: Advanced, hold: boolean, toShielded = false): { duffs: number | undefined; failed: boolean } {
  const b = useBackend();
  const source = coinSource(advanced);
  const picked = advanced.coins === "selected";
  const none = picked && advanced.selected.length === 0;
  const available = useQuery({
    queryKey: [...keys.coinsAll(walletId), "available", source],
    queryFn: () => b.maxSpendable(walletId, source, feeMode(advanced) ?? feeMode(DEFAULT_ADVANCED)!),
    enabled: !none && !hold,
    retry: false,
  });
  const others = useChosenSummary(walletId, advanced.selected, picked && !toShielded && !hold).data;
  if (none) return { duffs: undefined, failed: false };
  const failed = available.isError;
  if (!picked || (!failed && available.data !== undefined)) return { duffs: available.data, failed };
  return { duffs: toShielded ? undefined : others?.amount, failed };
}

/** The draft's live estimate of `spec` and what its refusal says: on a field, or under the form
 * (`general`, with what holds the payment back besides), or as a `notice`. `hold`: estimate
 * nothing (locked, or the form says why not). */
export function useEstimate(walletId: string, draft: DraftApi, spec: DraftSpec | null, advanced: Advanced, hold: boolean, shown: Shown, recipientRevision: string) {
  const b = useBackend();
  const sync = useShownSync(b);
  const { chain, amountUnit } = shown;
  const balance = useUi((s) => s.discreet) ? shown.masked : shown.withUnit;
  /** How many estimates in a row ended because an order's earlier moves can't be read, and what that said. */
  const unread = useRef<{ failures: number; text: string | null }>({ failures: 0, text: null });
  // Under the wallet's coin keys: a payment or new coins refresh the estimate (events.ts).
  const estimate = useQuery({
    queryKey: [...keys.coinsAll(walletId), "estimate", recipientRevision, spec] as const,
    queryFn: () =>
      draft.estimate(spec!).then(
        (e) => {
          unread.current.failures = 0;
          return e;
        },
        (e: unknown) => {
          unread.current = e instanceof PayFundingUnread ? { failures: unread.current.failures + 1, text: e.text } : { failures: 0, text: null };
          throw e;
        },
      ),
    enabled: !!spec && !hold,
    // Asked again only while it is enabled and its page shows: a lock, an expired order or another page ends it.
    refetchInterval: (q) => (q.state.error instanceof PayFundingUnread ? askAgainMs(unread.current.failures) : false),
    retry: false,
    gcTime: 0,
  });
  // A normal payment leaves a mixing wallet's mixed and mixing coins alone: say where they are.
  const normal = spec?.source.kind === "any";
  const mixing = useQuery({ queryKey: keys.coinjoinStatus(walletId), queryFn: () => b.coinjoinStatus(walletId), retry: false, enabled: normal });
  // A disabled query keeps its cached data: the hints are for the normal source alone.
  const { fullyMixed = 0, mixableUnfinished = 0 } = mixing.data?.balances ?? {};
  // With no mixing session running, a normal payment already counts the CoinJoin coins: nothing to point at.
  // Denominations the wallet cannot mix (restored BIP44 ones) are the send account's: a normal payment counts
  // them too, so none "stays apart".
  const idle = mixing.data?.state === "idle" && mixing.data.sessions.length === 0;
  const hints = normal ? { mixed: !idle && fullyMixed > 0, mixing: !idle && mixableUnfinished > 0, stalled: false } : undefined;
  const pending = usePaymentPending(walletId).confirming;
  const error = estimate.error;
  let refusal = estimate.isError ? sendErrorText(error, chain, amountUnit, hints) : null;
  if (normal && spec) {
    const requested = spec.recipient.amount + spec.more.reduce((sum, recipient) => sum + recipient.amount, 0);
    const shortfall = pendingRefusal(error, requested, pending, hints, balance);
    if (shortfall) refusal = { text: shortfall, field: "amount", line: pendingLine(pending, balance) };
  }
  // A fully mixed payment refused as an absurd fee: offer Subtract fee with what it would send,
  // from the engine's own estimate of it (MX-FEE); a refusal of that too leaves the reason alone.
  const mixed = estimate.isError && spec ? mixedFeeText(estimate.error, spec, chain, amountUnit) : null;
  // With added recipients the offer would make a second one subtract the fee: none is offered.
  const subtracted = mixed && spec && spec.more.length === 0 ? { ...spec, recipient: withSubtractFee(spec.recipient) } : null;
  const offer = useQuery({
    queryKey: [...keys.coinsAll(walletId), "estimate", recipientRevision, subtracted] as const,
    queryFn: () => draft.estimate(subtracted!),
    enabled: !!subtracted && !hold,
    retry: false,
    gcTime: 0,
  });
  let general: string | null = null;
  let notice: PayNotice | null = null;
  // A read that is made again clears its error meanwhile: what it said stays until there is an answer.
  if (!!spec && !hold && estimate.isPending && unread.current.failures > 0) general = unread.current.text;
  else if (mixed) general = mixed;
  // A refusal of a field shows under it and here too: Review's reason is the footer's.
  else if (estimate.isError) ({ general, notice } = estimateRefusal(estimate.error, !!spec && isContact(spec.recipient), refusal?.text ?? null, sync?.caughtUp !== true));
  else if (advanced.coins === "selected" && advanced.selected.length === 0) general = t("pay.form.chooseCoins");
  else if (!feeMode(advanced)) general = t("pay.form.enterRate");
  else if (advanced.changeAddress !== null && advanced.changeAddress.trim() === "") general = t("pay.form.enterChangeAddress");
  // The engine names which recipient it refused (`{kind: "recipient", index}`); without, the first.
  const data = estimate.isError ? (estimate.error as { data?: { kind?: string; index?: number } | null }).data : null;
  const refusedIndex = data?.kind === "recipient" && typeof data.index === "number" ? data.index : 0;
  const fieldError = (f: "address" | "amount", index = 0) => (refusal?.field === f && refusedIndex === index ? refusal.text : null);
  /** A phone's line for the amount's refusal (`AmountLine`); `null` with no refusal of it. */
  const fieldLine = (index = 0): AmountLine | null => (refusal?.field === "amount" && refusedIndex === index ? (refusal.line ?? { line: refusal.text }) : null);
  const ready = !!spec && estimate.isSuccess && !estimate.isFetching && !hold;
  /** Said until a read made again went through: its room stays, so that nothing under it moves. */
  const cleared = estimate.isSuccess ? unread.current.text : null;
  return { estimate, general, cleared, notice, fieldError, fieldLine, ready, offer: subtracted && offer.isSuccess ? offer.data.totalSent : null };
}

/** Max (U-03): everything the chosen coins can pay, the fee subtracted from it. */
export function useMax(
  walletId: string,
  advanced: Advanced,
  shown: Shown,
  set: (amountText: string) => void,
  othersTotal = 0,
  othersPending = false,
  recipientRevision = "",
  acceptResult: () => boolean = () => true,
  offer: (max: number) => number = (max) => max,
  choice = "",
) {
  const b = useBackend();
  const [refused, setRefused] = useState<{ of: string; why: { cause: unknown } | { asked: number; pending: number; max: number } } | null>(null);
  const balance = useUi((s) => s.discreet) ? shown.masked : shown.withUnit;
  const fee = feeMode(advanced);
  const source = coinSource(advanced);
  const pending = usePaymentPending(walletId).confirming;
  const scope = JSON.stringify([walletId, source, fee, shown.unit, recipientRevision]);
  // A refusal is said only of the coins and the balance (`choice`) it was made for.
  const refusedOf = JSON.stringify([walletId, source, choice]);
  const refusal = refused?.of === refusedOf ? refused.why : null;
  const currentScope = useRef(scope);
  currentScope.current = scope;
  const seq = useRef(0);
  const clearError = () => {
    seq.current += 1;
    setRefused(null);
  };
  // The added recipients' total now: an answer for another total is dropped.
  const others = useRef(othersTotal);
  others.current = othersTotal;
  const accept = useRef(acceptResult);
  accept.current = acceptResult;
  const run = async () => {
    setRefused(null);
    if (!fee || othersPending) return;
    const asked = others.current;
    const started = ++seq.current;
    const current = () => started === seq.current && scope === currentScope.current && asked === others.current && accept.current();
    try {
      const max = offer(await b.maxSpendable(walletId, source, fee));
      // With added recipients, Max is what is left once they are paid.
      if (!current()) return;
      if (max > asked) {
        set(fieldAmount(shown, max - asked));
      } else {
        setRefused({ of: refusedOf, why: { asked, max, pending: advanced.coins === "any" ? pending : 0 } });
      }
    } catch (e) {
      if (!current()) return;
      setRefused({ of: refusedOf, why: { cause: e } });
    }
  };
  let error = null;
  let line = null;
  if (refusal && "cause" in refusal) {
    const said = sendErrorText(refusal.cause, shown.chain, shown.amountUnit);
    error = said?.text ?? errorMessage(refusal.cause);
    line = said?.line ?? null;
  } else if (refusal) {
    const { asked, max, pending } = refusal;
    const shortfall = pendingShortfall(asked + 1, max, pending, balance);
    error = shortfall ?? t(asked > 0 ? "pay.error.exceedsBalance" : "common.noSpendable");
    line = shortfall ? pendingLine(pending, balance) : { line: t(asked > 0 ? "pay.amountLine.moreThanCanSend" : "pay.amountLine.noDash") };
  }
  /** Refused because these coins hold nothing to send now, not even beside other recipients. */
  const nothing = refusal !== null && !("cause" in refusal) && refusal.asked === 0;
  return { run, error, line, clearError, nothing, disabled: !fee || othersPending };
}

/** What the two amounts below are drawn with, read once by the component that draws them. */
export type AmountTools = { t: ReturnType<typeof useT>; keepsKeypad: ReturnType<typeof useKeepsKeypad> };

export type AmountFieldsProps = {
  shown: Shown;
  amount: ReturnType<typeof usePayAmount>;
  max: ReturnType<typeof useMax> & { busy?: boolean; why?: string | null };
  /** The amount is what Max filled in: a phone's Max shows it is on. */
  maxOn?: boolean;
  mask?: string;
  error: string | null;
  /** A phone's line for a refused amount (`amountLineOf`), and the notice its hint is in. */
  line?: AmountLine | null;
  noticeId?: string;
  available: number | undefined;
  pending?: number;
  /** What Home says is held in the Dash wallet. */
  held?: number;
  /** The coin source `available` counts. */
  coins: CoinChoice;
  subtractFee: boolean;
  onSubtractFee: (on: boolean) => void;
  inputRef?: Ref<HTMLInputElement>;
  /** A recipient is set: a phone's keypad comes up. */
  dock?: boolean;
};

/** The amount with Max, then Subtract fee (U-03), and the fiat toggle with the other unit under it
 * (MP-01). `error`: the estimate's refusal of the amount. Drawn by `SendAmount` (PayFromBalance.tsx). */
export function amountFields({
  shown,
  amount,
  max,
  error,
  available,
  pending = 0,
  held = 0,
  coins,
  subtractFee,
  onSubtractFee,
  inputRef,
  dock = false,
  maxOn = false,
  mask,
  line = null,
  noticeId,
}: AmountFieldsProps, { t, keepsKeypad }: AmountTools) {
  const { fiat } = amount;
  const availableAmount = available === undefined ? "" : fiat.discreet ? shown.masked() : shown.brief(available);
  const said = fiat.error ?? amount.error ?? error ?? max.error;
  const holds = heldText(held, fiat.discreet ? shown.masked : shown.briefWithUnit);
  const info = available !== undefined && (pending > 0 || holds !== null) && !fiat.discreet && <AvailableInfo shown={shown} available={available} pending={pending} holds={holds} />;
  if (shown.phone)
    return (
      <PhoneAmountRow
        shown={shown}
        amount={amount}
        mask={mask}
        inputRef={inputRef}
        dock={dock}
        said={said === null ? null : (line?.line ?? said)}
        describedBy={line?.hint ? noticeId : undefined}
        max={{ run: () => void max.run(), disabled: max.disabled, on: maxOn, busy: max.busy, why: max.why }}
        onValue={(text) => {
          max.clearError();
          fiat.onChange(text);
        }}
      >
        {/* From already says the balance: the available line stays for a screen reader's read of the field. */}
        {available !== undefined && (
          <span className="pay-available-line">
            <span className="pay-available" data-testid="pay-available">
              {coins === "any"
                ? t("pay.form.availableShort", { amount: availableAmount, unit: shown.name })
                : t("pay.form.availableLine", { label: availableLabel(coins), amount: availableAmount, unit: shown.name })}
            </span>
            {info}
          </span>
        )}
      </PhoneAmountRow>
    );
  return (
    <FormField
      label={t("pay.form.amount", { unit: fiat.unitName })}
      error={fiat.error ?? amount.error ?? error ?? max.error}
      hint={
        (available !== undefined || fiat.toggle.shown) && (
          <>
            <FiatSecondary entry={fiat} mask={mask} duffs={amount.duffs} testId="pay-amount-other" />
            {available !== undefined &&
              (shown.phone ? (
                // One quiet line; the ⓘ only when part of the balance is still arriving.
                <span className="pay-available-line">
                  <span className="pay-available" data-testid="pay-available">
                    {coins === "any"
                      ? t("pay.form.availableShort", { amount: availableAmount, unit: shown.name })
                      : t("pay.form.availableLine", { label: availableLabel(coins), amount: availableAmount, unit: shown.name })}
                  </span>
                  {info}
                </span>
              ) : (
                <>
                  <span className="pay-available" data-testid="pay-available">
                    {t("pay.form.availableLine", { label: availableLabel(coins), amount: availableAmount, unit: shown.name })}
                  </span>
                  {pending > 0 && (
                    <span className="pay-available-pending">
                      <span className="pay-available-dot"> · </span>
                      {t("common.pendingAmount", { amount: fiat.discreet ? shown.masked() : shown.briefWithUnit(pending) })}
                    </span>
                  )}
                  {holds !== null && (
                    <span className="pay-available-pending" data-testid="pay-available-held">
                      <span className="pay-available-dot"> · </span>
                      {holds}
                    </span>
                  )}
                </>
              ))}
          </>
        )
      }
      aside={
        <label className="checkbox-row pay-subtract-fee">
          <SwitchInput data-testid="pay-subtract-fee" checked={subtractFee} onChange={(e) => onSubtractFee(e.target.checked)} />
          {t("pay.form.subtractFee")}
        </label>
      }
    >
      {(p) => (
        <span className="amount-entry">
          <AmountInput
            {...p}
            inputRef={inputRef}
            dock={dock}
            unit={fiat.active ? fiat.currency : drawsGlyph(shown.name) ? <Glyph factor={0.78} /> : shown.name}
            data-testid="pay-amount"
            value={fiat.value}
            mask={mask}
            autoComplete="off"
            placeholder={fiat.placeholder}
            onValue={(text) => {
              max.clearError();
              fiat.onChange(text);
            }}
          />
          <FiatToggle entry={fiat} shown={shown} testId="pay-amount-toggle" />
          <DashButton {...keepsKeypad} variant="tintedBlue" size="small" className={max.busy === undefined ? undefined : "amount-max"} data-testid="pay-max" aria-busy={max.busy} title={max.disabled ? (max.why ?? undefined) : undefined} onClick={() => void max.run()} disabled={max.disabled}>
            <span className="amount-max-label">{t("pay.form.max")}</span>
            {max.busy && <span className="spinner" aria-hidden="true" />}
          </DashButton>
        </span>
      )}
    </FormField>
  );
}


/** A phone's amount on Send, from any source (compact-amount.css, the shared amount row): the amount
 * and its unit in the track, Max at the end, and under them one line held from the first frame, the
 * other currency and its switch or in its place what is wrong with the amount, so nothing moves when
 * either comes or the source changes. `children`: more for a screen reader's read of the line. */
/** How many times a one-line text's type may step down to fit its line (the steps are compact-money.css's). */
const FIT_STEPS = 2;

/** A one-line text that never wraps: while it runs past its line, its type steps down a size, as an amount's
 * digits do, and past the last step scales to its line; back to the first size when the text or the line's width
 * changes or its glyphs do. Every step is taken before paint: in layout effects, and on a width change or a
 * glyph change in a ResizeObserver's callback. */
function useFitLine(text: string | null) {
  const ref = useRef<HTMLSpanElement>(null);
  const words = useRef<HTMLSpanElement>(null);
  const [width, setWidth] = useState(0);
  const [drawn, setDrawn] = useState(0);
  const [sized, setSized] = useState(0);
  // A step is the step of one text at one width, as its glyphs are then drawn, at one text size: another starts again
  // at the first size.
  const key = `${text}\u0000${width}\u0000${drawn}\u0000${sized}`;
  const [fit, setFit] = useState<{ key: string; step: number; px: number | null }>({ key, step: 0, px: null });
  const step = fit.key === key ? fit.step : 0;
  const px = fit.key === key ? fit.px : null;
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el || el.scrollWidth <= el.clientWidth + 0.5) return;
    if (step < FIT_STEPS) return setFit({ key, step: step + 1, px: null });
    // Past the last step its type scales to its line, as the amount's digits do at their smallest size: never cut.
    const size = parseFloat(getComputedStyle(el).fontSize);
    setFit({ key, step, px: Math.floor(((size * el.clientWidth) / el.scrollWidth) * 10) / 10 });
  });
  useEffect(() => {
    const row = ref.current?.closest(".ph-amount-row");
    if (!row) return;
    // Rendered in the callback, before the frame at the new width is painted: never a frame of the old step.
    const seen = new ResizeObserver((entries) =>
      flushSync(() => {
        for (const entry of entries) {
          if (entry.target === row) setWidth(Math.round(entry.contentRect.width));
          else setDrawn(Math.round(entry.contentRect.width * 10));
        }
      }),
    );
    seen.observe(row);
    // The words at the line's first size, which no step resizes: their width changes only as their glyphs do (a
    // script's face, Cyrillic say, arriving after the line was fitted), and the line is fitted again before that
    // frame is painted.
    if (words.current) seen.observe(words.current);
    // The text size is set on <html>: the line is fitted again in the change's microtask, before the frame at the new
    // size is painted (an observer of the line's own boxes may hear of it only a frame later).
    const html = document.documentElement;
    const scaleOf = () => html.style.getPropertyValue("--compact-text-scale");
    let scale = scaleOf();
    const root = new MutationObserver(() => {
      if (scaleOf() === scale) return;
      scale = scaleOf();
      flushSync(() => setSized((n) => n + 1));
    });
    root.observe(html, { attributes: true, attributeFilter: ["style"] });
    return () => {
      seen.disconnect();
      root.disconnect();
    };
  }, [text === null]);
  return { ref, words, step, px };
}

/** A phone's empty amount: beside a unit written out ("mtDASH") a "0", which the large type holds as it holds
 * one digit, so the first key never changes the figure's size; else the entry's own placeholder. */
export const phonePlaceholder = (shown: Shown, fiat: { active: boolean; placeholder: string }) => (!fiat.active && !drawsGlyph(shown.name) ? "0" : fiat.placeholder);

/** A refused amount said on a phone amount row's one line (`.ph-amount-row`): its type steps down to fit, it never
 * wraps and is never cut (`useFitLine`). */
export function OneLineRefusal({ said, id, hidden = false }: { said: string; id?: string; hidden?: boolean }) {
  const fit = useFitLine(said);
  return (
    <>
      <span ref={fit.ref} id={id} className="field-error" aria-hidden={hidden || undefined} data-fit={fit.step || undefined} style={fit.px === null ? undefined : { fontSize: `${fit.px}px` }}>
        {said}
      </span>
      <span ref={fit.words} className="field-error-words" aria-hidden="true">
        {said}
      </span>
    </>
  );
}

export function PhoneAmountRow({
  shown,
  amount,
  inputRef,
  dock = false,
  said,
  mask,
  describedBy,
  max,
  onValue,
  field,
  children,
}: {
  shown: Shown;
  amount: Pick<ReturnType<typeof usePayAmount>, "fiat" | "duffs">;
  inputRef?: Ref<HTMLInputElement>;
  dock?: boolean;
  /** A refused amount, said on the row's one line: its type steps down to fit, it never wraps. */
  said: string | null;
  mask?: string;
  /** More about it elsewhere on the form (the notice under Options). */
  describedBy?: string;
  max?: { run: () => void; disabled: boolean; busy?: boolean; why?: string | null; on?: boolean };
  /** What a key does to the text: the entry's own change by default. */
  onValue?: (text: string) => void;
  /** What the field shows in place of the typed amount (Max), and whether it takes keys. */
  field?: { value?: string; placeholder?: string; disabled?: boolean };
  children?: ReactNode;
}) {
  const t = useT();
  const id = useId();
  const { fiat } = amount;
  const keepsKeypad = useKeepsKeypad();
  return (
    <div className="pay-amount-row ph-amount-row">
      <label className="form-field ph-amount-track" htmlFor={id}>
        {t("pay.form.amount", { unit: fiat.unitName })}
        <AmountInput
          id={id}
          inputRef={inputRef}
          dock={dock}
          unit={fiat.active ? fiat.currency : drawsGlyph(shown.name) ? <Glyph factor={0.78} /> : shown.name}
          data-testid="pay-amount"
          value={fiat.value}
          mask={mask}
          autoComplete="off"
          placeholder={phonePlaceholder(shown, fiat)}
          aria-invalid={!!said}
          aria-describedby={said ? [`${id}-error`, describedBy].filter(Boolean).join(" ") : `${id}-sub`}
          onValue={onValue ?? fiat.onChange}
          {...field}
        />
      </label>
      {max && (
        <DashButton {...keepsKeypad} variant="tintedBlue" size="small" className="ph-amount-max" data-testid="pay-max" aria-pressed={max.on} aria-busy={max.busy} disabled={max.disabled} title={max.disabled ? (max.why ?? undefined) : undefined} onClick={max.run}>
          {t("pay.form.max")}
          {max.busy !== undefined && <span className="spinner" aria-hidden="true" style={{ visibility: max.busy ? "visible" : "hidden" }} />}
        </DashButton>
      )}
      <div className="ph-amount-sub amount-switch-line" id={said ? undefined : `${id}-sub`}>
        {said ? (
          <>
            <OneLineRefusal said={said} id={`${id}-error`} />
            {fiat.unpriced && <FiatToggle entry={fiat} shown={shown} testId="pay-amount-toggle" />}
          </>
        ) : (
          <>
            <FiatSecondary entry={fiat} mask={mask} duffs={amount.duffs} testId="pay-amount-other" />
            <FiatToggle entry={fiat} shown={shown} testId="pay-amount-toggle" />
          </>
        )}
        {children}
      </div>
    </div>
  );
}

/** A phone's ⓘ after the available line: the exact amount, what is still arriving and what is held (`holds`). */
function AvailableInfo({ shown, available, pending, holds }: { shown: Shown; available: number; pending: number; holds: string | null }) {
  const t = useT();
  return (
    <InfoTip label={t("pay.form.availableInfo.open")} title={t("pay.form.availableInfo.title")} testId="pay-available-info">
      <p className="sheet-text" data-testid="pay-available-exact">
        {t("pay.form.availableInfo.available", { amount: shown.briefWithUnit(available) })}
      </p>
      {pending > 0 && (
        <p className="sheet-text" data-testid="pay-available-pending">
          {t("pay.form.availableInfo.pending", { amount: shown.briefWithUnit(pending) })}
        </p>
      )}
      {holds !== null && (
        <p className="sheet-text" data-testid="pay-available-held">
          {[holds, t("home.core.pendingExcludedDetail")].join(t("home.core.separator"))}
        </p>
      )}
    </InfoTip>
  );
}

/** Today's value of an amount where a phone shows it (none while Discreet mode hides amounts). */
export function usePhoneFiat(phone: boolean): ((duffs: number) => string | null) | null {
  const fiat = useFiat();
  const discreet = useUi((s) => s.discreet);
  return phone && !discreet ? fiat.text : null;
}

/** A fee as a phone says it: in the local currency, else short, never eight decimals of dust. */
export function phoneFee(duffs: number, shown: Shown, fiat: ((duffs: number) => string | null) | null): string {
  const money = fiat?.(duffs);
  if (money) return money;
  if (duffs > 0 && duffs < TINY_FEE) return t("pay.form.feeUnder", { amount: shown.brief(TINY_FEE), unit: shown.name });
  const short = shown.brief(duffs);
  return short === shown.exact(duffs) ? `${short} ${shown.name}` : t("pay.form.feeAbout", { amount: short, unit: shown.name });
}

/** A phone's fee cap: keep the exact amount so compact wording never rounds below the limit. */
export function phoneFeeAtMost(duffs: number, shown: Shown): string {
  return shown.withUnit(duffs);
}

/** Below this a fee is "under" it (0.0001 DASH). */
const TINY_FEE = 10_000;

/** The fee line, or what holds the payment back; then Review. */
export function PayFooter({
  problem,
  fee,
  total = null,
  entered = null,
  mask,
  shown,
  ready,
  incomplete,
  reviewRef,
  offer,
  reviewLabel,
  form = "address",
  above,
  heldBy,
  waitsFor,
  show,
}: {
  reviewLabel?: string;
  /** What an incomplete form still needs. */
  form?: PayForm;
  problem: string | null;
  /** Subtract fee would send this amount; its button turns it on (MX-FEE). Pass it only for settled fields. */
  offer?: { amount: number; accept: () => void } | null;
  /** The form has no address or amount to estimate yet (as against an estimate still being worked out). */
  incomplete: boolean;
  /** The estimate's fee, when there is one for the current form. */
  fee: number | null;
  /** What leaves the wallet in all with that fee (the confirm sheet's total), when known. */
  total?: number | null;
  /** The amount typed, when the fee may come out of it; otherwise the total less the fee. */
  entered?: number | null;
  mask?: string;
  shown: Shown;
  ready: boolean;
  reviewRef: Ref<HTMLButtonElement>;
  /** What has to be answered before Review, on a row of its own above it. */
  above?: ReactNode;
  /** The id of the text in `above` that says why Review waits, while it does. */
  heldBy?: string;
  /** What a complete form waits for, where that is known. */
  waitsFor?: string;
  /** Opens the move that the form waits for, or that holds it back. */
  show?: { label: string; run: () => void } | null;
}) {
  const t = useT();
  const fiat = usePhoneFiat(shown.phone);
  const waiting = incomplete ? incompleteText(form) : (waitsFor ?? t("pay.checking"));
  // Outside #pay-reason, so Review's description stays the reason alone.
  const shows = show && !incomplete && (
    <>
      {" "}
      <DashButton variant="tintedBlue" size="small" data-testid="pay-show-move" onClick={show.run}>
        {show.label}
      </DashButton>
    </>
  );
  return (
    <div className="pay-footer" data-testid="pay-footer">
      {above}
      <div className="pay-footer-text" aria-live="polite">
        {/* A phone has no room for the fee beside what is asked first. */}
        {shown.phone && heldBy && !problem ? null : problem ? (
          <>
            <span className="form-problem" id="pay-reason" data-testid="pay-problem">
              {problem}
            </span>
            {shows}
            {offer && (
              <span className="form-problem" data-testid="pay-offer">
                {" "}
                {t.rich("pay.form.offer", { amount: <AmountText text={mask ?? shown.exact(offer.amount)} unitName={shown.name} glyph={false} /> })}{" "}
                <DashButton variant="tintedBlue" size="small" data-testid="pay-subtract-offer" onClick={offer.accept}>
                  {t("pay.form.turnOnSubtractFee")}
                </DashButton>
              </span>
            )}
          </>
        ) : fee !== null ? (
          // A phone says the fee in one quiet line, in money people know, and leaves the total to the
          // Review. A window says both in the short form; the exact figures are the Review's, and a hover away.
          <span className="pay-footer-sum" id="pay-reason">
            <span className="pay-fee-line" data-testid="pay-fee-line">
              {shown.phone
                ? t("pay.form.networkFee", { amount: phoneFee(fee, shown, fiat) })
                : t.rich("pay.form.networkFee", { amount: <AmountText text={shown.brief(fee)} unitName={shown.name} glyph={false} title={shown.withUnit(fee)} /> })}
            </span>
            {!shown.phone && total !== null && (
              <span className="pay-total-line" data-testid="pay-total">
                {t.rich("pay.form.total", { amount: <AmountText text={mask ?? shown.briefTotal(total, entered ?? total - fee)} unitName={shown.name} glyph={false} title={mask ?? shown.withUnit(total)} /> })}
              </span>
            )}
          </span>
        ) : !ready ? (
          <>
            <span className="field-hint" id="pay-reason" data-testid="pay-incomplete" data-waits={!incomplete && waitsFor ? "" : undefined}>
              {waiting}
            </span>
            {shows}
          </>
        ) : null}
      </div>
      <DashButton ref={reviewRef} type="submit" variant="filledBlue" size="large" data-testid="pay-continue" disabled={!ready} aria-describedby={heldBy} why={problem ?? (heldBy ? null : waiting)} whyId="pay-reason">
        {reviewLabel ?? t("pay.form.review")}
      </DashButton>
    </div>
  );
}
