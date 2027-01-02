// Settings ▸ Backups and Advanced ▸ Export for Dash Core (QT-106…110, QT-116).

import { useQueryClient } from "@tanstack/react-query";
import { useEffect, useId, useState, type ComponentProps } from "react";
import type { BackupSummary, WalletSummary } from "../../api/generated/types";
import { backupsQuery, keys, useAutomaticBackupFailures, useAutomaticBackups, useBackend, useBackupDirectory, useBackupPolicy, useKnownBackups, useLockStatus, useRestored, useWallets } from "../../api/queries";
import { useLaunch } from "../../app/App";
import { chooseFilePath, fileErrorText } from "../../app/files";
import { noteKeepFileRead } from "../../app/keepFile";
import { keptAcrossLock, useAcrossLock } from "../../app/acrossLock";
import { downloadFailureText, importAfterQuestion } from "../../app/downloadAnswer";
import { phraseNotBackedUp, usePhraseBackups } from "../../app/phraseBackup";
import { CaptureGuard, ui, useSecretScreen, useUi } from "../../app/ui";
import { useKeysAreItsBackup, usePhraseOnly } from "../../app/useDeviceUnlock";
import { DashButton } from "../../components/basics";
import { ActionOnPhone, ChoiceOnPhone, RowIcon } from "../../components/adaptive";
import { useCompact } from "../../app/layout";
import { CopyValue, DetailRow } from "../../components/detail";
import { NewPassphraseForm, PassphrasePrompt } from "../../components/passphrase";
import { ProtectionPending, ProtectionText } from "../../components/phrase";
import { Sheet } from "../../components/sheet";
import { WalletName, walletNamePart } from "../../components/walletName";
import { detailDate } from "../../format/tx";
import { shownName } from "../../format/accounts";
import { walletDisplayName } from "../../format/walletName";
import { formatLocale, useT } from "../../i18n";
import { failureText, useModel } from "../../onboarding/model";
import { BackupModel, coreExportNote, deletedByKeep, ExportModel, FilesText, folderErrorText, ImportFileModel, ImportKeysModel, isCoreFile, keepAsks, KEY_KINDS, saysHowToCopy, type ImportDone, type KeyKind } from "../../settings/files";
import { needsItsKeys } from "../../app/needsItsKeys";
import { useLockTimer } from "../LockScreen";
import { BackupOutcome } from "./BackupOutcome";
import { ListedBackupsCard, ListedBackupSheet } from "./ListedBackups";
import { Done, Hint, pendingText, Problem, SettingsCard } from "./parts";
import { canPickFiles, device } from "../../app/device";
import { useEmptied } from "../../app/emptiedField";

type BackupsSheet = { kind: "backup" | "export"; wallet: WalletSummary } | { kind: "listed"; backup: BackupSummary; restored?: boolean } | { kind: "importFile"; listed?: BackupSummary; before?: string[] } | { kind: "importKeys" } | null;

/** A sheet whose file was being written or read, or whose result was up, when the vault locked:
 * it opens again with the same model after the unlock, so where the file went, or why it failed,
 * is still said (app/acrossLock.ts). */
type Kept<M> = { sheet: NonNullable<BackupsSheet>; model: M };
const SLOT = "settings-backups";
const EXPORT_SLOT = "settings-core-export";

function useKeptSheet<M>(sheet: NonNullable<BackupsSheet>, make: () => M, holds: (m: M) => boolean, end?: (m: M) => void): M {
  const slot = sheet.kind === "export" ? EXPORT_SLOT : SLOT;
  return useAcrossLock<Kept<M>>(slot, () => ({ sheet, model: make() }), (k) => holds(k.model), end && ((k) => end(k.model))).model;
}

const KEEP_CHOICES = Array.from({ length: 11 }, (_, i) => i);

