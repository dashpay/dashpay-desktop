// Shielded funds (shielded/flow.ts): the steps Transfer shows for moves between balances and Pay
// shows once Review opens a send from Shielded, and the address with its QR that Receive shows.

import { tipName } from "../dashpay/tips";
import { createContext, useContext, useId, useRef, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import type { NetworkInfo, ShieldedStatus, ShieldQuote } from "../api/generated/types";
import { CREDITS_PER_DUFF, creditsToDuffs, SHIELDED_CODES } from "../api/pending";
import { keys, latestSyncRead, SHIELDED_SCAN_POLL_MS, shieldedDuffs, useBackend, useShieldedBind, useRereadWhenBound, useShieldedEstimate, useShieldedQuote, useShieldedSyncInfo, type ShieldedQuoteView } from "../api/queries";
import { ui, useUi } from "../app/ui";
import { useCompact } from "../app/layout";
import { DashButton } from "../components/basics";
import { MoveSteps } from "../components/MoveSteps";
import { TransferOutcome } from "../components/TransferOutcome";
import { confirmedFees, payoutFeeCredits, ReviewSummary } from "../components/ReviewSummary";
import { usePhoneAmount } from "../components/phoneAmount";
import { DetailRow } from "../components/detail";
import { Sheet } from "../components/sheet";
import { useDisplay } from "../format/display";
import { percentText } from "../format/sync";
import { t as translate, useT } from "../i18n";
import { feeWarning, feeWarningText } from "../format/feeWarning";
import { useModel } from "../onboarding/model";
import { balanceMoved, isCode, pendingSpendOutcome, refusedForEarlier, SHIELDED_COPY as C, shieldedCanChange, shieldedErrorText, type OptimisticShieldedMove, type ShieldedFlow } from "../shielded/flow";
import { SHIELDED_SPENDS_COPY, shieldedSpendsOff, spendsOffText } from "../shielded/spends";
import { SHIELDED_SYNC_COPY, scanShare, shieldedReceiveGate, shieldedSyncing, shieldedWait, shieldedWaitText } from "../shielded/syncing";
import { coreMaxNotes } from "../transfer/model";
import { Qr } from "./Receive";
import { ArrivalSeen, arrivedAfterAll } from "./pay/ArrivalSeen";
import { FinishReview } from "./pay/FinishReview";
import { useReviewHolds } from "../transfer/reviewHolds";
import { GrantSheet } from "./tools/common";
import { platformHoldText } from "../api/platformHold";

/** Formats for transaction figures. Balance and pending callers use the masked default, while reviews pass clear. */
export function useFormats(network: NetworkInfo, style: "exact" | "brief" = "exact", clear = false) {
  const shown = useDisplay(network);
  const discreet = useUi((s) => s.discreet);
  const duffs = (d: number) => (!clear && discreet ? shown.masked() : `${shown[style](d)} ${shown.name}`);
  return { shown, mask: discreet ? shown.masked() : undefined, duffs, credits: (c: string) => duffs(creditsToDuffs(c)) };
}

function optimisticMoveOf(walletId: string, q: ShieldedQuoteView, status: ShieldedStatus | null): OptimisticShieldedMove {
  const baselineDuffs = status?.active && status.ready ? creditsToDuffs(status.balance) : undefined;
  const baselineReadAt = latestSyncRead(`status:${walletId}`)?.takenAt;
  if (q.kind === "add") {
    return { deltaDuffs: creditsToDuffs(q.quote.credits), amountCredits: q.quote.credits, baselineDuffs, baselineReadAt };
  }
  const amountCredits =
    q.quote.expectedDuffs !== null ? String(BigInt(q.quote.expectedDuffs) * CREDITS_PER_DUFF) : q.quote.credits;
  return { deltaDuffs: -creditsToDuffs(q.quote.totalCredits), amountCredits, baselineDuffs, baselineReadAt };
}

/** A shield's figures in credits: what leaves the Dash wallet, its network and pool fees, and what Shielded gains. */
function shieldFigures(q: ShieldQuote) {
  return { taken: BigInt(q.totalDuffs) * CREDITS_PER_DUFF, fees: [BigInt(q.feeDuffs) * CREDITS_PER_DUFF, BigInt(q.poolFeeCredits)], received: BigInt(q.credits) };
}

export function ShieldedReview({ quote: q, request, fmt, flow, balance }: {
  quote: ShieldedQuoteView;
  request: ShieldedFlow["request"];
  fmt: Pick<ReturnType<typeof useFormats>, "duffs" | "credits">;
  /** Keeps the fees line for this flow's result. */
  flow?: ShieldedFlow;
  /** The Shielded balance a spend comes from, in credits: its Total never reads above it. */
  balance?: string;
}) {
  const remember = flow ? { owner: flow, key: request } : undefined;
  const t = useT();
  const { duffs } = fmt;
  if (q.kind === "add") {
    const quote = q.quote;
    const { taken, fees } = shieldFigures(quote);
    return (
      <ReviewSummary
        testId="shielded-quote"
        action="shield"
        source="core"
        remember={remember}
        destination={t("transfer.pools.shielded")}
        received={BigInt(quote.credits)}
        receivedId="shielded-quote-gain"
        receivedBound="about"
        taken={taken}
        takenId="shielded-quote-total"
        takenBound={quote.max ? "exact" : "atMost"}
        duffs={duffs}
        fees={[
          { label: t("transfer.review.networkFeeAtMost"), credits: fees[0], testId: "shielded-quote-fee", bound: "atMost" },
          { label: t("transfer.review.poolFee"), credits: fees[1], testId: "shielded-quote-pool-fee" },
        ]}
      />
    );
  }

  const quote = q.quote;
  // Pay's sends name their recipient; Transfer's moves, the wallet's own balance.
  const send = request?.kind === "send" || (request?.kind === "out" && request.to) ? request : null;
  const pool = request?.kind === "out" ? "core" : "platform";
  // A payment to a username names them, never the address they publish.
  const paidUser = request?.kind === "send" && request.tip ? tipName(request.tip) : undefined;
  const unshield = quote.expectedDuffs !== null;
  const payoutFee = unshield ? payoutFeeCredits(quote.credits, quote.expectedDuffs!) : 0n;
  return (
    <ReviewSummary
      testId="shielded-quote"
      action={send ? "send" : "unshield"}
      source="shielded"
      remember={remember}
      recipient={!!send}
      destination={send ? paidUser : t(`transfer.pools.${pool}`)}
      destinationVerbatim={!!paidUser}
      address={paidUser ? undefined : send?.to}
      addressId="shielded-quote-to"
      received={unshield ? BigInt(quote.expectedDuffs!) * CREDITS_PER_DUFF : BigInt(quote.credits)}
      receivedId={unshield ? "shielded-quote-receive" : "shielded-quote-amount"}
      receivedBound={unshield ? "about" : "exact"}
      taken={BigInt(quote.totalCredits)}
      takenFrom={balance !== undefined ? BigInt(balance) : undefined}
      takenId="shielded-quote-total"
      duffs={duffs}
      fees={[
        { label: t("transfer.review.platformFee"), credits: BigInt(quote.feeCredits), testId: "shielded-quote-fee" },
        ...(unshield ? [{ label: t("transfer.review.networkFeeAbout"), credits: payoutFee, testId: "shielded-quote-core-fee", bound: "about" as const }] : []),
      ]}
      details={
        send?.kind === "send" && send.memo ? (
          <DetailRow label={C.confirm.memo}><bdi data-testid="shielded-quote-memo">{send.memo}</bdi></DetailRow>
        ) : (
          !send && quote.transitions > 1 && <DetailRow label={t("transfer.review.rows.steps")}><span data-testid="shielded-quote-steps">{t("transfer.review.stepsCount", { count: quote.transitions })}</span></DetailRow>
        )
      }
    />
  );
}

/** A move between the wallet's own balances: its review goes back to Transfer's form. */
const ownMove = (r: ShieldedFlow["request"]): boolean => r?.kind === "add" || r?.kind === "toPlatform" || (r?.kind === "out" && !r.to);

/** What a review asks to approve. */
const reviewed = (q: ShieldedQuoteView): string =>
  q.kind === "add"
    ? [q.quote.duffs, q.quote.feeDuffs, q.quote.poolFeeCredits, q.quote.credits].join()
    : [q.quote.credits, q.quote.feeCredits, q.quote.totalCredits, q.quote.expectedDuffs, q.quote.transitions].join();

/** About how long one step of a move out of Shielded takes, hold and pass included (measured on testnet). */
const STEP_SECS = 21;

/** How long a spend of `steps` steps takes, as its confirmation says it: a minute's worth or less in the
 * plain words, more in about as many minutes as they take. */
export function slowText(steps: number): string {
  const secs = steps * STEP_SECS;
  return secs <= 60 ? C.confirm.slow : translate("transfer.shielded.confirm.slowSteps", { count: Math.ceil(secs / 60) });
}

function ConfirmStep({ flow, walletId, status, fmt, network, hideNeeded }: { hideNeeded: boolean; flow: ShieldedFlow; walletId: string; status: ShieldedStatus | null; fmt: ReturnType<typeof useFormats>; network: NetworkInfo }) {
  const compact = useCompact();
  const quote = useShieldedQuote(walletId, flow.request, flow.running);
  const q = quote.data;
  const own = ownMove(flow.request);
  useReviewHolds(own ? flow.request : null, own && q && !quote.isFetching && !quote.isError && !quote.isPlaceholderData ? reviewed(q) : null, own && quote.isError && !quote.isFetching && balanceMoved(quote.error), flow.running, () => flow.sendBack());
  const coreMax = flow.request?.kind === "add" && !!flow.request.all;
  const masked = useFormats(network);
  const notes = q?.kind === "add" && coreMax ? coreMaxNotes(q.quote.max, masked.duffs) : [];
  const kind = flow.kind;
  const syncing = shieldedSyncing(status);
  const spendsOff = shieldedSpendsOff(status);
  const spendBlocked = spendsOff && kind !== "resume";
  // DEC-1057: a send or move from a wallet with an unrecorded spend needs the user's confirmation
  // first, and passes it to the engine; a shield does not.
  const unrecorded = kind !== "add" && (status?.unrecordedSpends.length ?? 0) > 0;
  const [asking, setAsking] = useState(false);
  // The fees against what is added or sent: for an add, the Core fee and the pool fee.
  const warning = !q ? null : q.kind === "add" ? feeWarning(BigInt(q.quote.feeDuffs) * CREDITS_PER_DUFF + BigInt(q.quote.poolFeeCredits), BigInt(q.quote.duffs) * CREDITS_PER_DUFF) : feeWarning(BigInt(q.quote.feeCredits), BigInt(q.quote.credits));
  return (
    <>
      {quote.isError ? (
        <p className="form-problem" role="alert" data-testid="shielded-quote-error">
          {platformHoldText(quote.error, false) ?? shieldedErrorText(quote.error, fmt.credits, fmt.duffs, kind, shieldedWait(status), coreMax, spendsOff, false, { chain: masked.shown.chain, balance: masked.mask, needed: hideNeeded || coreMax ? masked.mask : undefined })}
        </p>
      ) : !q ? (
        <p className="sheet-text" role="status">
          {C.confirm.quoting}
        </p>
      ) : (
        <ShieldedReview quote={q} request={flow.request} fmt={fmt} flow={flow} balance={status?.active && status.ready ? status.balance : undefined} />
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
        <p className="fee-warning" role="alert" data-testid="shielded-fee-warning">
          {feeWarningText(warning)}
        </p>
      )}
      {flow.notice === "late" && (
        <p className="form-problem" role="alert" data-testid="shielded-check-late">
          {translate("transfer.checkLate")}
        </p>
      )}
      {kind !== "add" && (
        <p className="field-hint" data-testid="shielded-slow">
          {slowText(q?.kind === "spend" ? q.quote.transitions : 1)} {status && !status.proverReady ? C.confirm.slowFirst : ""}
        </p>
      )}
      <div className="sheet-actions">
        <DashButton variant="tintedGray" size="large" data-testid="shielded-back" disabled={flow.running} onClick={() => flow.back()}>
          {C.confirm.back}
        </DashButton>
        <DashButton variant="filledBlue" size="large" data-testid="shielded-go" arm why={compact && flow.running ? null : spendBlocked ? spendsOffText(kind) : syncing ? shieldedWaitText(status) : quote.isError ? C.confirm.quoteFailed : flow.running ? C.running.title : C.confirm.quoting} disabled={!q || quote.isError || quote.isFetching || flow.running || syncing || spendBlocked} onClick={() => q && (unrecorded ? setAsking(true) : void flow.run(q.quote.grant, false, q.kind === "add" ? q.quote.max?.coinSet : undefined, optimisticMoveOf(flow.walletId, q, status)))}>
          {C.confirm.goFor(flow.request)}
        </DashButton>
      </div>
      {asking && q && (
        <Sheet title={C.unrecorded.title} width="small" testId="shielded-unrecorded-dialog" onClose={() => setAsking(false)}>
          <p className="form-problem" role="alert" data-testid="shielded-unrecorded-text">
            {C.unrecorded.text}
          </p>
          <div className="sheet-actions">
            <DashButton variant="tintedGray" size="large" data-testid="shielded-unrecorded-back" onClick={() => setAsking(false)}>
              {C.unrecorded.back}
            </DashButton>
            <DashButton
              variant="filledBlue"
              size="large"
              data-testid="shielded-unrecorded-go"
              arm
              onClick={() => {
                setAsking(false);
                void flow.run(q.quote.grant, true, undefined, optimisticMoveOf(flow.walletId, q, status));
              }}
            >
              {C.unrecorded.go[kind === "send" ? "send" : "out"]}
            </DashButton>
          </div>
        </Sheet>
      )}
    </>
  );
}

/** How Pay's Shielded sheet is left by its user (Done, close, back, a drag); a Transfer's move closes its flow. */
const ShieldedLeave = createContext<(() => void) | null>(null);
/** Pay's: closes the sheet and shows the payment's review again. */
const ShieldedReviewAgain = createContext<(() => void) | null>(null);

function Outcome({ flow, fmt, steps }: { flow: ShieldedFlow; fmt: ReturnType<typeof useFormats>; steps: ShieldedFlow["moveSteps"] }) {
  const leave = useContext(ShieldedLeave);
  const outcomeId = useId();
  const r = flow.result;
  if (!r) return null;
  let title: string;
  let text: string;
  if (r.kind === "shield") {
    const s = r.outcome.state;
    if (s.kind === "applied") ({ title, text } = C.done.add);
    else if (s.kind === "proofWaiting") return null;
    else if (s.kind === "consumptionUnknown") ({ title, text } = C.done.checking);
    else {
      title = C.done.notApplied.title;
      text = C.done.notApplied.text(s.error);
    }
  } else if (r.outcome.state === "pending") {
    const copy = pendingSpendOutcome(r.outcome.pendingReason);
    if (!copy) return null;
    ({ title, text } = copy);
  } else if (flow.kind === "toPlatform") {
    ({ title } = C.done.toPlatform);
    text = C.done.toPlatform.text(r.outcome.to);
  } else if (flow.kind === "out") {
    ({ title } = C.done.out);
    text = C.done.out.text(fmt.credits(r.outcome.credits));
  } else {
    ({ title } = C.done.send);
    text = C.done.send.text(fmt.credits(r.outcome.credits));
  }
  return (
    <div>
      <div role="status">
        <p className="topup-title" id={`${outcomeId}-title`} data-testid="shielded-outcome-title">
          {title}
        </p>
        <p className="sheet-text shielded-outcome-text" id={`${outcomeId}-text`} data-testid="shielded-outcome-text">
          {text}
        </p>
      </div>
      <MoveSteps steps={steps} testId="shielded-progress" />
      <div className="sheet-actions">
        <DashButton variant="filledBlue" size="large" data-testid="shielded-done" data-result-action aria-describedby={`${outcomeId}-title ${outcomeId}-text`} onClick={() => (leave ? leave() : flow.close())}>
          {C.close}
        </DashButton>
      </div>
    </div>
  );
}

function ShieldedTransferOutcome({ flow, fmt, network }: {
  flow: ShieldedFlow;
  fmt: ReturnType<typeof useFormats>;
  network: NetworkInfo;
}) {
  const t = useT();
  const leave = useContext(ShieldedLeave);
  const close = () => (leave ? leave() : flow.close());
  const result = flow.result;
  const running = flow.displayStep === "running";
  const estimating = useShieldedEstimate(flow.walletId) !== null;
  const refreshing = flow.displayStep === "confirmedRefreshing" || (flow.displayStep === "done" && estimating);
  const steps = flow.moveSteps;
  const stage = steps.find((item) => item.state === "current")?.stage;
  const progress = steps.length > 0 && <MoveSteps steps={steps} testId="shielded-progress" />;
  const line = confirmedFees(flow, flow.request);
  // "About" a figure: a phone's short one (`usePhoneAmount`), not eight decimals.
  const phone = usePhoneAmount();
  const common = { kind: network.kind, prefix: "shielded", details: progress, fees: line && { line, duffs: fmt.duffs } };
  if (flow.request?.kind === "resume" && flow.request.recipient) {
    const { recipientName, amountDuffs, txid } = flow.request;
    const sent = result?.kind === "shield" && result.outcome.state.kind === "applied";
    // Its Dash had been used before: nothing was sent now, and this is what that showed.
    if (!running && amountDuffs !== undefined && result?.kind === "shield" && result.outcome.usedBefore) {
      const name = recipientName && <bdi className="verbatim" dir="ltr">{recipientName}</bdi>;
      const dash = amountDuffs !== null && <bdi dir="ltr">{fmt.duffs(amountDuffs)}</bdi>;
      const unconfirmed = () => {
        if (dash) return name ? t.rich("transfer.pending.unconfirmed.line", { name, amount: dash }) : t.rich("transfer.pending.unconfirmed.lineAddress", { amount: dash });
        return name ? t.rich("transfer.pending.unconfirmed.advice", { name }) : t("transfer.pending.unconfirmed.adviceAddress");
      };
      const arrived = <>{dash ? t.rich("pay.earlier.shown", { amount: dash }) : t("pay.earlier.shownNoAmount")}<ArrivalSeen walletId={flow.walletId} txid={txid} /></>;
      return <TransferOutcome kind={network.kind} prefix="shielded" success={sent}
        title={sent ? t("pay.result.title.sent") : t("transfer.pending.unconfirmed.status")}
        text={sent ? arrived : unconfirmed()}
        onDone={close} />;
    }
    return <TransferOutcome kind={network.kind} prefix="shielded" success={sent}
      title={running ? t("pay.route.card.finishing") : sent ? t("pay.result.title.sent") : t("pay.route.pendingTitle")}
      text={<bdi className={flow.request.recipientName ? "verbatim" : "withdraw-to"} dir="ltr">{flow.request.recipientName ?? flow.request.recipient}</bdi>}
      onDone={running ? undefined : close} />;
  }
  if (running) {
    return <TransferOutcome {...common} title={C.running.title} onCancel={flow.canCancel ? () => flow.cancelCheck() : undefined}
      currentStep={stage && t(`transfer.shielded.progress.stage.${stage}`)}
      text={flow.kind === "resume" ? C.running.lock : flow.kind === "send" ? C.running.prove : undefined}
      progressTextId={steps.length ? undefined : "shielded-progress"} />;
  }

  const actions = { onDone: close };
  const about = (credits: string) => (phone ? phone(creditsToDuffs(credits)).text : fmt.credits(credits));
  const amount = flow.quotedAmountCredits === null ? null : about(flow.quotedAmountCredits);
  const refreshLine = refreshing && t("transfer.shielded.done.backgroundRefresh");
  if (result?.kind === "shield" && result.outcome.state.kind === "applied") {
    return <TransferOutcome {...common} {...actions} success refreshing={refreshLine}
      title={C.done.add.title} text={amount ? t.rich("transfer.outcome.addedToShielded", { amount: <bdi dir="ltr">{amount}</bdi> }) : C.done.add.text}
      identifiers={[{ value: result.outcome.txid, transaction: true }]} />;
  }
  if (result?.kind === "spend" && result.outcome.state === "done") {
    const { outcome } = result;
    if (flow.kind === "toPlatform") {
      return <TransferOutcome {...common} {...actions} success refreshing={refreshLine}
        title={C.done.toPlatform.title} text={t.rich("transfer.outcome.addedToPlatform", { amount: <bdi dir="ltr">{fmt.credits(outcome.credits)}</bdi> })}
        details={<>{progress}<p>{C.done.toPlatform.text(outcome.to)}</p></>}
        identifiers={"record" in outcome && typeof outcome.record === "string" ? [{ value: outcome.record }] : undefined} />;
    }
    if (flow.kind === "send" && flow.request?.kind !== "out") {
      return <TransferOutcome {...common} {...actions} success
        title={C.done.send.title} text={C.done.send.text(fmt.credits(outcome.credits))} />;
    }
    return <TransferOutcome {...common} {...actions} success refreshing={refreshLine}
      title={C.done.out.title}
      text={t.rich(flow.kind === "send" ? "transfer.outcome.arrivesForRecipient" : "transfer.outcome.arrivesInWallet", { amount: <bdi dir="ltr">{amount ?? about(outcome.credits)}</bdi> })}
      details={<><p>{t("transfer.outcome.withdrawalMined")}</p>{progress}</>} />;
  }
  if (result?.kind === "spend" && result.outcome.state === "pending") return <Outcome flow={flow} fmt={fmt} steps={flow.moveSteps} />;
  if (refreshing) {
    if (flow.kind === "out") {
      return <TransferOutcome {...common} {...actions} success refreshing={refreshLine}
        title={C.done.out.title} text={amount && C.done.out.text(amount)}
        details={<><p>{t("transfer.outcome.withdrawalMined")}</p>{progress}</>} />;
    }
    const toPlatform = flow.kind === "toPlatform";
    return <TransferOutcome {...common} {...actions} success refreshing={refreshLine}
      title={toPlatform ? C.done.toPlatform.title : C.done.add.title}
      text={amount && t.rich(toPlatform ? "transfer.outcome.addedToPlatform" : "transfer.outcome.addedToShielded", { amount: <bdi dir="ltr">{amount}</bdi> })} />;
  }
  return <Outcome flow={flow} fmt={fmt} steps={flow.moveSteps} />;
}

/** The steps of a Shielded move: its form, confirmation, progress and outcome. */
export function ShieldedBody({ flow, walletId, network, status, hideNeeded = false }: { hideNeeded?: boolean; flow: ShieldedFlow; walletId: string; network: NetworkInfo; status: ShieldedStatus | null }) {
  useModel(flow);
  const tr = useT();
  const fmt = useFormats(network);
  const clearFmt = useFormats(network, "exact", true);
  const step = flow.displayStep;
  const steps = flow.moveSteps;
  const reviewAgain = useContext(ShieldedReviewAgain);
  const coreMax = flow.request?.kind === "add" && !!flow.request.all;
  const refusal = step === "refused"
    ? shieldedErrorText(flow.error, clearFmt.credits, clearFmt.duffs, flow.kind, shieldedWait(status), coreMax, shieldedSpendsOff(status), false, { chain: fmt.shown.chain, balance: fmt.mask, needed: hideNeeded || coreMax ? fmt.mask : undefined })
    : undefined;
  const said = <>{refusal}<ArrivalSeen walletId={walletId} txid={arrivedAfterAll(flow.error)} /></>;
  return (
    <div className="move-body" data-testid="shielded-body" data-step={step} data-kind={flow.kind}>
      {step === "confirm" && flow.request?.kind === "resume" && <FinishReview flow={flow} network={network} />}
      {step === "confirm" && flow.request?.kind !== "resume" && <ConfirmStep hideNeeded={hideNeeded} flow={flow} walletId={walletId} status={status} fmt={clearFmt} network={network} />}
      {(step === "running" || step === "confirmedRefreshing" || step === "done") && <ShieldedTransferOutcome flow={flow} fmt={clearFmt} network={network} />}
      {(step === "checkActivity" || step === "balanceUnavailable") && (
        <>
          <p role="status" className="sheet-text">{tr(step === "balanceUnavailable" ? "transfer.shielded.progress.balanceUnavailable" : "transfer.shielded.progress.checkActivity")}</p>
          {step === "balanceUnavailable" && <MoveSteps steps={steps} testId="shielded-progress" />}
          <div className="sheet-actions">
            <DashButton variant="filledBlue" size="large" onClick={() => flow.close()}>{C.close}</DashButton>
          </div>
        </>
      )}
      {step === "refused" && (
        <>
          <MoveSteps steps={steps} testId="shielded-progress" refusal={refusal === undefined ? undefined : { text: said, testId: "shielded-refusal" }} />
          {!steps.some((step) => step.state === "failed") && (
            <p className="form-problem" role="alert" data-testid="shielded-refusal">{said}</p>
          )}
          <div className="sheet-actions">
            {shieldedCanChange(flow.error) && flow.request?.kind !== "resume" && (
              <DashButton variant="tintedGray" size="large" data-testid="shielded-refused-back" onClick={() => flow.back()}>
                {C.confirm.back}
              </DashButton>
            )}
            {reviewAgain && refusedForEarlier(flow.error) ? (
              <DashButton variant="filledBlue" size="large" data-testid="shielded-review-again" onClick={reviewAgain}>
                {tr("pay.form.review")}
              </DashButton>
            ) : (
              <DashButton variant="filledBlue" size="large" data-testid="shielded-close" onClick={() => flow.close()}>
                {C.close}
              </DashButton>
            )}
          </div>
        </>
      )}
    </div>
  );
}

/** Pay from Shielded: the confirm, progress and outcome of a send Pay's Review opened (the moves
 * between the wallet's own balances are Transfer's, TransferSheet.tsx). The flow's passphrase sheet
 * is always here, whichever sheet asks. */
export function ShieldedSheet({ flow, walletId, network, status, onSentDone, onReviewAgain }: { flow: ShieldedFlow; walletId: string; network: NetworkInfo; status: ShieldedStatus | null; onSentDone?: () => void; onReviewAgain?: () => void }) {
  const t = useT();
  useModel(flow);
  // `onSentDone` only when the user leaves a payment shown as sent (Done, the close button, back, a drag): never
  // when the flow closes otherwise (a lock, an error's fallback, a reset).
  const leave = () => {
    const sent = flow.kind === "send" && flow.result?.kind === "spend" && flow.result.outcome.state === "done";
    flow.close();
    if (sent) onSentDone?.();
  };
  if (!flow.open || flow.kind !== "send" || flow.step === "form") return <GrantSheet grants={flow.grants} />;
  return (
    <>
      <Sheet title={t("pay.shielded.title")} width="small" testId="shielded-sheet" stepKey={flow.displayStep === "confirmedRefreshing" ? "done" : flow.displayStep} stepHolds={flow.displayStep === "running"} grants={flow.grants} onClose={leave}>
        <ShieldedLeave.Provider value={leave}>
          <ShieldedReviewAgain.Provider value={onReviewAgain ? () => (flow.close(), onReviewAgain()) : null}>
            <ShieldedBody hideNeeded={flow.kind !== "send" || flow.fromMax} flow={flow} walletId={walletId} network={network} status={status} />
          </ShieldedReviewAgain.Provider>
        </ShieldedLeave.Provider>
      </Sheet>
      <GrantSheet grants={flow.grants} />
    </>
  );
}

/** Receive in Shielded's content (Receive's Shielded tab, the card's body). The address is the
 * viewing key's, so it shows as soon as the key is bound, while the first scan still runs, with that
 * scan's progress under it. Without the key (the first bind needs an unlock, or the wallet is
 * watch-only) it says why and shows no address. `enabled`: read the address now. */
export function useShieldedReceiveContent(walletId: string, network: NetworkInfo, enabled = true) {
  const tr = useT();
  const b = useBackend();
  const fmt = useFormats(network);
  // The sync read answers while a pass holds the note store.
  const infoRead = useShieldedSyncInfo(walletId, enabled);
  const status = infoRead.data ?? null;
  const gate = shieldedReceiveGate(status);
  const spendsOff = shieldedSpendsOff(status);
  useShieldedBind(walletId, status, enabled);
  const settled = infoRead.data !== undefined || infoRead.isError;
  const address = useQuery({ queryKey: keys.shieldedAddress(walletId), queryFn: () => b.shieldedReceiveAddress(walletId), retry: false, enabled: enabled && settled && gate === "address" && !spendsOff });
  useRereadWhenBound(status?.account === "bound", enabled, address.isError, address.refetch);
  const firstScan = !!status?.active && !status.established;
  const percent = firstScan ? scanShare(status?.scan) : null;
  const scanning = firstScan && (gate === "address" || gate === "binding");
  const progress = scanning ? (
    <p className="field-hint" role="status" data-testid="shielded-receive-progress">
      {SHIELDED_SYNC_COPY.progress(percent === null ? null : percentText(percent))}
    </p>
  ) : null;
  const waiting = address.isError && isCode(address.error, SHIELDED_CODES.notSynced);
  // "New address" gives another address of the same balance; it is shown until the page closes, as Dash's.
  const [fresh, setFresh] = useState<string | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const issuing = useRef(false);
  const newAddress = async () => {
    if (issuing.current) return;
    issuing.current = true;
    setProblem(null);
    try {
      setFresh((await b.shieldedNewAddress(walletId)).address);
    } catch (e) {
      setProblem(platformHoldText(e, false) ?? shieldedErrorText(e, fmt.credits, fmt.duffs));
    } finally {
      issuing.current = false;
    }
  };
  const shown = !spendsOff && gate === "address" && !address.isError && address.data ? (fresh ?? address.data.address) : null;
  const link = useQuery({
    queryKey: ["receiveUri", shown ?? "", null] as const,
    queryFn: () => b.buildPaymentUri(shown!, null, null, null, null),
    enabled: !!shown,
    staleTime: Infinity,
  });
  const loading = (
    <p className="sheet-text" role="status">
      {C.receive.loading}
    </p>
  );
  const before = (() => {
    if (spendsOff)
      return (
        <p className="field-hint" data-testid="shielded-receive-spends-off">
          {SHIELDED_SPENDS_COPY.receive}
        </p>
      );
    if (gate === "unlock") {
      // Unlocked for mixing only: the same full unlock, named as Pay names it.
      const mixingOnly = status?.account === "mixingOnly";
      return (
        <div className="shielded-receive-why" data-testid="shielded-receive-locked">
          <p className="sheet-text">{mixingOnly ? C.receive.mixingOnly : C.receive.locked}</p>
          <DashButton variant="tintedBlue" size="small" data-testid="shielded-receive-unlock" onClick={() => ui.set({ dialog: "unlock" })}>
            {mixingOnly ? tr("shell.status.unlockFully") : C.receive.unlock}
          </DashButton>
        </div>
      );
    }
    if (gate === "watchOnly")
      return (
        <p className="sheet-text" data-testid="shielded-receive-watch-only">
          {C.receive.watchOnly}
        </p>
      );
    if (gate === "binding" || waiting) return progress ?? loading;
    if (address.isError)
      return (
        <p className="form-problem" role="alert" data-testid="shielded-receive-error">
          {platformHoldText(address.error, false) ?? shieldedErrorText(address.error, fmt.credits, fmt.duffs)}
        </p>
      );
    if (shown) return <Qr text={shown} label={tr("transfer.shielded.receive.qr", { address: shown })} testId="shielded-receive-qr" />;
    return loading;
  })();
  useQuery({
    queryKey: ["shieldedReceiveCheck", walletId],
    queryFn: () => status?.syncing ? null : b.shieldedReceiveCheck(),
    enabled: enabled && !!shown,
    staleTime: 0,
    refetchInterval: SHIELDED_SCAN_POLL_MS,
    retry: false,
  });
  return {
    /** The address on show, the wallet's or a new one; `null` while there is none to show. */
    address: shown,
    /** Its payment link, once built. */
    link: link.data,
    newAddress,
    /** Why the last New address gave none. */
    problem,
    /** The address is being read, with no other wait (a bind, a sync, a refusal) before it. */
    loading: !spendsOff && gate === "address" && !address.isError && !address.data,
    loadingLabel: C.receive.loading,
    before,
    /** Under the address while the first scan runs. */
    scan: scanning ? (
      <div className="shielded-receive-scan" data-testid="shielded-receive-scan">
        {progress}
        <p className="field-hint">{C.receive.early}</p>
      </div>
    ) : null,
    /** The same while the address is read, hidden: no test id or live region twice. */
    scanRoom: scanning ? (
      <div className="shielded-receive-scan">
        <p className="field-hint">{SHIELDED_SYNC_COPY.progress(percent === null ? null : percentText(percent))}</p>
        <p className="field-hint">{C.receive.early}</p>
      </div>
    ) : null,
  };
}

/** Why Pay can't send from Shielded now: syncing, a call running, another kind's result not yet seen
 * (a Transfer move), or nothing to send; `null` when it can. `estimating`: a confirmed move's change
 * or new note is not the engine's yet (`useShieldedEstimate`). `empty`: what an empty balance says. */
export function shieldedPayWhy(flow: ShieldedFlow, status: ShieldedStatus, estimating: boolean, empty: string | null = C.card.why.empty): string | null {
  return shieldedWaitText(status) ?? (flow.running ? C.card.why.busy : flow.unseen && flow.kind !== "send" ? C.unseenSend : !shieldedDuffs(status) ? (estimating ? C.card.why.refreshing : empty) : null);
}
