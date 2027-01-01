// "Move to Dash wallet" (platform/move.ts): the steps Transfer shows for it (the quote, Confirm & move,
// progress and outcome), and what holds a move back.

import { useReviewHolds } from "../transfer/reviewHolds";
import { useEffect, useId, useRef } from "react";
import type { MoveToCoreQuote, NetworkInfo } from "../api/generated/types";
import { CREDITS_PER_DUFF, creditsToDuffs } from "../api/pending";
import { usePlatformActivity, usePlatformAddresses, usePlatformMoveQuote } from "../api/queries";
import { openActivity } from "../app/ui";
import { DashButton } from "../components/basics";
import { useT } from "../i18n";
import { TransferOutcome } from "../components/TransferOutcome";
import { confirmedFees, payoutFeeCredits, ReviewSummary } from "../components/ReviewSummary";
import { MoveSteps } from "../components/MoveSteps";
import { usePhoneAmount } from "../components/phoneAmount";
import { useDisplay } from "../format/display";
import { useUi } from "../app/ui";
import { feeWarning, feeWarningText } from "../format/feeWarning";
import { useModel } from "../onboarding/model";
import { exitUnresolved, hasUnansweredOp, moveBlock, moveExit, moveExitLine, sendHolds, moveCanRetry, moveErrorText, moveOutcomeCopy, MOVE_COPY as C, type MoveBlock, type PlatformMoveFlow } from "../platform/move";
import { platformHoldText } from "../api/platformHold";
import { toastTransferFailure } from "../transfer/dispatch";

/** Platform → Dash wallet's review of `q`: the fee reserve is a limit ("up to") when it is more than the estimate.
 * The Total is what the authorisation binds, the grant's cap (`credits`: the withdrawal and its reserve), "up to",
 * and never reads above the Platform balance it takes (`balance`, the movable credits Home shows). */
export function PlatformMoveReview({ quote: q, amount, remember, balance }: { quote: MoveToCoreQuote; amount: (duffs: number) => string; remember?: { owner: object; key: unknown }; balance?: string }) {
  const tr = useT();
  const reserve = BigInt(q.credits) - BigInt(q.withdrawalCredits);
  const capped = reserve > BigInt(q.feeCredits);
  const networkFee = payoutFeeCredits(q.withdrawalCredits, q.expectedDuffs);
  return (
    <ReviewSummary
      testId="platform-move-quote"
      action="withdraw"
      source="platform"
      remember={remember}
      destination={tr("transfer.pools.core")}
      address={q.to}
      addressId="platform-move-quote-to"
      received={BigInt(q.expectedDuffs) * CREDITS_PER_DUFF}
      receivedId="platform-move-quote-duffs"
      receivedBound="about"
      taken={BigInt(q.credits)}
      takenId="platform-move-quote-total"
      takenBound="atMost"
      takenFrom={balance !== undefined ? BigInt(balance) : undefined}
      duffs={amount}
      fees={[
        { label: tr(capped ? "transfer.review.platformFeeAtMost" : "transfer.review.platformFeeAbout"), credits: reserve, testId: "platform-move-quote-fee", bound: capped ? "atMost" : "about" },
        { label: tr("transfer.review.networkFeeAbout"), credits: networkFee, testId: "platform-move-quote-core-fee", bound: "about" },
      ]}
    />
  );
}

