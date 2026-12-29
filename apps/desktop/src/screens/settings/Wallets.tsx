// Settings ▸ Wallets (UX-SPEC §4.17, QT-101, QT-102, QT-114, IOS-110, IOS-111): U-02 D23's
// Wallet card grown into the list of every registered wallet (D17), with Open/Close, the startup
// list, Rename, Remove (D18), the extended public key and a watch-only wallet.

import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useId, useState, type ReactNode } from "react";
import type { NetworkInfo } from "../../api/generated/types";
import { keys, settledBalance, useBackend, useBalance, useIncomingTransfers, usePoolBalances, useQrMatrix, useRestored, useStayingBackups, useWallets } from "../../api/queries";
import { downloadFailureText, importAfterQuestion } from "../../app/downloadAnswer";
import { phraseNotBackedUp, usePhraseBackups } from "../../app/phraseBackup";
import { ui, useUi } from "../../app/ui";
import { usePhraseOnly } from "../../app/useDeviceUnlock";
import { useEmptied } from "../../app/emptiedField";
import { ActionOnPhone, CompactOnly, RegularOnly, SwitchRow } from "../../components/adaptive";
import { AmountText, Chip, DashButton } from "../../components/basics";
import { CopyValue, DetailRow } from "../../components/detail";
import { PassphrasePrompt } from "../../components/passphrase";
import { QrCode } from "../../components/qr";
import { Sheet } from "../../components/sheet";
import { WalletName, walletNamePart } from "../../components/walletName";
import { useDisplay } from "../../format/display";
import { homeBalance } from "../../format/homeBalance";
import { walletDisplayName, withoutRefusedNameCharacters } from "../../format/walletName";
import { useT } from "../../i18n";
import { UnfinishedSwaps, useUnfinishedSwaps } from "../../dex/unfinished";
import { failureText, useModel } from "../../onboarding/model";
import { accountOf } from "../../onboarding/trezorPath";
import { RemoveWalletModel, removeFundedKey, removeQuestionKey, WalletsModel, WalletsText, WatchOnlyModel, type WalletRow } from "../../settings/wallets";
import { useLockTimer } from "../LockScreen";
import { Done, Hint, Problem, SettingsCard, useBackupsStay } from "./parts";

type WalletSheet = { kind: "rename" | "remove" | "xpub"; row: WalletRow } | { kind: "watchOnly" } | null;

