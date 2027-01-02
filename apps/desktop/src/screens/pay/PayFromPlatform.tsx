// Pay ▸ To an address, given a Platform address (platform/send.ts): the amount (or Max) from the
// Platform balance, the fee estimate and its band, then a confirm sheet that runs the send and
// shows how it ended.

import { summaryMark } from "../../components/stepSummary";
import { useKeysFirst } from "../../app/useKeysFirst";
import { leaveFinishedFlow } from "../../app/navigation";
import { tipName, type TipRecipient } from "../../dashpay/tips";
import { useEffect, useRef, useState, type ReactNode, type Ref } from "react";
import { createPortal } from "react-dom";
import { hasCode } from "../../api/backend";
import type { KnownPayee, NetworkInfo, PlatformActivity, PlatformSendOutcome, PlatformSendQuote, WithdrawAmount } from "../../api/generated/types";
import { creditsToDuffs } from "../../api/pending";
import { useBackend, usePlatformActivity, usePlatformAddresses, usePlatformSendQuote } from "../../api/queries";
import { openActivity, useUi } from "../../app/ui";
import { DashButton } from "../../components/basics";
import { reviewDuffs } from "../../components/ReviewSummary";
import { Sheet } from "../../components/sheet";
import { useDisplay } from "../../format/display";
import { useT } from "../../i18n";
import { useModel } from "../../onboarding/model";
import { addressSendsOff, MAINNET_OFF_COPY, platformAddressSendsDisabledInSettings } from "../../platform/mainnetOff";
import { hasUnansweredOp } from "../../platform/move";
import { canRetry, heldSend, paysNoMore, recipientText, retryAsks, sendAmount, sendCanRetry, sendErrorText, sendFor, sendOutcomeCopy, sendRefusalText, sendWent, settledBy, staleConfirm, SEND_COPY as C, type PlatformSendFlow, type Settled } from "../../platform/send";
import { GrantSheet } from "../tools/common";
import type { usePayAmount } from "./form";
import type { AmountLine } from "./model";
import { BalanceAmount } from "./PayFromBalance";
import { PublicRecipient } from "./PublicRecipient";
import { platformHoldText } from "../../api/platformHold";
import { NotKept } from "../../app/KeptPage";
import { refusedForEarlier } from "../../shielded/flow";
import { ArrivalSeen, arrivedAfterAll } from "./ArrivalSeen";

/** `seen`: the Platform activity when Confirm opened (what a later read is compared with). */
/** `payee`: whom it pays, where that is known; none for a retry, which is the earlier payment itself. `acceptEarlier`:
 * the earlier payments to them that the user was warned of (txids). */
type Confirmed = { fromMax: boolean; tip?: TipRecipient; payee: KnownPayee | null; acceptEarlier: string[]; quote: PlatformSendQuote; amount: WithdrawAmount; seen: readonly PlatformActivity[] | null | undefined };

/** A retry of the held payment pays nobody once more: no earlier payment is in its way. */
const RETRY = { payee: null, acceptEarlier: [] };

/** `binds`: the total is what the grant binds, which the PIN step repeats. */
function Row({ label, testId, children, total, binds, address }: { label: string; testId: string; children: ReactNode; total?: boolean; binds?: boolean; address?: boolean }) {
  return (
    <div className={total ? `detail-row topup-total${binds ? " review-summary-total" : ""}` : "detail-row"}>
      <dt className="detail-label">{label}</dt>
      <dd className={address ? "detail-value withdraw-to" : "detail-value"} data-testid={testId}>
        {children}
      </dd>
    </div>
  );
}