function WalletFileCard({ kind, own, activeWalletId, onOpen }: {
  kind: "backup" | "export";
  own: WalletSummary[];
  activeWalletId: string | null;
  onOpen: (wallet: WalletSummary) => void;
}) {
  const t = useT();
  const asked = useUi((s) => s.backupsAsked);
  const [selection, setSelection] = useState<{ activeWalletId: string | null; asked: number; walletId: string | null }>({ activeWalletId, asked, walletId: null });
  if (selection.activeWalletId !== activeWalletId || selection.asked !== asked) setSelection({ activeWalletId, asked, walletId: null });
  const id = useId();
  const chosen = own.find((w) => w.walletId === selection.walletId) ?? own.find((w) => w.walletId === activeWalletId) ?? own[0];
  const backup = kind === "backup";
  return (
    <SettingsCard title={backup ? t("settings.backups.cardBackupTitle") : t("settings.backups.cardExportTitle")} testId={`settings-${kind}-card`}>
      {own.length > 1 && (
        <ChoiceOnPhone
          title={t("settings.backups.wallet")}
          icon="wallet"
          tone="green"
          choices={own.map((w) => ({ value: w.walletId, label: walletDisplayName(w), testId: `settings-${kind}-wallet-${w.walletId.slice(0, 8)}` }))}
          current={chosen?.walletId ?? ""}
          onPick={(walletId) => setSelection({ activeWalletId, asked, walletId })}
          testId={`settings-${kind}-wallet`}
        >
        <div className="settings-row">
          <label className="settings-row-title" htmlFor={id}>
            {t("settings.backups.wallet")}
          </label>
          <select
            id={id}
            className="settings-select verbatim"
            data-testid={`settings-${kind}-wallet`}
            value={chosen?.walletId ?? ""}
            onChange={(event) => setSelection({ activeWalletId, asked, walletId: event.target.value })}
          >
            {own.map((wallet) => (
              <option key={wallet.walletId} value={wallet.walletId}>
                {shownName(wallet, own)}
              </option>
            ))}
          </select>
        </div>
        </ChoiceOnPhone>
      )}
      {chosen ? (
        <div className="card-actions">
          {backup ? (
            <ActionOnPhone icon="backup" variant="filledBlue" data-testid="settings-backup" onClick={() => onOpen(chosen)}>
              {t("settings.backups.backUp")}
            </ActionOnPhone>
          ) : (
            <ActionOnPhone icon="fileOut" tone="gray" variant="tintedBlue" data-testid="settings-export" onClick={() => onOpen(chosen)}>
              {t("settings.backups.exportCore")}
            </ActionOnPhone>
          )}
        </div>
      ) : (
        <Hint>{backup ? t("settings.backups.noWalletToBackUp") : t("settings.backups.noWalletToExport")}</Hint>
      )}
    </SettingsCard>
  );
}

export function CoreExportCard({ activeWalletId }: { activeWalletId: string | null }) {
  const own = (useWallets().data ?? []).filter((wallet) => !wallet.watchOnly);
  const [wallet, setWallet] = useState(() => {
    const sheet = keptAcrossLock<Kept<unknown>>(EXPORT_SLOT)?.sheet;
    return sheet?.kind === "export" ? sheet.wallet : null;
  });
  return (
    <>
      <WalletFileCard kind="export" own={own} activeWalletId={activeWalletId} onOpen={setWallet} />
      {wallet && <ExportSheet wallet={wallet} onClose={() => setWallet(null)} />}
    </>
  );
}

export function BackupsTab({ activeWalletId }: { activeWalletId: string | null }) {
  const client = useQueryClient();
  const t = useT();
  const wallets = useWallets();
  const [sheet, setSheet] = useState<BackupsSheet>(() => keptAcrossLock<Kept<unknown>>(SLOT)?.sheet ?? null);
  const restoreOnly = useRestored().data === true;
  const own = (wallets.data ?? []).filter((w) => !w.watchOnly);
  const phraseOnly = usePhraseOnly();
  const openListed = (backup: BackupSummary, restored = false) => setSheet({ kind: "listed", backup, restored });
  return (
    <>
      {phraseOnly && <PhraseCard wallet={own.find((w) => w.walletId === activeWalletId) ?? own[0]} />}
      {phraseOnly === false && <WalletFileCard kind="backup" own={own} activeWalletId={activeWalletId} onOpen={(wallet) => setSheet({ kind: "backup", wallet })} />}
      {phraseOnly === false && <AutomaticBackupsCard names={new Map((wallets.data ?? []).map((w) => [w.walletId, shownName(w, wallets.data ?? [])]))} own={own} onBackUp={(wallet) => setSheet({ kind: "backup", wallet })} />}
      {phraseOnly !== null && device.info.mobile && <ListedBackupsCard onOpen={(b) => openListed(b)} />}
      {!restoreOnly && (
        <SettingsCard title={t("settings.backups.cardImportTitle")} testId="settings-import-card">
          <div className="card-actions">
            {canPickFiles() && (
              <ActionOnPhone icon="fileIn" variant="tintedBlue" data-testid="settings-import-file" onClick={() => setSheet({ kind: "importFile" })}>
                {t("settings.backups.importFile")}
              </ActionOnPhone>
            )}
            <ActionOnPhone icon="key" tone="gray" variant="tintedBlue" data-testid="settings-import-keys" onClick={() => setSheet({ kind: "importKeys" })}>
              {t("settings.backups.importKeys")}
            </ActionOnPhone>
          </div>
        </SettingsCard>
      )}
      {sheet?.kind === "backup" && <BackupSheet wallet={sheet.wallet} onClose={() => setSheet(null)} />}
      {sheet?.kind === "listed" && <KeptListedSheet key={sheet.backup.path} backup={sheet.backup} restored={sheet.restored} canRestore={!restoreOnly} onRestore={() => setSheet({ kind: "importFile", listed: sheet.backup, before: client.getQueryData<BackupSummary[]>(keys.backups)?.map((b) => b.path) })} onClose={() => setSheet(null)} />}
      {sheet?.kind === "importFile" && !restoreOnly && <ImportFileSheet listed={sheet.listed} before={sheet.before} onSaveCopy={openListed} onClose={() => setSheet(null)} />}
      {sheet?.kind === "importKeys" && !restoreOnly && <ImportKeysSheet onClose={() => setSheet(null)} />}
    </>
  );
}

