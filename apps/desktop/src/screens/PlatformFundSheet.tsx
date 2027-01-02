// "Add from Dash wallet" (platform/fund.ts): the quote's confirmation, progress and outcome, which
// Transfer shows after its form (TransferSheet.tsx). A lock not applied yet is pending on Platform's
// balance row (UnfinishedTransfersCard.tsx).

import { useReviewHolds } from "../transfer/reviewHolds";
import { useId, useRef } from "react";
import { useUi } from "../app/ui";
import type { NetworkInfo, PendingPlatformFund, PlatformFundQuote } from "../api/generated/types";
import { CREDITS_PER_DUFF, creditsToDuffs, fundAmount, type RefusalMasks } from "../api/pending";
import { usePendingPlatformFunds, usePlatformActivity, usePlatformAddresses, usePlatformFundQuote } from "../api/queries";
import { DashButton } from "../components/basics";
import { MoveSteps } from "../components/MoveSteps";
import { CheckLate, TransferOutcome } from "../components/TransferOutcome";
import { confirmedFees, ReviewSummary } from "../components/ReviewSummary";
import { useDisplay } from "../format/display";
import { feeWarning, feeWarningText } from "../format/feeWarning";
import { useT } from "../i18n";
import { useModel } from "../onboarding/model";
import { preparingText } from "../transfer/preparing";
import { endedBeforeApply, finishAfter, fundCanChange, fundErrorText, fundMoved, FUND_COPY as C, type PlatformFundFlow } from "../platform/fund";
import { coreMaxNotes } from "../transfer/model";
import { namedElsewhere } from "../tools/grant";
import { platformHoldText } from "../api/platformHold";

/** Formats for the sheet. Balance-derived figures stay masked by default, while clear is for a reviewed transaction. */
function useFormats(network: NetworkInfo, clear = false) {
  const shown = useDisplay(network);
  const discreet = useUi((s) => s.discreet);
  const duffs = (d: number) => (!clear && discreet ? shown.masked() : `${shown.exact(d)} ${shown.name}`);
  return { shown, mask: discreet ? shown.masked() : undefined, duffs, credits: (c: string) => duffs(creditsToDuffs(c)) };
}

type Formats = ReturnType<typeof useFormats>;

/** A fund's two fees in credits: the lock's network fee and Platform's. */
const fees = (q: PlatformFundQuote) => [BigInt(q.feeDuffs) * CREDITS_PER_DUFF, BigInt(q.feeCredits)];

/** Dash wallet → Platform's review of `q`. */
export function PlatformFundReview({ quote: q, duffs, remember }: { quote: PlatformFundQuote; duffs: (duffs: number) => string; remember?: { owner: object; key: unknown } }) {
  const tr = useT();
  return (
    <ReviewSummary
      testId="platform-fund-confirm"
      action="topUp"
      source="core"
      remember={remember}
      destination={C.confirm.rows.toValue}
      destinationId="platform-fund-confirm-to-label"
      address={q.to}
      addressId="platform-fund-confirm-to"
      received={BigInt(q.credits)}
      receivedId="platform-fund-confirm-receive"
      receivedBound="atLeast"
      taken={BigInt(q.totalDuffs) * CREDITS_PER_DUFF}
      takenId="platform-fund-confirm-total"
      takenBound={q.max ? "exact" : "atMost"}
      duffs={duffs}
      fees={[
        { label: tr("transfer.review.networkFeeAtMost"), credits: fees(q)[0], testId: "platform-fund-confirm-fee", bound: "atMost" },
        { label: tr("transfer.review.platformFeeAtMost"), credits: fees(q)[1], testId: "platform-fund-confirm-platform-fee", bound: "atMost" },
      ]}
    />
  );
}

