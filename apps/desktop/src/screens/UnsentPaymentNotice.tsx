import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useId, useState } from "react";
import { keys, PENDING_MOVE_REFETCH_MS, useBackend, useSyncStatus, useWalletCatchUp, useWalletScanHeight } from "../api/queries";
import { useCompact } from "../app/layout";
import { DashButton } from "../components/basics";
import { markRemoved } from "../components/leavingRows";
import { useT } from "../i18n";
import { LeavingNotices, NoticeRow, offerWaits } from "./HomeNotice";
import { dismissUnsent, readUnsent, type UnsentPayment } from "./pay/unsentPayment";
import { focusHomeOnceGone } from "./ProtocolAdvisoryBanner";

/** The notice the user put away: it collapses out of Home's notices. */
const REMOVED_UNSENT = "home-unsent-payment";

/** Home's notice that a payment from Shielded was not sent, and where the Dash moved for it is. */
export function UnsentPaymentNotice({ walletId }: { walletId: string }) {
  const tr = useT();
  const b = useBackend();
  const client = useQueryClient();
  const compact = useCompact();
  const titleId = useId();
  const queryKey = [...keys.paymentMoves(walletId), "unsent"];
  // It comes once the wallet has caught up by the engine's own latest reading (`now`). One that shows stays while only
  // new blocks come: the status bar says Synced, and the wallet's scan takes no step back. By the readings Home has.
  const now = useWalletCatchUp(walletId).arrival === "settled";
  const synced = useSyncStatus().data?.caughtUp === true;
  const scan = useWalletScanHeight(walletId);
  const height = scan.isError ? null : (scan.data ?? null);
  const [shown, setShown] = useState<{ walletId: string; height: number } | null>(null);
  // Not while Home is kept behind another page, where it is still drawn: a payment made there may change the answer.
  const [onScreen, setOnScreen] = useState(false);
  useEffect(() => {
    setOnScreen(true);
    return () => setOnScreen(false);
  }, []);
  const stays = synced && height !== null && shown?.walletId === walletId && height >= shown.height;
  const read = useQuery({
    queryKey,
    queryFn: () => readUnsent(b, walletId),
    enabled: now || stays,
    refetchInterval: ({ state: { data, status } }) => (status === "error" || data?.coming ? PENDING_MOVE_REFETCH_MS : false),
    retry: false,
  });
  // It does not come on an answer from before an event, nor stay on one that could not be read again: a payment may have
  // gone since.
  const unsent = ((stays || (now && !read.isStale)) && !read.isError && read.data) || null;
  const next = onScreen && unsent && height !== null ? { walletId, height } : null;
  if (next?.walletId !== shown?.walletId || next?.height !== shown?.height) setShown(next);
  const keyOf = (u: UnsentPayment) => u.addresses.join(",");
  const text = (u: UnsentPayment) => tr(u.coming ? "home.unsentPayment.coming" : "home.unsentPayment.arrived");
  const dismiss = (u: UnsentPayment, from: Element) => {
    if (compact) markRemoved(REMOVED_UNSENT, keyOf(u));
    dismissUnsent(walletId, u);
    client.setQueryData(queryKey, null);
    if (compact) focusHomeOnceGone(from);
  };
  if (compact)
    return (
      <LeavingNotices list={REMOVED_UNSENT} rows={unsent ? [unsent] : []} keyOf={keyOf} when={() => !unsent && !offerWaits()}>
        {(u, leave) => (
          <NoticeRow
            leave={leave}
            testId="unsent-payment-notice"
            icon="warning"
            tone="reward"
            title={tr("home.unsentPayment.title")}
            details={{ title: tr("home.unsentPayment.title"), testId: "unsent-payment-sheet", body: () => <p className="sheet-text" data-testid="unsent-payment-text">{text(u)}</p> }}
            openTestId="unsent-payment-open"
            onDismiss={(e) => dismiss(u, e.currentTarget)}
            dismissTestId="unsent-payment-dismiss"
          />
        )}
      </LeavingNotices>
    );
  if (!unsent) return null;
  return (
    <section className="protocol-advisory-banner history-gap-notice card-l1" data-testid="unsent-payment-notice" aria-labelledby={titleId}>
      <svg className="protocol-advisory-icon" viewBox="0 0 20 20" aria-hidden="true">
        <circle cx="10" cy="10" r="7.5" />
        <path d="M10 6v5M10 13.5v.5" />
      </svg>
      <div className="protocol-advisory-body" role="status">
        <h2 className="history-gap-title" id={titleId}>{tr("home.unsentPayment.title")}</h2>
        <p className="protocol-advisory-text" data-testid="unsent-payment-text">{text(unsent)}</p>
        <div className="history-gap-actions">
          <DashButton variant="tintedGray" size="small" data-testid="unsent-payment-dismiss" onClick={(e) => dismiss(unsent, e.currentTarget)}>
            {tr("components.toast.dismiss")}
          </DashButton>
        </div>
      </div>
    </section>
  );
}