/** In the place of a wallet's backup files where only its phrase brings it back. */
function PhraseCard({ wallet }: { wallet: WalletSummary | undefined }) {
  const t = useT();
  const unchecked = phraseNotBackedUp(usePhraseBackups(), wallet);
  if (!wallet) return null;
  return (
    <SettingsCard title={t("settings.backups.cardBackupTitle")} testId="settings-phrase-card">
      <Hint>{t(needsItsKeys(wallet) ? "settings.backups.keysOnly" : "settings.backups.phraseOnly")}</Hint>
      {needsItsKeys(wallet) && <Hint testId="settings-backups-keys-lost">{t("settings.backups.keysLost")}</Hint>}
      {wallet.hasMnemonic && <div className="card-actions">
        <ActionOnPhone icon="key" variant="filledBlue" data-testid="settings-backups-phrase" onClick={() => ui.set({ dialog: "recoveryPhrase", recoveryWallet: wallet.walletId, recoveryBackup: unchecked })}>
          {t(unchecked ? "settings.security.backUpPhrase" : "settings.security.showPhrase")}
        </ActionOnPhone>
      </div>}
    </SettingsCard>
  );
}

function AutomaticBackupsCard({ names, own, onBackUp }: { names: Map<string, string>; own: WalletSummary[]; onBackUp: (wallet: WalletSummary) => void }) {
  const backend = useBackend();
  const client = useQueryClient();
  const policy = useBackupPolicy();
  const directory = useBackupDirectory();
  const backups = useAutomaticBackups();
  const known = useKnownBackups();
  const [problem, setProblem] = useState<string | null>(null);
  const t = useT();
  const [folderProblem, setFolderProblem] = useState<string | null>(null);
  // A phone's backups stay in the app's own storage: no folder or path to show.
  const paths = device.info.capabilities.fileManager;
  const compact = useCompact();
  const showFolder = async () => {
    setFolderProblem(null);
    try {
      await backend.openBackupDirectory();
    } catch (e) {
      setFolderProblem(folderErrorText(e));
    }
  };
  /** A lower count waiting for its confirmation: it deletes files at each wallet's next automatic backup (D30, D47). */
  const [asking, setAsking] = useState<{ keep: number; deleted: number | null } | null>(null);
  const [saving, setSaving] = useState(false);
  const id = useId();
  const setKeep = async (keep: number) => {
    setProblem(null);
    setSaving(true);
    try {
      await backend.setBackupPolicy(keep);
    } catch (e) {
      setProblem(failureText(e));
    }
    await client.invalidateQueries({ queryKey: keys.backupsAll });
    setSaving(false);
    setAsking(null);
  };
  const choose = (keep: number) => {
    // A count that may delete backups asks first: every count lower than the current one, even when
    // the list shows nothing to delete (D42), and from Off any count the list doesn't show deletes
    // none (D47). Off itself deletes nothing. A list still being read is not counted (D30), nor is
    // an old one after a failed read.
    const list = backups.isFetching ? undefined : known;
    if (!keepAsks(policy.isError ? null : (policy.data?.keep ?? 0), keep, list)) return void setKeep(keep);
    setAsking({ keep, deleted: deletedByKeep(list, keep) });
  };
  return (
    <SettingsCard title={t("settings.backups.cardAutomaticTitle")} testId="settings-automatic-backups">
      <AutomaticBackupFailures own={own} onBackUp={onBackUp} />
      <ChoiceOnPhone
        title={t("settings.backups.keep")}
        icon="backup"
        tone="gray"
        choices={KEEP_CHOICES.map((n) => ({ value: n, label: n === 0 ? t("settings.backups.keepOff") : n.toLocaleString(formatLocale(undefined)), testId: `settings-backup-keep-${n}` }))}
        current={policy.data?.keep ?? -1}
        value={policy.data ? undefined : ""}
        onPick={choose}
        disabled={!policy.data || saving}
        testId="settings-backup-keep"
      >
      <div className="settings-row">
        <label className="settings-row-title" htmlFor={`${id}-keep`}>
          {t("settings.backups.keepForEachWallet")}
        </label>
        <select
          id={`${id}-keep`}
          className="settings-select"
          data-testid="settings-backup-keep"
          value={policy.data?.keep ?? ""}
          disabled={!policy.data || saving}
          onChange={(e) => choose(Number(e.target.value))}
        >
          {KEEP_CHOICES.map((n) => (
            <option key={n} value={n}>
              {n === 0 ? t("settings.backups.keepNoneOff") : n}
            </option>
          ))}
        </select>
      </div>
      </ChoiceOnPhone>
      <Problem text={problem ?? (policy.isError ? failureText(policy.error) : null)} testId="settings-backup-policy-error" />
      {asking && (
        <Sheet title={FilesText.keepTitle} width="small" testId="settings-backup-keep-sheet" closable={!saving} onClose={() => setAsking(null)}>
          <p className="sheet-warning" role="note">
            {FilesText.keepDeletes(asking.keep, asking.deleted, (paths && directory.data) || null)}
          </p>
          <div className="sheet-actions">
            <DashButton variant="tintedGray" data-autofocus disabled={saving} onClick={() => setAsking(null)}>
              {t("common.cancel")}
            </DashButton>
            <DashButton variant="plainRed" data-testid="settings-backup-keep-confirm" disabled={saving} onClick={() => void setKeep(asking.keep)}>
              {FilesText.keepConfirm(asking.keep)}
            </DashButton>
          </div>
        </Sheet>
      )}
      {paths && (
        <>
          <div className="settings-row" data-testid="settings-backup-folder">
            <span className="settings-row-title">{t("settings.backups.folder")}</span>
            <span className="settings-row-value">
              {directory.data ? <CopyValue value={directory.data} action={t("settings.backups.copyFolder")} mono /> : pendingText(directory)}
            </span>
          </div>
          <div className="card-actions">
            <ActionOnPhone icon="external" tone="gray" variant="tintedBlue" data-testid="settings-show-folder" onClick={() => void showFolder()}>
              {t("settings.backups.showFolder")}
            </ActionOnPhone>
          </div>
          <Problem text={folderProblem} testId="settings-show-folder-error" />
        </>
      )}
      {known?.length === 0 && <Hint>{t("settings.backups.noAutomaticYet")}</Hint>}
      {backups.data && backups.data.length > 0 && !device.info.mobile && (
        <ul className="settings-backup-list" data-testid="settings-backup-list">
          {backups.data.map((b) => {
            const name = <WalletName className="verbatim" name={names.get(b.walletId) ?? `${b.walletId.slice(0, 8)}…`} />;
            const when = detailDate(new Date(b.createdAt * 1000), backend.locale);
            // A phone: a row of the group, the date its title and the wallet its value, on the group's text edge.
            return compact ? (
              <li key={b.path} className="settings-backup ph-item ph-row">
                <RowIcon name="document" tone="gray" />
                <span className="ph-item-title">{when}</span>
                <span className="ph-item-value">{name}</span>
              </li>
            ) : (
              <li key={b.path} className="settings-backup">
                <span>
                  {name} · {when}
                </span>
                {paths && <CopyValue value={b.path} action={t("settings.backups.copyBackupPath")} mono />}
              </li>
            );
          })}
        </ul>
      )}
      {backups.isError && <Problem text={failureText(backups.error)} testId="settings-backup-list-error" />}
    </SettingsCard>
  );
}