function ConfirmStep({ flow, walletId, fmt, masked, masks }: { masks: RefusalMasks; flow: PlatformFundFlow; walletId: string; fmt: Formats; masked: Formats }) {
  useT();
  const request = flow.request?.kind === "add" ? flow.request : null;
  const quote = usePlatformFundQuote(walletId, request ? fundAmount(request) : null, flow.running);
  const q = quote.data;
  useReviewHolds(request, quote, (now) => [now.duffs, now.feeDuffs, now.feeCredits, now.credits].join(), fundMoved, flow);
  const { duffs } = fmt;
  const notes = q && request?.all ? coreMaxNotes(q.max, masked.duffs) : [];
  // The fees (the lock's and Platform's) against what is added.
  const warning = q ? feeWarning(BigInt(q.feeDuffs) * CREDITS_PER_DUFF + BigInt(q.feeCredits), BigInt(q.duffs) * CREDITS_PER_DUFF) : null;
  return (
    <>
      {quote.isError ? (
        <p className="form-problem" role="alert" data-testid="platform-fund-quote-error">
          {platformHoldText(quote.error, false) ?? fundErrorText(quote.error, fmt.credits, fmt.duffs, { request }, masks)}
        </p>
      ) : !q ? (
        <p className="sheet-text" role="status">
          {C.confirm.quoting}
        </p>
      ) : (
        <PlatformFundReview quote={q} duffs={duffs} remember={{ owner: flow, key: flow.request }} />
      )}
      {notes.length > 0 && (
        <div className="core-max-confirm" data-testid="core-max-confirm">
          {notes.map((note) => (
            <p key={note} className="field-hint" data-testid="core-max-note">
              {note}
            </p>
          ))}
        </div>
      )}
      {warning && (
        <p className="fee-warning" role="alert" data-testid="platform-fund-fee-warning">
          {feeWarningText(warning)}
        </p>
      )}
      <CheckLate notice={flow.notice} prefix="platform-fund" />
      <div className="sheet-actions">
        <DashButton variant="tintedGray" size="large" data-testid="platform-fund-back" disabled={flow.running} onClick={() => flow.back()}>
          {C.confirm.back}
        </DashButton>
        <DashButton
          variant="filledBlue"
          size="large"
          data-testid="platform-fund-go" arm
          why={quote.isError ? C.confirm.quoteFailed : flow.running ? C.running.title : C.confirm.quoting}
          disabled={!q || quote.isError || quote.isFetching || flow.running}
          onClick={() => q && void flow.run(q.grant, q.max?.coinSet)}
        >
          {C.confirm.go}
        </DashButton>
      </div>
    </>
  );
}

function Outcome({ flow, fmt, balanceFmt, pending, network }: { flow: PlatformFundFlow; fmt: Formats; balanceFmt: Formats; pending: readonly PendingPlatformFund[] | null | undefined; network: NetworkInfo }) {
  const tr = useT();
  const outcomeId = useId();
  const balance = usePlatformAddresses(flow.walletId);
  const activity = usePlatformActivity(flow.walletId);
  // The balance shows once read after the apply came back, never a read from before it.
  const appliedAt = useRef<number | null>(null);
  const steps = flow.moveSteps;
  const stage = steps.find((step) => step.state === "current")?.stage;
  const progress = <MoveSteps steps={steps} testId="platform-fund-progress" />;
  if (flow.step === "running") {
    return <TransferOutcome
      kind={network.kind} prefix="platform-fund" title={C.running.title} onCancel={flow.canCancel ? () => flow.cancelCheck() : undefined} cancelTooLate={flow.cancelTooLate}
      currentStep={stage && tr(`transfer.shielded.progress.stage.${stage}`)}
      text={flow.preparing.shown && !steps.length ? preparingText() : C.running.text}
      details={progress}
    />;
  }
  const o = flow.outcome;
  if (!o) return null;
  const s = o.state;
  if (s.kind === "proofWaiting") return null;
  if (s.kind === "applied") {
    appliedAt.current ??= Date.now();
    const line = confirmedFees(flow, flow.request);
    const applied = activity.data?.find((row) => row.id === `fund-${o.txid}` && row.state === "done" && !row.estimated);
    const fresh = !balance.isFetching && balance.dataUpdatedAt >= appliedAt.current ? balance.data : null;
    return <TransferOutcome
      success kind={network.kind} prefix="platform-fund"
      title={C.done.applied.title}
      text={applied ? tr.rich("transfer.outcome.addedToPlatform", { amount: <bdi dir="ltr">{fmt.credits(applied.credits)}</bdi> }) : C.done.applied.text(fmt.credits(s.credits))}
      balance={fresh ? balanceFmt.credits(fresh.credits) : undefined}
      details={progress} identifiers={[{ value: o.txid, transaction: true }]}
      fees={line && { line, duffs: fmt.duffs }}
      onDone={() => flow.close()}
    />;
  }
  if (s.kind === "alreadyAdded") {
    return <TransferOutcome
      success kind={network.kind} prefix="platform-fund"
      title={C.done.applied.title} text={tr("onboarding.unfinished.sheet.done.reportedUsed")}
      details={progress} identifiers={[{ value: o.txid, transaction: true }]}
      onDone={() => flow.close()}
    />;
  }
  const duffs = lockDuffs(flow, pending, o.txid);
  const ended = s.kind === "notApplied" ? endedBeforeApply(s.error, duffs === undefined ? null : fmt.duffs(duffs)) : null;
  const { title, text } = s.kind === "consumptionUnknown"
    ? C.done.checking
    : { title: C.done.notApplied.title, text: ended ?? (s.error === "credits.rules_unsupported" ? tr("errors.credits.rules_unsupported") : C.done.notApplied.text(s.error)) };
  const failed = steps.some((stage) => stage.state === "failed");
  return (
    <div>
      <div role="status">
        <p className="topup-title" id={`${outcomeId}-title`} data-testid="platform-fund-outcome-title">{title}</p>
        {!failed && <p className="sheet-text" id={`${outcomeId}-text`} data-testid="platform-fund-outcome-text">{text}</p>}
      </div>
      <MoveSteps steps={steps} testId="platform-fund-progress" refusal={failed ? { text, testId: "platform-fund-outcome-text", id: `${outcomeId}-text` } : undefined} />
      <div className="sheet-actions">
        {ended && (
          <DashButton variant="filledBlue" size="large" data-testid="platform-fund-outcome-finish" arm onClick={() => finishNamed(flow, o.txid, duffs, fmt, tr)}>
            {C.approvalEnded.finish}
          </DashButton>
        )}
        <DashButton variant={ended ? "tintedGray" : "filledBlue"} size="large" data-testid="platform-fund-done" data-result-action={!ended ? "" : undefined} aria-describedby={`${outcomeId}-title ${outcomeId}-text`} onClick={() => flow.close()}>
          {C.close}
        </DashButton>
      </div>
    </div>
  );
}