export function WalletsTab({ network }: { network: NetworkInfo }) {
  const t = useT();
  const backend = useBackend();
  const client = useQueryClient();
  const [model] = useState(() => new WalletsModel(backend));
  useModel(model);
  // Every wallet event refreshes the list too: the shell's list and this one move together.
  const wallets = useWallets();
  useEffect(() => void model.load(), [model, wallets.dataUpdatedAt]);
  const [sheet, setSheet] = useState<WalletSheet>(null);
  const backups = useStayingBackups();
  const restoreOnly = useRestored().data === true;
  const [notice, setNotice] = useState<string | null>(null);
  const refresh = () => void client.invalidateQueries({ queryKey: keys.wallets });
  const closeSheet = (message?: string) => {
    setSheet(null);
    if (message) setNotice(message);
    refresh();
  };
  // Read before a Remove sheet opens, so the sheet has its line from the start.
  useUnfinishedSwaps(wallets.data ?? [], network);
  return (
    <>
      <SettingsCard title={t("settings.wallets.title")} testId="settings-wallet">
        <div className="card-actions">
          <ActionOnPhone icon="plus" variant="filledBlue" data-testid="settings-add-wallet" onClick={() => ui.set({ onboarding: true })}>
            {t("settings.wallets.addWallet")}
          </ActionOnPhone>
          {!restoreOnly && (
            <ActionOnPhone icon="eye" tone="gray" variant="tintedBlue" data-testid="settings-add-watch-only" onClick={() => setSheet({ kind: "watchOnly" })}>
              {t("settings.wallets.addWatchOnly")}
            </ActionOnPhone>
          )}
          {/* A phone has each wallet's own Recovery phrase row below. */}
          <RegularOnly>
            <DashButton variant="tintedBlue" data-testid="settings-recovery-phrase" onClick={() => ui.set({ dialog: "recoveryPhrase", recoveryWallet: null, recoveryBackup: false })}>
              {t("settings.wallets.showPhrase")}
            </DashButton>
          </RegularOnly>
        </div>
      </SettingsCard>
      <SettingsCard title={t("settings.wallets.list")} testId="settings-wallets">
        <Done text={notice} testId="settings-wallets-notice" />
        <Problem text={model.error} testId="settings-wallets-error" />
        {model.fallback && <Hint>{WalletsText.noLoadStates}</Hint>}
        {model.loading ? (
          <p className="field-hint" role="status">
            {t("settings.wallets.loading")}
          </p>
        ) : (
          <ul className="settings-wallet-list" data-testid="settings-wallet-list">
            {model.rows.map((row) => (
              <WalletItem
                key={row.walletId}
                row={row}
                network={network}
                displayName={walletDisplayName(row)}
                model={model}
                onSheet={(kind) => setSheet({ kind, row })}
                onChanged={(message) => {
                  setNotice(message ?? null);
                  refresh();
                }}
              />
            ))}
          </ul>
        )}
      </SettingsCard>
      {sheet?.kind === "rename" && <RenameSheet row={sheet.row} model={model} onClose={closeSheet} />}
      {sheet?.kind === "remove" && <RemoveSheet row={sheet.row} displayName={walletDisplayName(sheet.row)} network={network} keepsBackups={backups ? backups.some((b) => b.walletId === sheet.row.walletId) : null} onClose={closeSheet} />}
      {sheet?.kind === "xpub" && <XpubSheet row={sheet.row} displayName={walletDisplayName(sheet.row)} onClose={() => setSheet(null)} />}
      {sheet?.kind === "watchOnly" && !restoreOnly && <WatchOnlySheet onClose={closeSheet} />}
    </>
  );
}

