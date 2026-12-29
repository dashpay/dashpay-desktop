import { useEffect, useId, useState } from "react";
import { hasCode } from "../api/backend";
import { useBackend, useUnownedAddresses } from "../api/queries";
import { useCompact } from "../app/layout";
import { DashButton } from "../components/basics";
import { markRemoved } from "../components/leavingRows";
import { showToast } from "../components/toast";
import { saveErrorText } from "../dashpay/editProfile";
import { keep, notKept, putOwnBack, unownedKinds, type UnownedAddresses } from "../dashpay/ownAddresses";
import { useT } from "../i18n";
import { useModel } from "../onboarding/model";
import { GrantModel } from "../tools/grant";
import { LeavingNotices, NoticeRow, offerWaits } from "./HomeNotice";
import { focusHomeOnceGone } from "./ProtocolAdvisoryBanner";
import { GrantSheet } from "./tools/common";

/** The notice the user answered: it collapses out of Home's notices. */
const REMOVED_ADDRESS = "home-own-address";

/** Home's notice that an own profile publishes a payment address that isn't this wallet's: said once for
 * those addresses, with one press that puts the wallet's own back. */
export function OwnAddressNotice({ walletId }: { walletId: string }) {
  const tr = useT();
  const b = useBackend();
  const compact = useCompact();
  const titleId = useId();
  const read = useUnownedAddresses(walletId);
  const [model] = useState(() => new GrantModel(b));
  const grants = useModel(model);
  useEffect(() => () => grants.cancel(), [grants]);
  const [, setKept] = useState(0);
  /** The notice being put right: it stays while the PIN is asked, whatever a read says meanwhile. */
  const [acting, setActing] = useState<UnownedAddresses | null>(null);
  const [problem, setProblem] = useState<{ key: string; text: string } | null>(null);

  const keyOf = (u: UnownedAddresses) => [walletId, u.identity, ...unownedKinds(u.addresses).map((kind) => u.addresses[kind])].join(":");
  const unanswered = (read.data?.found ?? []).flatMap((u) => notKept(walletId, u) ?? []);
  const shown = acting ?? unanswered[0] ?? null;
  const busy = acting !== null;
  const problemText = shown && problem?.key === keyOf(shown) ? problem.text : null;
  const title = (u: UnownedAddresses) => (u.username ? tr("home.ownAddress.title", { name: `@${u.username}` }) : tr("home.ownAddress.titleUnnamed"));

  const putBack = async (u: UnownedAddresses) => {
    if (busy) return;
    const from = document.activeElement ?? document.body;
    setActing(u);
    setProblem(null);
    try {
      const put = await putOwnBack(b, grants, walletId, u);
      if (put === "cancelled") return;
      if (put === "some") {
        await read.refetch();
        showToast(tr("home.ownAddress.some"));
        return;
      }
      if (compact) markRemoved(REMOVED_ADDRESS, keyOf(u));
      await read.refetch();
      showToast(tr("home.ownAddress.done"));
      if (compact) focusHomeOnceGone(from);
    } catch (e) {
      const text = hasCode(e, "profile.conflict")
        ? tr("dashpay.tips.conflict")
        : hasCode(e, "profile.empty")
          ? tr("dashpay.tips.emptyProfile")
          : hasCode(e, "invalid_argument") || hasCode(e, "shielded.not_synced")
            ? tr("home.ownAddress.notReady")
            : saveErrorText(e);
      setProblem({ key: keyOf(u), text });
      void read.refetch();
    } finally {
      setActing(null);
    }
  };
  const dismiss = (u: UnownedAddresses, from: Element) => {
    if (compact) markRemoved(REMOVED_ADDRESS, keyOf(u));
    keep(walletId, u);
    setKept((n) => n + 1);
    if (compact) focusHomeOnceGone(from);
  };

  if (compact)
    return (
      <>
        <LeavingNotices list={REMOVED_ADDRESS} rows={shown ? [shown] : []} keyOf={keyOf} when={() => !shown && !offerWaits()}>
          {(u, leave) => (
            <NoticeRow
              leave={leave}
              testId="own-address-notice"
              icon="warning"
              tone="reward"
              title={title(u)}
              action={{ label: tr("home.ownAddress.fix"), testId: "own-address-fix", disabled: busy, run: () => void putBack(u) }}
              onDismiss={(e) => dismiss(u, e.currentTarget)}
              dismissTestId="own-address-keep"
              dismissLabel={tr("home.ownAddress.keep")}
              dismissDisabled={busy}
              problem={problemText}
              problemTestId="own-address-error"
            />
          )}
        </LeavingNotices>
        <GrantSheet grants={grants} />
      </>
    );
  if (!shown) return null;
  return (
    <section className="protocol-advisory-banner history-gap-notice card-l1" data-testid="own-address-notice" aria-labelledby={titleId}>
      <svg className="protocol-advisory-icon" viewBox="0 0 20 20" aria-hidden="true">
        <circle cx="10" cy="10" r="7.5" />
        <path d="M10 6v5M10 13.5v.5" />
      </svg>
      <div className="protocol-advisory-body" role="status">
        <h2 className="history-gap-title" id={titleId}>{title(shown)}</h2>
        <p className="protocol-advisory-text" data-testid="own-address-text">{tr("home.ownAddress.text")}</p>
        {problemText && (
          <p className="field-error" role="alert" data-testid="own-address-error">{problemText}</p>
        )}
        <div className="history-gap-actions">
          <DashButton variant="tintedBlue" size="small" data-testid="own-address-fix" disabled={busy} onClick={() => void putBack(shown)}>
            {tr("home.ownAddress.fix")}
          </DashButton>
          <DashButton variant="tintedGray" size="small" data-testid="own-address-keep" disabled={busy} onClick={(e) => dismiss(shown, e.currentTarget)}>
            {tr("home.ownAddress.keep")}
          </DashButton>
        </div>
      </div>
      <GrantSheet grants={grants} />
    </section>
  );
}
