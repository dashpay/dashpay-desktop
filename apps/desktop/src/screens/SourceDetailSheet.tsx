// The details of a Shielded or Platform-address row in Activity. Such a row has no Core transaction,
// so the sheet shows its own activity record, from the reads Activity already holds.

import { summaryMark } from "../components/stepSummary";
import { useId } from "react";
import type { NetworkInfo, PlatformActivity } from "../api/generated/types";
import { hasCode } from "../api/backend";
import { errorMessage } from "../api/errorText";
import { tipName } from "../dashpay/tips";
import { creditsToDuffs } from "../api/pending";
import { useBackend, usePlatformActivity, usePlatformAddresses, useShieldedHistory, useShieldedStatus } from "../api/queries";
import { ui, useUi } from "../app/ui";
import { AmountText, DashButton, Icon } from "../components/basics";
import { CopyValue, DetailRow } from "../components/detail";
import { LoadingState } from "../components/history";
import { Sheet } from "../components/sheet";
import { useDisplay } from "../format/display";
import { contactLine, detailBoundDate, detailDate, figureType, isProblem, rowDate, shownAmount, txIcon } from "../format/tx";
import { DETAIL_ICON } from "../components/txDetailIcon";
import { useModel } from "../onboarding/model";
import { cancelFor, cancelResult, cancelResultText, CANCEL_COPY, recipientOf, type CancelKind, type PlatformCancelFlow } from "../platform/cancel";
import { addressSendsOff } from "../platform/mainnetOff";
import { cancelOf, isHeldCancel, isHeldSend, MOVE_COPY, moveErrorText } from "../platform/move";
import { moveToDashWallet } from "./dashpay/DashPayCard";
import { GrantSheet } from "./tools/common";
import { activityRowTitle, findSourceRecord, heldActivities, isMayLandRow, isReplacedRow, isSettledUnknownRow, paidUserOf, rowFigure, rowSource, settledUnknownText, SourceRowText, type SourceRecord } from "../history/sourceRows";
import { useT } from "../i18n";

function Address({ value }: { value: string }) {
  const t = useT();
  return <CopyValue value={value} action={t("activity.sourceDetail.copyAddress")} mono truncate />;
}

/** "Move to Dash wallet": the way out of a held send or cancel, or of a held move or contact payment
 * the cancel refused (too small, or its re-send refused). */
function MoveButton({ onMove }: { onMove: () => void }) {
  const t = useT();
  return (
    <DashButton variant="filledBlue" size="large" data-testid="source-detail-move-to-core" onClick={onMove}>
      {t("activity.sourceDetail.moveToCore")}
    </DashButton>
  );
}

/** A cancel refusal that leaves "Move to Dash wallet" as the way out: the held item is too small to
 * cancel, or Platform's pre-check refused the cancel. */
const movesInstead = (e: unknown) => hasCode(e, "credits.send_out_of_range") || hasCode(e, "credits.preflight_refused") || hasCode(e, "credits.rules_unsupported");

/** The cancel of a held move or contact payment, in place of the details' actions: its confirmation,
 * progress and outcome. The outcome follows Activity's row of the cancel. `onMove`: Move to Dash wallet,
 * offered where the cancel is refused. */
