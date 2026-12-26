import { useId } from "react";
import { useBackend, useSyncWait } from "../api/queries";
import { useCompact } from "../app/layout";
import { DashButton } from "../components/basics";
import { showToast } from "../components/toast";
import { useT } from "../i18n";
import { failureText } from "../onboarding/model";
import { NoticeRow } from "./HomeNotice";

/** A phone's or a tablet's sync that waits for Wi-Fi, why, and the way to go on without it. */
export function WifiWaitNotice() {
  const t = useT();
  const backend = useBackend();
  const compact = useCompact();
  const lineId = useId();
  const wait = useSyncWait();
  if (!wait?.waits && !wait?.waitsLater) return null;
  const title = t(wait.waitsLater ? "home.wifiWait.later" : wait.paused ? "home.wifiWait.paused" : "home.wifiWait.title");
  const action = { label: t("home.wifiWait.now"), testId: "wifi-wait-now", run: () => void backend.answerWifi("downloadNow", false).catch((e: unknown) => showToast(failureText(e))) };
  if (compact) return <NoticeRow testId="wifi-wait" icon="info" tone="accent" title={title} action={action} />;
  return (
    <section className="protocol-advisory-banner card-l1" data-testid="wifi-wait" aria-labelledby={lineId}>
      <svg className="protocol-advisory-icon" viewBox="0 0 20 20" aria-hidden="true">
        <circle cx="10" cy="10" r="7.5" />
        <path d="M10 9v5M10 6v.5" />
      </svg>
      <div className="protocol-advisory-body" role="status">
        <p className="protocol-advisory-text" id={lineId}>
          {title}
        </p>
      </div>
      <div className="protocol-advisory-actions">
        <DashButton variant="tintedBlue" size="small" data-testid={action.testId} aria-describedby={lineId} onClick={action.run}>
          {action.label}
        </DashButton>
      </div>
    </section>
  );
}