function WalletItem({
  row,
  network,
  displayName,
  model,
  onSheet,
  onChanged,
}: {
  row: WalletRow;
  network: NetworkInfo;
  displayName: string;
  model: WalletsModel;
  onSheet: (kind: "rename" | "remove" | "xpub") => void;
  onChanged: (message?: string) => void;
}) {
  const t = useT();
  const id = useId();
  const testId = `settings-wallet-${row.walletId.slice(0, 8)}`;
  const busy = model.busy !== null;
  const account = row.trezorPath === null ? null : accountOf(network.kind, row.trezorPath);
  const closeWallet = async () => {
    const closed = await model.close(row.walletId);
    if (ui.get().walletId === row.walletId && (closed || model.rows.some((w) => w.walletId === row.walletId && !w.loaded))) {
      ui.set({ walletId: null });
    }
    onChanged();
  };
  const closable = model.canClose(row);
  const removable = model.canRemove(row);
  const untickable = model.canUntickStartup(row);
  const cannotClose = row.loaded && !closable && !model.fallback;
  const hint =
    cannotClose && !removable
      ? WalletsText.openAnotherToCloseOrRemove
      : cannotClose
        ? WalletsText.openAnotherToClose
        : row.loaded && !removable
          ? WalletsText.openAnotherToRemove
          : null;
  const remove = (
    <ActionOnPhone variant="plainRed" size="small" data-testid={`${testId}-remove`} disabled={busy || !removable} onClick={() => onSheet("remove")}>
      {t("settings.wallets.remove")}
    </ActionOnPhone>
  );
  return (
    <li className="settings-wallet" data-testid={testId} aria-labelledby={`${id}-name`}>
      <div className="settings-wallet-head">
        <span id={`${id}-name`} className="settings-wallet-name">
          <WalletName name={displayName} />
        </span>
        {/* A phone has no open and closed wallets to tell apart, only one that is not open yet. */}
        {row.loaded ? (
          <RegularOnly>
            <span className="field-hint" data-testid={`${testId}-state`}>
              {t("settings.wallets.open")}
            </span>
          </RegularOnly>
        ) : (
          <span className="field-hint" data-testid={`${testId}-state`}>
            {t("settings.wallets.closed")}
          </span>
        )}
        {row.watchOnly && <Chip tone="info">{t(row.trezor ? "onboarding.hardware.name" : "settings.wallets.watchOnly")}</Chip>}
        {row.trezorPath && (
          <span className="field-hint" data-testid={`${testId}-account`}>
            {account !== null ? t("onboarding.hardware.accounts.named", { number: account }) : <bdi className="mono">{row.trezorPath}</bdi>}
          </span>
        )}
      </div>
      <RegularOnly>
        <span className="mono field-hint">{row.walletId}</span>
      </RegularOnly>
      {!model.fallback && (
        <RegularOnly>
          <SwitchRow
            data-testid={`${testId}-startup`}
            checked={row.loadOnStartup}
            disabled={busy || !untickable}
            aria-describedby={untickable ? undefined : `${id}-startup-why`}
            onChange={(e) => void model.setStartup(row.walletId, e.target.checked).then(() => onChanged())}
          >
            {t("settings.wallets.openAtStart")}
          </SwitchRow>
          {!untickable && (
            <span id={`${id}-startup-why`} className="field-hint" data-testid={`${testId}-startup-why`}>
              {WalletsText.oneOpensAtStart}
            </span>
          )}
        </RegularOnly>
      )}
      {/* The group names the wallet the buttons act on ("Remove…" of which wallet). */}
      <div className="settings-wallet-actions" role="group" aria-labelledby={`${id}-name`}>
        {!model.fallback &&
          (row.loaded ? (
            <RegularOnly>
              <DashButton
                variant="tintedGray"
                size="small"
                data-testid={`${testId}-close`}
                disabled={busy || !closable}
                title={closable ? undefined : WalletsText.openAnotherFirst}
                onClick={() => void closeWallet()}
              >
                {t("settings.wallets.closeWallet")}
              </DashButton>
            </RegularOnly>
          ) : (
            <ActionOnPhone icon="wallet" tone="green" chevron={false} variant="tintedBlue" size="small" data-testid={`${testId}-open`} disabled={busy} onClick={() => void model.open(row.walletId).then(() => onChanged())}>
              {t("settings.wallets.openWallet")}
            </ActionOnPhone>
          ))}
        <ActionOnPhone icon="pencil" variant="tintedGray" size="small" data-testid={`${testId}-rename`} disabled={busy || !row.loaded} onClick={() => onSheet("rename")}>
          {t("settings.wallets.rename")}
        </ActionOnPhone>
        {row.loaded && row.hasMnemonic && (
          <ActionOnPhone
            icon="key"
            variant="tintedGray"
            size="small"
            data-testid={`${testId}-phrase`}
            disabled={busy}
            onClick={() => ui.set({ dialog: "recoveryPhrase", recoveryWallet: row.walletId, recoveryBackup: false })}
          >
            {t("settings.wallets.phrase")}
          </ActionOnPhone>
        )}
        <ActionOnPhone icon="code" tone="gray" variant="tintedGray" size="small" data-testid={`${testId}-xpub`} disabled={busy || !row.loaded} onClick={() => onSheet("xpub")}>
          {t("settings.wallets.xpub")}
        </ActionOnPhone>
        <RegularOnly>{remove}</RegularOnly>
      </div>
      {hint && (
        <RegularOnly>
          <span className="field-hint">{hint}</span>
        </RegularOnly>
      )}
      {/* A phone's destructive row is a group of its own, under the wallet's. */}
      <CompactOnly>
        <div className="settings-wallet-danger">
          {remove}
          {row.loaded && !removable && <span className="field-hint">{WalletsText.openAnotherToRemove}</span>}
        </div>
      </CompactOnly>
    </li>
  );
}