/** Each wallet whose latest automatic backup failed, until one succeeds (issue 340). */
function AutomaticBackupFailures({ own, onBackUp }: { own: WalletSummary[]; onBackUp: (wallet: WalletSummary) => void }) {
  const t = useT();
  const backend = useBackend();
  const failures = useAutomaticBackupFailures();
  return (failures.data ?? []).map(({ walletId, failedAt }) => {
    const wallet = own.find((w) => w.walletId === walletId);
    if (!wallet) return null;
    const date = detailDate(new Date(failedAt * 1000), backend.locale);
    return (
      <div key={walletId} className="settings-backup-failed" data-testid="settings-backup-failed">
        <p className="settings-backup-failed-title">{t("settings.backups.automaticFailed.title")}</p>
        <p>{t.rich("settings.backups.automaticFailed.body", { wallet: <span className="verbatim">{walletNamePart(shownName(wallet, own))}</span>, date })}</p>
        <DashButton variant="filledBlue" size="small" data-testid="settings-backup-failed-back-up" onClick={() => onBackUp(wallet)}>
          {t("settings.backups.backUp")}
        </DashButton>
      </div>
    );
  });
}

function BackupSheet({ wallet, onClose }: { wallet: WalletSummary; onClose: () => void }) {
  const t = useT();
  const backend = useBackend();
  const lock = useLockStatus();
  const displayName = shownName(wallet, useWallets().data ?? []);
  const model = useKeptSheet({ kind: "backup", wallet }, () => new BackupModel(backend, () => backend.now()), (m) => m.working || m.done !== null || m.error !== null);
  useModel(model);
  const encrypted = lock.data?.encrypted !== false;
  useReadListAgain(model);
  return (
    <Sheet
      title={t.rich("settings.backups.sheetTitle", { wallet: <WalletName className="verbatim" name={displayName} /> })}
      width="medium"
      testId="settings-backup-sheet"
      focusKey={String(!!model.done)}
      closable={!model.working}
      onClose={onClose}
    >
      {model.done ? (
        <BackupOutcome model={model} onClose={onClose} />
      ) : encrypted ? (
        <>
          <p className="sheet-text">{FilesText.backupUnlocked}</p>
          <Problem text={model.error} testId="settings-backup-error" />
          <DashButton
            variant="filledBlue"
            size="large"
            fill
            data-autofocus
            data-testid="settings-backup-write"
            disabled={model.working}
            onClick={() => void model.backup(wallet.walletId, wallet.name, null, null)}
          >
            {t("settings.backups.writeBackup")}
          </DashButton>
        </>
      ) : (
        <>
          <p className="sheet-text">{FilesText.backupPassphraseHint}</p>
          <NewPassphraseForm
            testId="settings-backup-passphrase"
            error={model.error}
            submitLabel={t("settings.backups.writeBackup")}
            onEdit={() => model.edited()}
            onSubmit={(text, confirmation) => model.backup(wallet.walletId, wallet.name, text, confirmation)}
          />
        </>
      )}
    </Sheet>
  );
}

