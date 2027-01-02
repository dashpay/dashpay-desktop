// The backups in the app's own folder, on a phone: nobody can reach the app's folder there, so each row opens a
// sheet that restores the wallet from it or saves a copy outside the app.

import type { BackupSummary, NetworkInfo } from "../../api/generated/types";
import { useBackend, useBackups, useWalletLoadStates, useWallets } from "../../api/queries";
import { useLaunch } from "../../app/App";
import { useCompact } from "../../app/layout";
import { usePhraseOnly } from "../../app/useDeviceUnlock";
import { ActionOnPhone } from "../../components/adaptive";
import { DashButton } from "../../components/basics";
import { Sheet } from "../../components/sheet";
import { WalletName, walletNamePart } from "../../components/walletName";
import { detailDate } from "../../format/tx";
import { shownName } from "../../format/accounts";
import { useT } from "../../i18n";
import { networkName } from "../../network/choice";
import { failureText, useModel } from "../../onboarding/model";
import type { BackupModel } from "../../settings/files";
import { BackupOutcome } from "./BackupOutcome";
import { Problem, SettingsCard } from "./parts";

const networkLabel = (n: NetworkInfo) => (n.kind === "devnet" ? n.dirName : networkName(n.kind));

/** A backup's wallet by its name, or by the start of its id once it was removed: the name is sealed in the file. */
export function useBackupWallets() {
  const t = useT();
  const open = useWallets().data ?? [];
  const read = useWalletLoadStates();
  const states = read.data ?? [];
  return {
    /** Which wallets there are has been read, or can't be: until then a closed one looks removed. */
    known: !read.isPending,
    nameOf: (b: BackupSummary) => {
      const wallet = open.find((w) => w.walletId === b.walletId) ?? states.find((w) => w.walletId === b.walletId);
      return wallet ? shownName(wallet, states.length > 0 ? states : open) : t("settings.backups.removedWallet", { id: b.walletId.slice(0, 8) });
    },
    /** In the app with its keys, open or closed. One that only watches gets them from its backup. */
    present: (b: BackupSummary) => {
      const wallet = open.find((w) => w.walletId === b.walletId);
      return wallet ? !wallet.watchOnly : states.some((w) => w.walletId === b.walletId && !w.watchOnly);
    },
  };
}

export function ListedBackupRows({ backups, disabled, onOpen }: { backups: readonly BackupSummary[]; disabled?: boolean; onOpen: (b: BackupSummary) => void }) {
  const t = useT();
  const { locale } = useBackend();
  const { nameOf } = useBackupWallets();
  const compact = useCompact();
  return (
    <ul className={compact ? "listed-backups" : "choice-list listed-backups in-window"} data-testid="settings-backup-list">
      {backups.map((b) => {
        const label = t(b.automatic ? "settings.backups.listedAutomatic" : "settings.backups.listedYours", { when: detailDate(new Date(b.createdAt * 1000), locale) });
        const name = <WalletName className="verbatim" name={nameOf(b)} />;
        return (
          <li key={b.path}>
            {compact ? (
              <ActionOnPhone icon="document" tone="gray" variant="tintedGray" disabled={disabled} data-testid="listed-backup" label={label} value={name} onClick={() => onOpen(b)} />
            ) : (
              <button type="button" className="choice-row" disabled={disabled} data-testid="listed-backup" onClick={() => onOpen(b)}>
                {name}
                <span className="form-hint">{label}</span>
              </button>
            )}
          </li>
        );
      })}
    </ul>
  );
}

/** Which wallet a listed backup is of. */
export function BackupOf({ backup }: { backup: BackupSummary }) {
  const t = useT();
  const { nameOf } = useBackupWallets();
  return <>{t.rich("settings.backups.listedTitle", { wallet: walletNamePart(nameOf(backup)) })}</>;
}

/** When a listed backup was made, and on which network. */
export function BackupMade({ backup }: { backup: BackupSummary }) {
  const t = useT();
  const { locale } = useBackend();
  const { network } = useLaunch();
  return <>{t("settings.backups.listedMade", { when: detailDate(new Date(backup.createdAt * 1000), locale), network: networkLabel(network) })}</>;
}

/** What is in the app's own folder, automatic or made by the user; nothing where there is none. */
export function ListedBackupsCard({ onOpen }: { onOpen: (b: BackupSummary) => void }) {
  const t = useT();
  const { data, isError, error } = useBackups();
  if (!isError && !data?.length) return null;
  return (
    <SettingsCard title={t("settings.backups.cardInAppTitle")} testId="settings-listed-backups">
      {isError ? <Problem text={failureText(error)} testId="settings-listed-error" /> : <ListedBackupRows backups={data!} onOpen={onOpen} />}
    </SettingsCard>
  );
}

/** Under an older backup of a wallet that has a newer one in the list: what it lacks. */
export function OlderBackup({ backup }: { backup: BackupSummary }) {
  const t = useT();
  if (!useBackups().data?.some((b) => b.walletId === backup.walletId && b.createdAt > backup.createdAt)) return null;
  return (
    <p className="form-hint" data-testid="listed-backup-older">
      {t("settings.backups.listedOlder")}
    </p>
  );
}

/** `restored`: the wallet just came back from this very file. */
export function ListedBackupSheet({ backup, restored, model, canRestore, onRestore, onClose }: {
  backup: BackupSummary;
  restored?: boolean;
  model: BackupModel;
  canRestore: boolean;
  onRestore: () => void;
  onClose: () => void;
}) {
  const t = useT();
  const { nameOf, present, known } = useBackupWallets();
  const phraseOnly = usePhraseOnly() === true;
  useModel(model);
  const inApp = present(backup);
  return (
    <Sheet
      title={t.rich("settings.backups.listedTitle", { wallet: walletNamePart(nameOf(backup)) })}
      width="medium"
      testId="listed-backup-sheet"
      focusKey={String(!!model.done)}
      closable={!model.working}
      onClose={onClose}
    >
      {model.done ? (
        <BackupOutcome model={model} onClose={onClose} />
      ) : (
        <>
          <p className="sheet-text" data-testid="listed-backup-made">
            <BackupMade backup={backup} />
          </p>
          {inApp ? (
            <p className="form-hint" data-testid="listed-backup-present">
              {t("settings.backups.listedPresent")}
            </p>
          ) : (
            <OlderBackup backup={backup} />
          )}
          {phraseOnly && (
            <p className="form-hint" data-testid="listed-backup-opens-with">
              {t("settings.backups.listedOpensWith")}
            </p>
          )}
          <Problem text={model.error} testId="listed-backup-error" />
          {!inApp && canRestore && (
            <DashButton variant="filledBlue" size="large" fill data-testid="listed-backup-restore" disabled={model.working || !known} onClick={onRestore}>
              {t("settings.backups.restore")}
            </DashButton>
          )}
          <DashButton variant="tintedBlue" size="large" fill data-testid="listed-backup-save" disabled={model.working} onClick={() => void model.share(backup, restored)}>
            {t("settings.backups.saveCopy")}
          </DashButton>
        </>
      )}
    </Sheet>
  );
}