function ConfirmRows({ q, credits, balance, duffs, who }: { q: PlatformSendQuote; credits: (c: string) => string; balance: (c: string) => string; duffs: (d: bigint) => string; who?: string }) {
  const t = useT();
  const recipientGets = String(BigInt(q.amountCredits) - BigInt(q.feeCredits));
  // Not Max: the grant binds the amount and the fee bound (`credits`), "up to"; the Total rounds up to the
  // duff, the amount down, and the fee is their difference, so the rows add up.
  const bound = q.feeFromAmount ? null : reviewDuffs(BigInt(q.credits), [BigInt(q.credits) - BigInt(q.amountCredits)], BigInt(q.amountCredits));
  return (
    <>
      <dl className="detail-list topup-quote" data-testid="platform-send-confirm" {...summaryMark(t("components.pinStep.action.send", { amount: credits(q.amountCredits) }), t("components.pinStep.tail.send", { who: who ?? q.to }))}>
        <Row label={C.rows.from} testId="platform-send-confirm-from">
          {C.rows.fromValue}
        </Row>
        <Row label={C.rows.to} testId="platform-send-confirm-to" address={!who}>
          {who ? <span className="verbatim">{who}</span> : q.to}
        </Row>
        <Row label={C.rows.amount} testId="platform-send-confirm-amount">
          {q.feeFromAmount ? C.rows.amountEverything(credits(q.amountCredits)) : <bdi dir="ltr">{credits(q.amountCredits)}</bdi>}
        </Row>
        <Row label={bound ? t("transfer.review.platformFeeAtMost") : C.rows.fee} testId="platform-send-confirm-fee">
          {bound ? <bdi dir="ltr">{duffs(bound.feesTotal)}</bdi> : C.feeValue(credits(q.feeCredits))}
        </Row>
        {q.feeSource !== null && (
          <Row label={C.rows.feeSource} testId="platform-send-confirm-fee-source" address>
            {q.feeSource}
          </Row>
        )}
        {q.feeFromAmount && (
          <Row label={C.rows.recipientGets} testId="platform-send-confirm-recipient">
            <bdi dir="ltr">{credits(recipientGets)}</bdi>
          </Row>
        )}
        <Row label={bound ? t("transfer.review.rows.totalAtMost") : C.rows.totalExact} testId="platform-send-confirm-total" total binds={!!bound}>
          <bdi dir="ltr">{bound ? duffs(bound.taken) : credits(q.credits)}</bdi>
        </Row>
      </dl>
      <p className="field-hint" data-testid={q.feeFromAmount ? "platform-send-fee-from-amount" : "platform-send-fee-source"}>
        {q.feeFromAmount || q.feeSourceCredits === null ? C.feeFromAmount : C.feeSource(credits(q.feeCredits), balance(q.feeSourceCredits))}
      </p>
      {q.retryOf !== null && (
        <p className="field-hint" data-testid="platform-send-retry-note">
          {C.retryNote}
        </p>
      )}
    </>
  );
}

