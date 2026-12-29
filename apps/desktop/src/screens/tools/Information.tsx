// Tools ▸ Information (QT-143, QT-144, QT-040): dash-qt's Information tab over `nodeInfo`, read
// again on every sync status change (D4); the warning banner shows the most severe warning. The
// DashPay card is DP6-03's; a phone shows only its quorum warning.

import { useState } from "react";
import { useBackend, useSyncStatus } from "../../api/queries";
import { useLaunch } from "../../app/App";
import { device } from "../../app/device";
import { CopyValue, DetailRow } from "../../components/detail";
import { LoadingState } from "../../components/history";
import { useT } from "../../i18n";
import { useModel } from "../../onboarding/model";
import { informationSections, InformationModel } from "../../tools/information";
import { Outcome, ToolCard, useReloadOnSync } from "./common";
import { DashPayInfoCard } from "./DashPayInfo";
import { phaseText } from "../SyncSheet";

export function InformationTab() {
  const t = useT();
  const b = useBackend();
  const launch = useLaunch();
  const [model] = useState(() => new InformationModel(b));
  useModel(model);
  useReloadOnSync(() => void model.load());
  // A phone shows what the wallet knows, in its own words (as its catalog variants do): no row
  // that only says why it is empty.
  const { mobile } = device.info;
  if (model.error && !model.info) return <Outcome ok={false} text={model.error} testId="information-error" />;
  if (!model.info) return <LoadingState testId="information-loading" text={t("tools.information.loading")} />;
  return (
    <div className="tool-stack" data-testid="tools-information">
      {model.banner && (
        <p className="tool-banner" role="status" data-testid="information-banner">
          {model.banner}
        </p>
      )}
      {informationSections(launch, model.info)
        .map((section) => ({ ...section, rows: section.rows.filter((r) => (!r.path || device.info.capabilities.fileManager) && !(mobile && (r.missing || r.computerOnly))) }))
        .filter((section) => section.rows.length > 0)
        .map((section) => (
          <ToolCard key={section.id} title={section.title} testId={`information-${section.id}`}>
            <dl className="detail-list">
              {section.rows.map((r) => (
                <DetailRow key={r.title} label={r.title}>
                  {r.copy && mobile ? (
                    <CopyValue value={r.value} action={t("tools.information.copyBlockHash")} line mono />
                  ) : (
                    <span className={mobile && r.phoneValue ? "tool-value tool-figure" : "tool-value"}>{r.ltr ? <bdi dir="ltr">{r.value}</bdi> : mobile && r.phoneValue ? r.phoneValue : r.value}</span>
                  )}
                  {r.note && <span className="field-hint tool-note">{r.note}</span>}
                </DetailRow>
              ))}
            </dl>
          </ToolCard>
        ))}
      {mobile && <SyncPhasesCard />}
      <DashPayInfoCard phone={mobile} />
    </div>
  );
}

/** A phone's sync phases: where the Sync progress sheet's network detail lives on a phone. */
function SyncPhasesCard() {
  const t = useT();
  const { locale } = useBackend();
  const sync = useSyncStatus().data;
  if (!sync || sync.phases.length === 0) return null;
  return (
    <ToolCard title={t("shell.status.syncProgress")} testId="information-sync">
      <dl className="detail-list">
        {sync.phases.map((p) => (
          <DetailRow key={p.phase} label={t(`shell.sync.phase.${p.phase}`)} testId={`information-phase-${p.phase}`}>
            <span className="tool-value tool-figure">{phaseText(t, p, locale, sync.scan)}</span>
          </DetailRow>
        ))}
        {sync.scan && (
          <DetailRow label={t("shell.sync.blocksRead")} testId="information-blocks-read">
            <span className="tool-value tool-figure">{new Intl.NumberFormat(locale).format(sync.scan.blocksRead)}</span>
          </DetailRow>
        )}
      </dl>
    </ToolCard>
  );
}