/** No wallet added yet. */
const NONE: readonly string[] = [];

/** `onSaveCopy`: the wallet came from a backup inside the app, which goes with it. */
function DoneLines({ done, keepFile, busy = false, onSaveCopy, onClose }: { done: ImportDone; keepFile: boolean; busy?: boolean; onSaveCopy?: () => void; onClose: () => void }) {
  const t = useT();
  return (
    <>
      {done.lines.map((l, i) => (
        <Done key={l} text={l} testId={`settings-import-done-${i}`} />
      ))}
      {keepFile && (
        <p className="sheet-warning" role="status" data-testid="settings-import-keep-file">
          {t(onSaveCopy ? "settings.backups.inAppOnly" : "settings.backups.keysOnly")}
        </p>
      )}
      {keepFile && onSaveCopy && (
        <DashButton variant="filledBlue" size="large" fill data-testid="settings-import-save-copy" disabled={busy} onClick={onSaveCopy}>
          {t("settings.backups.saveCopy")}
        </DashButton>
      )}
      <DashButton variant={keepFile && onSaveCopy ? "tintedBlue" : "filledBlue"} size="large" fill data-autofocus data-testid="settings-import-close" disabled={busy} onClick={onClose}>
        {t("settings.backups.done")}
      </DashButton>
    </>
  );
}

/** The list was read before `model` wrote its file, or before the file went. */
function useReadListAgain(model: BackupModel) {
  const client = useQueryClient();
  const { listStale } = model;
  useEffect(() => {
    if (listStale > 0) void client.invalidateQueries({ queryKey: keys.backupsAll });
  }, [listStale, client]);
}

function KeptListedSheet({ backup, restored, ...props }: Omit<ComponentProps<typeof ListedBackupSheet>, "model">) {
  const backend = useBackend();
  const model = useKeptSheet({ kind: "listed", backup, restored }, () => new BackupModel(backend, () => backend.now()), (m) => m.working || m.done !== null || m.error !== null);
  useModel(model);
  useReadListAgain(model);
  return <ListedBackupSheet backup={backup} restored={restored} model={model} {...props} />;
}

/** `listed`: a backup from the app's own list, opened at once; there is no other file to choose then. `before`: the paths
 * of all in that list at the time. */