function ConfirmStep({ flow, walletId, credits, balanceCredits, amount, block }: { flow: PlatformMoveFlow; walletId: string; credits: (c: string) => string; balanceCredits: (c: string) => string; amount: (duffs: number) => string; block: MoveBlock | null }) {
  const tr = useT();
  const quote = usePlatformMoveQuote(walletId, true);
  const activity = usePlatformActivity(walletId);
  const addresses = usePlatformAddresses(walletId).data;
  const q = quote.data;
  const figures = q && !quote.isFetching && !quote.isError ? [q.credits, q.feeCredits, q.withdrawalCredits, q.expectedDuffs, q.exitOf].join() : null;
  const held = addresses?.movableCredits;
  const quotedAt = useRef(held);
  const quoteAgain = quote.refetch;
  // While the move runs it is the engine's to check; an approval given up since leaves the review to be read again.
  const { running } = flow;
  useEffect(() => {
    if (running || quotedAt.current === held) return;
    quotedAt.current = held;
    void quoteAgain();
  }, [held, running, quoteAgain]);
  useReviewHolds(flow, figures, quote.isError && !quote.isFetching && moveCanRetry(quote.error), flow.running, () => flow.sendBack());
  const withdrawal = q ? BigInt(q.withdrawalCredits) : 0n;
  const warning = q ? feeWarning(BigInt(q.feeCredits), withdrawal) : null;
  // The move is the way out of a payment, move or cancel that may still go through: only one goes through.
  const exited = moveExit(activity.data, q?.exitOf);
  // Go waits until Activity shows the record the quote names; an answered read without it is read again once.
  const unresolved = exitUnresolved(activity.data, q?.exitOf);
  const checkingId = useId();
  const exitCheck = block === "failed" ? C.check.failed : C.check.loading;
  const stale = unresolved && !!activity.data;
  const { refetch } = activity;
  useEffect(() => {
    if (stale) void refetch();
  }, [stale, q?.exitOf, refetch]);
  return (
    <>
      {block === "pending" ? (
        // A move turned up while this confirmation was open (a late Activity read): it is not offered again.
        <p className="form-problem" role="alert" data-testid="platform-move-blocked">
          {C.waiting.text}
        </p>
      ) : unresolved ? (
        <p className="sheet-text" role="status" id={checkingId} data-testid="platform-move-exit-checking">
          {exitCheck}
        </p>
      ) : null}
      {exited && (
        <p className="sheet-text" role="note" data-testid="platform-move-exit-send" data-exit={exited.kind}>
          {moveExitLine(exited, credits)}
        </p>
      )}
      {quote.isError ? (
        <p className="form-problem" role="alert" data-testid="platform-move-quote-error">
          {platformHoldText(quote.error, false) ?? moveErrorText(quote.error, balanceCredits, activity.data)}
        </p>
      ) : !q ? (
        <p className="sheet-text" role="status">
          {C.quoting}
        </p>
      ) : (
        <PlatformMoveReview quote={q} amount={amount} remember={{ owner: flow, key: flow }} balance={addresses?.movableCredits} />
      )}
      {warning && (
        <p className="fee-warning" role="alert" data-testid="platform-move-fee-warning">
          {feeWarningText(warning)}
        </p>
      )}
      {flow.notice === "late" && (
        <p className="form-problem" role="alert" data-testid="platform-move-check-late">
          {tr("transfer.checkLate")}
        </p>
      )}
      <div className="sheet-actions">
        <DashButton variant="tintedGray" size="large" data-testid="platform-move-cancel" disabled={flow.running} onClick={() => flow.close()}>
          {C.back}
        </DashButton>
        {block === "pending" ? (
          <DashButton variant="filledBlue" size="large" data-testid="platform-move-blocked-view" onClick={() => { flow.close(); openActivity(); }}>
            {C.waiting.action}
          </DashButton>
        ) : (
          <DashButton
            variant="filledBlue"
            size="large"
            data-testid="platform-move-go" arm
            why={unresolved ? exitCheck : block === "checking" ? C.check.loading : block === "failed" ? C.check.failed : quote.isError ? (platformHoldText(quote.error, false) ?? moveErrorText(quote.error, balanceCredits, activity.data)) : flow.running ? C.running.title : C.quoting}
            whyId={unresolved ? checkingId : undefined}
            disabled={block !== null || !q || quote.isError || quote.isFetching || flow.running || unresolved}
            onClick={() => block === null && q && void flow.move(q)}
          >
            {C.go}
          </DashButton>
        )}
      </div>
    </>
  );
}

/** The steps of a move: the quote's confirmation, progress and outcome (Transfer shows them,
 * TransferSheet.tsx). */