/** What `txid`'s lock holds: a Max's is what the drain credited, known from its pending row; an
 * amount's is the amount. */
function lockDuffs(flow: PlatformFundFlow, pending: readonly PendingPlatformFund[] | null | undefined, txid: string): number | undefined {
  const r = flow.request;
  return r?.kind === "add" && !r.all ? r.duffs : pending?.find((p) => p.txid === txid)?.duffs;
}

/** Finish on an outcome: its PIN step names the lock it finishes, when its amount is known. */
function finishNamed(flow: PlatformFundFlow, txid: string, duffs: number | undefined, fmt: Formats, tr: ReturnType<typeof useT>) {
  if (duffs !== undefined) flow.grants.name(namedElsewhere({ head: tr("components.pinStep.finish", { amount: fmt.duffs(duffs) }), tail: "" }));
  void flow.resume(txid);
}

/** The steps of an add after its form (Transfer's, TransferSheet.tsx): the quote's confirmation,
 * progress and outcome, and Finish for a lock its approval left unapplied. */
export function FundBody({ flow, walletId, network, fromMax = false }: { fromMax?: boolean; flow: PlatformFundFlow; walletId: string; network: NetworkInfo }) {
  useModel(flow);
  const tr = useT();
  const masked = useFormats(network);
  const fmt = useFormats(network, true);
  const pending = usePendingPlatformFunds(walletId).data;
  const { step } = flow;
  const ctx = { request: flow.request, pending };
  const retry = step === "refused" ? finishAfter(flow.error, ctx) : null;
  const steps = flow.moveSteps;
  const failed = steps.some((stage) => stage.state === "failed");
  const max = fromMax || (flow.request?.kind === "add" && flow.request.all);
  const masks = { chain: fmt.shown.chain, balance: masked.mask, needed: max ? masked.mask : undefined };
  const refusal = step === "refused" ? fundErrorText(flow.error, fmt.credits, fmt.duffs, ctx, masks) : "";
  return (
    <div className="move-body" data-testid="platform-fund-body" data-step={step}>
      {step === "confirm" && <ConfirmStep flow={flow} walletId={walletId} fmt={fmt} masked={masked} masks={masks} />}
      {(step === "running" || step === "done") && <Outcome flow={flow} fmt={fmt} balanceFmt={masked} pending={pending} network={network} />}
      {step === "refused" && (
        <>
          <MoveSteps steps={steps} testId="platform-fund-progress" refusal={{ text: refusal, testId: "platform-fund-refusal" }} />
          {!failed && <p className="form-problem" role="alert" data-testid="platform-fund-refusal">{refusal}</p>}
          <div className="sheet-actions">
            {retry && (
              <DashButton variant="filledBlue" size="large" data-testid="platform-fund-refused-finish" arm onClick={() => finishNamed(flow, retry.txid, lockDuffs(flow, pending, retry.txid), fmt, tr)}>
                {retry.action === "finish" ? C.approvalEnded.finish : C.approvalEnded.checkAgain}
              </DashButton>
            )}
            {fundCanChange(flow.error) && flow.request?.kind !== "resume" && (
              <DashButton variant="tintedGray" size="large" data-testid="platform-fund-refused-back" onClick={() => flow.back()}>
                {C.back}
              </DashButton>
            )}
            <DashButton variant={retry ? "tintedGray" : "filledBlue"} size="large" data-testid="platform-fund-close" onClick={() => flow.close()}>
              {C.close}
            </DashButton>
          </div>
        </>
      )}
    </div>
  );
}