function SendSheet({
  flow,
  confirmed,
  network,
  settled,
  activity,
  onClose,
  onRetry,
  onLookAgain,
  onLeave = leaveFinishedFlow,
}: {
  /** Leaves a payment shown as sent (by default, back to where Send was opened from): `paid`, the username it paid. */
  onLeave?: (paid?: TipRecipient) => void;
  flow: PlatformSendFlow;
  confirmed: Confirmed | null;
  network: NetworkInfo;
  settled: Settled | null;
  activity: readonly PlatformActivity[] | null | undefined;
  onClose: (sent: boolean) => void;
  onRetry: () => void;
  /** Looks at the earlier payments to them anew: one was in the way. */
  onLookAgain?: () => void;
}) {
  const t = useT();
  const { step, outcome } = flow;
  // The payment's own amounts read clear in its review and outcome; a balance stays masked.
  const { credits, duffs } = useCredits(network, true);
  const { credits: balance, mask } = useCredits(network);
  const q = confirmed?.quote;
  const sent = step === "done" && sendWent(outcome, settled);
  const close = () => flow.running ? flow.dismiss() : onClose(sent);
  // A payment sent: its Done, the close button, back and a drag all return to where Send was opened from.
  const finish = () => {
    close();
    if (sent && !flow.running) onLeave(confirmed?.tip);
  };
  // Not once a lock took its form away: there is nothing left to review.
  const reviewsAgain = !!onLookAgain && refusedForEarlier(flow.error);
  // Refused for good: nothing is held, so the payment can be sent again from the form.
  const notSent = settled === "refused" || (outcome?.state === "failed" && !outcome.mayLand);
  return (
    <Sheet title={C.title} width="small" testId="platform-send-sheet" stepKey={step} stepHolds={step === "running"} grants={flow.grants} onClose={finish} closable={!flow.running || step === "running"}>
      <div className="form-stack" data-testid="platform-send-body" data-step={step}>
        {step === "confirm" && q && confirmed && (
          <>
            <p className="sheet-text">{C.confirmText}</p>
            <ConfirmRows q={q} credits={credits} balance={balance} duffs={duffs} who={confirmed.tip && tipName(confirmed.tip)} />
            <PublicRecipient tip={confirmed.tip} />
            <div className="sheet-actions">
              <DashButton variant="tintedGray" size="large" data-testid="platform-send-cancel" disabled={flow.running} onClick={close}>
                {C.cancel}
              </DashButton>
              <DashButton variant="filledBlue" size="large" data-testid="platform-send-go" arm disabled={flow.running || flow.isSpent(q.operation)} onClick={() => void flow.send(q, confirmed.payee, confirmed.acceptEarlier, confirmed.tip, confirmed.fromMax)}>
                {C.go}
              </DashButton>
            </div>
          </>
        )}
        {step === "running" && (
          <div role="status" className="topup-running">
            <p className="topup-title">
              {C.running.title}
              <span className="spinner" aria-hidden="true" />
            </p>
            <p className="sheet-text">{C.running.text}</p>
          </div>
        )}
        {step === "done" && outcome && (
          <div className="form-stack" role="status" data-result-success={sent || undefined}>
            <p className="topup-title" data-testid="platform-send-outcome-title" data-state={outcome.state}>
              {sendOutcomeCopy(outcome, credits, settled, flow.retryOf !== null).title}
            </p>
            <p className="sheet-text" data-testid="platform-send-outcome-text">
              {sent
                ? settled === "went"
                  ? t("pay.platform.done.confirmed")
                  : t(outcome.feeFromAmount ? "pay.platform.done.debit" : "pay.platform.done.debitAbout", { amount: credits(outcome.credits) })
                : sendOutcomeCopy(outcome, credits, settled, flow.retryOf !== null).text}
            </p>
            {flow.noRetry && (
              <p className="form-problem" role="alert" data-testid="platform-send-no-retry">
                {C.noRetry}
              </p>
            )}
            <div className="sheet-actions">
              {!sendWent(outcome, settled) && !notSent && (
                <DashButton variant="tintedGray" size="large" data-testid="platform-send-view" onClick={() => { close(); openActivity(); }}>
                  {C.view}
                </DashButton>
              )}
              {canRetry(outcome) && settled === null && (
                <DashButton variant="tintedBlue" size="large" data-testid="platform-send-retry" disabled={flow.running} onClick={onRetry}>
                  {C.retry}
                </DashButton>
              )}
              <DashButton variant="filledBlue" size="large" data-testid="platform-send-done" data-result-action={sent ? "" : undefined} onClick={finish}>
                {sent ? t("transfer.outcome.done") : notSent ? C.back : C.close}
              </DashButton>
            </div>
          </div>
        )}
        {step === "refused" && (
          <>
            <p className="form-problem" role="alert" data-testid="platform-send-refusal">
              {sendRefusalText(flow.error, credits, activity, flow.retryOf, { balance: mask, needed: flow.fromMax ? mask : undefined })}
              <ArrivalSeen walletId={flow.walletId} txid={arrivedAfterAll(flow.error)} />
            </p>
            <div className="sheet-actions">
              {sendCanRetry(flow.error) && (
                <DashButton variant="tintedGray" size="large" data-testid="platform-send-refused-back" onClick={() => onClose(false)}>
                  {hasCode(flow.error, "credits.quote_changed") ? C.reviewAgain : C.back}
                </DashButton>
              )}
              <DashButton variant={reviewsAgain ? "tintedGray" : "filledBlue"} size="large" data-testid="platform-send-close" onClick={close}>
                {C.close}
              </DashButton>
              {reviewsAgain && (
                <DashButton variant="filledBlue" size="large" data-testid="platform-send-review-again" onClick={() => (onClose(false), onLookAgain())}>
                  {t("pay.form.review")}
                </DashButton>
              )}
            </div>
          </>
        )}
      </div>
    </Sheet>
  );
}

