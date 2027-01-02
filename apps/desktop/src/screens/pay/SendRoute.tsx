// Pay ▸ a payment the address's own balance cannot make (sendRoute.ts): the Shielded or Platform
// balance paying a Dash address, or the Dash wallet paying a Shielded one, authorized once and
// routed by destination. The confirm starts it and its sheet follows it to Sent; left before it
// lands, a route lives in history (RoutePending.tsx).

import { sendWords } from "../../components/sendWords";
import { summaryMark } from "../../components/stepSummary";
import { tipName, type TipRecipient } from "../../dashpay/tips";
import { useEffect, useId, useRef, useState, type ReactNode } from "react";
import { useQueryClient } from "@tanstack/react-query";
import type { NetworkInfo, SendRouteView } from "../../api/generated/types";
import { keys, SEND_ROUTE_WATCH_MS, sendRoutesNow, useBackend, useEarlierStep, usePaymentSync, usePlatformAddresses, useSendRoutes, useShieldedStatus } from "../../api/queries";
import { routeOpen, SHIELDED_CODES } from "../../api/pending";
import { isCode, refusedForEarlier, SHIELDED_COPY } from "../../shielded/flow";
import { ArrivalSeen, arrivedAfterAll } from "./ArrivalSeen";
import { device } from "../../app/device";
import { useCompact } from "../../app/layout";
import { leaveFinishedFlow } from "../../app/navigation";
import { AddressLine } from "../../components/AddressLine";
import { DashButton, Icon } from "../../components/basics";
import { Sheet } from "../../components/sheet";
import { WalletName } from "../../components/walletName";
import { useT } from "../../i18n";
import { useModel } from "../../onboarding/model";
import { useFormats } from "../ShieldedSheet";
import { sourceLabel } from "./fromBalance";
import { useCancelWaits } from "./cancelWaits";
import { paymentTotal, refusalAdds, refusesFigures, resumeRefusalText, routeErrorText, routeProgress, routeWaitsForSync, sendRouteFor, withRoute, type PaymentQuote, type RouteProgress } from "./sendRouteFlow";
import { syncOffOf } from "./paymentSync";
import { useSendHold } from "./usePaymentSyncHold";
import { type WalletPayee } from "./wallet";
import { UnknownAsk } from "../RoutePending";
import { ReviewedWalletPayee, walletPayeeSub } from "./WalletPayeeView";

function Row({ label, testId, children, address, className }: { label: string; testId: string; children: ReactNode; address?: boolean; className?: string }) {
  return (
    <div className={className ? `detail-row ${className}` : "detail-row"}>
      <dt className="detail-label">{label}</dt>
      <dd className={address ? "detail-value withdraw-to" : "detail-value"} data-testid={testId}>
        {children}
      </dd>
    </div>
  );
}

/** A payment the sheet started, from Send to its result: on its way, paid, or stopped. Sending and
 * sent share one footprint, so nothing moves when the payment lands; a stopped one says more. */
