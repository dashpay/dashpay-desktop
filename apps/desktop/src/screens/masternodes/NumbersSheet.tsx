// Governance numbers… (QT-134, MG-00 D20, §4.25.3): this cycle's heights and dates, the voting
// weight, the funding line and the budget, from `info` (the counts once synced).

import type { GovernanceInfo, NetworkInfo } from "../../api/generated/types";
import { DashButton } from "../../components/basics";
import { DetailRow } from "../../components/detail";
import { Sheet } from "../../components/sheet";
import { useDisplay } from "../../format/display";
import { numbersRows } from "../../governance/model";
import { useGovernanceSyncState, useProposals } from "../../governance/queries";
import { useT } from "../../i18n";

export function NumbersSheet({ info, network, onClose }: { info: GovernanceInfo; network: NetworkInfo; onClose: () => void }) {
  const t = useT();
  const shown = useDisplay(network);
  const sync = useGovernanceSyncState();
  const rows = useProposals("current", "", sync.data?.phase === "synced").data;
  const { cycle, votes } = numbersRows(info, sync.data, rows, (d) => shown.briefWithUnit(d));
  return (
    <Sheet title={t("masternodes.governance.numbersSheet.title")} width="medium" testId="numbers-sheet" onClose={onClose}>
      <div className="mg-sheet-body form-stack">
        <h3 className="mg-section-title mg-flush">{t("masternodes.governance.numbersSheet.cycle")}</h3>
        <NumbersList rows={cycle} testId="numbers-cycle" />
        <h3 className="mg-section-title mg-flush">{t("masternodes.governance.numbersSheet.votes")}</h3>
        <NumbersList rows={votes} testId="numbers-votes" />
        <footer className="mg-sheet-footer">
          <span />
          <span className="mg-actions">
            <DashButton variant="filledBlue" size="medium" data-testid="numbers-done" data-autofocus onClick={onClose}>
              {t("masternodes.governance.numbersSheet.done")}
            </DashButton>
          </span>
        </footer>
      </div>
    </Sheet>
  );
}

function NumbersList({ rows, testId }: { rows: { label: string; value: string }[]; testId: string }) {
  return (
    <dl className="detail-list card-l1" data-testid={testId}>
      {rows.map((r) => (
        <DetailRow key={r.label} label={r.label}>
          {r.value}
        </DetailRow>
      ))}
    </dl>
  );
}
