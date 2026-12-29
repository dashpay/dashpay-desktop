// Settings ▸ Advanced: the one place the downloaded store and ATM directory is deleted. It comes
// back from Stores or ATMs with a tap.

import { useState } from "react";
import { DashButton } from "../../components/basics";
import { QuestionSheet } from "../../components/sheet";
import { useExploreConsent, useExploreStatus } from "../../explore/queries";
import { checkedThisRun, setExploreRemoved } from "../../explore/removed";
import { useT } from "../../i18n";
import { SettingsCard } from "../settings/parts";

export function DirectorySettingsCard({ net }: { net: string }) {
  const t = useT();
  const status = useExploreStatus(net);
  const consent = useExploreConsent(net);
  const [confirm, setConfirm] = useState(false);
  if (!status.data?.installed) return null;
  return (
    <SettingsCard title={t("explore.directory.title")} testId="settings-directory">
      <DashButton variant="plainRed" size="small" data-testid="explore-remove" disabled={consent.isPending} onClick={() => setConfirm(true)}>
        {t("explore.directory.remove")}
      </DashButton>
      {confirm && (
        <QuestionSheet
          title={t("explore.directory.remove")}
          text={t("explore.directory.removeConfirm")}
          confirm={t("explore.directory.remove")}
          testId="explore-remove-sheet"
          destructive
          confirmTestId="explore-remove-confirm"
          onConfirm={() => {
            checkedThisRun.delete(net);
            setExploreRemoved(net, true);
            consent.mutate(false);
          }}
          onClose={() => setConfirm(false)}
        />
      )}
    </SettingsCard>
  );
}