function RouteProgressView({ progress, amount, recipient, recipientName, refused, seen, starting, resuming, busy, cancelling, cancelLast, cancelWaits, onResume, onCancel, onClose, onDone }: {
  progress: RouteProgress;
  amount: string;
  recipient: string;
  recipientName?: string;
  /** Why Resume did not send it. */
  refused: string | null;
  /** At its end: notes that the user read it. */
  seen: ReactNode;
  /** Start still runs: the payment can't be left yet. */
  starting: boolean;
  resuming: boolean;
  /** Resume or Cancel runs. */
  busy: boolean;
  /** Cancel does, and goes on without the sheet. */
  cancelling: boolean;
  /** Cancel was chosen last, here: Close keeps the focus, also until the payment is read again. */
  cancelLast: boolean;
  /** Cancel waits until another payment is sent. */
  cancelWaits: boolean;
  onResume: () => void;
  /** Offered while no answer says whether it was sent. */
  onCancel: () => void;
  onClose: () => void;
  onDone: () => void;
}) {
  const t = useT();
  const compact = useCompact();
  // A phone keeps the address to one line; the window shows every character, as a payment's review must.
  const to = recipientName
    ? <WalletName className="verbatim" name={recipientName} />
    : compact ? <AddressLine address={recipient} /> : <bdi className="withdraw-to" dir="ltr">{recipient}</bdi>;
  const sent = progress.kind === "sent";
  const stopped = progress.kind === "stopped" ? progress : null;
  const waits = useCancelWaits<HTMLParagraphElement>(cancelWaits);
  const look = sent ? "result-sent" : stopped?.ended ? "result-failed" : stopped ? "result-unknown" : "";
  return (
    <div className="form-stack">
      <div className={`result pay-route-progress ${look}`} role="status" data-testid="pay-route-progress" data-state={progress.kind} data-result-success={sent || undefined}>
        <span className="pay-route-progress-mark">
          {progress.kind === "sending" ? <span className="spinner" aria-hidden="true" /> : <Icon id={sent ? "txDetailSent" : stopped?.ended ? "txDetailError" : "messageWarning"} size={50} />}
        </span>
        <p className="result-amount">
          <bdi dir="ltr">{amount}</bdi>
        </p>
        <p ref={waits.ref} className="result-text pay-route-progress-text" data-testid="pay-route-progress-text" style={{ minHeight: waits.minHeight }}>
          {stopped && waits.says ? t("pay.route.card.cancelWaits") : stopped ? <>{stopped.text}{!refused && seen}</> : t.rich(sent ? "pay.route.sheet.sentTo" : "pay.route.sheet.sendingTo", { recipient: to })}
        </p>
        <p className="pay-route-progress-note" data-testid="pay-route-progress-note">
          {progress.kind === "sending" && !starting ? t("pay.route.sheet.keepsGoing") : null}
        </p>
      </div>
      {refused && (
        <p className="form-problem" role="alert" data-testid="pay-route-refused">
          {refused}
          {seen}
        </p>
      )}
      <div className="sheet-actions">
        {sent ? (
          <DashButton variant="filledBlue" size="large" data-testid="pay-route-done" data-autofocus data-result-action onClick={onDone}>
            {t("transfer.outcome.done")}
          </DashButton>
        ) : (
          <>
            <DashButton variant="tintedGray" size="large" data-testid="pay-route-close" data-autofocus={!stopped?.resume || cancelLast || undefined} disabled={starting || (busy && !cancelling)} onClick={onClose}>
              {t("pay.result.close")}
            </DashButton>
            {stopped?.unknown && stopped.resume && (
              <DashButton variant="tintedGray" size="large" data-testid="pay-route-cancel" disabled={starting || busy} onClick={onCancel}>
                {t("pay.route.card.cancel")}
              </DashButton>
            )}
            {stopped?.resume && (
              <DashButton variant="filledBlue" size="large" data-testid="pay-route-resume" data-autofocus arm disabled={busy} onClick={onResume}>
                {resuming ? t("pay.route.card.finishing") : t("pay.route.card.finish")}
              </DashButton>
            )}
          </>
        )}
      </div>
    </div>
  );
}

/** The balance a two-step payment takes from, in credits, as Pay's From shows it (Shielded's, or Platform's movable
 * credits); none while unread or for a Dash payment. */
export function useRouteSourceBalance(walletId: string, source: PaymentQuote["source"] | null | undefined): bigint | undefined {
  const shielded = useShieldedStatus(walletId).data;
  const platform = usePlatformAddresses(walletId).data;
  if (source === "shielded") return shielded?.active && shielded.ready ? BigInt(shielded.balance) : undefined;
  if (source === "platform") return platform ? BigInt(platform.movableCredits) : undefined;
  return undefined;
}

