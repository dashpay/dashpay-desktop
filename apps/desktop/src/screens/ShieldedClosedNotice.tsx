import { useId, useState } from "react";
import { useBackend, useShieldedStatus } from "../api/queries";
import { useCompact } from "../app/layout";
import { DashButton } from "../components/basics";
import { Sheet } from "../components/sheet";
import { useT } from "../i18n";
import { useModel } from "../onboarding/model";
import { SHIELDED_CLOSED_TEXT, shieldedClosedReason, type ShieldedClosedReason } from "../shielded/flow";
import { NoticeRow } from "./HomeNotice";
import { FailedLink } from "./settings/About";
import { OpenFailureActions, useReport } from "./StoreRefusal";

/** Home's notice while the upgrade's move of the old Shielded records stopped: Shielded stays closed
 * this session; the rest of the wallet is open. Home says so in one line; its sheet says why, with
 * Restart only where a start may open it (another program held the data, or the move failed) and
 * Report a problem, with its warning, where the user needs support. Gone once Shielded opens. */
export function ShieldedClosedNotice({ walletId }: { walletId: string }) {
  const tr = useT();
  const compact = useCompact();
  const backend = useBackend();
  const [open, setOpen] = useState(false);
  const lineId = useId();
  // The notice's, not its sheet's: a Report that fails after the sheet closed still names its link when it opens again.
  const [actions] = useState(() => new OpenFailureActions(backend));
  useModel(actions);
  const reason = shieldedClosedReason(useShieldedStatus(walletId).error);
  if (reason === null) return null;
  const title = tr("transfer.shielded.closed.title");
  if (compact)
    return (
      <NoticeRow
        testId="shielded-closed-notice"
        icon="warning"
        tone="reward"
        title={title}
        titleTestId="shielded-closed-title"
        openTestId="shielded-closed-open"
        details={{ title, testId: "shielded-closed-sheet", body: () => <ClosedSheetBody reason={reason} actions={actions} /> }}
      />
    );
  // In use by another copy: closing it and restarting is the fix, and a window has the room to say so,
  // as it always has.
  if (reason === "in_use") return <InUseNotice actions={actions} />;
  return (
    <section className="protocol-advisory-banner card-l1" data-testid="shielded-closed-notice" data-reason={reason} aria-label={title}>
      <svg className="protocol-advisory-icon" viewBox="0 0 20 20" aria-hidden="true">
        <circle cx="10" cy="10" r="7.5" />
        <path d="M10 6v5M10 13.5v.5" />
      </svg>
      <div className="protocol-advisory-body" role="status">
        <p className="protocol-advisory-text" data-testid="shielded-closed-title" id={lineId}>
          {title}
        </p>
      </div>
      <div className="protocol-advisory-actions">
        <DashButton variant="tintedBlue" size="small" data-testid="shielded-closed-open" aria-haspopup="dialog" aria-describedby={lineId} onClick={() => setOpen(true)}>
          {tr("common.details")}
        </DashButton>
      </div>
      {open && (
        <Sheet title={title} width="small" testId="shielded-closed-sheet" onClose={() => setOpen(false)}>
          <ClosedSheetBody reason={reason} actions={actions} />
        </Sheet>
      )}
    </section>
  );
}

/** A window's notice while another copy holds Shielded: its title, the fix and Restart, drawn as before. */
function InUseNotice({ actions }: { actions: OpenFailureActions }) {
  const tr = useT();
  const titleId = useId();
  return (
    <section className="protocol-advisory-banner history-gap-notice card-l1" data-testid="shielded-closed-notice" data-reason="in_use" aria-labelledby={titleId}>
      <svg className="protocol-advisory-icon" viewBox="0 0 20 20" aria-hidden="true">
        <circle cx="10" cy="10" r="7.5" />
        <path d="M10 6v5M10 13.5v.5" />
      </svg>
      <div className="protocol-advisory-body" role="status">
        <h2 className="history-gap-title" id={titleId} data-testid="shielded-closed-title">
          {tr("transfer.shielded.closed.title")}
        </h2>
        <p className="protocol-advisory-text" data-testid="shielded-closed-text">
          {tr(SHIELDED_CLOSED_TEXT.in_use)}
        </p>
        {actions.problem && (
          <p className="field-error" role="alert" data-testid="shielded-closed-error">
            {actions.problem}
          </p>
        )}
        <div className="history-gap-actions">
          <DashButton variant="tintedBlue" size="small" data-testid="shielded-closed-restart" disabled={actions.running} onClick={() => void actions.restart()}>
            {tr("transfer.shielded.closed.restart")}
          </DashButton>
        </div>
      </div>
    </section>
  );
}

/** Why Shielded is closed and what may open it: Restart, Report a problem and the warning under it. */
function ClosedSheetBody({ reason, actions }: { reason: ShieldedClosedReason; actions: OpenFailureActions }) {
  const tr = useT();
  useModel(actions);
  const [run, sheet] = useReport(actions);
  const restart = reason === "in_use" || reason === "failed";
  const report = reason !== "in_use";
  return (
    <div data-reason={reason}>
      <p className="sheet-text" data-testid="shielded-closed-text">
        {tr(SHIELDED_CLOSED_TEXT[reason])}
      </p>
      {actions.problem && (
        <p className="field-error" role="alert" data-testid="shielded-closed-error">
          {actions.problem}
        </p>
      )}
      {actions.failedLink && (
        <p className="sheet-text" data-testid="shielded-closed-link">
          <FailedLink url={actions.failedLink} />
        </p>
      )}
      <div className="sheet-actions">
        {restart && (
          <DashButton variant="filledBlue" size="large" data-testid="shielded-closed-restart" disabled={actions.running} onClick={() => void actions.restart()}>
            {tr("transfer.shielded.closed.restart")}
          </DashButton>
        )}
        {report && (
          <DashButton variant={restart ? "tintedBlue" : "filledBlue"} size="large" data-testid="shielded-closed-report" disabled={actions.running} onClick={() => run("report", () => {})}>
            {tr("settings.about.links.issues")}
          </DashButton>
        )}
      </div>
      {report && (
        <p className="field-hint" data-testid="shielded-closed-issues-hint">
          {tr("settings.about.links.issuesHint")}
        </p>
      )}
      {sheet}
    </div>
  );
}