export function CancelPanel({ flow, record, kind, ended, activity, network, onMove }: { flow: PlatformCancelFlow; /** Platform pays the address a cancel goes to no more. */ ended: boolean; record: PlatformActivity; kind: CancelKind; activity: readonly PlatformActivity[] | null | undefined; network: NetworkInfo; onMove: () => void }) {
  useModel(flow);
  const t = useT();
  const outcomeId = useId();
  const display = useDisplay(network);
  const discreet = useUi((s) => s.discreet);
  // Active cancellation confirmation always shows the real quoted amount and fee before authorization.
  const credits = (c: string) => display.withUnit(creditsToDuffs(c));
  const recipient = recipientOf(record);
  const whom = contactLine(record.contact) ?? record.to;
  const { step, quote } = flow;
  const refusal = (e: unknown) => {
    if (hasCode(e, "platform.restored")) return CANCEL_COPY.restoreRefusal(kind);
    if (hasCode(e, "credits.send_out_of_range")) return CANCEL_COPY.tooSmall(kind, credits(record.credits), recipient);
    if (ended && hasCode(e, "credits.preflight_refused")) return CANCEL_COPY.closed;
    return moveErrorText(e, credits, activity, null, { balance: discreet ? display.masked() : undefined });
  };
  const move = () => {
    flow.close();
    onMove();
  };
  if (step === "running")
    return (
      <p className="sheet-text" role="status" data-testid="platform-cancel-running">
        {CANCEL_COPY.pending}
        <span className="spinner" aria-hidden="true" />
      </p>
    );
  if (step === "done" && flow.outcome) {
    const result = cancelResult(flow.outcome, activity, record.id);
    return (
      <div className="tx-actions" role="status" data-testid="platform-cancel-outcome" data-result={result}>
        <p className="sheet-text" id={`${outcomeId}-text`}>{cancelResultText(result, kind, recipient)}</p>
        <div className="sheet-actions">
          <DashButton variant="filledBlue" size="large" data-testid="platform-cancel-close" data-result-action aria-describedby={`${outcomeId}-text`} onClick={() => flow.close()}>
            {MOVE_COPY.close}
          </DashButton>
        </div>
      </div>
    );
  }
  if (step === "refused")
    return (
      <div className="tx-actions" data-testid="platform-cancel-refused">
        <p className="form-problem" role="alert">
          {refusal(flow.error)}
        </p>
        <div className="sheet-actions">
          <DashButton variant={movesInstead(flow.error) ? "tintedGray" : "filledBlue"} size="large" data-testid="platform-cancel-close" onClick={() => flow.close()}>
            {MOVE_COPY.close}
          </DashButton>
          {movesInstead(flow.error) && <MoveButton onMove={move} />}
        </div>
      </div>
    );
  return (
    <div className="tx-actions" data-testid="platform-cancel-confirm" {...summaryMark(t("components.pinStep.cancelTransfer", { amount: credits(record.credits) }), whom ? t("components.pinStep.tail.cancel", { who: whom }) : "")}>
      <p className="topup-title">{CANCEL_COPY.title(kind)}</p>
      {flow.quoteError ? (
        <p className="form-problem" role="alert" data-testid="platform-cancel-quote-error">
          {refusal(flow.quoteError)}
        </p>
      ) : !quote ? (
        <p className="sheet-text" role="status">
          {MOVE_COPY.quoting}
        </p>
      ) : (
        <p className="sheet-text" data-testid="platform-cancel-body">
          {CANCEL_COPY.body(kind, credits(record.credits), credits(quote.feeCredits), recipient)}
        </p>
      )}
      <div className="sheet-actions">
        <DashButton variant="tintedGray" size="large" data-testid="platform-cancel-dismiss" disabled={flow.running} onClick={() => flow.dismiss()}>
          {CANCEL_COPY.dismiss}
        </DashButton>
        {movesInstead(flow.quoteError) ? (
          <MoveButton onMove={move} />
        ) : (
          <DashButton variant="filledBlue" size="large" data-testid="platform-cancel-go" arm disabled={!quote || !!flow.quoteError || flow.running} onClick={() => void flow.confirm()}>
            {CANCEL_COPY.confirm(kind)}
          </DashButton>
        )}
      </div>
    </div>
  );
}

/** A held Platform item's way out: Move to Dash wallet beside a held send or cancel (Transfer plans it
 * from that item's inputs), Cancel beside a held move or contact payment. */