export function RouteConfirmSheet({ fromMax, tip, acceptEarlier, quote, wallet, walletId, network, onClose, onReviewAgain, onLeave = leaveFinishedFlow }: {
  fromMax?: boolean;
  /** Leaves a payment shown as sent, after `onClose` (by default, back to where Send was opened from). */
  onLeave?: () => void;
  tip?: TipRecipient;
  /** The earlier payments to them the user was warned of. */
  acceptEarlier?: string[];
  quote: PaymentQuote;
  wallet?: WalletPayee;
  walletId: string;
  network: NetworkInfo;
  onClose: (started: boolean) => void;
  /** Shows this payment's review again, once the sheet has closed. */
  onReviewAgain?: () => void;
}) {
  const t = useT();
  const compact = useCompact();
  const b = useBackend();
  const client = useQueryClient();
  const flow = useModel(sendRouteFor(b, walletId));
  const fmt = useFormats(network);
  // What is paid, its fee and total: every duff, without a phone's padding zeros.
  const pay = useFormats(network, "exact", true);
  const sourceBalance = useRouteSourceBalance(walletId, quote.source);
  const total = paymentTotal(quote, sourceBalance);
  const status = useShieldedStatus(walletId);
  const warning = quote.source === "shielded" && (!!status.data?.unrecordedSpends.length || isCode(flow.error?.error, SHIELDED_CODES.unrecordedSpend));
  const [result, setResult] = useState<"sent" | "pending" | "unknown" | null>(null);
  // A refusal of an earlier Start is not this one's; a route's own refusal stays (Home says it).
  useEffect(() => {
    if (flow.error?.call === "start") flow.clearError();
  }, [flow]);
  // The two-step payment this sheet started: it stays up until the payment lands or the user
  // leaves it to its card.
  const [started, setStarted] = useState<SendRouteView | null>(null);
  // From Send to Start's answer, once it had its authorization: the model reports the answer a
  // render before `started` is set, and the sending view must not blink in between.
  const [launching, setLaunching] = useState(false);
  const authorized = useRef(false);
  if (launching && flow.sending) authorized.current = true;
  // The routes there before Send, read fresh as Send is pressed: the one that appears since, to
  // this recipient for this amount, is this payment, whose record the engine writes before the
  // funds move. `null`: that read failed, and no route is taken for this payment before Start
  // answers.
  const known = useRef<ReadonlySet<string> | null>(null);
  const asking = useRef(false);
  const gone = useRef(false);
  useEffect(() => {
    gone.current = false;
    return () => {
      gone.current = true;
    };
  }, []);
  const format = { credits: fmt.credits, duffs: fmt.duffs, chain: fmt.shown.chain, unit: fmt.shown.amountUnit };
  // Read often only while it is on its way: not once it landed or stopped.
  const [watching, setWatching] = useState(false);
  /** The payment whose Cancel asks, as it stood then. */
  const [cancelling, setCancelling] = useState<SendRouteView | null>(null);
  const [cancelLast, setCancelLast] = useState(false);
  const routes = useSendRoutes(walletId, watching ? SEND_ROUTE_WATCH_MS : undefined);
  const starting = quote.source !== "core" && launching && authorized.current;
  // Start answers only once its own records are settled, which can be well after the recipient
  // was paid: the payment's result is shown as soon as its route says so.
  // `handed`: one that was handed over counts too, whatever is known of it.
  const paidIn = (all: SendRouteView[] | undefined, handed = false) => known.current === null ? undefined : all?.find((r) => !known.current?.has(r.id) && (r.state.kind === "sent" || (handed && (r.state.kind === "sending" || r.state.kind === "unknown"))) && r.recipient === quote.recipient.trim() && r.amountDuffs === quote.amountDuffs);
  const paidEarly = starting && !started ? paidIn(routes.data) : undefined;
  const route = started ? (routes.data?.find((r) => r.id === started.id) ?? started) : (paidEarly ?? null);
  // Step 1 pays the Dash wallet: with the sync off, nothing sees it land and step 2 never runs.
  const { held: syncHeld, text: syncHold } = useSendHold(walletId, quote.source !== "core" && result === null && !launching && route === null);
  // The engine's refusal for the sync is the hold's to say while there is one, and over once the hold went.
  const held = useRef(false);
  useEffect(() => {
    if (held.current && !syncHeld && isCode(flow.error?.error, "platform.sync_not_ready")) flow.clearError();
    held.current = syncHeld;
  }, [flow, syncHeld]);
  // Its refusal for an earlier step is over once that one ended, and says how it stands until then. The coins that step
  // took may refuse the payment after it: these figures are not to be approved then.
  useEarlierStep(walletId, { recipient: quote.recipient, duffs: quote.amountDuffs, coins: quote.source === "core" ? quote.coins : null }, quote.source === "core" && flow.error?.call === "start" ? flow.error.error : null, (now, ended) => {
    if (!now) return flow.clearError();
    flow.refusedNow(now, ended);
    void client.invalidateQueries({ queryKey: ["sendRouteQuote", walletId] });
  });
  const holdId = useId();
  const syncOff = syncOffOf(usePaymentSync(walletId, !!route && routeWaitsForSync(route)).data);
  const { refetch: rereadRoutes } = routes;
  useEffect(() => {
    if (syncOff) void rereadRoutes();
  }, [syncOff, rereadRoutes]);
  const progress: RouteProgress | null = route ? routeProgress(route, format, syncOff) : starting ? { kind: "sending" } : null;
  const onItsWay = progress?.kind === "sending";
  const paidNow = progress?.kind === "sent";
  useEffect(() => {
    if (paidNow) device.haptic("success");
  }, [paidNow]);
  useEffect(() => setWatching(onItsWay), [onItsWay]);
  const routeId = route?.id ?? null;
  useEffect(() => {
    flow.watch(routeId);
    return () => flow.watch(null);
  }, [flow, routeId]);
  const close = () => {
    // A Cancel goes on without this sheet: Activity has the payment, and what Cancel came to.
    if (launching || (flow.busy !== null && flow.busy !== "cancel")) return;
    // What another payment's Cancel came to is not this sheet's to drop.
    if (flow.busy === null) flow.clearError();
    onClose(result !== null || started !== null);
  };
  const refused = flow.error !== null && flow.error.id === null ? routeErrorText(flow.error.error, flow.error.call, { ...format, credits: pay.credits, duffs: pay.duffs, balance: fmt.mask, needed: fromMax ? fmt.mask : undefined }, quote.source, quote.source === "core" && quote.coins !== null) : null;
  // Refused while a payment is open (another one, or this one recorded before its move failed): its
  // sheet finishes or cancels it.
  const other = refused !== null ? (routes.data?.find(routeOpen) ?? null) : null;
  // The Dash wallet's approval is for the fee it was reviewed with. A coin that came since may change that, which reads
  // the same as an approval that ran out: another press would be refused again, a new review helps with both.
  const reviewsAgain = refusedForEarlier(flow.error?.error) || flow.error?.outdated === true || (quote.source === "core" && isCode(flow.error?.error, "platform.grant_invalid"));
  const after = () => void client.invalidateQueries({ queryKey: keys.sendRoutes(walletId) });
  // A paid route's Done (or Escape) forgets it: nothing of a finished payment stays on Send. A
  // refusal to forget it is left to its card, which shows it.
  const done = () => {
    if (route?.state.kind !== "sent") return close();
    flow.forgetWhenIdle(route, () => {
      if (flow.error === null) client.setQueryData<SendRouteView[]>(keys.sendRoutes(walletId), (all) => all?.filter((r) => r.id !== route.id));
      after();
    });
    onClose(true);
    leaveFinishedFlow();
  };
  // A payment to a Shielded address sent here: Done leaves it as Send's other results do.
  const leaveResult = () => {
    close();
    if (result === "sent") onLeave();
  };
  // What Resume or Cancel answers is the route as it stands: shown at once, so neither can be pressed again
  // before the list is read.
  const answered = (v: SendRouteView | null) => {
    client.setQueryData<SendRouteView[]>(keys.sendRoutes(walletId), (all) => withRoute(all, v));
    after();
  };
  const resume = async (v: SendRouteView) => {
    setCancelLast(false);
    // Its progress view is no review: its PIN step says what the payment does, as Home's row does.
    const paid = await flow.resume(v, sendWords(pay.duffs(v.amountDuffs), v.recipient));
    answered(paid);
  };
  const start = async () => {
    if (asking.current || syncHeld) return;
    // What this press named, taken before the routes are read again.
    const named = flow.grants.pressed();
    asking.current = true;
    authorized.current = false;
    known.current = null;
    setLaunching(true);
    const before = await sendRoutesNow(client, walletId, routes.refetch);
    known.current = before && new Set(before.map((r) => r.id));
    const view = gone.current ? null : await flow.start(quote, warning, tip, acceptEarlier, named);
    asking.current = false;
    // The sheet is gone (Done on a payment that had already landed, or the screen left): what
    // Start says now has no reader here, and the payment's card shows the rest.
    if (gone.current) return flow.clearError();
    // Start failed: if the recipient was paid all the same, the payment's record stands, and the
    // sheet stays on it rather than offer the payment again.
    const paid = view === null || view === "unknown" ? paidIn((await routes.refetch()).data, true) : undefined;
    if (gone.current) return flow.clearError();
    after();
    setLaunching(false);
    if (paid) {
      flow.clearError();
      return setStarted(paid);
    }
    if (view === null) {
      // The form asks for them again once this sheet is closed.
      if (refusesFigures(flow.error?.error)) void client.invalidateQueries({ queryKey: ["sendRouteQuote", walletId] });
      return;
    }
    if (view === "unknown") setResult("unknown");
    else if ("txid" in view) {
      void client.invalidateQueries({ queryKey: keys.shieldedStatus(walletId) });
      setResult(view.state.kind === "applied" ? "sent" : "pending");
    } else setStarted(view);
  };
  if (progress) {
    const stopped = progress.kind === "stopped" ? progress : null;
    const title = progress.kind === "sending" ? t("pay.result.sendingTitle") : progress.kind === "sent" ? t("pay.result.title.sent") : stopped?.unknown ? t("pay.result.title.unknown") : stopped?.ended ? t("pay.result.title.failed") : t("pay.route.pendingTitle");
    return (
      <Sheet title={title} width="small" testId="pay-route-sheet" stepKey={`progress:${progress.kind}`} stepHolds={progress.kind === "sending"} grants={flow.grants} focusKey={route === null ? "starting" : flow.busy === "cancel" ? "cancels" : progress.kind} onClose={progress.kind === "sent" ? done : close}>
        <RouteProgressView
          progress={progress}
          amount={pay.duffs(quote.amountDuffs)}
          recipient={quote.recipient}
          recipientName={wallet?.name ?? (tip && tipName(tip))}
          refused={route && route.state.kind !== "sent" && flow.error?.id === route.id && refusalAdds(route, flow.error.error) ? routeErrorText(flow.error.error, flow.error.call, format) : route && resumeRefusalText(route, format)}
          seen={<ArrivalSeen walletId={walletId} txid={arrivedAfterAll(flow.error ? flow.error.error : route?.auto.kind === "refused" ? route.auto.error : null)} />}
          starting={route === null}
          resuming={flow.busy === "finish" || flow.busy === "resume"}
          busy={route !== null && flow.busy !== null && flow.busy !== "start"}
          cancelling={flow.busy === "cancel"}
          cancelLast={cancelLast}
          cancelWaits={route?.state.kind === "unknown" && route.cancelWaits && flow.busy === "cancel"}
          onResume={() => route && void resume(route)}
          onCancel={() => setCancelling(route)}
          onClose={close}
          onDone={done}
        />
        {cancelling && (
          <UnknownAsk
            onClose={() => setCancelling(null)}
            onConfirm={() => {
              setCancelling(null);
              setCancelLast(true);
              void flow.cancel(cancelling).then(answered);
            }}
          />
        )}
      </Sheet>
    );
  }
  return (
    <Sheet title={result === null ? t("pay.confirm.title") : result === "sent" ? t("pay.result.title.sent") : result === "pending" ? t("pay.route.pendingTitle") : t("pay.result.title.unknown")} width="small" testId="pay-route-sheet" stepKey={`confirm:${result ?? ""}`} grants={flow.grants} focusKey="confirm" onClose={result === "sent" ? leaveResult : close}>
      {/* A phone draws it as every review: inline rows, who is paid whole (B2-02). */}
      <div className={compact ? "form-stack review-rows" : "form-stack"}>
        <dl
          className="detail-list card-l1 topup-quote"
          data-testid="pay-route-confirm"
          {...summaryMark(
            t("components.pinStep.action.send", { amount: pay.duffs(quote.amountDuffs) }),
            // Another of this app's wallets: named as the review names it, with what tells two of one name apart.
            wallet ? t("components.pinStep.tail.sendContact", { name: wallet.name, sub: walletPayeeSub(wallet, quote.recipient) }) : t("components.pinStep.tail.send", { who: tip ? tipName(tip) : quote.recipient }),
          )}
        >
          <Row label={t("pay.confirm.payTo")} testId="pay-route-confirm-to" address={!wallet && !tip && !compact}>
            {tip ? <span className="confirm-label verbatim">{tipName(tip)}</span> : wallet ? (
              <ReviewedWalletPayee wallet={wallet} address={quote.recipient} testId="pay-route-confirm-wallet-address" />
            ) : compact ? <span className="address-full"><AddressLine address={quote.recipient} /></span> : quote.recipient}
          </Row>
          <Row label={t("pay.route.confirm.amount")} testId="pay-route-confirm-amount">
            <bdi dir="ltr" data-headline="">{pay.duffs(quote.amountDuffs)}</bdi>
          </Row>
          <Row label={t("pay.route.confirm.from")} testId="pay-route-confirm-from">
            {sourceLabel(quote.source)}
          </Row>
          {quote.source === "core" && quote.coins && (
            <Row label={t("pay.confirm.usingLabel")} testId="pay-route-confirm-coins">
              {t("pay.route.confirm.onlyCoins", { count: quote.coins.length })}
            </Row>
          )}
          <Row label={t("pay.confirm.networkFee")} testId="pay-route-fee">
            <bdi dir="ltr">{pay.duffs(total - quote.amountDuffs)}</bdi>
          </Row>
          <Row label={t("pay.confirm.total")} testId="pay-route-total" className="review-summary-total">
            <bdi dir="ltr">{pay.duffs(total)}</bdi>
          </Row>
        </dl>
        {result === "pending" && <p role="status" className="sheet-text">{t("pay.route.pendingNote")}</p>}
        {result === "unknown" && <p role="status" className="sheet-text">{t("pay.route.unknown")}</p>}
        {warning && !result && <p className="sheet-text" role="alert" data-testid="pay-route-unrecorded">{SHIELDED_COPY.unrecorded.text}</p>}
        {refused && !(syncHold !== null && isCode(flow.error?.error, "platform.sync_not_ready")) && !isCode(flow.error?.error, SHIELDED_CODES.unrecordedSpend) && (
          <p className="form-problem" role="alert" data-testid="pay-route-refused">
            {refused}
            <ArrivalSeen walletId={walletId} txid={arrivedAfterAll(flow.error?.error)} />
          </p>
        )}
        {syncHold !== null && (
          <p id={holdId} className="placeholder-note" role="status" data-testid="pay-sync-hold">
            {syncHold}
          </p>
        )}
        <div className="sheet-actions">
          {result === null &&
            (other ? (
              <DashButton
                variant="tintedGray"
                size="large"
                data-testid="pay-route-show-open"
                disabled={launching || flow.busy !== null}
                onClick={() => {
                  flow.clearError();
                  onClose(false);
                  flow.show(other.id);
                }}
              >
                {t("pay.route.refused.show")}
              </DashButton>
            ) : (
              // A phone goes back with the sheet's ×, which does the same.
              !compact && (
                <DashButton variant="tintedGray" size="large" data-testid="pay-route-back" disabled={launching || flow.busy !== null} onClick={close}>
                  {t("pay.route.confirm.back")}
                </DashButton>
              )
            ))}
          <DashButton variant="filledBlue" size="large" data-testid={reviewsAgain ? "pay-route-review-again" : "pay-route-go"} arm={result === null} why={syncHold} whyId={syncHold !== null ? holdId : undefined} aria-disabled={syncHeld} disabled={syncHold !== null || launching || flow.busy !== null} onClick={() => (result ? leaveResult() : reviewsAgain ? (close(), onReviewAgain?.()) : void start())}>
            {reviewsAgain ? t("pay.form.review") : result ? t("pay.route.card.dismiss") : flow.busy === "start" ? t("pay.route.card.finishing") : warning ? SHIELDED_COPY.unrecorded.go.send : t("pay.confirm.send")}
          </DashButton>
        </div>
      </div>
    </Sheet>
  );
}