function useCredits(network: NetworkInfo, clear = false) {
  const shown = useDisplay(network);
  const discreet = useUi((s) => s.discreet);
  // Money leaving the wallet, exactly: every duff (trailing zeros trimmed on a phone).
  const duffs = (d: bigint) => (discreet && !clear ? shown.masked() : `${shown.exact(Number(d))} ${shown.name}`);
  return { shown, mask: discreet ? shown.masked() : undefined, credits: (c: string) => duffs(BigInt(creditsToDuffs(c))), duffs };
}

/** The wallet's send when the form holds no Platform address to show it under (a lock took the page
 * down while it ran, and the form came back empty): its sheet, until it is closed. */
export function HeldPlatformSend({ walletId, network }: { walletId: string; network: NetworkInfo }) {
  const b = useBackend();
  const flow = useModel(sendFor(b, walletId));
  const activity = usePlatformActivity(walletId);
  const [confirmed, setConfirmed] = useState<Confirmed | null>(null);
  const retry = async () => {
    const got = await flow.retry("");
    if (got) setConfirmed({ ...RETRY, ...got, fromMax: flow.fromMax, seen: activity.data });
  };
  const close = () => {
    setConfirmed(null);
    flow.reset();
  };
  const settled = flow.step === "done" ? settledBy(flow.outcome, activity.data) : null;
  const sentInBackground = flow.step === "done" && flow.dismissed && sendWent(flow.outcome, settled);
  useEffect(() => {
    if (sentInBackground) {
      setConfirmed(null);
      flow.reset();
    }
  }, [flow, sentInBackground]);
  if (sentInBackground || (flow.running && flow.dismissed) || (confirmed === null && !flow.running && flow.step === "confirm")) {
    return <GrantSheet grants={flow.grants} />;
  }
  return (
    <>
      <SendSheet flow={flow} confirmed={confirmed} network={network} settled={settled} activity={activity.data} onClose={close} onRetry={() => void retry()} />
      <GrantSheet grants={flow.grants} />
    </>
  );
}

/** Per wallet, the last Platform send from Send that may still land, and the Send form (Pay's
 * instance) it was sent from (PayFromPlatform `landing`). */
const landingSends = new Map<string, { outcome: PlatformSendOutcome; payInstance: string }>();

/** A Platform send from Send of `walletId` may still land: Send is not kept meanwhile (KeptPage). */
export const platformSendMayLand = (walletId: string) => landingSends.has(walletId);

/** The Platform half of the address form: shown below "Pay to" once it holds a Platform address.
 * `amount` is the form's own field, so what was typed before the address was recognised stays. */

