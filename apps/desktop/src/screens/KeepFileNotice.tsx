import { useEffect, useId } from "react";
import type { WalletSummary } from "../api/generated/types";
import { useWallets } from "../api/queries";
import { forgetKeepFileRead, keepFileWasRead, noteKeepFileRead, useKeepFileRead } from "../app/keepFile";
import { device } from "../app/device";
import { useCompact } from "../app/layout";
import { needsItsKeys } from "../app/needsItsKeys";
import { navigate, switchWallet, ui } from "../app/ui";
import { DashButton } from "../components/basics";
import { markRemoved } from "../components/leavingRows";
import { WalletName, walletNamePart } from "../components/walletName";
import { walletDisplayName } from "../format/walletName";
import { useT } from "../i18n";
import { LeavingNotices, NoticeRow, offerWaits } from "./HomeNotice";
import { focusHomeOnceGone } from "./ProtocolAdvisoryBanner";

/** The notice someone closed: it collapses out of Home's notices. */
const REMOVED_KEEP_FILE = "home-keep-file";

/** Home's notice of the wallets that only their file or keys bring back, until someone has closed the line
 * that says so, here or at the end of their import. One notice for all of them. */
export function KeepFileNotice() {
  const tr = useT();
  const compact = useCompact();
  const titleId = useId();
  const wallets = useWallets().data;
  const read = useKeepFileRead();
  // One whose keys went, or that a phrase covers now, is told of again should that change.
  useEffect(() => {
    for (const w of wallets ?? []) if (!needsItsKeys(w)) forgetKeepFileRead(w.walletId);
  }, [wallets]);
  // A computer keeps its backup files; a phone's go with the app, and under a PIN or its lock it makes none.
  const owed = device.info.mobile ? (wallets ?? []).filter((w) => needsItsKeys(w) && !keepFileWasRead(read, w)) : [];
  const keyOf = (of: readonly WalletSummary[]) => of.map((w) => w.walletId).join(",");
  const title = (of: readonly WalletSummary[]) =>
    of.length === 1 ? tr.rich("home.keepFile.title", { wallet: walletNamePart(walletDisplayName(of[0])) }) : tr("home.keepFile.titleMany", { count: of.length });
  const text = tr("settings.backups.keysOnly");
  /** Settings ▸ Backups speaks of the open wallet: the one this line is about becomes that, and only its line was read. */
  const toBackups = (w: WalletSummary) => {
    noteKeepFileRead([w.walletId], w.createdAt ?? 0);
    if (ui.get().walletId !== w.walletId) switchWallet(w.walletId);
    navigate("settings", { settingsTab: "backups", backupsAsked: ui.get().backupsAsked + 1 });
  };
  /** Each wallet's line; one of several has its name over it and its own way to its backups under it. */
  const lines = (of: readonly WalletSummary[], className: string) =>
    of.length === 1 ? (
      <p className={className} data-testid="keep-file-text">
        {text}
      </p>
    ) : (
      of.map((w) => (
        <div key={w.walletId} className="keep-file-wallet">
          <p className={className} data-testid="keep-file-text">
            <strong id={`${titleId}-${w.walletId}`}>
              <WalletName className="verbatim" name={walletDisplayName(w)} />
            </strong>
            <br />
            {text}
          </p>
          <DashButton variant="tintedBlue" size="small" data-testid="keep-file-backups" aria-describedby={`${titleId}-${w.walletId}`} onClick={() => toBackups(w)}>
            {tr("settings.tabs.backups")}
          </DashButton>
        </div>
      ))
    );
  const closed = (of: readonly WalletSummary[], from?: Element | null) => {
    if (compact) markRemoved(REMOVED_KEEP_FILE, keyOf(of));
    noteKeepFileRead(of.map((w) => w.walletId), Math.max(...of.map((w) => w.createdAt ?? 0)));
    if (compact) focusHomeOnceGone(from ?? document.body);
  };
  if (compact)
    return (
      <LeavingNotices list={REMOVED_KEEP_FILE} rows={owed.length > 0 ? [owed] : []} keyOf={keyOf} when={() => owed.length === 0 && !offerWaits()}>
        {(of, leave) => (
          <NoticeRow
            leave={leave}
            testId="keep-file-notice"
            icon="warning"
            tone="reward"
            title={title(of)}
            details={{
              title: of.length === 1 ? tr("home.keepFile.title", { wallet: walletDisplayName(of[0]) }) : tr("home.keepFile.titleMany", { count: of.length }),
              testId: "keep-file-sheet",
              onClose: () => closed(of, document.activeElement),
              body: () => (
                <>
                  {lines(of, "sheet-text")}
                  {of.length === 1 && (
                    <div className="sheet-actions">
                      <DashButton variant="filledBlue" size="large" data-testid="keep-file-backups" onClick={() => toBackups(of[0])}>
                        {tr("settings.tabs.backups")}
                      </DashButton>
                    </div>
                  )}
                </>
              ),
            }}
          />
        )}
      </LeavingNotices>
    );
  if (owed.length === 0) return null;
  return (
    <section className="protocol-advisory-banner history-gap-notice card-l1" data-testid="keep-file-notice" aria-labelledby={titleId}>
      <svg className="protocol-advisory-icon" viewBox="0 0 20 20" aria-hidden="true">
        <circle cx="10" cy="10" r="7.5" />
        <path d="M10 6v5M10 13.5v.5" />
      </svg>
      <div className="protocol-advisory-body" role="status">
        <h2 className="history-gap-title" id={titleId}>
          {title(owed)}
        </h2>
        {lines(owed, "protocol-advisory-text")}
        <div className="history-gap-actions">
          {owed.length === 1 && (
            <DashButton variant="tintedBlue" size="small" data-testid="keep-file-backups" onClick={() => toBackups(owed[0])}>
              {tr("settings.tabs.backups")}
            </DashButton>
          )}
          <DashButton variant="tintedGray" size="small" data-testid="keep-file-close" onClick={() => closed(owed)}>
            {tr("settings.backups.done")}
          </DashButton>
        </div>
      </div>
    </section>
  );
}
