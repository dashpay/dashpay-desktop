// Advanced: an unsigned transaction (P15). The payment as entered becomes a PSBT to sign
// elsewhere, reviewed on the confirm sheet and then opened in Tools ▸ PSBT to copy or save.
// Closed by default; open from the start for a watch-only wallet, whose only way to pay it is.

import { useEffect, useState, type Ref } from "react";
import { useCompact } from "../../app/layout";
import { FoldOnPhone } from "../../components/adaptive";
import { DashButton } from "../../components/basics";
import { useT } from "../../i18n";

export function UnsignedPsbt({
  watchOnly,
  why,
  onCreate,
  buttonRef,
  summaryRef,
}: {
  watchOnly: boolean;
  why: string | null;
  onCreate: () => void;
  buttonRef: Ref<HTMLButtonElement>;
  summaryRef: Ref<HTMLElement>;
}) {
  const t = useT();
  const compact = useCompact();
  const [open, setOpen] = useState(watchOnly);
  useEffect(() => {
    if (watchOnly) setOpen(true);
  }, [watchOnly]);
  // A phone: a row of Advanced's group that opens its own sheet, as the rows above it do (B-36); a watch-only
  // wallet's stays open, as in a window, since it is that wallet's only way to pay.
  if (compact && !watchOnly)
    return (
      <div className="ph-group pay-psbt-group">
        <FoldOnPhone title={t("pay.psbt.summary")} testId="pay-advanced-psbt" rowRef={summaryRef}>
          <p className="placeholder-note" data-testid="pay-psbt-note">
            {watchOnly ? t("pay.psbt.watchOnly") : t("pay.psbt.note")}
          </p>
          <div className="sheet-actions">
            <DashButton ref={buttonRef} variant="filledBlue" size="large" data-testid="pay-create-psbt" disabled={why !== null} why={why} onClick={onCreate}>
              {t("pay.psbt.create")}
            </DashButton>
          </div>
        </FoldOnPhone>
      </div>
    );
  return (
    <details className="disclosure card-l1" data-testid="pay-advanced-psbt" open={open} onToggle={(e) => setOpen(e.currentTarget.open)}>
      <summary ref={summaryRef}>{t("pay.psbt.summary")}</summary>
      {open && (
        <div className="coin-control-body">
          <p className="placeholder-note" data-testid="pay-psbt-note">
            {watchOnly ? t("pay.psbt.watchOnly") : t("pay.psbt.note")}
          </p>
          <div className="tool-actions">
            <DashButton ref={buttonRef} variant={watchOnly ? "filledBlue" : "tintedBlue"} size="small" data-testid="pay-create-psbt" disabled={why !== null} why={why} onClick={onCreate}>
              {t("pay.psbt.create")}
            </DashButton>
          </div>
        </div>
      )}
    </details>
  );
}