export function MoveBody({ flow, walletId, network, block, soleClose = true }: { flow: PlatformMoveFlow; walletId: string; network: NetworkInfo; block: MoveBlock | null; soleClose?: boolean }) {
  useModel(flow);
  const tr = useT();
  const shown = useDisplay(network);
  const activity = usePlatformActivity(walletId);
  const amount = (duffs: number) => `${shown.exact(duffs)} ${shown.name}`;
  const discreet = useUi((s) => s.discreet);
  const balance = (duffs: number) => (discreet ? shown.masked() : `${shown.exact(duffs)} ${shown.name}`);
  const credits = (c: string) => amount(creditsToDuffs(c));
  const balanceCredits = (c: string) => balance(creditsToDuffs(c));
  // "About" a figure: a phone's short one, not eight decimals.
  const phone = usePhoneAmount();
  const row = activity.data?.find((a) => a.id === flow.outcome?.id);
  // Activity's final answer replaces what the move returned: done, replaced, or failed and unable to land.
  const final = row && (row.state === "done" || row.state === "replaced" || (row.state === "failed" && !row.mayLand));
  const { step } = flow;
  const failedId = step === "done" && row?.state === "failed" && !row.mayLand ? row.id : null;
  useEffect(() => {
    if (failedId !== null) toastTransferFailure();
  }, [failedId]);
  const outcome = final && flow.outcome ? { ...flow.outcome, state: row.state, credits: row.credits, expectedDuffs: row.expectedDuffs, feeCredits: row.feeCredits, winnerKnown: row.winnerKnown } : flow.outcome;
  // A failed move that may still execute is shown as not confirmed; one that cannot found its credits used.
  const failed = outcome?.state === "failed" && !row?.mayLand && (flow.exitOf === null || row?.state === "failed");
  // What the move was the exit of, which the outcome names.
  const exit = moveExit(activity.data, flow.exitOf);
  const copy = outcome ? moveOutcomeCopy(outcome, failed, credits, amount, exit) : null;
  const settledStage = step !== "done" || outcome?.winnerKnown === false ? undefined : outcome?.state === "done" ? "done" : failedId !== null ? "failed" : undefined;
  const steps = flow.moveSteps(settledStage);
  const stage = steps.find((item) => item.state === "current")?.stage;
  const failedStage = steps.some((stage) => stage.state === "failed");
  const refusal = step === "refused" ? moveErrorText(flow.error, balanceCredits, activity.data, flow.exitOf) : "";
  const outcomeId = useId();
  const line = confirmedFees(flow, flow);
  return (
    <div className="move-body" data-testid="platform-move-body" data-step={step}>
      {step === "confirm" && <ConfirmStep flow={flow} walletId={walletId} credits={credits} balanceCredits={balanceCredits} amount={amount} block={block} />}
      {(step === "running" || (step === "done" && outcome?.state === "done" && outcome.winnerKnown !== false && outcome.expectedDuffs !== null)) && (
        <TransferOutcome
          kind={network.kind} prefix="platform-move"
          onCancel={flow.canCancel ? () => flow.cancelCheck() : undefined}
          success={step === "done"}
          title={step === "done" && outcome?.expectedDuffs != null
            ? tr("transfer.outcome.onItsWay")
            : C.running.title}
          currentStep={stage && tr(`transfer.shielded.progress.stage.${stage}`)}
          text={step === "done" && outcome?.expectedDuffs != null
            ? tr.rich("transfer.outcome.arrivesInWallet", { amount: <bdi dir="ltr">{phone ? phone(outcome.expectedDuffs).text : amount(outcome.expectedDuffs)}</bdi> })
            : C.running.text}
          details={<>
            {step === "done" && <p>{tr("transfer.outcome.withdrawalMined")}</p>}
            {step === "done" && copy && exit && <p data-testid="platform-move-exit-outcome">{copy.text}</p>}
            {step === "done" && row?.feeCredits != null && !row.estimated && <p>{tr("transfer.outcome.platformFeePaid", { fee: credits(row.feeCredits) })}</p>}
            <MoveSteps steps={steps} testId="platform-move-progress" />
          </>}
          identifiers={step === "done" && outcome ? [{ value: outcome.id }] : undefined}
          fees={line && { line, duffs: amount }}
          onDone={step === "done" ? () => flow.close() : undefined}
          focusDone={soleClose}
        />
      )}
      {step === "done" && copy && (outcome?.state !== "done" || outcome.winnerKnown === false || outcome.expectedDuffs === null) && (
        <div>
          <div role="status">
            <p className="topup-title" id={`${outcomeId}-title`} data-testid="platform-move-outcome-title">{copy.title}</p>
            {!failedStage && <p className="sheet-text" id={`${outcomeId}-text`} data-testid="platform-move-outcome-text">{copy.text}</p>}
          </div>
          <MoveSteps steps={steps} testId="platform-move-progress" refusal={failedStage ? { text: copy.text, testId: "platform-move-outcome-text", id: `${outcomeId}-text` } : undefined} />
          <div className="sheet-actions">
            <DashButton variant="filledBlue" size="large" data-testid="platform-move-done" data-result-action={soleClose ? "" : undefined} aria-describedby={`${outcomeId}-title ${outcomeId}-text`} onClick={() => flow.close()}>
              {C.close}
            </DashButton>
          </div>
        </div>
      )}
      {step === "refused" && (
        <>
          <MoveSteps steps={steps} testId="platform-move-progress" refusal={{ text: refusal, testId: "platform-move-refusal" }} />
          {!failedStage && <p className="form-problem" role="alert" data-testid="platform-move-refusal">{refusal}</p>}
          <div className="sheet-actions">
            {moveCanRetry(flow.error) && (
              <DashButton variant="tintedGray" size="large" data-testid="platform-move-refused-back" onClick={() => flow.back()}>
                {C.back}
              </DashButton>
            )}
            <DashButton variant="filledBlue" size="large" data-testid="platform-move-close" onClick={() => flow.close()}>
              {C.close}
            </DashButton>
          </div>
        </>
      )}
    </div>
  );
}

/** What holds a move back on `flow`'s wallet, from Activity: a move Platform has not confirmed (this
 * session's result, or after a restart Activity's record), a payment that may still go through, and
 * whether Activity has answered at all. */
export function usePlatformHold(walletId: string, flow: PlatformMoveFlow) {
  useModel(flow);
  const activity = usePlatformActivity(walletId);
  // Only an unanswered move or send waits here: one that failed by height and may still land leaves Move
  // offered (a move at the same inputs follows a held move and frees it); the engine refuses the rest.
  const waiting = flow.pending || hasUnansweredOp(activity.data);
  const sendHeld = !flow.pending && sendHolds(activity.data);
  return { activity, waiting, sendHeld, block: moveBlock(waiting, activity), waitingText: sendHeld ? C.waiting.sendHeld : C.waiting.text };
}