function HeldActions({ record, walletId, network }: { record: PlatformActivity; walletId: string; network: NetworkInfo }) {
  const backend = useBackend();
  const activity = usePlatformActivity(walletId).data;
  const addresses = usePlatformAddresses(walletId).data;
  const sendsOff = addressSendsOff(addresses);
  const flow = cancelFor(backend, walletId);
  useModel(flow);
  const kind = cancelOf(record, activity, sendsOff);
  const onMove = () => {
    ui.set({ detail: null });
    moveToDashWallet(backend, walletId);
  };
  if (flow.of === record.id && (kind || flow.step !== "confirm"))
    return <CancelPanel ended={addresses?.oldRecipientsRefused === true} flow={flow} record={record} kind={kind ?? (record.kind === "contactPayment" ? "payment" : "move")} activity={activity} network={network} onMove={onMove} />;
  if (isHeldSend(record) || isHeldCancel(record))
    return (
      <div className="sheet-actions">
        <MoveButton onMove={onMove} />
      </div>
    );
  if (!kind) return null;
  return (
    <div className="sheet-actions">
      <DashButton variant="tintedGray" size="large" data-testid="source-detail-cancel" disabled={flow.running} onClick={() => void flow.begin(record.id)}>
        {CANCEL_COPY.action(kind)}
      </DashButton>
    </div>
  );
}

function Body({ found, network, walletId }: { found: SourceRecord; network: NetworkInfo; walletId: string }) {
  const t = useT();
  const backend = useBackend();
  const display = useDisplay(network);
  const discreet = useUi((s) => s.discreet);
  const unit = display.name;
  const { row } = found;
  const replaced = isReplacedRow(row);
  const unknown = isSettledUnknownRow(row);
  const shown = shownAmount(row.amount, figureType(row));
  const date = rowDate(row);
  const whenText = date ? detailDate(date, backend.locale) : detailBoundDate(row, backend.locale);
  const status = unknown
    ? settledUnknownText(row).text
    : replaced
      ? SourceRowText.replaced
      : isMayLandRow(row)
        ? SourceRowText.mayLand
        : t(row.status.kind === "confirmed" ? "activity.sourceDetail.status.confirmed" : row.status.kind === "notAccepted" ? "activity.sourceDetail.status.notAccepted" : "activity.sourceDetail.status.pending");
  const problem = !replaced && !unknown && !isMayLandRow(row) && isProblem(row.status);
  // The row's icon, one per move (A-25); a replaced, unsettled or may-still-land row is not drawn as failed here.
  const iconKind = problem ? "error" : txIcon(figureType(row), { ...row.status, kind: "confirmed" }, row.amount, row.purpose);
  const fee = found.record.feeCredits;
  const hasFacts =
    fee !== null ||
    row.blockHeight !== null ||
    (found.source === "shielded" ? !!found.record.memo || !!found.record.counterparty : !!found.record.address || !!found.record.to);
  const refusal = found.source === "shielded" ? found.record.refusal : undefined;
  const paidUser = found.source === "shielded" ? paidUserOf(found.record) : undefined;
  const refusalText =
    refusal === "held"
      ? shown.duffs !== 0
        ? t("activity.sourceDetail.refusal.held", { amount: discreet ? display.masked() : display.briefWithUnit(Math.abs(shown.duffs)) })
        : t("activity.sourceDetail.refusal.heldNoAmount")
      : refusal === "released"
        ? t("activity.sourceDetail.refusal.released")
        : null;
  const pendingShieldedSpend =
    found.source === "shielded" &&
    !refusal &&
    !isMayLandRow(row) &&
    found.record.status === "pending" &&
    found.record.direction !== "in" &&
    found.record.kind !== "shield" &&
    found.record.kind !== "shieldFromCore";
  return (
    <>
      <div className="tx-detail-summary" data-testid="source-detail-summary" data-icon={iconKind}>
        <Icon id={DETAIL_ICON[iconKind]} size={50} />
        <div className="tx-detail-heading">
          <h3 className="tx-detail-title" title={activityRowTitle(row)} data-testid="source-detail-title">
            {activityRowTitle(row)}
          </h3>
        </div>
        {!replaced && !(unknown && row.amount === 0) && !row.amountUnknown && <AmountText className="tx-detail-amount" testId="source-detail-amount" text={discreet ? display.masked() : rowFigure(row, display.exact).text} unitName={unit} glyphFactor={0.8} />}
        <div className="tx-detail-status">
          {whenText && (
            <span className="tx-detail-date" data-testid="source-detail-when">
              {whenText}
            </span>
          )}
          <span className={problem ? "tx-detail-state is-problem" : "tx-detail-state"} data-testid="source-detail-status">
            {status}
          </span>
        </div>
        {refusalText && (
          <p className="tx-detail-note" data-testid="source-detail-refusal">
            {refusalText}
          </p>
        )}
        {pendingShieldedSpend && (
          <p className="tx-detail-note" data-testid="source-detail-pending-note">
            {t("activity.sourceDetail.pendingShieldedSpend")}
          </p>
        )}
        {row.amountUnknown && (
          <p className="tx-detail-note" data-testid="source-detail-amount-unknown">
            {t("activity.sourceDetail.amountUnknown")}
          </p>
        )}
      </div>
      {hasFacts && (
        <dl className="detail-list card-l1" data-testid="source-detail-facts">
          {found.source === "shielded" ? (
            <>
              {found.record.memo && (
                <DetailRow label={t("activity.sourceDetail.memo")} testId="source-detail-memo">
                  <bdi>{found.record.memo}</bdi>
                </DetailRow>
              )}
              {found.record.counterparty && (
                <DetailRow label={t(found.record.direction === "in" ? "activity.sourceDetail.from" : "activity.sourceDetail.to")} testId="source-detail-counterparty">
                  {/* A payment to a username names them, never the address. */}
                  {paidUser ? <bdi className="verbatim" dir="ltr">{tipName(paidUser)}</bdi> : <Address value={found.record.counterparty} />}
                </DetailRow>
              )}
            </>
          ) : (
            <>
              {found.record.address && (
                <DetailRow label={t("activity.sourceDetail.platformAddress")} testId="source-detail-address">
                  <Address value={found.record.address} />
                </DetailRow>
              )}
              {found.record.to && (
                <DetailRow label={t("activity.sourceDetail.to")} testId="source-detail-to">
                  <Address value={found.record.to} />
                </DetailRow>
              )}
            </>
          )}
          {fee !== null && (
            <DetailRow label={t(found.source === "platform" && found.record.estimated ? "activity.sourceDetail.feeEstimated" : "activity.sourceDetail.fee")} testId="source-detail-fee">
              <AmountText text={discreet ? display.masked() : display.exact(creditsToDuffs(fee))} unitName={unit} glyph={display.phone} />
            </DetailRow>
          )}
          {row.blockHeight !== null && (
            <DetailRow label={t("activity.sourceDetail.platformBlock")} testId="source-detail-block">
              {row.blockHeight.toLocaleString(backend.locale)}
            </DetailRow>
          )}
        </dl>
      )}
      {found.source === "platform" && <HeldActions record={found.record} walletId={walletId} network={network} />}
    </>
  );
}