function ImportFileSheet({ listed, before, onSaveCopy, onClose }: { listed?: BackupSummary; before?: string[]; onSaveCopy: (backup: BackupSummary, restored: boolean) => void; onClose: () => void }) {
  const backend = useBackend();
  const client = useQueryClient();
  const { network } = useLaunch();
  const model = useKeptSheet({ kind: "importFile", listed, before }, () => new ImportFileModel(backend, network.dirName), (m) => m.step === "working" || m.step === "done", (m) => m.reset());
  useModel(model);
  const [path, setPath] = useState("");
  const [passphrase, setPassphrase] = useState("");
  const passphraseField = useEmptied<HTMLInputElement>(passphrase);
  const [name, setName] = useState("");
  const [browsing, setBrowsing] = useState(false);
  const id = useId();
  const plan = model.plan;
  const keepFile = useKeysAreItsBackup(model.done?.walletIds ?? NONE);
  const close = () => {
    // Its file is still only inside the app: Home goes on saying so.
    if (keepFile && model.done && !model.fromApp) noteKeepFileRead(model.done.walletIds);
    onClose();
  };
  // Done once it is known whether the file must be kept: the sheet does not close before that.
  const step = model.step === "done" && keepFile === null ? "working" : model.step;
  const confirming = step === "confirming";
  const working = browsing || confirming || step === "inspecting" || step === "working";
  const focusStep = step === "confirming" || step === "inspecting" ? "path" : step;
  const t = useT();
  // The system's open dialog fills the path; a cancel leaves it as it was.
  const browse = async () => {
    if (working) return;
    setBrowseProblem(null);
    model.clearError();
    setBrowsing(true);
    const generation = model.generation;
    try {
      const chosen = await chooseFilePath(backend, "walletFile", false, null);
      // The sheet went while the picker was open (a lock): a phone's copy goes too.
      if (chosen !== null && generation !== model.generation) void backend.forgetPickedFile(chosen).catch(() => undefined);
      else if (chosen !== null) {
        setPath(chosen);
        model.noteChosen(chosen);
      }
    } catch (e) {
      setBrowseProblem(fileErrorText(e));
    } finally {
      setBrowsing(false);
    }
  };
  const [browseProblem, setBrowseProblem] = useState<string | null>(null);
  const [asking, setAsking] = useState(false);
  /** The backup the app made after the restore, which today's passphrase opens. Else the file it came from, unless
   * that one made room for another. */
  const saveCopy = async (from: BackupSummary) => {
    setAsking(true);
    const now = await client.fetchQuery({ ...backupsQuery(backend), staleTime: 0 }).catch(() => [from]);
    const own = now.filter((b) => b.walletId === from.walletId);
    const copy = own.find((b) => b.automatic && before && !before.includes(b.path)) ?? own.find((b) => b.path === from.path) ?? own[0] ?? from;
    onSaveCopy(copy, copy.path === from.path);
  };
  useEffect(() => {
    if (listed === undefined || model.step !== "path") return;
    void model.inspectListed(listed.path);
  }, [listed, model]);
  return (
    <Sheet title={t(listed === undefined ? "settings.backups.importFileTitle" : "settings.backups.restoreListedTitle")} width="medium" testId="settings-import-file-sheet" focusKey={focusStep} closable={!working && !asking} onClose={close}>
      {listed !== undefined && step === "path" && <Problem text={model.error} testId="settings-import-error" />}
      {listed === undefined && (step === "path" || confirming || step === "inspecting") && (
        <form
          className="secret-form"
          onSubmit={async (e) => {
            e.preventDefault();
            setBrowseProblem(null);
            const confirmed = await model.inspect(path);
            if (confirmed !== null) setPath(confirmed);
          }}
        >
          {/* A phone picks the file; a computer can also type its path. */}
          {!device.info.capabilities.fileManager ? (
            <DashButton variant="tintedBlue" size="large" fill data-testid="settings-import-browse" disabled={working} onClick={() => void browse()}>
              {path ? path.split(/[\\/]/).pop() : t("settings.backups.browse")}
            </DashButton>
          ) : <div className="form-field">
            <label htmlFor={`${id}-path`}>{t("settings.backups.filePathLabel")}</label>
            <span className="amount-entry">
              <input id={`${id}-path`} className="mono" data-testid="settings-import-path" data-autofocus autoComplete="off" spellCheck={false} disabled={working} value={path} onChange={(e) => setPath(e.target.value)} />
              <DashButton variant="tintedBlue" size="small" data-testid="settings-import-browse" disabled={working} onClick={() => void browse()}>
                {t("settings.backups.browse")}
              </DashButton>
            </span>
          </div>}
          {confirming && (
            <p className="form-hint" role="status" data-testid="settings-import-confirming">
              {t("settings.backups.confirmInDialog")}
            </p>
          )}
          <Problem text={browseProblem ?? model.error} testId="settings-import-error" />
          <DashButton type="submit" variant="filledBlue" size="large" fill data-testid="settings-import-inspect" disabled={working || (!device.info.capabilities.fileManager && !model.isChosen(path))}>
            {confirming ? t("settings.backups.confirmingFile") : t("settings.backups.continue")}
          </DashButton>
        </form>
      )}
      {(step === "details" || step === "working") && plan && (
        <form
          className="secret-form"
          onSubmit={(e) => {
            e.preventDefault();
            const p = plan.passphrase ? passphrase : null;
            const problem = model.problem(p, name);
            if (problem) {
              setPassphrase("");
              return model.refuse(problem);
            }
            void importAfterQuestion(backend, async () => {
              setPassphrase("");
              await model.run(p, name);
              return !!model.done?.walletIds.length;
            }).catch((e: unknown) => model.refuse(downloadFailureText(e)));
          }}
        >
          <p className="sheet-text" data-testid="settings-import-kind">
            {plan.summary}
          </p>
          {plan.refusal ? (
            <p className="sheet-warning" role="alert" data-testid="settings-import-refusal">
              {plan.refusal}
            </p>
          ) : (
            <>
              {saysHowToCopy(plan.kind) && (
                <p className="form-hint" role="note" data-testid="settings-import-copy">
                  {t("settings.backups.files.walletDatCopy")}
                </p>
              )}
              {isCoreFile(plan.kind) && (
                <p className="form-hint" role="note" data-testid="settings-import-also-in-core">
                  {FilesText.alsoInCore}
                </p>
              )}
              {plan.passphrase && (
                <div className="form-field">
                  <CaptureGuard />
                  <label htmlFor={`${id}-pass`}>{plan.passphrase}</label>
                  <input
                    ref={passphraseField}
                    id={`${id}-pass`}
                    type="password"
                    autoComplete="off"
                    data-testid="settings-import-passphrase"
                    data-autofocus
                    value={passphrase}
                    onChange={(e) => setPassphrase(e.target.value)}
                    aria-describedby={plan.kind === "dwBackup" && device.info.mobile ? `${id}-then` : undefined}
                  />
                  {plan.kind === "dwBackup" && device.info.mobile && (
                    <p id={`${id}-then`} className="form-hint" data-testid="settings-import-passphrase-then">
                      {t("onboarding.file.backupPassphraseHelp")}
                    </p>
                  )}
                </div>
              )}
              {plan.named && (
                <div className="form-field">
                  <label htmlFor={`${id}-name`}>{t("settings.backups.walletNameOptional")}</label>
                  <input id={`${id}-name`} data-testid="settings-import-name" autoComplete="off" maxLength={64} value={name} onChange={(e) => setName(e.target.value)} />
                </div>
              )}
            </>
          )}
          <Problem text={model.error} testId="settings-import-error" />
          <div className="sheet-actions">
            <DashButton variant="tintedGray" data-testid="settings-import-back" disabled={working} onClick={() => (listed === undefined ? model.back() : close())}>
              {t("settings.backups.back")}
            </DashButton>
            {!plan.refusal && (
              <DashButton type="submit" variant="filledBlue" data-testid="settings-import-run" disabled={working}>
                {plan.kind === "dwBackup" ? t("settings.backups.restore") : t("settings.backups.importAction")}
              </DashButton>
            )}
          </div>
        </form>
      )}
      {step === "done" && model.done && <DoneLines done={model.done} keepFile={keepFile === true} busy={asking} onSaveCopy={listed && (() => void saveCopy(listed))} onClose={close} />}
    </Sheet>
  );
}