function RenameSheet({ row, model, onClose }: { row: WalletRow; model: WalletsModel; onClose: (message?: string) => void }) {
  const t = useT();
  // A name an older build stored with refused characters is offered without them, so saving it works.
  const [name, setName] = useState(() => withoutRefusedNameCharacters(row.customName ?? ""));
  const id = useId();
  return (
    <Sheet title={t("settings.wallets.renameTitle")} width="small" testId="settings-rename-sheet" onClose={() => onClose()}>
      <form
        className="secret-form"
        onSubmit={(e) => {
          e.preventDefault();
          void model.rename(row.walletId, name).then((ok) => ok && onClose());
        }}
      >
        <div className="form-field">
          <label htmlFor={`${id}-name`}>{t("settings.wallets.name")}</label>
          <input id={`${id}-name`} className="verbatim" data-testid="settings-rename-field" data-autofocus autoComplete="off" maxLength={64} value={name} onChange={(e) => setName(e.target.value)} />
        </div>
        <Problem text={model.error} testId="settings-rename-error" />
        <DashButton type="submit" variant="filledBlue" size="large" fill data-testid="settings-rename-save" disabled={model.busy !== null}>
          {t("common.save")}
        </DashButton>
      </form>
    </Sheet>
  );
}

export function RemoveSheet({ row, displayName, network, keepsBackups = false, onClose }: { row: WalletRow; displayName: string; network: NetworkInfo; keepsBackups?: boolean | null; onClose: (message?: string) => void }) {
  const t = useT();
  const backend = useBackend();
  const [model] = useState(() => new RemoveWalletModel(backend, row.walletId, row.loaded));
  const keeps = useBackupsStay(keepsBackups);
  useModel(model);
  useLockTimer(model.lock);
  useEffect(() => {
    void model.load();
    return () => model.cancel();
  }, [model]);
  useEffect(() => {
    if (model.step === "done") {
      if (ui.get().walletId === row.walletId) ui.set({ walletId: null });
      onClose(WalletsText.removed(displayName));
    }
  }, [model.step, onClose, row, displayName]);
  if (model.step === "awaiting")
    return (
      <Sheet title={WalletsText.removeAwaitingTitle} width="medium" testId="settings-remove-sheet" focusKey="awaiting" closable={!model.busy} onClose={() => onClose()}>
        <p className="sheet-warning" role="alert" data-testid="settings-remove-awaiting">
          {t.rich("settings.wallets.removeAwaiting", { name: walletNamePart(displayName) })}
        </p>
        <div className="sheet-actions">
          <DashButton variant="tintedGray" size="large" data-testid="settings-remove-awaiting-cancel" disabled={model.busy} onClick={() => onClose()}>
            {t("common.cancel")}
          </DashButton>
          <DashButton variant="plainRed" size="large" data-testid="settings-remove-anyway" disabled={model.busy} onClick={() => void model.removeAnyway()}>
            {WalletsText.removeAnyway}
          </DashButton>
        </div>
      </Sheet>
    );
  if (model.step === "held")
    return (
      <Sheet title={WalletsText.removeHeldTitle} width="medium" testId="settings-remove-sheet" focusKey="held" onClose={() => onClose()}>
        <p className="sheet-warning" role="alert" data-testid="settings-remove-held">
          {model.held}
        </p>
        <DashButton variant="filledBlue" size="large" fill data-testid="settings-remove-held-ok" onClick={() => onClose()}>
          {WalletsText.removeHeldOk}
        </DashButton>
      </Sheet>
    );
  return (
    <Sheet title={t("settings.wallets.removeTitle")} width="medium" testId="settings-remove-sheet" focusKey={String(model.encrypted)} closable={!model.busy} onClose={() => onClose()}>
      <RemoveWarning row={row} displayName={displayName} network={network} keepsBackups={keeps} />
      <PhraseFirst row={row} onClose={onClose} />
      {model.encrypted ? (
        <PassphrasePrompt
          testId="settings-remove-passphrase"
          pinOnly
          error={model.message}
          busy={model.busy}
          disabled={model.lock.blocked}
          submitLabel={t("settings.wallets.removeConfirm")}
          onSubmit={(p) => model.remove(p)}
        />
      ) : (
        <>
          <Problem text={model.error} testId="settings-remove-error" />
          {/* No autofocus: Enter on opening must not remove the wallet (D35). */}
          <DashButton variant="filledBlue" size="large" fill data-testid="settings-remove-confirm" disabled={model.busy} onClick={() => void model.remove("")}>
            {t("settings.wallets.removeConfirm")}
          </DashButton>
        </>
      )}
    </Sheet>
  );
}