export function SourceDetailSheet({ walletId, txid, network }: { walletId: string; txid: string; network: NetworkInfo }) {
  const t = useT();
  const platform = usePlatformActivity(walletId);
  const shielded = useShieldedHistory(walletId);
  const read = rowSource({ txid }) === "platform" ? platform : shielded;
  const status = useShieldedStatus(walletId);
  const found = findSourceRecord(txid, platform.data, shielded.data, heldActivities(status.isError ? undefined : status.data));
  const cancel = cancelFor(useBackend(), walletId);
  useModel(cancel);
  return (
    <>
    <Sheet title={t("activity.sourceDetail.title")} width="medium" testId="source-detail" grants={cancel.grants} focusKey={`${cancel.of ?? ""}:${cancel.step}`} onClose={() => ui.set({ detail: null })}>
      {found ? (
        <Body found={found} network={network} walletId={walletId} />
      ) : read.isError ? (
        <p role="alert">{errorMessage(read.error)}</p>
      ) : read.isPending ? (
        <LoadingState testId="source-detail-loading" text={t("activity.sourceDetail.loading")} />
      ) : (
        <p data-testid="source-detail-gone">{t("activity.sourceDetail.gone")}</p>
      )}
    </Sheet>
    <GrantSheet grants={cancel.grants} />
    </>
  );
}