function ImportKeysSheet({ onClose }: { onClose: () => void }) {
  const t = useT();
  const backend = useBackend();
  const model = useKeptSheet({ kind: "importKeys" }, () => new ImportKeysModel(backend), (m) => m.working || m.done !== null);
  useModel(model);
  const [kind, setKind] = useState<KeyKind>("hdSeed");
  const [text, setText] = useState("");
  const keysField = useEmptied<HTMLTextAreaElement>(text);
  const [name, setName] = useState("");
  const id = useId();
  const keepFile = useKeysAreItsBackup(model.done?.walletIds ?? NONE);
  // As in the file's sheet: done once it is known whether the keys must be kept.
  const done = model.done !== null && keepFile !== null;
  const working = model.working || (model.done !== null && !done);
  // A seed or a private key: the sheet stays empty until the window is kept out of screen captures (D15, D27).
  const protection = useSecretScreen();
  const drawn = protection === "on" || protection === "unavailable";
  const close = () => {
    if (drawn && keepFile && model.done) noteKeepFileRead(model.done.walletIds);
    onClose();
  };
  return (
    <Sheet title={t("settings.backups.importKeysTitle")} width="medium" testId="settings-import-keys-sheet" focusKey={`${done} ${protection}`} closable={!working} onClose={close}>
      {!drawn ? (
        <ProtectionPending protection={protection} failedText={ProtectionText.failedKeys} />
      ) : model.done && done ? (
        <DoneLines done={model.done} keepFile={keepFile === true} onClose={close} />
      ) : (
        <>
        <form
          className="secret-form"
          onSubmit={(e) => {
            e.preventDefault();
            const raw = text;
            const problem = model.problem(kind, raw, name);
            if (problem) {
              setText("");
              return model.refuse(problem);
            }
            void importAfterQuestion(backend, async () => {
              setText("");
              await model.run(kind, raw, name);
              return model.done !== null;
            }).catch((e: unknown) => model.refuse(downloadFailureText(e)));
          }}
        >
          <div className="segmented segments-wrap" role="group" aria-label={t("settings.backups.keyKindGroup")}>
            {KEY_KINDS.map((k) => (
              <button key={k.kind} type="button" className="segment" data-testid={`settings-keys-${k.kind}`} aria-pressed={kind === k.kind} onClick={() => setKind(k.kind)}>
                {k.label}
              </button>
            ))}
          </div>
          <p id={`${id}-also-in-core`} className="form-hint" role="note" data-testid="settings-keys-also-in-core">
            {FilesText.alsoInCore}
          </p>
          <div className="form-field">
            <label htmlFor={`${id}-keys`}>{kind === "hdSeed" ? t("settings.backups.hdSeedHexField") : KEY_KINDS.find((k) => k.kind === kind)!.label}</label>
            <textarea
              ref={keysField}
              id={`${id}-keys`}
              className="mono settings-textarea"
              data-testid="settings-keys-text"
              aria-describedby={`${id}-also-in-core`}
              data-autofocus
              autoComplete="off"
              spellCheck={false}
              rows={kind === "descriptors" ? 6 : 2}
              value={text}
              onChange={(e) => setText(e.target.value)}
            />
          </div>
          <div className="form-field">
            <label htmlFor={`${id}-name`}>{t("settings.backups.walletNameOptional")}</label>
            <input id={`${id}-name`} data-testid="settings-keys-name" autoComplete="off" maxLength={64} value={name} onChange={(e) => setName(e.target.value)} />
          </div>
          <Problem text={model.error} testId="settings-keys-error" />
          <DashButton type="submit" variant="filledBlue" size="large" fill data-testid="settings-keys-import" disabled={working}>
            {t("settings.backups.importAction")}
          </DashButton>
        </form>
        </>
      )}
    </Sheet>
  );
}

