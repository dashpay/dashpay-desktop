import { useId, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { useBackend, useRestored } from "../api/queries";
import { useCompact } from "../app/layout";
import { DashButton } from "../components/basics";
import { Sheet } from "../components/sheet";
import { useT } from "../i18n";
import { NoticeRow } from "./HomeNotice";
import { RestoredStatePanel, restoredStateActions } from "./RestoredStatePanel";

/** While the wallet data restored from before the upgrade is in use and RESTORED is set (until the
 * engine's first full sync): one line, that anything that moves funds is paused. Its sheet says what is
 * missing, what the engine still waits for and its actions (`RestoredStatePanel`), unless something
 * failed, which Home shows itself. */
export function RestoredBanner() {
  const restored = useRestored();
  const tr = useT();
  const compact = useCompact();
  const [open, setOpen] = useState(false);
  const lineId = useId();
  const actions = restoredStateActions(useBackend(), useQueryClient());
  if (restored.data !== true) return null;
  const close = () => {
    setOpen(false);
    actions.seen();
  };
  const body = () => (
    <>
      <p className="sheet-text" data-testid="restored-banner-text">
        {tr("storeUpgrade.restored.text")}
      </p>
      <RestoredStatePanel in="sheet" />
    </>
  );
  if (compact)
    return (
      <NoticeRow
        testId="restored-banner"
        icon="warning"
        tone="reward"
        title={tr("storeUpgrade.restore.short")}
        titleTestId="restored-banner-paused"
        openTestId="restored-banner-open"
        details={{ title: tr("storeUpgrade.restore.short"), testId: "restored-banner-sheet", body, onClose: () => actions.seen() }}
      />
    );
  return (
    <section className="protocol-advisory-banner card-l1" data-testid="restored-banner" aria-label={tr("storeUpgrade.restore.banner")}>
      <svg className="protocol-advisory-icon" viewBox="0 0 20 20" aria-hidden="true">
        <circle cx="10" cy="10" r="7.5" />
        <path d="M10 6v5M10 13.5v.5" />
      </svg>
      <div className="protocol-advisory-body" role="status">
        <p className="protocol-advisory-text" data-testid="restored-banner-paused" id={lineId}>
          {tr("storeUpgrade.restore.banner")}
        </p>
      </div>
      <div className="protocol-advisory-actions">
        <DashButton variant="tintedBlue" size="small" data-testid="restored-banner-open" aria-haspopup="dialog" aria-describedby={lineId} onClick={() => setOpen(true)}>
          {tr("common.details")}
        </DashButton>
      </div>
      {open && (
        <Sheet title={tr("storeUpgrade.restore.short")} width="small" testId="restored-banner-sheet" onClose={close}>
          {body()}
        </Sheet>
      )}
    </section>
  );
}
