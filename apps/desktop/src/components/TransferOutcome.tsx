import { useId, useState, type ReactNode } from "react";
import type { NetworkKind } from "../api/generated/types";
import { useBackend } from "../api/queries";
import { useCompact } from "../app/layout";
import { explorerUrl } from "../format/explorer";
import { useT } from "../i18n";
import type { CheckEnd } from "../transfer/progress";
import { DashButton } from "./basics";
import { CopyValue } from "./detail";
import { DetailsSheet } from "./DetailsSheet";
import { usePhoneAmount } from "./phoneAmount";
import { useLongWait } from "./useLongWait";
import { DetailsPanel, FeeParts, type FeeLineData } from "./ReviewSummary";

/** The check before signing usually takes a moment: only one that takes longer offers Cancel. */
const CANCEL_AFTER_MS = 2_000;

/** On a review that came back because the last check before signing got no answer in time. */
export function CheckLate({ notice, prefix }: { notice: CheckEnd; prefix: string }) {
  const t = useT();
  if (notice !== "late") return null;
  return (
    <p className="form-problem" role="alert" data-testid={`${prefix}-check-late`}>
      {t("transfer.checkLate")}
    </p>
  );
}

export function TransferOutcome({
  title, text, balance, refreshing, success = false, details, identifiers = [],
  kind, prefix, onDone, onCancel, cancelTooLate = false, focusDone = true, doneId, progressTextId, currentStep, fees,
}: {
  title: ReactNode;
  text?: ReactNode;
  balance?: string;
  /** The balance refreshes in the background; a string says what was moved meanwhile. */
  refreshing?: boolean | string;
  success?: boolean;
  details?: ReactNode;
  identifiers?: readonly { value: string; transaction?: boolean }[];
  kind: NetworkKind;
  prefix: string;
  focusDone?: boolean;
  doneId?: string;
  progressTextId?: string;
  currentStep?: string;
  /** The fees, under Details: the line the confirmation showed, or what was paid. */
  fees?: { line: FeeLineData; duffs: (duffs: number) => string } | null;
  onDone?: () => void;
  /** Stops what runs, while nothing of it is signed: offered once that takes a while, in Done's place. */
  onCancel?: () => void;
  /** Cancel was pressed and nothing stops it any more: said in Cancel's place. */
  cancelTooLate?: boolean;
}) {
  const t = useT();
  const id = useId();
  const backend = useBackend();
  const [explorerFailed, setExplorerFailed] = useState<string | null>(null);
  // The result is its mark, its words and Done: the fees join the rest under Details, which a phone opens
  // as its own sheet.
  const phone = useCompact();
  const paid = success && fees ? fees : null;
  const trimmed = usePhoneAmount();
  const offersCancel = useLongWait(onCancel !== undefined, CANCEL_AFTER_MS);

  return (
    <section className="transfer-outcome" data-result-success={success || undefined}>
      <div className="transfer-outcome-hero" role="status">
        <div className="transfer-outcome-mark" data-success={success} aria-hidden="true">
          {success ? <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.5"><path d="m5 12 4 4 10-9" /></svg> : <span className="spinner" />}
        </div>
        <p className="transfer-outcome-title" id={`${id}-title`} data-testid={success ? `${prefix}-outcome-title` : undefined}>{title}</p>
        <div className="transfer-outcome-secondary" id={`${id}-text`}>
          {currentStep && <p>{currentStep}</p>}
          {text && <p data-testid={success ? `${prefix}-outcome-text` : progressTextId}>{text}</p>}
        </div>
      </div>
      {/* While it runs: the ring, its title and the step it is on; the engine's steps wait under Details. */}
      {details || balance || refreshing || identifiers.length > 0 || paid ? (
        <Disclosure phone={phone} testId={`${prefix}-details`} label={t("transfer.outcome.details")}>
          <div className="transfer-outcome-details">
            {paid && <FeeParts line={paid.line} duffs={trimmed ? (d) => trimmed(d).whole : paid.duffs} testId={`${prefix}-outcome-fee-line`} />}
            <div role="status">
              {balance && <p>{t.rich("transfer.outcome.balance", { balance: <bdi dir="ltr">{balance}</bdi> })}</p>}
              {refreshing && <p data-testid={`${prefix}-refreshing`}>{typeof refreshing === "string" ? refreshing : t("transfer.outcome.refreshing")}</p>}
            </div>
            {details}
            {identifiers.map(({ value, transaction }, i) => {
              const explorerTestId = identifiers.length === 1 ? "transfer-outcome-explorer" : `transfer-outcome-explorer-${i}`;
              return (
              <div className="transfer-outcome-id" key={value}>
                <span className="detail-label">{t(transaction ? "transfer.outcome.txid" : "transfer.outcome.reference")}</span>
                <CopyValue value={value} action={t(transaction ? "transfer.outcome.copyTxid" : "transfer.outcome.copyReference")} truncate mono />
                {transaction && explorerUrl(kind, value) && (
                  <DashButton variant="plainBlue" size="small" data-testid={explorerTestId} onClick={() => {
                    setExplorerFailed(null);
                    void backend.openTxInExplorer(value).catch(() => setExplorerFailed(value));
                  }}>{t("transfer.outcome.explorer")}</DashButton>
                )}
                {explorerFailed === value && <p className="form-problem" role="alert">{t("transfer.outcome.explorerFailed")}</p>}
              </div>
              );
            })}
          </div>
        </Disclosure>
      ) : null}
      <div className="sheet-actions sheet-actions-fit transfer-outcome-actions" aria-hidden={(!onDone && !offersCancel && !cancelTooLate) || undefined}>
        {cancelTooLate && !onDone && <p className="field-hint" role="status" data-testid={`${prefix}-cancel-late`}>{t("transfer.cancelTooLate")}</p>}
        {offersCancel && !onDone && (
          <DashButton variant="tintedGray" size="medium" data-testid={`${prefix}-check-cancel`} onClick={onCancel}>{t("common.cancel")}</DashButton>
        )}
        {onDone && (
          <>
            <DashButton variant="filledBlue" size="medium" data-testid={doneId ?? `${prefix}-done`} data-result-action={focusDone ? "" : undefined} aria-describedby={`${id}-title ${id}-text`} onClick={onDone}>{t("transfer.outcome.done")}</DashButton>
          </>
        )}
      </div>
    </section>
  );
}

/** A result's Details: a phone's row opening its own sheet, a window's panel over the rows above it. */
function Disclosure({ phone, testId, label, children }: { phone: boolean; testId: string; label: string; children: ReactNode }) {
  return phone ? (
    <DetailsSheet label={label} testId={testId} className="card-l1 transfer-outcome-details-row">
      {children}
    </DetailsSheet>
  ) : (
    <DetailsPanel testId={testId} summary={label}>
      {children}
    </DetailsPanel>
  );
}
