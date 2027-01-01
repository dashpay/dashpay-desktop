// Platform → Shielded's steps after the form (platform/shield.ts): the review of the quoted amount, the
// move while Dash Platform confirms it, and its outcome. One step, from the Platform balance.

import { useEffect, useRef } from "react";

import type { NetworkInfo, PlatformShieldQuote } from "../api/generated/types";
import { creditsToDuffs } from "../api/pending";
import { usePlatformActivity, usePlatformAddresses, useReturns } from "../api/queries";
import { DashButton } from "../components/basics";
import { confirmedFees, ReviewSummary } from "../components/ReviewSummary";
import { TransferOutcome } from "../components/TransferOutcome";
import { useDisplay } from "../format/display";
import { useUi } from "../app/ui";
import { useT } from "../i18n";
import { useModel } from "../onboarding/model";
import { moveCanRetry } from "../platform/move";
import { PLATFORM_SHIELD_COPY as C, platformShieldErrorText, type PlatformShieldFlow } from "../platform/shield";
import { reviewFigures } from "../transfer/review";

/** Platform → Shielded's review of `q`. The quote's debit is the approval cap across the selected
 * Platform addresses, so the Total and fee are shown as limits. */
export function PlatformShieldReview({ quote: q, amount, remember, balance }: { quote: PlatformShieldQuote; amount: (duffs: number) => string; remember?: { owner: object; key: unknown }; balance?: string }) {
  const tr = useT();
  const figures = reviewFigures({ route: "platformToShielded", quote: q });
  return (
    <ReviewSummary
      testId="platform-shield-quote"
      action="shield"
      source="platform"
      remember={remember}
      destination={tr("transfer.pools.shielded")}
      destinationId="platform-shield-quote-to"
      received={figures.received}
      receivedId="platform-shield-quote-receive"
      taken={figures.taken}
      takenId="platform-shield-quote-taken"
      takenBound="atMost"
      takenFrom={balance !== undefined ? BigInt(balance) : undefined}
      binds
      duffs={amount}
      fees={[{ label: tr("transfer.review.platformFeeAtMost"), credits: figures.fees, testId: "platform-shield-quote-fee", bound: "atMost" }]}
    />
  );
}

export function PlatformShieldBody({ flow, walletId, network, fromMax = false }: { fromMax?: boolean; flow: PlatformShieldFlow; walletId: string; network: NetworkInfo }) {
  const tr = useT();
  useModel(flow);
  const shown = useDisplay(network);
  const activity = usePlatformActivity(walletId);
  const addresses = usePlatformAddresses(walletId).data;
  const amount = (duffs: number) => `${shown.exact(duffs)} ${shown.name}`;
  const discreet = useUi((s) => s.discreet);
  const credits = (c: string | bigint) => amount(creditsToDuffs(String(c)));
  const mask = discreet ? shown.masked() : undefined;
  const masks = { balance: mask, needed: fromMax || flow.amount?.kind === "all" ? mask : undefined };
  const { step, quote: q } = flow;
  const held = `${addresses?.movableCredits} ${useReturns()}`;
  const quotedAt = useRef(held);
  // While the move runs it is the engine's to check; an approval given up since leaves the review to be read again.
  const { running } = flow;
  useEffect(() => {
    if (running || quotedAt.current === held) return;
    quotedAt.current = held;
    void flow.quoteAgain();
  }, [flow, held, running]);
  const row = activity.data?.find((a) => a.id === flow.outcome?.id);
  const pending = flow.outcome?.state === "pending" && row?.state !== "done";
  const figures = q ? reviewFigures({ route: "platformToShielded", quote: q }) : null;
  const line = confirmedFees(flow, flow.quote);
  return (
    <div className="move-body" data-testid="platform-shield-body" data-step={step}>
      {step === "confirm" && (
        <>
          {flow.quoteError ? (
            <p className="form-problem" role="alert" data-testid="platform-shield-quote-error">
              {platformShieldErrorText(flow.quoteError, credits, activity.data, masks)}
            </p>
          ) : !figures ? (
            <p className="sheet-text" role="status">
              {C.quoting}
            </p>
          ) : (
            <PlatformShieldReview quote={q!} amount={amount} remember={{ owner: flow, key: flow.quote }} balance={addresses?.movableCredits} />
          )}
          {flow.notice === "late" && (
            <p className="form-problem" role="alert" data-testid="platform-shield-check-late">
              {tr("transfer.checkLate")}
            </p>
          )}
          <div className="sheet-actions">
            <DashButton variant="tintedGray" size="large" data-testid="platform-shield-back" disabled={flow.running} onClick={() => flow.back()}>
              {C.back}
            </DashButton>
            <DashButton variant="filledBlue" size="large" data-testid="platform-shield-go" arm disabled={!q || flow.rereading || flow.running} why={flow.running ? C.running.title : !q && !flow.quoteError ? C.quoting : null} onClick={() => void flow.confirm()}>
              {C.go}
            </DashButton>
          </div>
        </>
      )}
      {(step === "running" || (step === "done" && flow.outcome)) && (
        <TransferOutcome
          kind={network.kind}
          prefix="platform-shield"
          onCancel={flow.canCancel ? () => flow.cancelCheck() : undefined}
          success={step === "done" && !pending}
          title={step === "running" ? C.running.title : pending ? C.pending.title : C.done.title}
          text={step === "running" ? C.running.text : pending ? C.pending.text : C.done.text(credits(flow.outcome!.credits))}
          identifiers={step === "done" && flow.outcome ? [{ value: flow.outcome.id }] : undefined}
          fees={line && { line, duffs: amount }}
          onDone={step === "done" ? () => flow.close() : undefined}
        />
      )}
      {step === "refused" && (
        <div className="topup-outcome">
          <p className="form-problem" role="alert" data-testid="platform-shield-refusal">
            {platformShieldErrorText(flow.error, credits, activity.data, masks)} {C.refused}
          </p>
          <div className="sheet-actions">
            {moveCanRetry(flow.error) && (
              <DashButton variant="tintedGray" size="large" data-testid="platform-shield-refused-back" onClick={() => flow.back()}>
                {C.back}
              </DashButton>
            )}
            <DashButton variant="filledBlue" size="large" data-testid="platform-shield-close" onClick={() => flow.close()}>
              {C.close}
            </DashButton>
          </div>
        </div>
      )}
    </div>
  );
}
