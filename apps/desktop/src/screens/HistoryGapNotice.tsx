import { useEffect, useId } from "react";
import { useCompact } from "../app/layout";
import { LeavingNotices, NoticeRow, offerWaits } from "./HomeNotice";
import { focusHomeOnceGone } from "./ProtocolAdvisoryBanner";
import { useQueryClient } from "@tanstack/react-query";
import { keys, useBackend, useHistoryGap, useSyncStatus, useWallets } from "../api/queries";
import { DashButton } from "../components/basics";
import { markRemoved } from "../components/leavingRows";
import { Sheet } from "../components/sheet";
import { useT } from "../i18n";
import { useModel } from "../onboarding/model";
import { historyGapModel, HistoryGapText, STUCK_SHEET, STUCK_SYNC, type HistoryGapModel } from "../tools/historyGap";
import { RepairText } from "../tools/repair";

/** The notice the user put away (Not now): it collapses out of Home's notices. */
const REMOVED = "home-history-gap";

interface Shown {
  /** Whom it is about, and what "Not now" hides it for. */
  ids: readonly string[];
  testId: "sync-stuck" | "history-gap";
  title: string;
  /** A phone's one line; the sheet it opens says the rest. */
  short: string;
  text: string;
  action: string | null;
}

/** A sync that is through takes the failure of its reset away. */
export function useSyncedEnds(model: HistoryGapModel, synced: boolean) {
  const failed = model.state.kind === "failed";
  useEffect(() => {
    if (synced && failed) model.synced();
  }, [model, synced, failed]);
}

/** Repair's question; Reset does what Repair's does. */
export function ResetConfirm({ model, testId }: { model: HistoryGapModel; testId: string }) {
  const tr = useT();
  const client = useQueryClient();
  return (
    <Sheet title={RepairText.resetChainData} width="small" testId={`${testId}-confirm`} onClose={() => model.dismiss()}>
      <p className="sheet-text">{RepairText.resetChainDataQuestion}</p>
      <div className="sheet-actions">
        <DashButton variant="tintedGray" size="large" data-testid={`${testId}-confirm-cancel`} onClick={() => model.dismiss()}>
          {tr("common.cancel")}
        </DashButton>
        <DashButton
          variant="filledBlue"
          size="large"
          data-testid={`${testId}-confirm-ok`}
          onClick={() =>
            void model.confirm().then((done) => {
              // The shell reads it again once sync has started; the old gap is gone now.
              if (done) client.setQueryData(keys.historyGap, null);
            })
          }
        >
          {RepairText.resetAction}
        </DashButton>
      </div>
    </Sheet>
  );
}

/** Offers Repair's reset, for one reason at a time: a stuck sync, or the open wallets whose history
 * starts before the stored block data. The reset helps both. */
export function HistoryGapNotice() {
  const tr = useT();
  const b = useBackend();
  const wallets = useWallets();
  const gap = useHistoryGap();
  const sync = useSyncStatus().data;
  const stuck = sync?.stuck ?? false;
  const model = useModel(historyGapModel(b));
  useSyncedEnds(model, sync?.caughtUp ?? false);
  const titleId = useId();
  // The sync progress sheet asks and answers in its own place.
  const inSheet = model.asks(STUCK_SHEET);
  const { state } = model;
  const compact = useCompact();
  const shown = ((): Shown | null => {
    if (model.asks(STUCK_SYNC) || (stuck && !model.hides(STUCK_SYNC))) {
      const title = tr("home.syncStuck.title");
      return { ids: STUCK_SYNC, testId: "sync-stuck", title, short: title, text: tr("home.syncStuck.text"), action: null };
    }
    const g = gap.data;
    if (!g || g.walletIds.length === 0 || model.hides(g.walletIds)) return null;
    return { ids: g.walletIds, testId: "history-gap", title: HistoryGapText.title, short: HistoryGapText.short, text: HistoryGapText.body(g, wallets.data ?? []), action: HistoryGapText.action };
  })();
  if (!shown && !compact) return null;
  const working = state.kind === "working";
  const failed = state.kind === "failed" && !inSheet ? state.text : null;
  const confirm = state.kind === "confirming" && !inSheet && shown && <ResetConfirm model={model} testId={shown.testId} />;
  // A phone: one row; what is wrong and the reset are in the sheet it opens, × is Not now.
  if (compact)
    return (
      <>
        <LeavingNotices list={REMOVED} rows={shown ? [shown] : []} keyOf={(s) => s.ids.join(",")} when={() => !shown && !offerWaits()}>
          {(s, leave) => (
            <NoticeRow
              leave={leave}
              testId={`${s.testId}-notice`}
              icon="warning"
              tone="reward"
              title={s.short}
              details={{
                title: s.title,
                testId: `${s.testId}-sheet`,
                body: (close) => (
                  <>
                    <p className="sheet-text" data-testid={`${s.testId}-text`}>
                      {s.text}
                    </p>
                    {s.action !== null && (
                      <p className="sheet-text" data-testid={`${s.testId}-action`}>
                        {s.action}
                      </p>
                    )}
                    <div className="sheet-actions">
                      <DashButton
                        variant="filledBlue"
                        size="large"
                        data-testid={`${s.testId}-reset`}
                        disabled={working}
                        onClick={() => {
                          close();
                          model.ask(s.ids);
                        }}
                      >
                        {HistoryGapText.reset}
                      </DashButton>
                    </div>
                  </>
                ),
              }}
              onDismiss={(e) => {
                markRemoved(REMOVED, s.ids.join(","));
                model.notNow(s.ids);
                focusHomeOnceGone(e.currentTarget);
              }}
              dismissTestId={`${s.testId}-not-now`}
              dismissLabel={HistoryGapText.notNow}
              dismissDisabled={working}
              problem={failed}
              problemTestId={`${s.testId}-error`}
            />
          )}
        </LeavingNotices>
        {confirm}
      </>
    );
  if (!shown) return null;
  return (
    <section className="protocol-advisory-banner history-gap-notice card-l1" data-testid={`${shown.testId}-notice`} aria-labelledby={titleId}>
      <svg className="protocol-advisory-icon" viewBox="0 0 20 20" aria-hidden="true">
        <circle cx="10" cy="10" r="7.5" />
        <path d="M10 6v5M10 13.5v.5" />
      </svg>
      <div className="protocol-advisory-body" role="status">
        <h2 className="history-gap-title" id={titleId}>{shown.title}</h2>
        <p className="protocol-advisory-text" data-testid={`${shown.testId}-text`}>
          {shown.text}
        </p>
        {shown.action !== null && (
          <p className="protocol-advisory-text" data-testid={`${shown.testId}-action`}>
            {shown.action}
          </p>
        )}
        {failed !== null && (
          <p className="field-error" role="alert" data-testid={`${shown.testId}-error`}>
            {failed}
          </p>
        )}
        <div className="history-gap-actions">
          <DashButton variant="tintedBlue" size="small" data-testid={`${shown.testId}-reset`} disabled={working} onClick={() => model.ask(shown.ids)}>
            {HistoryGapText.reset}
          </DashButton>
          <DashButton variant="tintedGray" size="small" data-testid={`${shown.testId}-not-now`} disabled={working} onClick={() => model.notNow(shown.ids)}>
            {HistoryGapText.notNow}
          </DashButton>
        </div>
      </div>
      {confirm}
    </section>
  );
}