export function PayFromPlatform({ fromMax, tip, payee, earlierNotice, heldBy, onReview, onLookAgain, reviewRef, walletId, network, to, amount, onSent, onLeave, recipientBusy, recipientRevision, payInstance, inputRef, amountSlot, amountLine }: { fromMax: boolean; tip?: TipRecipient; /** Whom it pays, where that is known. */ payee: KnownPayee | null; /** What an earlier payment to them asks first, and the id of its text while Review waits for that. */ earlierNotice: (ready: boolean) => ReactNode; heldBy: string | undefined; /** Opens the review, once the user was warned of what may still go through. */ onReview: (open: (acceptEarlier: string[]) => void) => void; onLookAgain: () => void; reviewRef: Ref<HTMLButtonElement>; walletId: string; network: NetworkInfo; to: string; amount: ReturnType<typeof usePayAmount>; onSent: () => void; onLeave?: (paid?: TipRecipient) => void; recipientBusy: boolean; recipientRevision: string; payInstance: string; inputRef?: Ref<HTMLInputElement>; amountSlot: HTMLElement | null; amountLine: AmountLine | null }) {
  const t = useT();
  const b = useBackend();
  const prefs = useUi((s) => s.prefs);
  const flow = useModel(sendFor(b, walletId));
  const { shown, credits, mask: balanceMask } = useCredits(network, true);
  const { credits: heldAmount } = useCredits(network);
  const [max, setMax] = useState(false);
  const [confirmed, setConfirmed] = useState<Confirmed | null>(null);
  const balance = usePlatformAddresses(walletId);
  const activity = usePlatformActivity(walletId);
  // Only an unanswered one waits here: a send that may still land is quoted (its exact retry passes; anything else is refused on the form).
  const waiting = hasUnansweredOp(activity.data);
  const [notice, setNotice] = useState<string | null>(null);
  // An amount refused in a currency leaves the DASH text empty already: only the entry can drop it.
  const clearAmount = () => {
    if (amount.text === "") amount.fiat.onChange("");
    else amount.setText("");
    setMax(false);
  };
  const asked = sendAmount(max, amount.settled ? amount.duffs : undefined);
  // Nothing is quoted behind a result: the send's own events would check its amount against what it left.
  const showing = flow.step === "done";
  // Where the build keeps sends off (the balance's `sendsOff`), only a held payment's retry is offered.
  const off = addressSendsOff(balance.data);
  const quote = usePlatformSendQuote(walletId, to, off || waiting || showing ? null : asked, recipientRevision);
  const tooOld = !showing && paysNoMore(balance.data, to);
  const empty = balance.data === null || (balance.data !== undefined && BigInt(balance.data.credits) === 0n);
  const sheetOpen = flow.running ? !flow.dismissed : confirmed !== null || flow.step !== "confirm";

  const q = quote.data;
  const keysFirst = useKeysFirst(walletId);
  const problem = keysFirst ?? (waiting ? C.waiting : quote.isError ? (hasCode(quote.error, "platform.timeout") ? t("common.tookTooLong") : (platformHoldText(quote.error, false) ?? sendErrorText(quote.error, credits, activity.data, null, { balance: balanceMask, needed: max || fromMax ? balanceMask : undefined }))) : tooOld ? recipientText("old_address") : max ? null : (amount.error ?? null));
  // An operation is single use: after an attempt, Confirm waits for a quote taken since.
  const ready = keysFirst === null && !flow.running && !recipientBusy && !waiting && !tooOld && !!q && !quote.isFetching && !quote.isError && asked !== null && !flow.isSpent(q.operation);
  const requote = quote.refetch;
  const handledAttempts = useRef(flow.attempts);
  useEffect(() => {
    if (flow.attempts === handledAttempts.current || showing) return;
    handledAttempts.current = flow.attempts;
    if (!waiting && asked !== null && to !== "") void requote();
  }, [flow.attempts, showing]); // eslint-disable-line react-hooks/exhaustive-deps
  // A Confirm whose quote Activity has overtaken goes back to the form, with a fresh quote.
  useEffect(() => {
    if (!confirmed || flow.step !== "confirm" || flow.running || flow.isSpent(confirmed.quote.operation)) return;
    const stale = staleConfirm(confirmed.quote, confirmed.seen, activity.data);
    if (!stale) return;
    setConfirmed(null);
    setNotice(stale === "went" ? C.went : stale === "gone" ? C.gone : null);
    void requote();
  }, [activity.data, confirmed, flow.step, flow.running, requote]);
  // The last send that may still land (pending, or failed but may land), from the moment its outcome
  // arrives until Activity settles it; kept per wallet, so a remount of this form does not lose it, and
  // Send is not kept meanwhile. It ends the Send form it was sent from (Pay's instance, whatever edits
  // came since) while that form still pays its recipient.
  const [landingEntry, setLandingState] = useState(() => landingSends.get(walletId) ?? null);
  const landing = landingEntry?.outcome ?? null;
  const setLanding = (o: PlatformSendOutcome | null) => {
    const entry = o ? { outcome: o, payInstance } : null;
    if (entry) landingSends.set(walletId, entry);
    else landingSends.delete(walletId);
    setLandingState(entry);
  };
  const arrived = flow.step === "done" && flow.outcome?.mayLand ? flow.outcome : null;
  useEffect(() => {
    if (arrived) setLanding(arrived);
  }, [arrived]); // eslint-disable-line react-hooks/exhaustive-deps
  // Once it settles: one that went, or may have (its group names no winner), ends a form that still
  // pays its recipient, as a result that went does; a refused one leaves the form to send again.
  const landedAs = landing === null ? null : settledBy(landing, activity.data);
  useEffect(() => {
    if (landing === null || landedAs === null || flow.step === "done" || flow.running || confirmed !== null) return;
    // The engine answers an address in its canonical lower case; bech32m is never mixed case.
    if (landedAs !== "refused" && landingEntry?.payInstance === payInstance && landing.to !== null && landing.to.toLowerCase() === to.trim().toLowerCase()) {
      clearAmount();
      onSent();
    }
    setLanding(null);
  }, [landedAs, flow.step, flow.running, confirmed]); // eslint-disable-line react-hooks/exhaustive-deps
  const close = (sent: boolean) => {
    setConfirmed(null);
    flow.reset();
    if (sent) {
      setLanding(null);
      clearAmount();
      onSent();
    }
  };
  // Retry this payment: the same recipient and amount, quoted again (the engine answers the exact retry).
  const retry = async () => {
    const previousTip = confirmed?.tip;
    const got = await flow.retry(to);
    if (got) setConfirmed({ ...RETRY, tip: previousTip, ...got, fromMax: flow.fromMax, seen: activity.data });
  };
  // An earlier payment that may still go through, retried from the form after its sheet is gone.
  const held = heldSend(activity.data);
  const retryHeld = async () => {
    if (!held?.to) return;
    setNotice(null);
    const got = await flow.quoteRetry({ id: held.id, to: held.to }, retryAsks(held));
    if (got) setConfirmed({ ...RETRY, ...got, fromMax: flow.fromMax, seen: activity.data });
  };
  const settled = flow.step === "done" ? settledBy(flow.outcome, activity.data) : null;
  // A send that went ends the form at once, as Pay's Core forms do.
  const went = flow.step === "done" && sendWent(flow.outcome, settled);
  const sentInBackground = went && flow.dismissed;
  useEffect(() => {
    if (sentInBackground) close(true);
    else if (went) {
      clearAmount();
    }
  }, [went, sentInBackground]); // eslint-disable-line react-hooks/exhaustive-deps

  const sheet = (
    <>
      {sheetOpen && !sentInBackground && <SendSheet flow={flow} confirmed={confirmed} network={network} settled={settled} activity={activity.data} onClose={close} onRetry={() => void retry()} onLookAgain={onLookAgain} onLeave={onLeave} />}
      <GrantSheet grants={flow.grants} />
    </>
  );
  const earlier = held?.to && (
    <div className="field-hint" data-testid="platform-send-earlier">
      <p>{C.earlier(heldAmount(held.credits), held.to)}</p>
      <DashButton variant="tintedBlue" size="small" data-testid="platform-send-retry-held" disabled={flow.running || keysFirst !== null} why={keysFirst} onClick={() => void retryHeld()}>
        {C.retryThat}
      </DashButton>
      {flow.noRetry && flow.step === "confirm" && (
        <p className="form-problem" role="alert" data-testid="platform-send-no-retry-form">
          {C.noRetry}
        </p>
      )}
    </div>
  );
  // A send unanswered, its result not closed, or closed on a result that may still land, settles Send's
  // form only while Send shows: Send is not kept until it settles.
  const notKept = <NotKept when={flow.running || flow.step === "done" || landing !== null} />;
  // In the form's own place for the amount, above From. Where nothing can be sent it still stands there, so From keeps its place.
  const pays = !off && !empty;
  const setTo = (all: boolean) => {
    setNotice(null);
    setMax(all);
  };
  const typed = { ...amount, fiat: { ...amount.fiat, onChange: (text: string) => { setTo(false); amount.fiat.onChange(text); } } };
  const amountField = amountSlot && createPortal(
    <BalanceAmount mask={fromMax && !max ? balanceMask : undefined} shown={shown} amount={typed} inputRef={inputRef} line={amountLine} noticeId="pay-amount-notice" disabled={flow.running} hint={pays && max ? C.max : pays && balance.data && !amount.fiat.toggle.shown ? C.from(heldAmount(balance.data.credits)) : null} max={pays ? { run: () => setTo(!max), disabled: flow.running, on: max, everything: max } : undefined} />,
    amountSlot,
  );
  if (off)
    return (
      <>
        {notKept}
        {amountField}
        <p className="field-hint" role="status" data-testid="platform-send-mainnet-off">
          {platformAddressSendsDisabledInSettings(prefs, network) ? t("settings.experimental.disabledInSettings") : MAINNET_OFF_COPY.moveAndSend}
        </p>
        {earlier}
        {sheet}
      </>
    );
  // A send that emptied the balance keeps its result sheet up.
  if (empty)
    return (
      <>
        {notKept}
        {amountField}
        <p className="form-problem" role="alert" data-testid="platform-send-empty">
          {C.empty}
        </p>
        {tooOld && (
          <p className="form-problem" role="alert" data-testid="platform-send-too-old">
            {recipientText("old_address")}
          </p>
        )}
        {sheet}
      </>
    );

  return (
    <>
      {notKept}
      {amountField}
      {(!tip || (max && shown.phone)) && (
        <p className="placeholder-note" data-testid="platform-send-intro">
          {max && shown.phone ? C.max : C.intro}
        </p>
      )}
      {earlier}
      {notice && (
        <p className="field-hint" role="status" data-testid="platform-send-notice">
          {notice}
        </p>
      )}
      <div className="pay-footer" data-testid="pay-footer">
        {earlierNotice(ready)}
        <div className="pay-footer-text" aria-live="polite">
          {/* A phone has no room for the fee beside what is asked first. */}
          {shown.phone && heldBy && !problem ? null : problem ? (
            <span className="form-problem" id="pay-reason" data-testid="pay-problem">
              {problem}
              {waiting && (
                <>
                  {" "}
                  <DashButton variant="tintedBlue" size="small" data-testid="platform-send-waiting-view" onClick={() => openActivity()}>
                    {C.view}
                  </DashButton>
                </>
              )}
            </span>
          ) : q ? (
            <span className="pay-fee-line" id="pay-reason" data-testid="pay-fee-line">
              {C.fee(credits(q.feeCredits), q.feeFromAmount)}
            </span>
          ) : (
            <span className="field-hint" id="pay-reason" data-testid="pay-incomplete">
              {asked === null ? t("pay.platform.enterAmount") : C.quoting}
            </span>
          )}
        </div>
        <DashButton
          type="button"
          variant="filledBlue"
          size="large"
          data-testid="pay-continue"
          ref={reviewRef}
          disabled={!ready || heldBy !== undefined}
          aria-describedby={heldBy}
          why={problem ?? (heldBy ? null : C.quoting)}
          whyId="pay-reason"
          onClick={() => {
            if (!q || !asked) return;
            setNotice(null);
            onReview((acceptEarlier) => setConfirmed({ tip, fromMax, payee, acceptEarlier, quote: q, amount: asked, seen: activity.data }));
          }}
        >
          {t("pay.form.review")}
        </DashButton>
      </div>
      {sheet}
    </>
  );
}
