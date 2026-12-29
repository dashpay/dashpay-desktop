// "Move mixed coins" (IOS-057): to the wallet, the plan's fully and not fully mixed
// amounts, the fee and the number of transactions; into Shielded, the lock's fees and what Shielded
// gains, or the consolidation round more than `SHIELD_MOVE_MAX_COINS` (coinjoin/move.ts) coins need first. Stop Mixing when mixing runs,
// progress, and the outcome. The flow is coinjoin/move.ts; the sheet can close while the move runs
// and reopen to its result.

import { useId } from "react";
import type { NetworkInfo } from "../../api/generated/types";
import { DashButton } from "../../components/basics";
import { confirmedFees, DetailsPanel, paidFee, ReviewSummary } from "../../components/ReviewSummary";
import { usePhoneAmount } from "../../components/phoneAmount";
import { TransferOutcome } from "../../components/TransferOutcome";
import { Sheet } from "../../components/sheet";
import { summaryMark } from "../../components/stepSummary";
import { CREDITS_PER_DUFF, creditsToDuffs } from "../../api/pending";
import {
  canRetry,
  combineResultText,
  MOVE_COPY,
  planFee,
  planReceives,
  refusalText,
  resultText,
  shieldResultText,
  type MoveMixedFlow,
} from "../../coinjoin/move";
import { useDisplay } from "../../format/display";
import { useUi } from "../../app/ui";
import { useT } from "../../i18n";
import { useShieldedStatus } from "../../api/queries";
import { shieldedWait } from "../../shielded/syncing";
import { useModel } from "../../onboarding/model";
import { GrantSheet } from "../tools/common";

function Row({ label, value, testId, total }: { label: string; value: string; testId: string; total?: boolean }) {
  return (
    <div className={total ? "detail-row topup-total" : "detail-row"}>
      <dt className="detail-label">{label}</dt>
      <dd className="detail-value" data-testid={testId}>
        <bdi dir="ltr">{value}</bdi>
      </dd>
    </div>
  );
}