/** A wallet only its phrase brings back, whose phrase was never checked: the phrase first. */
function PhraseFirst({ row, onClose }: { row: WalletRow; onClose: () => void }) {
  const t = useT();
  const phraseOnly = usePhraseOnly();
  const unchecked = phraseNotBackedUp(usePhraseBackups(), useWallets().data?.find((w) => w.walletId === row.walletId));
  if (phraseOnly === false || !unchecked) return null;
  return (
    <>
      <p className="sheet-text" data-testid="settings-remove-phrase-unchecked">
        {t("settings.wallets.removePhraseUnchecked")}
      </p>
      <DashButton
        variant="filledBlue"
        size="large"
        fill
        data-testid="settings-remove-phrase"
        onClick={() => {
          onClose();
          // The app drops a dialog while a sheet still holds the layer: a frame later this one has let go.
          requestAnimationFrame(() => ui.set({ dialog: "recoveryPhrase", recoveryWallet: row.walletId, recoveryBackup: true }));
        }}
      >
        {t("settings.security.backUpPhrase")}
      </DashButton>
    </>
  );
}

/** One warning (audit C-23): what an open wallet holds, when it holds something; otherwise the question.
 * A closed wallet's balance and swaps are not read. */
function RemoveWarning({ row, displayName, network, keepsBackups }: { row: WalletRow; displayName: string; network: NetworkInfo; keepsBackups: boolean | null }) {
  const t = useT();
  const phraseOnly = usePhraseOnly() !== false;
  const unfinished = useUnfinishedSwaps(row.loaded ? [row] : [], network);
  const question = (
    <p className="sheet-warning" role="note">
      {t.rich(removeQuestionKey(row, phraseOnly), { name: walletNamePart(displayName) })}
    </p>
  );
  return (
    <>
      {row.loaded ? <FundedWarning row={row} displayName={displayName} network={network} question={question} /> : question}
      <TrezorPathWarning row={row} network={network} />
      {keepsBackups !== false && (
        <p className="field-hint" data-testid="settings-remove-keeps">
          {t(keepsBackups === null ? "settings.wallets.backupsMayStay" : phraseOnly ? "settings.wallets.removeKeepsEarlier" : "settings.wallets.removeKeepsBackups")}
        </p>
      )}
      <UnfinishedSwaps unfinished={unfinished} phraseOnly={phraseOnly} />
    </>
  );
}

/** What a Trezor account past the first needs to be added again: removing the wallet forgets it. */
function TrezorPathWarning({ row, network }: { row: WalletRow; network: NetworkInfo }) {
  const t = useT();
  if (!row.trezor) return null;
  const account = row.trezorPath === null ? null : accountOf(network.kind, row.trezorPath);
  if (account === 1) return null;
  return (
    <p className="sheet-warning" role="note" data-testid="settings-remove-trezor-path">
      {row.trezorPath === null
        ? t("settings.wallets.removeTrezorUnread")
        : account !== null
        ? t("settings.wallets.removeTrezorAccount", { number: account })
        : t.rich("settings.wallets.removeTrezorPath", { path: <bdi className="mono">{row.trezorPath}</bdi> })}
    </p>
  );
}

function FundedWarning({ row, displayName, network, question }: { row: WalletRow; displayName: string; network: NetworkInfo; question: ReactNode }) {
  const t = useT();
  const phraseOnly = usePhraseOnly() !== false;
  const funded = useFundedAmount(row, network);
  if (!funded) return question;
  return (
    <p className="sheet-warning" role="note" data-testid="settings-remove-funded">
      {t.rich(removeFundedKey(row, phraseOnly), { name: walletNamePart(displayName), amount: funded })}
    </p>
  );
}

/** What the wallet holds, as Home's total counts it; null while that is zero, or while a part
 * of it is still being read or could not be read (a partial total is not what it holds). */
