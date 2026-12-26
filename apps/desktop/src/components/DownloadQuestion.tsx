import { useEffect, useSyncExternalStore } from "react";
import { useBackend } from "../api/queries";
import { answerPending, pendingDownload, watchDownload, type Download } from "../app/downloadAnswer";
import { useT } from "../i18n";
import { downloadSize } from "../onboarding/birthHeight";
import { DashButton } from "./basics";
import { Sheet } from "./sheet";

/** A large download over a connection that may charge for data: asked once, before it starts. */
export function DownloadSheet({ bytes, onAnswer, onClose }: { bytes: number; onAnswer: (answer: Download) => void; onClose: () => void }) {
  const t = useT();
  const { locale } = useBackend();
  return (
    <Sheet title={t("onboarding.download.title")} width="small" testId="restore-download" onClose={onClose}>
      <p className="sheet-text" data-testid="restore-download-text">
        {t("onboarding.download.text", { size: downloadSize(bytes, locale) })}
      </p>
      <div className="sheet-actions">
        <DashButton variant="tintedBlue" data-testid="restore-download-now" onClick={() => onAnswer("now")}>
          {t("onboarding.download.now")}
        </DashButton>
        <DashButton variant="filledBlue" data-autofocus data-testid="restore-download-wait" onClick={() => onAnswer("wait")}>
          {t("onboarding.download.wait")}
        </DashButton>
      </div>
    </Sheet>
  );
}

/** Shows what `askDownload` asks, over the sheet it was asked from. A lock takes it away unanswered:
 * it is not mounted then. */
export function DownloadQuestion() {
  const bytes = useSyncExternalStore(watchDownload, pendingDownload, () => null);
  useEffect(() => () => answerPending(null), []);
  if (bytes === null) return null;
  return <DownloadSheet bytes={bytes} onAnswer={answerPending} onClose={() => answerPending(null)} />;
}
