// Activity ▸ Export: the format the history the filters show is saved in. Dash Core's CSV is the
// engine's own (history/exportCsv.ts); the tax report and TaxBit's CSV are built here from every
// page of the filtered history and the wallet's notes and tax categories (history/taxCsv.ts).

import { useId, useState } from "react";
import { DashButton } from "../components/basics";
import { Sheet } from "../components/sheet";
import { device } from "../app/device";
import { useT } from "../i18n";
import type { TaxFormat } from "../history/taxCsv";
import "./everyday.css";

export type ExportFormat = "core" | TaxFormat;

const FORMATS = [
  { id: "core", title: "activity.export.core" },
  { id: "taxReport", title: "activity.export.taxReport", hint: "activity.export.taxReportHint" },
  { id: "taxBit", title: "activity.export.taxBit" },
] as const;

export function ExportHistorySheet({
  coreWhy,
  onExport,
  onClose,
}: {
  /** Why Dash Core's CSV can't be chosen now (a filter only the renderer applies); `null`: it can. */
  coreWhy: string | null;
  onExport: (format: ExportFormat) => void;
  onClose: () => void;
}) {
  const t = useT();
  const id = useId();
  const [format, setFormat] = useState<ExportFormat>(coreWhy ? "taxReport" : "core");
  return (
    <Sheet title={t("activity.export.title")} width="small" testId="tx-export-sheet" onClose={onClose}>
      <p className="sheet-text">{t("activity.export.intro")}</p>
      <fieldset className="export-formats" data-testid="tx-export-formats">
        <legend className="sr-only">{t("activity.export.format")}</legend>
        {FORMATS.map((f) => {
          const disabled = f.id === "core" && coreWhy !== null;
          return (
            <label key={f.id} className="export-format" data-disabled={disabled || undefined}>
              <input
                type="radio"
                name={`${id}-format`}
                value={f.id}
                checked={format === f.id}
                disabled={disabled}
                data-testid={`tx-export-${f.id}`}
                onChange={() => {
                  device.haptic("selection");
                  setFormat(f.id);
                }}
              />
              <span className="export-format-text">
                <span className="export-format-title">{t(f.title)}</span>
                {disabled ? <span className="export-format-hint">{coreWhy}</span> : "hint" in f && <span className="export-format-hint">{t(f.hint)}</span>}
              </span>
            </label>
          );
        })}
      </fieldset>
      <div className="sheet-actions">
        <DashButton variant="filledBlue" data-testid="tx-export-run" onClick={() => onExport(format)}>
          {t("activity.export.export")}
        </DashButton>
        <DashButton variant="tintedGray" data-testid="tx-export-cancel" data-dismiss onClick={onClose}>
          {t("common.cancel")}
        </DashButton>
      </div>
    </Sheet>
  );
}