function useFundedAmount(row: WalletRow, network: NetworkInfo) {
  const balance = settledBalance(useBalance(row.walletId).data ?? null);
  const { shieldedDisplay: shielded, platform } = usePoolBalances(row.walletId);
  const shown = useDisplay(network);
  const discreet = useUi((s) => s.discreet);
  const partial = [shielded, platform].some((r) => r === "loading" || r === "failed");
  // As Home counts it: what the engine reports on its way from Platform or Shielded included.
  const incoming = (useIncomingTransfers(row.walletId).data ?? []).reduce((sum, t) => sum + t.duffs, 0);
  const total = balance && !partial ? homeBalance(balance, shielded, platform, undefined, undefined, incoming).total : 0;
  if (total <= 0) return null;
  return <AmountText text={discreet ? shown.masked() : shown.brief(total)} unitName={shown.name} glyph={false} />;
}

function XpubSheet({ row, displayName, onClose }: { row: WalletRow; displayName: string; onClose: () => void }) {
  const t = useT();
  const backend = useBackend();
  const xpub = useQuery({ queryKey: ["accountXpub", row.walletId, 0], queryFn: () => backend.accountXpub(row.walletId, 0) });
  const qr = useQrMatrix(xpub.data?.xpub);
  return (
    <Sheet title={WalletsText.xpubTitle} width="medium" testId="settings-xpub-sheet" onClose={onClose}>
      {xpub.isError && <Problem text={failureText(xpub.error)} testId="settings-xpub-error" />}
      {xpub.data && (
        <>
          <p className="sheet-text">{WalletsText.xpubHint}</p>
          {qr.data && (
            <div className="request-qr">
              <QrCode matrix={qr.data} size={220} label={t("settings.wallets.xpubQr", { name: displayName })} testId="settings-xpub-qr" />
            </div>
          )}
          <dl className="detail-list card-l1">
            <DetailRow label={t("settings.wallets.account")} testId="settings-xpub-path">
              {xpub.data.derivationPath}
            </DetailRow>
            <DetailRow label={t("settings.wallets.key")} testId="settings-xpub-key">
              <CopyValue value={xpub.data.xpub} action={t("settings.wallets.copyXpub")} mono />
            </DetailRow>
          </dl>
        </>
      )}
    </Sheet>
  );
}

function WatchOnlySheet({ onClose }: { onClose: (message?: string) => void }) {
  const t = useT();
  const backend = useBackend();
  const [model] = useState(() => new WatchOnlyModel(backend));
  useModel(model);
  const [xpub, setXpub] = useState("");
  const xpubField = useEmptied<HTMLInputElement>(xpub);
  const [name, setName] = useState("");
  const id = useId();
  useEffect(() => {
    if (model.added) onClose(WalletsText.watchOnlyAdded(model.added.name));
  }, [model.added, onClose]);
  return (
    <Sheet title={t("settings.wallets.watchOnlyTitle")} width="medium" testId="settings-watch-only-sheet" closable={!model.working} onClose={() => onClose()}>
      <form
        className="secret-form"
        onSubmit={(e) => {
          e.preventDefault();
          // Refused before anything is asked.
          if (xpub.trim() === "") return void model.add(xpub, name);
          void importAfterQuestion(backend, async () => {
            await model.add(xpub, name);
            return model.added !== null;
          }).catch((e: unknown) => model.refuse(downloadFailureText(e)));
        }}
      >
        <div className="form-field">
          <label htmlFor={`${id}-xpub`}>{t("settings.wallets.watchOnlyField")}</label>
          <input ref={xpubField} id={`${id}-xpub`} className="mono" data-testid="settings-watch-only-xpub" data-autofocus autoComplete="off" spellCheck={false} value={xpub} onChange={(e) => setXpub(e.target.value)} />
        </div>
        <div className="form-field">
          <label htmlFor={`${id}-name`}>{t("settings.wallets.watchOnlyName")}</label>
          <input id={`${id}-name`} data-testid="settings-watch-only-name" autoComplete="off" maxLength={64} value={name} onChange={(e) => setName(e.target.value)} />
        </div>
        <Problem text={model.error} testId="settings-watch-only-error" />
        <DashButton type="submit" variant="filledBlue" size="large" fill data-testid="settings-watch-only-add" disabled={model.working}>
          {t("settings.wallets.watchOnlyAdd")}
        </DashButton>
      </form>
    </Sheet>
  );
}