export function MoveMixedSheet({ flow, network }: { flow: MoveMixedFlow; network: NetworkInfo }) {
  const t = useT();
  // As the review decides a phone: its Details sheet then says these rows too.
  const phone = usePhoneAmount(true);
  useModel(flow);
  const shieldedStatus = useShieldedStatus(flow.walletId).data;
  const display = useDisplay(network);
  const discreet = useUi((s) => s.discreet);
  const exact = (duffs: number) => display.withUnit(duffs);
  const balance = (duffs: number) => (discreet ? display.masked() : exact(duffs));
  const credits = (c: string) => exact(creditsToDuffs(c));
  const outcomeId = useId();
  if (!flow.open) return <GrantSheet grants={flow.grants} />;
  const { step, plan, result, shieldQuote: quote, consolidation } = flow;
  const outcome =
    step !== "done"
      ? null
      : flow.shielded
        ? { kind: "shielded" as const, ...shieldResultText(flow.shielded) }
        : result && flow.combined
          ? { ...combineResultText(result, exact), combined: true }
          : result
            ? resultText(result, exact)
            : null;
  const shield = flow.shielded;
  const shieldApplied = shield?.state.kind === "applied" ? shield.state : null;
  const swept = step === "done" && result && !flow.combined && result.failureCode === null ? result : null;
  const shieldLine = shieldApplied ? confirmedFees(flow, quote) : null;
  const replanned = flow.replanned && (
    <p className="form-problem" role="alert" data-testid="move-mixed-replanned">
      {MOVE_COPY.planChanged}
    </p>
  );
  const mixedRows = (fully: number, partly: number, figure = exact) => (
    <>
      <Row label={MOVE_COPY.confirm.fullyMixed} value={figure(fully)} testId="move-mixed-fully" />
      <Row label={MOVE_COPY.confirm.notFullyMixed} value={figure(partly)} testId="move-mixed-partly" />
    </>
  );
  // In the review's Details sheet, as its fee rows are drawn (`FeeParts`): one card, every figure whole.
  const phoneRows = (fully: number, partly: number) =>
    phone && <dl className="detail-list card-l1 review-summary-rows review-fee-sheet-parts">{mixedRows(fully, partly, (d) => phone(d).whole)}</dl>;
  const combinedNote = (fully: number) =>
    fully > 0 && (
      <p className="sheet-text" data-testid="move-mixed-combined">
        {MOVE_COPY.confirm.combined}
      </p>
    );
  const waiting = (n: number) =>
    n > 0 && (
      <p className="sheet-text" data-testid="move-mixed-waiting">
        {MOVE_COPY.confirm.waiting(n)}
      </p>
    );
  const actions = (go: string, testId: string, onGo: () => void) => (
    <div className="sheet-actions">
      <DashButton variant="tintedGray" size="large" data-testid="move-mixed-cancel" disabled={flow.running} onClick={() => flow.close()}>
        {MOVE_COPY.confirm.cancel}
      </DashButton>
      <DashButton variant="filledBlue" size="large" data-testid={testId} arm disabled={flow.running} onClick={onGo}>
        {go}
      </DashButton>
    </div>
  );
  // Close is the only action on an outcome that offers no Again, Resend or Shield next.
  const soleClose = !!outcome && outcome.kind !== "partial" && !(outcome.kind === "unknown" && flow.resent !== "resolved") && !("combined" in outcome);
  const close = (
    <DashButton variant="filledBlue" size="large" data-testid="move-mixed-close" data-result-action={soleClose ? "" : undefined} aria-describedby={outcome ? `${outcomeId}-title ${outcomeId}-text` : undefined} onClick={() => flow.close()}>
      {MOVE_COPY.close}
    </DashButton>
  );
  return (
    <>
      <Sheet title={MOVE_COPY.title} width="small" testId="move-mixed-sheet" grants={flow.grants} onClose={() => flow.close()}>
        <div className="coinjoin-move-body" data-testid="move-mixed-body" data-step={step} data-destination={flow.destination} data-outcome={outcome?.kind}>
          {step === "plan" && (
            <p className="sheet-text" role="status">
              {MOVE_COPY.planning}
              <span className="spinner" aria-hidden="true" />
            </p>
          )}
          {step === "confirm" && plan && (
            <>
              {replanned}
              <p className="sheet-text">{MOVE_COPY.confirm.message}</p>
              <ReviewSummary
                testId="move-mixed-plan"
                action="move"
                source="mixed"
                destination={t("transfer.pools.core")}
                received={BigInt(planReceives(plan)) * CREDITS_PER_DUFF}
                receivedId="move-mixed-receive"
                taken={BigInt(plan.total) * CREDITS_PER_DUFF}
                takenId="move-mixed-total"
                duffs={exact}
                fees={[{ label: t("transfer.review.networkFee"), credits: BigInt(planFee(plan)) * CREDITS_PER_DUFF, testId: "move-mixed-fee" }]}
                more={phoneRows(plan.fullyMixed, plan.notFullyMixed) || undefined}
              />
              {/* A phone says these under the review's one Details. */}
              {!phone && (
                <DetailsPanel testId="move-mixed-plan-details" summary={t("transfer.outcome.details")}>
                  <dl className="detail-list">{mixedRows(plan.fullyMixed, plan.notFullyMixed)}</dl>
                </DetailsPanel>
              )}
              {combinedNote(plan.fullyMixed)}
              <p className="sheet-text" data-testid="move-mixed-transactions">
                {MOVE_COPY.confirm.transactions(plan.chunks.length)}
              </p>
              {waiting(plan.unconfirmed)}
              {actions(MOVE_COPY.confirm.move, "move-mixed-confirm", () => void flow.move())}
            </>
          )}
          {step === "confirm" && quote && (
            <>
              {replanned}
              <p className="sheet-text">{MOVE_COPY.shielded.message}</p>
              <ReviewSummary
                testId="move-mixed-plan"
                action="move"
                source="mixed"
                destination={t("transfer.pools.shielded")}
                remember={{ owner: flow, key: quote }}
                received={BigInt(quote.credits)}
                receivedId="move-mixed-receive"
                receivedBound="atLeast"
                taken={BigInt(quote.totalDuffs) * CREDITS_PER_DUFF}
                takenId="move-mixed-total"
                duffs={exact}
                fees={[
                  { label: t("transfer.review.networkFeeAtMost"), credits: BigInt(quote.feeDuffs) * CREDITS_PER_DUFF, testId: "move-mixed-fee", bound: "atMost" },
                  { label: t("transfer.review.poolFee"), credits: BigInt(quote.poolFeeCredits), testId: "move-mixed-pool-fee" },
                ]}
                more={phoneRows(quote.fullyMixedDuffs, quote.notFullyMixedDuffs) || undefined}
              />
              {/* A phone says these under the review's one Details. */}
              {!phone && (
                <DetailsPanel testId="move-mixed-plan-details" summary={t("transfer.outcome.details")}>
                  <dl className="detail-list">{mixedRows(quote.fullyMixedDuffs, quote.notFullyMixedDuffs)}</dl>
                </DetailsPanel>
              )}
              {combinedNote(quote.fullyMixedDuffs)}
              {actions(MOVE_COPY.confirm.move, "move-mixed-confirm", () => void flow.move())}
            </>
          )}
          {step === "combine" && consolidation && (
            <>
              {replanned}
              <p className="sheet-text" data-testid="move-mixed-combine-text">
                {MOVE_COPY.combine.text(consolidation.chunks.reduce((n, c) => n + c.inputs, 0))}
              </p>
              <dl
                className="detail-list topup-quote"
                data-testid="move-mixed-plan"
                {...summaryMark(t("components.pinStep.combine", { coins: String(consolidation.chunks.reduce((n, c) => n + c.inputs, 0)), amount: exact(planFee(consolidation)) }))}
              >
                {mixedRows(consolidation.fullyMixed, consolidation.notFullyMixed)}
                <Row label={MOVE_COPY.confirm.fee} value={exact(planFee(consolidation))} testId="move-mixed-fee" />
                <Row label={MOVE_COPY.combine.after} value={String(consolidation.coinsAfter)} testId="move-mixed-coins-after" total />
              </dl>
              <p className="sheet-text" data-testid="move-mixed-transactions">
                {MOVE_COPY.confirm.transactions(consolidation.chunks.length)}
              </p>
              {waiting(consolidation.unconfirmed)}
              {actions(MOVE_COPY.combine.go, "move-mixed-combine", () => void flow.combine())}
            </>
          )}
          {step === "mixing" && (
            <>
              <p className="sheet-text" role="alert" data-testid="move-mixed-mixing">
                {MOVE_COPY.mixing.text}
              </p>
              {actions(MOVE_COPY.mixing.stop, "move-mixed-stop", () => void flow.stopMixing())}
            </>
          )}
          {(step === "running" || swept || (step === "done" && shieldApplied)) && (
            <TransferOutcome kind={network.kind} prefix="move-mixed" success={step === "done"}
              title={swept ? t("transfer.outcome.sentToWallet") : step === "done" ? outcome?.title : MOVE_COPY.running.title}
              text={swept ? t.rich("transfer.outcome.toWallet", { amount: <bdi dir="ltr">{exact(swept.received)}</bdi> }) : step === "done" ? outcome?.text : MOVE_COPY.running.text}
              fees={swept ? { line: paidFee(t("transfer.review.networkFee"), swept.fee, "move-mixed-outcome-fee"), duffs: exact } : shieldLine && { line: shieldLine, duffs: exact }}
              balance={shieldApplied ? balance(creditsToDuffs(shieldApplied.balance)) : undefined}
              identifiers={swept ? swept.txids.map((value) => ({ value, transaction: true })) : shield ? [{ value: shield.txid, transaction: true }] : undefined}
              doneId="move-mixed-close" onDone={step === "done" ? () => flow.close() : undefined}
            />
          )}
          {outcome && !swept && !shieldApplied && (
            <div role="status" className="coinjoin-move-outcome">
              <p className="topup-title" id={`${outcomeId}-title`} data-testid="move-mixed-outcome-title">
                {outcome.title}
              </p>
              <p className="sheet-text" id={`${outcomeId}-text`} data-testid="move-mixed-outcome-text">
                {outcome.text}
              </p>
              {outcome.kind === "unknown" && flow.resent && (
                <p className="sheet-text" data-testid="move-mixed-resent" data-state={flow.resent}>
                  {MOVE_COPY.resent[flow.resent]}
                </p>
              )}
              <div className="sheet-actions">
                {outcome.kind === "unknown" && flow.resent !== "resolved" && (
                  <DashButton variant="tintedGray" size="large" data-testid="move-mixed-resend" disabled={flow.running} onClick={() => void flow.resend()}>
                    {MOVE_COPY.again}
                  </DashButton>
                )}
                {outcome.kind === "partial" && (
                  <DashButton variant="tintedGray" size="large" data-testid="move-mixed-again" onClick={() => flow.again()}>
                    {MOVE_COPY.again}
                  </DashButton>
                )}
                {"combined" in outcome && outcome.kind === "done" && (
                  <DashButton variant="tintedGray" size="large" data-testid="move-mixed-shield-next" onClick={() => flow.again()}>
                    {MOVE_COPY.card.shield}
                  </DashButton>
                )}
                {close}
              </div>
            </div>
          )}
          {step === "refused" && (
            <>
              <p className="form-problem" role="alert" data-testid="move-mixed-refusal">
                {refusalText(flow, exact, shieldedWait(shieldedStatus))}
              </p>
              <div className="sheet-actions">
                {canRetry(flow.error) && (
                  <DashButton variant="tintedGray" size="large" data-testid="move-mixed-again" onClick={() => flow.again()}>
                    {MOVE_COPY.again}
                  </DashButton>
                )}
                {close}
              </div>
            </>
          )}
        </div>
      </Sheet>
      <GrantSheet grants={flow.grants} />
    </>
  );
}