function ExportSheet({ wallet, onClose }: { wallet: WalletSummary; onClose: () => void }) {
  const t = useT();
  const backend = useBackend();
  const displayName = shownName(wallet, useWallets().data ?? []);
  const model = useKeptSheet(
    { kind: "export", wallet },
    () => new ExportModel(backend, () => backend.now(), wallet.walletId, wallet.name),
    (m) => m.step === "working" || m.step === "done",
    (m) => m.cancel(),
  );
  useModel(model);
  useLockTimer(model.lock);
  useEffect(() => {
    if (model.step === "loading") void model.load();
  }, [model]);
  const { format } = model;
  return (
    <Sheet
      title={t.rich("settings.backups.exportSheetTitle", { wallet: <WalletName className="verbatim" name={displayName} /> })}
      width="medium"
      testId="settings-export-sheet"
      focusKey={model.step}
      closable={!model.busy}
      onClose={onClose}
    >
      {model.step === "loading" && (
        <p className="sheet-text" role="status">
          {t("settings.backups.checking")}
        </p>
      )}
      {(model.step === "confirm" || model.step === "working") && (
        <>
          <div className="segmented segments-wrap" role="group" aria-label={t("settings.backups.fileFormat")}>
            <button type="button" className="segment" data-testid="settings-export-dumpwallet" aria-pressed={format === "dumpWallet"} disabled={model.busy} onClick={() => model.choose("dumpWallet")}>
              {t("settings.backups.formats.dumpWallet")}
            </button>
            <button
              type="button"
              className="segment"
              data-testid="settings-export-descriptors"
              aria-pressed={format === "importDescriptorsJson"}
              disabled={model.busy} onClick={() => model.choose("importDescriptorsJson")}
            >
              {t("settings.backups.formats.descriptors")}
            </button>
            <button type="button" className="segment" data-testid="settings-export-walletdat" aria-pressed={format === "walletDat"} disabled={model.busy} onClick={() => model.choose("walletDat")}>
              {t("settings.backups.formats.walletDat")}
            </button>
          </div>
          <p className="sheet-warning" role="note">
            {FilesText.exportWarning}
          </p>
          {model.warnings.map((w) => (
            <p key={w} className="sheet-warning" data-testid={`settings-export-warning-${w}`}>
              {FilesText.warnings[w]}
            </p>
          ))}
          <p className="sheet-warning" role="note" data-testid="settings-export-core-note">
            {coreExportNote(format)}
          </p>
          {model.encrypted ? (
            <PassphrasePrompt
              testId="settings-export-passphrase"
              pinOnly
              error={model.message}
              busy={model.busy}
              disabled={model.lock.blocked}
              submitLabel={t("settings.backups.exportAction")}
              onSubmit={(p) => model.export(p)}
            />
          ) : (
            <>
              <Problem text={model.error} testId="settings-export-error" />
              {/* No autofocus: Enter on opening must not write the keys out (D35). */}
              <DashButton variant="filledBlue" size="large" fill data-testid="settings-export-confirm" disabled={model.busy} onClick={() => void model.export("")}>
                {t("settings.backups.exportAction")}
              </DashButton>
            </>
          )}
        </>
      )}
      {model.step === "done" && model.done && (
        <>
          <Done text={FilesText.exported(model.done.keyCount, model.done.path)} testId="settings-export-done" />
          {model.done.warnings.map((w) => (
            <p key={w} className="sheet-warning" data-testid={`settings-export-done-warning-${w}`}>
              {FilesText.warnings[w]}
            </p>
          ))}
          <p className="sheet-warning" role="note" data-testid="settings-export-done-keys">
            {FilesText.exportWarning}
          </p>
          <p className="sheet-warning" role="note" data-testid="settings-export-done-core-note">
            {coreExportNote(model.done.format)}
          </p>
          {device.info.capabilities.fileManager && (
            <dl className="detail-list card-l1">
              <DetailRow label={t("settings.backups.file")} testId="settings-export-path">
                <CopyValue value={model.done.path} action={t("settings.backups.copyExportPath")} mono />
              </DetailRow>
            </dl>
          )}
          <DashButton variant="filledBlue" size="large" fill data-autofocus data-testid="settings-export-close" onClick={onClose}>
            {t("settings.backups.done")}
          </DashButton>
        </>
      )}
    </Sheet>
  );
}
