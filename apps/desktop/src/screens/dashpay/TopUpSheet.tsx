// The top-up sheet (DASHPAY F8, IOS-131, AND-078; DP1-10 T1–T8): the amount (iOS presets, a
// custom amount), the quote's confirm step with Android's copy, progress, the outcome, and a
// refusal routed to Tools ▸ Repair when the funding's outcome is unknown. The flow is
// dashpay/topup.ts; the sheet can close while the call runs and reopen to its result (D14).

import { useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { hasCode } from "../../api/backend";
import type { CostTable, NetworkInfo, ShieldedSpendQuote, TopUpFromPlatformQuote } from "../../api/generated/types";
import { CREDITS_PER_DUFF, creditsToDuffs } from "../../api/pending";
import { assetLockBalance, useBackend, usePlatformActivity, usePlatformAddresses, usePoolBalances, useShieldedStatus, useUtxos } from "../../api/queries";
import { heldForRescan } from "../../app/rescanHold";
import { useCoreGapText } from "../../payments/coreGap";
import { RescanHoldAction } from "../RescanHoldAction";
import { useDebounced } from "../../app/useDebounced";
import { useCompact } from "../../app/layout";
import { navigate, useUi } from "../../app/ui";
import { AmountInput } from "../../components/AmountInput";
import { DashButton, drawsGlyph, Glyph } from "../../components/basics";
import { reviewDuffs, takenDuffs } from "../../components/ReviewSummary";
import { StayingActions } from "../../components/pinnedFoot";
import { Sheet } from "../../components/sheet";
import { creditBalance, estimateText } from "../../dashpay/profile";
import { useCostTable, usePendingTopUps, useTopUpQuote } from "../../dashpay/profileQueries";
import { amountCanChange, minTopUp, outcomeText, platformAmount, PRESETS, routesToRepair, TOPUP_COPY, topUpCredits, topUpDuffs, topUpErrorText, unshieldCreditsFor, TopUpFlow } from "../../dashpay/topup";
import {
  canPay,
  FROM_PLATFORM_COPY,
  FROM_SHIELDED_COPY,
  fromPlatformErrorText,
  liveOutcome,
  offersMove,
  platformHold,
  platformOutcomeText,
  SOURCE_COPY,
  topUpSources,
  type PlatformHold,
  type SourceRow,
} from "../../dashpay/topupSource";
import { shieldedErrorText } from "../../shielded/flow";
import { type Display, useDisplay } from "../../format/display";
import { useT } from "../../i18n";
import { summaryMark } from "../../components/stepSummary";
import { useModel } from "../../onboarding/model";
import { GrantSheet } from "../tools/common";
import { moveToDashWallet } from "./DashPayCard";
import { platformHoldText } from "../../api/platformHold";

/** "Move to Dash wallet" for a held top-up: Home's transfer, at the move to the Dash wallet. */
function useMoveToCore(flow: TopUpFlow, walletId: string) {
  const b = useBackend();
  return () => {
    flow.close();
    moveToDashWallet(b, walletId);
  };
}

/** The sources as the picker shows them, from the balances and the Platform hold; with them, Activity and the
 * Platform balance as read. */
function useSources(flow: TopUpFlow, walletId: string, network: NetworkInfo, amount: (duffs: number) => string, discreet: boolean) {
  const coins = useUtxos(walletId, true);
  const coreHeld = heldForRescan(coins.error);
  const platform = usePlatformAddresses(walletId);
  const activity = usePlatformActivity(walletId);
  const pools = usePoolBalances(walletId);
  const shielded = pools.shielded;
  const shieldedDuffs = typeof shielded === "number" ? shielded : shielded === "absent" ? null : undefined;
  const hold = platformHold(activity.data);
  const coreDuffs = assetLockBalance(coins.isError ? undefined : coins.data);
  const coreGap = useCoreGapText(walletId, network, coreHeld ? null : coreDuffs);
  const listed = topUpSources({
    coreDuffs,
    coreHeld,
    // Holds come from Activity: unread, nothing is known about them yet.
    platform: platform.isError || activity.isError ? "unread" : activity.data === undefined ? undefined : platform.data,
    hold,
    shieldedDuffs,
    shieldedMoving: activity.isError ? "unread" : activity.data === undefined ? undefined : flow.openMove(activity.data)?.state === "pending",
    amount,
    discreet,
  });
  const rows = listed.map((r) => (r.source === "core" && coreGap ? { ...r, detail: coreGap } : r));
  return { rows, hold, coreHeld, activity: activity.data, platform: platform.data };
}

/** "Pay with" (C3-8): each source with its balance, or why it cannot pay. Dash wallet first. A chosen
 * source that can no longer pay stays chosen with its reason: Continue waits for another choice. */
function PayWith({ flow, walletId, rows, hold, coreHeld }: { flow: TopUpFlow; walletId: string; rows: SourceRow[]; hold: PlatformHold; coreHeld: boolean }) {
  useT();
  const id = useId();
  const moveToCore = useMoveToCore(flow, walletId);
  return (
    <fieldset className="topup-choices topup-sources" aria-label={SOURCE_COPY.title} data-testid="topup-pay-with">
      <legend className="detail-label">{SOURCE_COPY.title}</legend>
      {rows.map((r) => (
        <label key={r.source} className="topup-choice" data-testid={`topup-source-${r.source}`} data-disabled={r.reason !== null || undefined}>
          <input
            type="radio"
            name={`${id}-source`}
            checked={flow.source === r.source}
            disabled={(r.reason !== null && flow.source !== r.source) || flow.running}
            onChange={() => flow.chooseSource(r.source)}
          />
          <span className="topup-choice-amount">{r.label}</span>
          {r.balance !== null && (
            <span className="topup-choice-buys">
              <bdi dir="ltr">{r.balance}</bdi>
            </span>
          )}
          {r.reason !== null && <span className="topup-choice-buys topup-source-reason">{r.reason}</span>}
          {r.detail && (
            <span className="topup-choice-buys topup-source-detail" data-testid={`topup-source-${r.source}-detail`}>
              {r.detail}
            </span>
          )}
        </label>
      ))}
      {coreHeld && <RescanHoldAction before={() => flow.close()} />}
      {offersMove(hold) && (
        <DashButton variant="tintedBlue" size="small" type="button" data-testid="topup-source-move-to-core" onClick={moveToCore}>
          {FROM_PLATFORM_COPY.held.action}
        </DashButton>
      )}
    </fieldset>
  );
}

/** T1: the presets and "Other amount", each with what it buys. */
function AmountStep({ flow, walletId, costs, network, amount, discreet }: { flow: TopUpFlow; walletId: string; costs: CostTable | undefined; network: NetworkInfo; amount: (duffs: number) => string; discreet: boolean }) {
  useT();
  const b = useBackend();
  const id = useId();
  const shown = useDisplay(network);
  // A phone types a custom amount on a step of its own, its keypad docked from that step's first frame, so the
  // presets never move; Back returns to them as they were, with the preset chosen before (a typed amount never
  // outlives the step). Coming back from Confirm, a custom amount reopens its step.
  const compact = useCompact();
  const otherField = useRef<HTMLInputElement>(null);
  const { choice } = flow;
  const [otherStep, setOtherStep] = useState(() => compact && choice.kind === "other");
  const openOther = () => {
    if (choice.kind !== "other") flow.choose({ kind: "other", text: "" });
    setOtherStep(true);
  };
  const closeOther = () => {
    flow.choose(flow.beforeOther);
    setOtherStep(false);
  };
  const text = choice.kind === "other" ? choice.text.trim() : "";
  const checked = useDebounced(text, 300);
  const parsed = useQuery({ queryKey: ["parseAmount", shown.unit, checked], queryFn: () => b.parseAmount(checked, shown.unit), enabled: checked !== "", staleTime: Infinity });
  // A source's balance reads as a list's balance does (a phone's two decimals).
  const sources = useSources(flow, walletId, network, (duffs) => `${shown.brief(duffs)} ${shown.name}`, discreet);
  useLayoutEffect(() => flow.resume(sources.activity, sources.platform));
  const platform = flow.source === "platform";
  const shielded = flow.source === "shielded";
  // Platform's own floor is the engine's (`credits.send_out_of_range`), far below Core's. Shielded's is Core's:
  // the engine refuses a top-up whose Platform address could not pay a move back to the Dash wallet.
  const min = platform ? 1 : minTopUp(costs);
  const otherDuffs = choice.kind === "other" && checked === text && typeof parsed.data === "number" ? parsed.data : null;
  const otherProblem =
    choice.kind !== "other" || text === "" || checked !== text || parsed.isPending
      ? null
      : parsed.data === null || parsed.data === undefined
        ? TOPUP_COPY.amount.invalid
        : parsed.data < min
          ? TOPUP_COPY.amount.below(amount(min))
          : null;
  const max = choice.kind === "max";
  const chosen = choice.kind === "preset" ? choice.duffs : choice.kind === "other" && otherProblem === null ? otherDuffs : null;
  // More than the source holds is said here, not first on Confirm; the fee is Confirm's.
  const held = sources.rows.find((r) => r.source === flow.source)?.duffs ?? null;
  const over = chosen !== null && held !== null && chosen > held;
  const problem = otherProblem ?? (over && held !== null ? TOPUP_COPY.amount.over(discreet ? null : amount(held)) : null);
  const duffs = over ? null : chosen;
  // From Platform or Shielded the identity gains the amount itself; the fee is taken besides it.
  const buys = (d: number) => (costs ? estimateText(platform || shielded ? BigInt(d) * CREDITS_PER_DUFF : topUpCredits(d, costs), costs) : null);
  const payable = canPay(sources.rows, flow.source);
  const otherBuys = otherDuffs !== null && problem === null ? buys(otherDuffs) : null;
  const submit = (e: { preventDefault: () => void }) => {
    e.preventDefault();
    if (payable && (duffs !== null || max)) flow.next(max ? null : duffs);
  };
  const next = (
    <DashButton variant="filledBlue" size="large" type="submit" data-testid="topup-next" disabled={!payable || (duffs === null && !max)} why={payable && problem === null ? TOPUP_COPY.amount.first : null}>
      {TOPUP_COPY.amount.next}
    </DashButton>
  );
  const problemLine = (
    <p className="form-problem ph-slot" id={`${id}-problem`} role="alert" data-testid="topup-amount-problem">
      {problem}
    </p>
  );
  if (compact && otherStep)
    return (
      <form className="topup-form topup-other-step" data-testid="topup-other-step" onSubmit={submit}>
        <div className="topup-other-slot ph-amount-row">
          <label className="form-field ph-amount-track">
            {TOPUP_COPY.amount.fieldUnit(shown.name)}
            <AmountInput
              inputRef={otherField}
              data-testid="topup-other-field"
              unit={drawsGlyph(shown.name) ? <Glyph factor={0.78} /> : shown.name}
              dock
              data-autofocus
              placeholder={shown.placeholder}
              value={choice.kind === "other" ? choice.text : ""}
              aria-invalid={problem !== null}
              aria-describedby={`${id}-problem`}
              onValue={(text) => flow.choose({ kind: "other", text })}
            />
          </label>
          <p className="ph-amount-sub topup-other-buys" data-testid="topup-other-buys">
            {otherBuys}
          </p>
        </div>
        {problemLine}
        <div className="sheet-actions">
          <DashButton variant="tintedGray" size="large" type="button" data-testid="topup-other-back" onClick={closeOther}>
            {TOPUP_COPY.confirm.back}
          </DashButton>
          {next}
        </div>
      </form>
    );
  return (
    <form className="topup-form" onSubmit={submit}>
      <PayWith flow={flow} walletId={walletId} rows={sources.rows} hold={sources.hold} coreHeld={sources.coreHeld} />
      <fieldset className="topup-choices" aria-label={TOPUP_COPY.amount.field}>
        <legend className="detail-label">{TOPUP_COPY.amount.field}</legend>
        {PRESETS.map((p) => (
          <label key={p} className="topup-choice" data-testid={`topup-preset-${p}`}>
            <input type="radio" name={`${id}-amount`} checked={choice.kind === "preset" && choice.duffs === p} onChange={() => flow.choose({ kind: "preset", duffs: p })} />
            <span className="topup-choice-amount">
              <bdi dir="ltr">{amount(p)}</bdi>
            </span>
            {buys(p) && <span className="topup-choice-buys">{buys(p)}</span>}
          </label>
        ))}
        <label className="topup-choice" data-testid="topup-other">
          <input
            type="radio"
            name={`${id}-amount`}
            checked={choice.kind === "other"}
            onChange={() => (compact ? openOther() : flow.choose({ kind: "other", text: "" }))}
            onClick={() => compact && choice.kind === "other" && openOther()}
          />
          <span className="topup-choice-amount">{TOPUP_COPY.amount.other}</span>
          {!compact && otherBuys && <span className="topup-choice-buys">{otherBuys}</span>}
        </label>
        {flow.source === "platform" && (
          <label className="topup-choice" data-testid="topup-max">
            <input type="radio" name={`${id}-amount`} checked={max} onChange={() => flow.choose({ kind: "max" })} />
            <span className="topup-choice-amount">{SOURCE_COPY.max}</span>
          </label>
        )}
      </fieldset>
      {!compact && choice.kind === "other" && (
        <label className="form-field topup-other-slot">
          {TOPUP_COPY.amount.fieldUnit(shown.name)}
          <input
            ref={otherField}
            data-testid="topup-other-field"
            inputMode="decimal"
            autoFocus={choice.kind === "other"}
            placeholder={shown.placeholder}
            value={choice.kind === "other" ? choice.text : ""}
            aria-invalid={problem !== null}
            aria-describedby={`${id}-problem`}
            onChange={(e) => flow.choose({ kind: "other", text: e.target.value })}
          />
        </label>
      )}
      {problemLine}
      <StayingActions>
        <DashButton variant="tintedGray" size="large" type="button" data-dismiss data-testid="topup-cancel" onClick={() => flow.close()}>
          {TOPUP_COPY.amount.cancel}
        </DashButton>
        {next}
      </StayingActions>
    </form>
  );
}

/** T2: the quote, Android's confirm copy, Confirm & pay under the quote's grant. */
function ConfirmStep({ flow, walletId, costs, amount, discreet, inline, shown }: { shown: Display; flow: TopUpFlow; walletId: string; costs: CostTable | undefined; amount: (duffs: number) => string; discreet: boolean; inline?: InlineTopUp }) {
  const t = useT();
  const quote = useTopUpQuote(walletId, flow.identity, flow.duffs);
  const q = quote.isSuccess && !quote.isFetching ? quote.data : undefined;
  const needsDash = hasCode(quote.error, "credits.funding_insufficient");
  return (
    <>
      {inline && <p className="sheet-text">{t("dashpay.topUp.shortfall.confirm")}</p>}
      {quote.isError ? (
        <p className="form-problem" role="alert" data-testid="topup-quote-error">
          {platformHoldText(quote.error, false) ?? topUpErrorText(quote.error, amount, discreet, shown)}
        </p>
      ) : !q ? (
        <p className="sheet-text" role="status">
          {TOPUP_COPY.confirm.quoting}
        </p>
      ) : (
        <>
          <div className="review-summary">
            <dl className="detail-list card-l1 review-summary-rows topup-quote" data-testid="topup-quote" {...summaryMark(t("components.pinStep.action.topUp", { amount: amount(flow.duffs ?? 0) }))}>
              {/* Which balance pays, as the Platform and Shielded reviews say theirs. */}
              <div className="detail-row" data-testid="topup-from">
                <dt className="detail-label">{TOPUP_COPY.confirm.from}</dt>
                <dd className="detail-value">{SOURCE_COPY.core}</dd>
              </div>
              <div className="detail-row">
                <dt className="detail-label">{TOPUP_COPY.confirm.amount}</dt>
                <dd className="detail-value">
                  <bdi dir="ltr">{amount(flow.duffs ?? 0)}</bdi>
                </dd>
              </div>
              <div className="detail-row">
                <dt className="detail-label">{TOPUP_COPY.confirm.fee}</dt>
                <dd className="detail-value">
                  <bdi dir="ltr">{amount(q.feeDuffs)}</bdi>
                </dd>
              </div>
              {/* What the grant binds (its maxDuffs): the figure a confirmation repeats. */}
              <div className="detail-row topup-total review-summary-total">
                <dt className="detail-label">{TOPUP_COPY.confirm.total}</dt>
                <dd className="detail-value">
                  <bdi dir="ltr">{amount(q.totalDuffs)}</bdi>
                </dd>
              </div>
            </dl>
          </div>
          {costs && (
            <p className="sheet-text topup-adds" data-testid="topup-adds">
              {TOPUP_COPY.confirm.adds(amount(Number(BigInt(q.credits) / BigInt(costs.creditsPerDuff))))} <span className="topup-adds-estimate">{estimateText(q.credits, costs)}</span>
            </p>
          )}
        </>
      )}
      <div className="sheet-actions">
        <DashButton variant="tintedGray" size="large" data-testid="topup-back" disabled={flow.running} onClick={() => inline ? inline.close(false) : flow.back()}>
          {inline ? TOPUP_COPY.amount.cancel : TOPUP_COPY.confirm.back}
        </DashButton>
        {inline && quote.isError ? (
          <DashButton variant="filledBlue" size="large" data-testid={needsDash ? "topup-receive" : "topup-requote"} onClick={needsDash ? inline.receive : () => void quote.refetch()}>
            {needsDash ? t("dashpay.topUp.shortfall.receive") : t("dashpay.topUp.shortfall.refresh")}
          </DashButton>
        ) : (
          <DashButton variant="filledBlue" size="large" data-testid="topup-pay" arm disabled={!q || flow.running} onClick={() => q && void flow.pay(q.grant)}>
            {TOPUP_COPY.confirm.pay}
          </DashButton>
        )}
      </div>
    </>
  );
}

/** T2 from Platform: the quote, the D-C3 confirm copy, Confirm & pay under the quote's grant. */
function PlatformConfirmStep({ flow, walletId, name, amount, discreet }: { flow: TopUpFlow; walletId: string; name: string; amount: (duffs: number) => string; discreet: boolean }) {
  const t = useT();
  const b = useBackend();
  const activity = usePlatformActivity(walletId);
  // After a move out of Shielded: Platform holds nothing to quote until the move is done.
  const moveRow = flow.move === null ? undefined : activity.data?.find((a) => a.id === flow.move)?.state;
  const moving = flow.shieldedPhase === "platformTopUp" && flow.moveState === "pending";
  useEffect(() => {
    if (moveRow) flow.moveRead(moveRow);
  }, [flow, moveRow]);
  const asked = platformAmount(flow.duffs);
  const quote = useQuery<TopUpFromPlatformQuote>({
    queryKey: ["dashpay", "topUpFromPlatformQuote", walletId, flow.identity, asked],
    queryFn: () => b.creditsTopUpFromPlatformQuote(walletId, flow.identity!, asked),
    enabled: flow.identity !== null && !moving,
    retry: false,
    staleTime: 0,
    gcTime: 0,
  });
  // Only a current answer pays: never one cached from before, one being read again, or one a
  // later read refused.
  const q = quote.isSuccess && !quote.isFetching ? quote.data : undefined;
  const credits = (c: string) => amount(creditsToDuffs(c));
  // The grant binds the claims and the fee bound (`debitCredits`): the Total says it "up to", rounded up to
  // the duff, the amount rounds down, and the fee is their difference, so the rows add up.
  const d = q ? reviewDuffs(BigInt(q.debitCredits), [BigInt(q.debitCredits) - BigInt(q.credits)], BigInt(q.credits)) : null;
  const duffs = (v: bigint) => amount(Number(v));
  return (
    <>
      {moving ? (
        <div role="status" className="topup-running" data-testid="topup-moving">
          <p className="topup-title">
            {FROM_SHIELDED_COPY.running.title}
            <span className="spinner" aria-hidden="true" />
          </p>
          <p className="sheet-text">{FROM_SHIELDED_COPY.running.text}</p>
        </div>
      ) : quote.isError ? (
        <p className="form-problem" role="alert" data-testid="topup-quote-error">
          {platformHoldText(quote.error, false) ?? fromPlatformErrorText(quote.error, amount, discreet)}
        </p>
      ) : !q ? (
        <p className="sheet-text" role="status">
          {TOPUP_COPY.confirm.quoting}
        </p>
      ) : (
        <>
          <p className="sheet-text topup-platform-message" data-testid="topup-platform-message">
            {FROM_PLATFORM_COPY.confirm(name, credits(q.credits), duffs(d!.taken), duffs(d!.feesTotal), q.inputs[0]?.address ?? "")}
          </p>
          <div className="review-summary">
            <dl className="detail-list card-l1 review-summary-rows topup-quote" data-testid="topup-quote" {...summaryMark(t("components.pinStep.action.topUp", { amount: credits(q.credits) }), t("components.pinStep.tail.topUp", { who: name }))}>
              <div className="detail-row">
                <dt className="detail-label">{TOPUP_COPY.confirm.amount}</dt>
                <dd className="detail-value">
                  <bdi dir="ltr">{credits(q.credits)}</bdi>
                </dd>
              </div>
              <div className="detail-row">
                <dt className="detail-label">{t("transfer.review.platformFeeAtMost")}</dt>
                <dd className="detail-value" data-testid="topup-quote-fee">
                  <bdi dir="ltr">{duffs(d!.feesTotal)}</bdi>
                </dd>
              </div>
              {/* What the grant binds: the PIN step repeats it. */}
              <div className="detail-row topup-total review-summary-total">
                <dt className="detail-label">{t("transfer.review.rows.totalAtMost")}</dt>
                <dd className="detail-value" data-testid="topup-quote-total">
                  <bdi dir="ltr">{duffs(d!.taken)}</bdi>
                </dd>
              </div>
            </dl>
          </div>
        </>
      )}
      <div className="sheet-actions">
        <DashButton variant="tintedGray" size="large" data-testid="topup-back" disabled={flow.running} onClick={() => flow.back()}>
          {TOPUP_COPY.confirm.back}
        </DashButton>
        <DashButton variant="filledBlue" size="large" data-testid="topup-pay" arm disabled={!q || flow.running} onClick={() => q && void flow.payFromPlatform(q)}>
          {TOPUP_COPY.confirm.pay}
        </DashButton>
      </div>
    </>
  );
}

/** Shielded top-up step 1: quote the unshield to Platform, show the quote, Confirm & pay. */
export function ShieldedConfirmStep({ flow, walletId, name, amount, balanceAmount }: { flow: TopUpFlow; walletId: string; name: string; amount: (duffs: number) => string; balanceAmount: (duffs: number) => string }) {
  const t = useT();
  const b = useBackend();
  const status = useShieldedStatus(walletId).data;
  const balance = status?.active && status.ready ? BigInt(status.balance) : undefined;
  const quote = useQuery<ShieldedSpendQuote>({
    queryKey: ["dashpay", "unshieldToPlatformQuote", walletId, flow.duffs],
    queryFn: async () => b.unshieldToPlatformQuote(walletId, unshieldCreditsFor(flow.duffs!, await b.creditsCostTable(walletId)), null),
    enabled: flow.duffs !== null,
    retry: false,
    staleTime: 0,
    gcTime: 0,
  });
  const q = quote.isSuccess && !quote.isFetching ? quote.data : undefined;
  const creditsAmount = (c: string) => amount(creditsToDuffs(c));
  // The rows add up as shown: the Total rounds up to the duff (never below what the grant binds, nor above the
  // Shielded balance it is taken from), the amount rounds down, and the fee is their difference.
  const totalDuffs = q ? Number(takenDuffs(BigInt(q.totalCredits), balance)) : 0;
  const feeDuffs = q ? totalDuffs - creditsToDuffs(q.credits) : 0;
  return (
    <>
      {quote.isError ? (
        <p className="form-problem" role="alert" data-testid="topup-quote-error">
          {shieldedErrorText(quote.error, (c) => balanceAmount(creditsToDuffs(c)), balanceAmount, "toPlatform")}
        </p>
      ) : !q ? (
        <p className="sheet-text" role="status">
          {TOPUP_COPY.confirm.quoting}
        </p>
      ) : (
        <>
          <p className="sheet-text topup-platform-message" data-testid="topup-shielded-message">
            {FROM_SHIELDED_COPY.confirm(amount(flow.duffs ?? 0), name, amount(feeDuffs))}
          </p>
          <div className="review-summary">
            <dl className="detail-list card-l1 review-summary-rows topup-quote" data-testid="topup-quote" {...summaryMark(t("components.pinStep.action.topUp", { amount: creditsAmount(q.credits) }), t("components.pinStep.tail.topUp", { who: name }))}>
              <div className="detail-row">
                <dt className="detail-label">{FROM_SHIELDED_COPY.amount}</dt>
                <dd className="detail-value">
                  <bdi dir="ltr">{creditsAmount(q.credits)}</bdi>
                </dd>
              </div>
              <div className="detail-row">
                <dt className="detail-label">{FROM_SHIELDED_COPY.fee}</dt>
                <dd className="detail-value">
                  <bdi dir="ltr">{amount(feeDuffs)}</bdi>
                </dd>
              </div>
              {/* What the grant binds (its maxCredits), rounded up to the duff: never below it. */}
              <div className="detail-row topup-total review-summary-total">
                <dt className="detail-label">{FROM_SHIELDED_COPY.total}</dt>
                <dd className="detail-value">
                  <bdi dir="ltr">{amount(totalDuffs)}</bdi>
                </dd>
              </div>
            </dl>
          </div>
        </>
      )}
      <div className="sheet-actions">
        <DashButton variant="tintedGray" size="large" data-testid="topup-back" disabled={flow.running} onClick={() => flow.back()}>
          {TOPUP_COPY.confirm.back}
        </DashButton>
        <DashButton variant="filledBlue" size="large" data-testid="topup-pay" arm busy={flow.checking} disabled={!q || flow.running} onClick={() => q && void flow.payFromShielded(q)}>
          {TOPUP_COPY.confirm.pay}
        </DashButton>
      </div>
    </>
  );
}

type InlineTopUp = { close: (applied: boolean) => void; receive: () => void };

export function TopUpSheet({ flow, walletId, network, costs, name, inline }: { flow: TopUpFlow; walletId: string; network: NetworkInfo; costs: CostTable | undefined; name: string; inline?: InlineTopUp }) {
  const t = useT();
  useModel(flow);
  const shown = useDisplay(network);
  const discreet = useUi((s) => s.discreet);
  const amount = (duffs: number) => `${shown.exact(duffs)} ${shown.name}`;
  const activity = usePlatformActivity(walletId);
  const moveToCore = useMoveToCore(flow, walletId);
  const first = flow.outcome;
  const resumed = flow.rowResult;
  const outcome = inline && first && resumed?.txid === first.txid ? resumed.outcome ?? first : first;
  const applied = outcome?.state.kind === "applied" || outcome?.state.kind === "alreadyApplied";
  const finishable = !!inline && (outcome?.state.kind === "proofWaiting" || outcome?.state.kind === "notApplied");
  const pending = usePendingTopUps(walletId, finishable);
  const row = finishable && pending.isSuccess ? pending.data.find((r) => r.txid === outcome?.txid) : undefined;
  const close = (completed = false) => inline ? inline.close(completed) : flow.close();
  const outcomeId = useId();
  if (!flow.open) return <GrantSheet grants={flow.grants} />;
  const { step } = flow;
  const balance = (credits: string) => creditBalance(credits, costs, discreet, amount, shown.masked());
  const balanceAmount = (duffs: number) => (discreet ? shown.masked() : amount(duffs));
  // A top-up from Platform answered `pending` may since have failed by height: Activity says.
  const fromPlatform = step === "done" && flow.platformOutcome ? platformOutcomeText(liveOutcome(flow.platformOutcome, activity.data), balance, amount) : null;
  const done = fromPlatform ?? (step === "done" && outcome ? outcomeText(outcome, balance, amount) : null);
  // Done is the only action once nothing still loading can add Finish or Move to Dash wallet beside it.
  const soleDone = !row && !fromPlatform?.move && !(finishable && pending.isPending) && !(flow.platformOutcome && activity.data === undefined);
  const errorText = flow.source === "platform" || flow.shieldedPhase === "platformTopUp" ? fromPlatformErrorText : flow.source === "shielded" ? (e: unknown) => shieldedErrorText(e, (c) => balanceAmount(creditsToDuffs(c)), balanceAmount, "toPlatform") : topUpErrorText;
  const shieldedUnshield = flow.source === "shielded" && flow.shieldedPhase !== "platformTopUp";
  const shieldedPlatform = flow.source === "shielded" && flow.shieldedPhase === "platformTopUp";
  return (
    <>
      <Sheet
        title={TOPUP_COPY.title}
        width="small"
        testId="topup-sheet"
        grants={flow.grants}
        closable={!inline || (!flow.running && flow.rowRunning === null)}
        focusKey={inline ? `${step}:${outcome?.state.kind ?? ""}` : undefined}
        onClose={() => close(applied)}
      >
        <div className="move-body" data-testid="topup-body" data-step={step} data-source={flow.source} data-phase={flow.shieldedPhase ?? undefined} data-outcome={flow.platformOutcome?.state ?? outcome?.state.kind}>
          {step === "amount" && <AmountStep flow={flow} walletId={walletId} costs={costs} network={network} amount={amount} discreet={discreet} />}
          {step === "confirm" && shieldedUnshield && <ShieldedConfirmStep flow={flow} walletId={walletId} name={name} amount={amount} balanceAmount={balanceAmount} />}
          {step === "confirm" && (flow.source === "platform" || shieldedPlatform) && <PlatformConfirmStep flow={flow} walletId={walletId} name={name} amount={amount} discreet={discreet} />}
          {step === "confirm" && flow.source === "core" && <ConfirmStep shown={shown} flow={flow} walletId={walletId} costs={costs} amount={amount} discreet={discreet} inline={inline} />}
          {step === "running" && (
            <div role="status" className="topup-running">
              <p className="topup-title">
                {shieldedUnshield ? FROM_SHIELDED_COPY.running.title : TOPUP_COPY.running.title}
                <span className="spinner" aria-hidden="true" />
              </p>
              <p className="sheet-text">{inline ? t("dashpay.topUp.shortfall.running") : shieldedUnshield ? FROM_SHIELDED_COPY.running.text : TOPUP_COPY.running.text}</p>
            </div>
          )}
          {done && (
            <div role="status" className="topup-outcome">
              <p className="topup-title" id={`${outcomeId}-title`} data-testid="topup-outcome-title">
                {done.title}
              </p>
              <p className="sheet-text" id={`${outcomeId}-text`} data-testid="topup-outcome-text">
                {done.text}
              </p>
              {inline && resumed?.error != null && <p className="form-problem" role="alert">{errorText(resumed.error, amount, discreet, shown)}</p>}
              <div className="sheet-actions">
                {fromPlatform?.move && (
                  <DashButton
                    variant="tintedBlue"
                    size="large"
                    data-testid="topup-move-to-core"
                    onClick={moveToCore}
                  >
                    {FROM_PLATFORM_COPY.held.action}
                  </DashButton>
                )}
                {row && (
                  <DashButton variant="filledBlue" size="large" data-testid="topup-finish" arm disabled={flow.rowRunning !== null} onClick={() => void flow.finish(row, { head: t("components.pinStep.finish", { amount: amount(row.duffs) }), tail: "" })}>
                    {t("dashpay.topUp.shortfall.finish")}
                  </DashButton>
                )}
                <DashButton variant={row ? "tintedGray" : "filledBlue"} size="large" data-testid="topup-done" data-result-action={soleDone ? "" : undefined} aria-describedby={`${outcomeId}-title ${outcomeId}-text`} disabled={flow.rowRunning !== null} onClick={() => close(applied)}>
                  {inline && applied ? t("dashpay.topUp.shortfall.continue") : TOPUP_COPY.done}
                </DashButton>
              </div>
            </div>
          )}
          {step === "refused" && (
            <>
              <p className="form-problem" role="alert" data-testid="topup-refusal">
                {errorText(flow.error, amount, discreet, shown)}
              </p>
              <div className="sheet-actions">
                {inline && hasCode(flow.error, "credits.funding_insufficient") ? (
                  <DashButton variant="tintedBlue" size="large" data-testid="topup-receive" onClick={inline.receive}>
                    {t("dashpay.topUp.shortfall.receive")}
                  </DashButton>
                ) : amountCanChange(flow.error) && (
                  <DashButton variant="tintedGray" size="large" data-testid="topup-refused-back" onClick={() => inline ? flow.next(flow.duffs) : flow.back()}>
                    {inline ? t("dashpay.topUp.shortfall.refresh") : TOPUP_COPY.confirm.back}
                  </DashButton>
                )}
                {routesToRepair(flow.error) && (
                  <DashButton
                    variant="tintedBlue"
                    size="large"
                    data-testid="topup-repair"
                    onClick={() => {
                      close();
                      navigate("tools", { toolsTab: "repair" });
                    }}
                  >
                    {TOPUP_COPY.repair}
                  </DashButton>
                )}
                <DashButton variant="filledBlue" size="large" data-testid="topup-close" onClick={() => close()}>
                  {TOPUP_COPY.close}
                </DashButton>
              </div>
            </>
          )}
        </div>
      </Sheet>
      <GrantSheet grants={flow.grants} />
    </>
  );
}

export function IdentityTopUp({ walletId, identity, network, shortfall, onClose, onReceive }: {
  walletId: string;
  identity: string;
  network: NetworkInfo;
  shortfall: bigint;
  onClose: (applied: boolean) => void;
  onReceive?: () => void;
}) {
  const t = useT();
  const costs = useCostTable(walletId);
  if (!costs.data) {
    return (
      <Sheet title={TOPUP_COPY.title} width="small" testId="topup-sheet" onClose={() => onClose(false)}>
        {costs.isError ? (
          <>
            <p className="form-problem" role="alert">{t("dashpay.topUp.shortfall.costUnavailable")}</p>
            <DashButton variant="filledBlue" onClick={() => void costs.refetch()}>{t("dashpay.topUp.shortfall.refresh")}</DashButton>
          </>
        ) : <p className="sheet-text" role="status">{TOPUP_COPY.confirm.quoting}</p>}
      </Sheet>
    );
  }
  return <FundShortfall key={`${walletId}:${identity}`} walletId={walletId} identity={identity} network={network} duffs={topUpDuffs(shortfall, costs.data)} costs={costs.data} onClose={onClose} onReceive={onReceive} />;
}

function FundShortfall({ walletId, identity, network, duffs, costs, onClose, onReceive }: {
  walletId: string;
  identity: string;
  network: NetworkInfo;
  duffs: number;
  costs: CostTable;
  onClose: (applied: boolean) => void;
  onReceive?: () => void;
}) {
  const b = useBackend();
  const [flow] = useState(() => {
    const flow = new TopUpFlow(b, walletId);
    flow.begin(identity);
    flow.next(duffs);
    return flow;
  });
  useEffect(() => () => flow.grants.cancel(), [flow]);
  const receive = () => {
    onReceive?.();
    navigate("receive");
    onClose(false);
  };
  return <TopUpSheet flow={flow} walletId={walletId} network={network} costs={costs} name="" inline={{ close: onClose, receive }} />;
}
