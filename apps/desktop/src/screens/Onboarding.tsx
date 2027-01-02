// Onboarding (IOS-002, IOS-004, IOS-007, IOS-010; U-02 D1–D7, D17): a full-window surface over
// the shell for the first wallet and for Wallet ▸ Add Wallet…. The steps are `OnboardingModel`'s;
// this renders them. The restore text is the only secret held here, in the textarea's state,
// until the flow ends.

import { biometricMethod, credentialChanged, ONBOARDING_PIN_WAIT_MS, unlockMethod, useDeviceProtected, useDeviceUnlock, useKeysAreItsBackup, usePinAvailable, usePinOfferDecided, useUnlockMethodName } from "../app/useDeviceUnlock";
import { isPinWallet } from "../app/pin";
import { PinChoices } from "../components/PinChoices";
import { PinAsked, PinDots, PinKeys, PinStatus, useNewPin } from "../components/PinPad";
import { useBackHandler, useBackSuspended } from "../app/navigation";
import { useCompact } from "../app/layout";
import { createContext, useContext, useEffect, useId, useLayoutEffect, useRef, useState, type FormEvent, type ReactNode } from "react";
import { canPickFiles, device } from "../app/device";
import { showToast } from "../components/toast";
import { hasCode } from "../api/backend";
import { errorMessage } from "../api/errorText";
import type { ChosenNetwork, NetworkInfo } from "../api/generated/types";
import { useQueryClient } from "@tanstack/react-query";
import { useBackend, useBackups, useRestored, useWallets } from "../api/queries";
import { walletReadyToOpen } from "../components/emptyStates";
import { noteKeepFileRead } from "../app/keepFile";
import { ui, useSecretScreen } from "../app/ui";
import { DashButton, DashLogo, NetworkCapsule } from "../components/basics";
import { NetworkPicker, useNetworkPicker } from "../components/networkPicker";
import { NewPassphraseForm, PassphrasePrompt } from "../components/passphrase";
import { Bip39Field, PhraseCopy, PhraseGrid, PhraseInput, ProtectionPending, VerifyWords } from "../components/phrase";
import { useModel } from "../onboarding/model";
import { OnboardingModel, type OnboardingFlow, type OnboardingStep } from "../onboarding/onboarding";
import { useT } from "../i18n";
import { clearWelcomeIntent, saveWelcomeIntent, takeWelcomeIntent } from "../onboarding/welcomeIntent";
import { isCoreFile, saysHowToCopy } from "../settings/files";
import { BackupMade, BackupOf, ListedBackupRows, OlderBackup, useBackupWallets } from "./settings/ListedBackups";
import { bip39PassphraseProblem } from "../onboarding/passphrase";
import { RecoveryText } from "../onboarding/recovery";
import { MAX_ACCOUNT } from "../onboarding/trezorPath";
import { chooseFilePath, fileErrorText } from "../app/files";
import type { WalletFileInfo } from "../api/generated/types";
import { MethodGlyph, useLockTimer } from "./LockScreen";
import { useStatusBarOver } from "../app/statusBar";
import { DateField, dayLabel, dayText, parseDay } from "../components/DateField";
import { DownloadSheet } from "../components/DownloadQuestion";
import { DashMark } from "../components/icons/dashMark";
import { VectorIcon } from "../components/icons/vector";
import { focusIsLost } from "../components/sheet";
import { AdvancedDisclosure } from "../components/AdvancedDisclosure";
import { SwitchInput } from "../components/adaptive";
import { useEmptied } from "../app/emptiedField";

const BACK_STEPS: ReadonlySet<OnboardingStep> = new Set([
  "hardware",
  "choosePassphrase",
  "biometricOffer",
  "unlockVault",
  "backupOffer",
  "showPhrase",
  "verifyPhrase",
  "restorePhrase",
  "restoreFile",
]);

export function Onboarding({
  network,
  inert = false,
  onCancel,
  onDone,
}: {
  network: NetworkInfo;
  /** The About sheet covers the flow. */
  inert?: boolean;
  /** Closes Add Wallet; `null` for the first wallet, which cannot be skipped. */
  onCancel: (() => void) | null;
  onDone: (walletId: string | null) => void | Promise<void>;
}) {
  const t = useT();
  const backend = useBackend();
  const [model] = useState(() => {
    const m = new OnboardingModel(backend, network.kind, { files: { api: backend, network: network.dirName }, device: backend, metered: () => device.metered() });
    m.phone = device.info.mobile;
    return m;
  });
  useModel(model);
  useLockTimer(model.lock);
  const { step } = model;
  const compact = useCompact();
  const [restoreText, setRestoreText] = useState("");
  useEffect(() => () => model.dispose(), [model]);
  // The restore text goes with the flow: once the wallet is added, or back at Welcome.
  useEffect(() => {
    if (step === "done" || step === "welcome") setRestoreText("");
  }, [step]);
  // The steps that show or take a recovery phrase keep the screen out of captures, each waiting for
  // that before it shows (`SecretStep`, D15, D27); on a phone so do a passphrase's steps, and the
  // app switcher is covered. A window's other steps can be captured (#2258).
  // System back (compact layout) steps back through the flow, or closes Add Wallet at Welcome;
  // the pages under the flow never take it.
  useBackSuspended(true);
  const stepsBack = BACK_STEPS.has(step);
  useBackHandler(!inert && (stepsBack || (step === "welcome" && onCancel !== null)), () => {
    if (model.busy) return;
    if (BACK_STEPS.has(model.step)) model.back();
    else onCancel?.();
  });

  // Each step starts on its first field, else its title, so screen readers hear the step. On a
  // phone a text field waits for a tap: focusing it raises the keyboard over the step's choices.
  const body = useRef<HTMLElement>(null);
  // A phone's first welcome is a brand screen (compact-core.css): blue under the status bar.
  const hero = step === "welcome" && onCancel === null;
  useStatusBarOver("light", compact && hero);
  const focusStep = () => focusStepIn(body.current, compact);
  useEffect(focusStep, [step, model.file?.step]);
  // A sheet over the flow (About) that closes with focus nowhere gives it back to the step.
  useEffect(() => {
    if (!inert && focusIsLost(body.current)) focusStep();
  }, [inert]);

  return (
    <div
      className="onboarding"
      data-testid="onboarding"
      data-hero={hero || undefined}
      inert={inert}
      onKeyDown={(event) => {
        if (event.key !== "Escape" || event.defaultPrevented || step !== "welcome" || !onCancel) return;
        event.preventDefault();
        event.stopPropagation();
        onCancel();
      }}
    >
      <div className="onboarding-panel">
        <header className="onboarding-header">
          <span className="onboarding-header-side">
            {/* Adding a wallet from Settings, a phone goes back from the top bar like every pushed page. */}
            {(BACK_STEPS.has(step) || (compact && step === "welcome" && onCancel)) && (
              <DashButton variant="tintedGray" size="small" data-testid="onboarding-back" disabled={model.busy} onClick={() => (BACK_STEPS.has(step) ? model.back() : onCancel?.())}>
                {t("onboarding.back")}
              </DashButton>
            )}
          </span>
          <span className="onboarding-brand">
            <DashLogo className="onboarding-logo" />
            <NetworkCapsule network={network} testId="onboarding-network-capsule" />
          </span>
          <span className="onboarding-header-side" />
          <StepProgress flow={model.flow} step={step} newVault={model.vaultState === "noVault"} pinRoute={!model.passphraseRoute} />
        </header>
        <main className="onboarding-body" ref={body} data-testid={`onboarding-${step}`}>
          <SecretSteps.Provider value={{ onCancel, focus: focusStep }}>
            <Step model={model} network={network} onCancel={onCancel} onDone={onDone} restoreText={restoreText} setRestoreText={setRestoreText} />
          </SecretSteps.Provider>
        </main>
      </div>
    </div>
  );
}

/** The flow's Cancel and its focus, for a step that waits for the screen protection. */
const SecretSteps = createContext<{ onCancel: (() => void) | null; focus: () => void }>({ onCancel: null, focus: () => undefined });

/** A step that shows or takes a secret (a recovery phrase, its check, a restore, a passphrase):
 * shown only once the screen is kept out of captures and the app switcher (D15, D27), and that
 * protection lasts until a frame after it is gone (`useSecretScreen`). A window protects only the
 * recovery phrase's steps (`phrase`, #2258); a phone protects every one. `when` false: no secret
 * here, shown as it is. */
function SecretStep({ when = true, phrase = false, children }: { when?: boolean; phrase?: boolean; children: ReactNode }) {
  return when && (phrase || device.info.mobile) ? <ProtectedStep>{children}</ProtectedStep> : <>{children}</>;
}

function ProtectedStep({ children }: { children: ReactNode }) {
  const { onCancel, focus } = useContext(SecretSteps);
  const protection = useSecretScreen();
  const ready = protection === "on" || protection === "unavailable";
  useEffect(() => {
    if (ready) focus();
  }, [ready]);
  return ready ? <>{children}</> : <ProtectionPending protection={protection} onCancel={onCancel} />;
}

/** A flow's own steps, for a phone's step indicator: choosing a passphrase only when there is no
 * vault yet, and a new vault's "Use Face ID?" (create and restore) as a step of its own where the
 * phone offers it.
 * Welcome, unlocking an existing vault and the end show none. */
function flowSteps(flow: string | null, newVault: boolean, biometric = false): OnboardingStep[] {
  const passphrase: OnboardingStep[] = newVault ? ["choosePassphrase"] : [];
  if (flow === "create") return [...passphrase, ...(newVault && biometric ? (["biometricOffer"] as const) : []), "showPhrase", "verifyPhrase"];
  if (flow === "restore") return ["restorePhrase", ...passphrase, ...(newVault && biometric ? (["biometricOffer"] as const) : [])];
  if (flow === "file") return ["restoreFile", ...passphrase];
  return [];
}

function StepProgress({ flow, step, newVault, pinRoute }: { flow: string | null; step: OnboardingStep; newVault: boolean; pinRoute: boolean }) {
  const t = useT();
  // As the PIN step offers it (`ChoosePassphrase`).
  const unlock = useDeviceUnlock();
  const pinSupported = usePinAvailable();
  const biometric = step === "biometricOffer" || (pinRoute && pinSupported && (unlock?.biometrics === true || device.info.capabilities.biometrics));
  const steps = flowSteps(flow, newVault, biometric);
  const at = steps.indexOf(step === "biometricOffer" && !steps.includes(step) ? "choosePassphrase" : step === "backupOffer" ? "showPhrase" : step) + 1;
  if (at === 0 || steps.length < 2) return null;
  const label = t("onboarding.progress", { step: at, count: steps.length });
  return (
    <div className="compact-only onboarding-progress" role="progressbar" aria-label={label} aria-valuemin={1} aria-valuemax={steps.length} aria-valuenow={at} data-testid="onboarding-progress">
      {steps.map((s, i) => (
        <span key={s} className="onboarding-progress-step" data-done={i < at || undefined} />
      ))}
    </div>
  );
}

function Title({ children }: { children: string }) {
  return (
    <h1 className="onboarding-title" tabIndex={-1}>
      {children}
    </h1>
  );
}

function Step({
  model,
  network,
  onCancel,
  onDone,
  restoreText,
  setRestoreText,
}: {
  model: OnboardingModel;
  network: NetworkInfo;
  onCancel: (() => void) | null;
  onDone: (walletId: string | null) => void | Promise<void>;
  restoreText: string;
  setRestoreText: (text: string) => void;
}) {
  const t = useT();
  const deviceLock = useDeviceProtected();
  const method = useUnlockMethodName();
  const pinVault = isPinWallet(useDeviceUnlock());
  switch (model.step) {
    case "welcome":
      return <Welcome model={model} onCancel={onCancel} />;
    case "hardware":
      return (
        <>
          <Title>{t("onboarding.hardware.title")}</Title>
          <p className="onboarding-text">{t("onboarding.hardware.intro")}</p>
          <TrezorAccountChoice model={model} />
          {/* Outside the options, which may be closed over what is wrong in them. */}
          {model.trezorProblem && (
            <p id="hardware-account-problem" className="form-problem" role="alert" data-testid="hardware-account-problem">
              {model.trezorProblem}
            </p>
          )}
          <DashButton variant="filledBlue" size="large" fill disabled={model.busy} data-testid="hardware-connect" onClick={() => void model.connectHardware()}>
            {model.busy ? t("onboarding.hardware.waiting") : t("onboarding.hardware.connect")}
          </DashButton>
          {model.failure && <p role="alert" className="form-problem" data-testid="hardware-failure">{model.failure}</p>}
        </>
      );
    case "choosePassphrase":
      return <ChoosePassphrase model={model} />;
    case "biometricOffer":
      return <BiometricOffer model={model} />;
    case "unlockVault":
      return (
        <>
          <Title>{t("onboarding.unlock.title")}</Title>
          {!pinVault && <p className="onboarding-text">{deviceLock ? t("lock.device.screenWith", { method }) : t("onboarding.unlock.text")}</p>}
          <SecretStep when={!pinVault && !deviceLock}>
            <PassphrasePrompt
              testId="onboarding-unlock"
              error={model.lock.message}
              busy={model.busy}
              disabled={model.lock.blocked}
              submitLabel={t("onboarding.unlock.submit")}
              onSubmit={(p) => model.unlockVault(p)}
            />
          </SecretStep>
        </>
      );
    case "backupOffer":
      return <BackupOffer model={model} />;
    case "showPhrase":
      return (
        <SecretStep phrase>
          <ShowPhrase model={model} />
        </SecretStep>
      );
    case "verifyPhrase":
      return (
        <SecretStep phrase>
          <VerifyPhrase model={model} />
        </SecretStep>
      );
    case "restorePhrase":
      return (
        <SecretStep phrase>
          <Title>{t("onboarding.restore.title")}</Title>
          <PhraseInput
            testId="restore"
            entry={model.entry}
            text={restoreText}
            onChange={(text) => {
              setRestoreText(text);
              void model.updateRestoreText(text);
            }}
            coreConfirm={{ checked: model.coreConfirmed, onChange: (on) => model.setCoreConfirmed(on) }}
          />
          <FirstUsed model={model} />
          <RestoreAdvanced model={model} />
          <DashButton
            variant="filledBlue"
            size="large"
            fill
            disabled={!model.canContinueRestore || model.busy}
            data-testid="restore-finish"
            onClick={() => void model.finishRestore()}
          >
            {t(model.vaultState === "noVault" ? "onboarding.continue" : "onboarding.options.finish")}
          </DashButton>
          <AskDownload model={model} />
        </SecretStep>
      );
    case "restoreFile":
      return (
        <SecretStep>
          <RestoreFile model={model} network={network.dirName} />
          <AskDownload model={model} />
        </SecretStep>
      );
    case "working":
      return (
        <>
          <Title>{t("onboarding.working.title")}</Title>
          <p className="onboarding-text" role="status">
            {t("onboarding.working.text")}
          </p>
        </>
      );
    case "done":
      return <Done model={model} onDone={onDone} />;
    case "failed":
      return (
        <>
          <Title>{t("onboarding.failed.title")}</Title>
          <p className="form-problem" role="alert" data-testid="onboarding-failure">
            {model.failure}
          </p>
          <DashButton variant="filledBlue" size="large" fill data-autofocus data-testid="onboarding-retry" onClick={() => model.back()}>
            {t("onboarding.back")}
          </DashButton>
        </>
      );
  }
}

/** The last step. A list read that fails after the wallet is saved stays here: it says so and tries
 * the read again, and Open wallet does not stay disabled. A phone goes straight to the wallet with a
 * success toast, unless the step has more to say (keys a file left out, a file to keep, a failed
 * read). */
function Done({ model, onDone }: { model: OnboardingModel; onDone: (walletId: string | null) => void | Promise<void> }) {
  const t = useT();
  const wallets = useWallets();
  const [opening, setOpening] = useState(false);
  const ready = walletReadyToOpen(model.walletId, wallets.data);
  const listFailed = !ready && wallets.isError;
  const mayHaveMore = wallets.data?.some((w) => (w.walletId === model.walletId || model.restoredIds.includes(w.walletId)) && w.restored && w.canHaveAccounts);
  const keepFile = useKeysAreItsBackup(model.restoredIds);
  // The file is one inside the app: Home goes on saying so until a copy is outside.
  const fromApp = model.file?.fromApp === true;
  const open = () => {
    setOpening(true);
    if (keepFile && !fromApp) noteKeepFileRead(model.restoredIds);
    void Promise.resolve(onDone(model.walletId)).finally(() => setOpening(false));
  };
  const p2pkLine = model.restoredP2pkLine;
  const goesStraightOn = device.info.mobile && !model.restoredSkipped && !p2pkLine && keepFile === false;
  const opened = useRef(false);
  useEffect(() => {
    if (!goesStraightOn || !ready || opened.current) return;
    opened.current = true;
    device.haptic("success");
    showToast(t("onboarding.ready.title"));
    open();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [goesStraightOn, ready]);
  return (
    <>
      <span className="compact-only onboarding-success-art" aria-hidden="true">
        <svg viewBox="0 0 48 48" className="onboarding-success-glyph">
          <path d="M14 25l7 7 13-15" />
        </svg>
      </span>
      <Title>{t(model.flow === "hardware" ? "onboarding.hardware.readyTitle" : "onboarding.ready.title")}</Title>
      <p className="onboarding-text">
        {model.flow === "hardware" ? t("onboarding.hardware.ready") : model.flow === "file" && model.restoredIds.length > 1
          ? t("onboarding.ready.restoredMany", { count: model.restoredIds.length })
          : model.flow === "create"
            ? t(model.withBip39Passphrase ? "onboarding.ready.createdWithBip39" : "onboarding.ready.created")
            : t("onboarding.ready.restored")}
      </p>
      {mayHaveMore && (
        <p className="field-hint" data-testid="onboarding-accounts-hint">
          {t("accounts.afterRestore")}
        </p>
      )}
      {model.restoredSkipped && (
        <p className="onboarding-text" role="status" data-testid="onboarding-file-skipped">
          {model.restoredSkipped.keys > 0 && t("onboarding.file.keysSkipped", { count: model.restoredSkipped.keys })}
          {model.restoredSkipped.keys > 0 && model.restoredSkipped.scripts > 0 && " "}
          {model.restoredSkipped.scripts > 0 && t("onboarding.file.scriptsSkipped", { count: model.restoredSkipped.scripts })}
        </p>
      )}
      {p2pkLine && (
        <p className="onboarding-text" role="status" data-testid="onboarding-file-p2pk">
          {p2pkLine}
        </p>
      )}
      {keepFile && (
        <p className="onboarding-text" role="status" data-testid="onboarding-keep-file">
          {t(fromApp ? "settings.backups.inAppOnly" : "settings.backups.keysOnly")}
        </p>
      )}
      {listFailed && (
        <p className="form-problem" role="alert" data-testid="onboarding-list-error">
          {t("onboarding.ready.listFailed")}
          {wallets.error ? ` ${errorMessage(wallets.error)}` : ""}
        </p>
      )}
      <DashButton variant="filledBlue" size="large" fill data-autofocus data-testid={listFailed ? "onboarding-list-retry" : "onboarding-open"} disabled={opening || keepFile === null} onClick={open}>
        {listFailed ? t("onboarding.ready.retry") : t("onboarding.ready.open")}
      </DashButton>
    </>
  );
}

/** Which account of the Trezor to add, under Advanced options: the first Dash account unless chosen. */
function TrezorAccountChoice({ model }: { model: OnboardingModel }) {
  const t = useT();
  const id = useId();
  const [open, setOpen] = useState(false);
  const byPath = model.trezorBy === "path";
  const path = model.trezorPath;
  const custom = !open && path !== model.firstTrezorPath;
  return (
    <AdvancedDisclosure testId="hardware-advanced" summary={t(custom ? "onboarding.options.custom" : "onboarding.advanced")} onOpenChange={setOpen}>
      <form
        className="secret-form"
        onSubmit={(e) => {
          e.preventDefault();
          void model.connectHardware();
        }}
      >
        <div className="segmented trezor-account-by" role="group" aria-label={t("onboarding.hardware.accounts.choose")}>
          {(["account", "path"] as const).map((by) => (
            <button
              key={by}
              type="button"
              className="segment"
              data-testid={`hardware-by-${by}`}
              aria-pressed={model.trezorBy === by}
              disabled={model.busy}
              onClick={() => model.setTrezorAccount({ trezorBy: by })}
            >
              {t(by === "path" ? "onboarding.hardware.accounts.byPath" : "onboarding.hardware.accounts.byNumber")}
            </button>
          ))}
        </div>
        <div className="form-field">
          <label htmlFor={`${id}-account`}>{t(byPath ? "onboarding.hardware.accounts.path" : "onboarding.hardware.accounts.number")}</label>
          <input
            key={model.trezorBy}
            id={`${id}-account`}
            className={byPath ? "mono" : undefined}
            dir="ltr"
            inputMode={byPath ? undefined : "numeric"}
            autoComplete="off"
            autoCapitalize="none"
            autoCorrect="off"
            spellCheck={false}
            placeholder={byPath ? model.firstTrezorPath : undefined}
            data-testid="hardware-account"
            disabled={model.busy}
            aria-invalid={model.trezorProblem !== null || undefined}
            aria-describedby={model.trezorProblem ? `hardware-account-problem ${id}-hint` : `${id}-hint`}
            value={byPath ? model.trezorPathText : model.trezorAccountText}
            onChange={(e) => model.setTrezorAccount(byPath ? { trezorPathText: e.target.value } : { trezorAccountText: e.target.value })}
          />
        </div>
        <p id={`${id}-hint`} className="form-hint">
          {!byPath && path && (
            <>
              <span className="mono" dir="ltr" data-testid="hardware-account-path">{path}</span>
              <br />
            </>
          )}
          {t(byPath ? "onboarding.hardware.accounts.pathHint" : "onboarding.hardware.accounts.numberHint", { max: MAX_ACCOUNT })}
        </p>
      </form>
    </AdvancedDisclosure>
  );
}

function startFlow(model: OnboardingModel, intent: OnboardingFlow, opts: { restoreOnly: boolean; canFile: boolean }) {
  if (intent === "create") {
    if (!opts.restoreOnly) void model.startCreate();
  } else if (intent === "restore") {
    void model.startRestore();
  } else if (intent === "file") {
    if (!opts.restoreOnly && opts.canFile) void model.startFileRestore();
  } else if (model.device && !model.phone) {
    model.startHardware();
  }
}

export function Welcome({ model, onCancel }: { model: OnboardingModel; onCancel: (() => void) | null }) {
  // A wallet is made on the network this window runs on. Choosing the other one moves the window
  // there (the page boots again), so until then no action may go on. "Add a wallet" adds to
  // this network and has no picker: switching networks is Settings' (row 74).
  const t = useT();
  const restoreOnly = useRestored().data === true;
  const picker = useNetworkPicker(clearWelcomeIntent);
  const showPicker = onCancel === null && (picker.available || picker.loading);
  const compact = useCompact();
  const [advancedOpen, setAdvancedOpen] = useState(false);
  // A first run opens no network until the user acts (issue 1867): any Welcome action chooses the
  // window's network first, then continues once the page boots again. That is Mainnet, or the one
  // picked under Advanced options when its choice could not be saved.
  const firstNetwork = picker.window ?? "mainnet";
  const pickOnTap = showPicker && picker.firstRun;
  const wait = showPicker && (picker.loading || picker.switching !== null);
  const canFile = Boolean(model.file && !restoreOnly && canPickFiles());
  const start = (intent: OnboardingFlow) => {
    if (model.busy || wait) return;
    if (pickOnTap) {
      if (ui.get().switching !== null) return;
      saveWelcomeIntent(intent, firstNetwork);
      if (!picker.choose(firstNetwork)) clearWelcomeIntent();
      return;
    }
    startFlow(model, intent, { restoreOnly, canFile });
  };
  useEffect(() => {
    if (onCancel !== null || wait || picker.firstRun || model.busy) return;
    const intent = takeWelcomeIntent(picker.window);
    if (intent) startFlow(model, intent, { restoreOnly, canFile });
  }, [onCancel, wait, picker.firstRun, picker.window, restoreOnly, canFile, model]);
  const pickerForControl = {
    ...picker,
    choose: (to: ChosenNetwork) => {
      clearWelcomeIntent();
      return picker.choose(to);
    },
  };
  const picked = showPicker && <NetworkPicker state={pickerForControl} testId="onboarding-network" assumed={firstNetwork} showProblem={advancedOpen} />;
  // A phone offers a file only once its picker hands back a file the app can read: never a typed path.
  const fileRestore = canFile && (
    <DashButton variant="tintedBlue" size="large" fill disabled={model.busy || wait} data-testid="onboarding-restore-file" onClick={() => start("file")}>
      {t("onboarding.welcome.restoreFile")}
    </DashButton>
  );
  const showAdvanced = compact ? !restoreOnly && Boolean(picked || fileRestore) : Boolean(picked);
  return (
    <>
      {!onCancel && (
        <div className="compact-only welcome-art" aria-hidden="true">
          <DashMark className="welcome-mark" />
        </div>
      )}
      <Title>{onCancel ? t("onboarding.welcome.addTitle") : t("onboarding.welcome.title")}</Title>
      {/* The title and the buttons say what this is; only a restore-only wallet folder needs a line. */}
      {restoreOnly && (
        <p className="onboarding-text" data-testid="onboarding-welcome-text">
          {t(`onboarding.welcome.${onCancel ? "restoreOnlyAdd" : "restoreOnly"}${model.device && !model.phone ? "Hardware" : ""}`)}
        </p>
      )}
      <div className="onboarding-actions" data-network-choice={(compact && !!picked) || undefined}>
        {!restoreOnly && (
          <DashButton variant="filledBlue" size="large" fill disabled={model.busy || wait} data-testid="onboarding-create" onClick={() => start("create")}>
            {t("onboarding.welcome.create")}
          </DashButton>
        )}
        <DashButton
          variant={restoreOnly ? "filledBlue" : "tintedBlue"}
          size="large"
          fill
          disabled={model.busy || wait}
          data-testid="onboarding-restore"
          onClick={() => start("restore")}
        >
          {t("onboarding.welcome.restore")}
        </DashButton>
        {!compact && fileRestore}
        {/* A Trezor connects over USB: a computer's way in only. */}
        {model.device && !model.phone && (
          <DashButton variant="tintedBlue" size="large" fill disabled={model.busy || wait} data-testid="onboarding-trezor" onClick={() => start("hardware")}>
            {t("onboarding.hardware.start")}
          </DashButton>
        )}
        {onCancel && !compact && (
          <DashButton variant="tintedGray" size="large" fill data-testid="onboarding-cancel" onClick={onCancel}>
            {t("common.cancel")}
          </DashButton>
        )}
      </div>
      {!advancedOpen && showPicker && picker.problem && (
        <p className="form-problem" role="alert" data-testid="onboarding-network-problem">
          {picker.problem}
        </p>
      )}
      {showAdvanced && (
        <AdvancedDisclosure testId="onboarding-advanced" summary={t("onboarding.advanced")} onOpenChange={setAdvancedOpen}>
          {picked}
          {compact && fileRestore}
        </AdvancedDisclosure>
      )}
    </>
  );
}

/** What the file is, in the catalog's words (the Settings sheet's plan, U-04 D21). */
function fileKindText(t: ReturnType<typeof useT>, info: WalletFileInfo): string {
  switch (info.kind) {
    case "dwBackup":
      return t("onboarding.file.kind.dwBackup", { count: info.walletCount });
    case "dumpWallet":
      return t("onboarding.file.kind.dumpWallet");
    case "walletDatSqlite":
      return t(info.encrypted ? "onboarding.file.kind.walletDatEncrypted" : "onboarding.file.kind.walletDat");
    case "walletDatBdb":
      return t(info.encrypted === true ? "onboarding.file.kind.walletDatEncrypted" : "onboarding.file.kind.walletDat");
    case "psbt":
      return t("onboarding.file.kind.psbt");
    case "unknown":
      return t("onboarding.file.kind.unknown");
  }
}

/** Why the file stops here, in the catalog's words (the plan's own sentence is Settings' English). */
function refusalText(t: ReturnType<typeof useT>, info: WalletFileInfo, network: string): string {
  if (info.kind === "psbt") return t("onboarding.file.psbtRefusal");
  if (info.kind === "unknown") return t("onboarding.file.unknownRefusal");
  if (info.kind === "dwBackup" && info.network === null) return t("onboarding.file.unknownNetwork");
  const theirs = info.kind === "dwBackup" || info.kind === "dumpWallet" ? info.network?.dirName : undefined;
  if (theirs && theirs !== network) return t("onboarding.file.otherNetwork", { network: theirs });
  return t("onboarding.file.emptyBackup");
}

/** Restore from a file: a path (typed or chosen), then the file's passphrase or a name when it
 * needs one. The passphrase lives in this step's state only until Restore takes it. */
function RestoreFile({ model, network }: { model: OnboardingModel; network: string }) {
  const t = useT();
  const backend = useBackend();
  const id = useId();
  const file = model.file!;
  const [path, setPath] = useState(file.path);
  const [chooseError, setChooseError] = useState<string | null>(null);
  const [browsing, setBrowsing] = useState(false);
  const confirming = file.step === "confirming";
  const reading = file.step === "inspecting";
  const busy = browsing || confirming || reading;
  const plan = file.plan;
  const choose = async () => {
    if (busy) return;
    setChooseError(null);
    const generation = file.generation;
    setBrowsing(true);
    try {
      const chosen = await chooseFilePath(backend, "walletFile", false, null);
      // The user left this selection while the dialog was open.
      if (chosen === null) return;
      if (generation !== file.generation || model.step !== "restoreFile") return void backend.forgetPickedFile(chosen).catch(() => undefined);
      setPath(chosen);
      file.noteChosen(chosen);
      await file.inspect(chosen);
    } catch (e) {
      setChooseError(fileErrorText(e));
    } finally {
      setBrowsing(false);
    }
  };
  // A phone's own backups: of a wallet that was removed, or from before everything was deleted.
  const { present, known } = useBackupWallets();
  const inApp = useBackups(device.info.mobile);
  const listed = (inApp.data ?? []).filter((b) => known && !present(b));
  // On a first start no network is open yet, so there are none.
  const unread = inApp.isError && !hasCode(inApp.error, "network_not_open");
  const open = async (listedPath: string) => {
    if (busy) return;
    setChooseError(null);
    setPath(listedPath);
    await file.inspectListed(listedPath);
  };
  if (file.step === "path" || confirming || reading || !plan || !file.info)
    return (
      <>
        <Title>{t("onboarding.file.title")}</Title>
        <p className="onboarding-text">{t("onboarding.file.text")}</p>
        <form
          className="onboarding-form form-stack"
          onSubmit={async (e) => {
            e.preventDefault();
            setChooseError(null);
            const confirmed = await file.inspect(path);
            if (confirmed !== null) setPath(confirmed);
          }}
        >
          <DashButton type="button" variant="tintedBlue" size="large" fill data-autofocus data-testid="restore-file-choose" disabled={busy} onClick={() => void choose()}>
            {t("onboarding.file.choose")}
          </DashButton>
          {unread ? (
            <div className="onboarding-listed" role="alert" data-testid="restore-file-listed-unread">
              <p className="form-problem">{t("onboarding.file.listedUnread")}</p>
              <DashButton type="button" variant="tintedGray" size="small" data-testid="restore-file-listed-again" disabled={inApp.isFetching} onClick={() => void inApp.refetch()}>
                {t("settings.security.tryAgain")}
              </DashButton>
            </div>
          ) : listed.length > 0 && (
            <div className="onboarding-listed" data-testid="restore-file-listed">
              <p className="form-hint">{t("onboarding.file.listed")}</p>
              <div className="ph-group">
                <ListedBackupRows backups={listed} disabled={busy} onOpen={(b) => void open(b.path)} />
              </div>
            </div>
          )}
          {device.info.capabilities.fileManager && <div className="form-field">
            <label htmlFor={`${id}-path`}>{t("onboarding.file.path")}</label>
            <input
              id={`${id}-path`}
              className="mono"
              data-testid="restore-file-path"
              autoComplete="off"
              spellCheck={false}
              value={path}
              disabled={busy}
              aria-describedby={`${id}-path-help`}
              onChange={(e) => setPath(e.target.value)}
            />
            <p id={`${id}-path-help`} className="form-hint">
              {t("onboarding.file.pathHelp")}
            </p>
          </div>}
          {confirming && (
            <p className="form-hint" role="status" data-testid="restore-file-confirming">
              {t("onboarding.file.confirmInDialog")}
            </p>
          )}
          {(file.error || chooseError) && (
            <p className="form-problem" role="alert" data-testid="restore-file-error">
              {chooseError ?? file.error}
            </p>
          )}
          <DashButton type="submit" variant="filledBlue" size="large" fill data-testid="restore-file-inspect" disabled={busy || (path.trim() === "" && !file.isChosen(path))}>
            {confirming ? t("onboarding.file.confirming") : reading ? t("onboarding.file.inspecting") : t("onboarding.file.inspect")}
          </DashButton>
        </form>
      </>
    );
  return <FileDetails key={`${file.generation} ${file.path}`} model={model} network={network} />;
}

/** The inspected file: what it is, then its passphrase or a name. Keyed by the selection, so a
 * passphrase typed for one file is never sent for another. */
function FileDetails({ model, network }: { model: OnboardingModel; network: string }) {
  const t = useT();
  const id = useId();
  const file = model.file!;
  const plan = file.plan!;
  const info = file.info!;
  const [passphrase, setPassphrase] = useState("");
  const passphraseField = useEmptied<HTMLInputElement>(passphrase);
  const [name, setName] = useState("");
  const backup = plan.kind === "dwBackup";
  // One of the app's own is told by when it was made: its file's name is only a long id.
  const inApp = useBackups(device.info.mobile).data;
  const listed = file.fromApp ? inApp?.find((b) => b.path === file.path) : undefined;
  return (
    <>
      <Title>{t("onboarding.file.title")}</Title>
      <p className="onboarding-text" data-testid="restore-file-kind">
        {listed ? <BackupOf backup={listed} /> : fileKindText(t, info)}
      </p>
      {listed ? (
        <>
          <p className="onboarding-text" data-testid="restore-file-made">
            <BackupMade backup={listed} />
          </p>
          <OlderBackup backup={listed} />
        </>
      ) : (
        <p className="form-hint mono" data-testid="restore-file-chosen">
          {device.info.capabilities.fileManager ? file.path : file.path.split("/").pop()}
        </p>
      )}
      <form
        className="onboarding-form form-stack"
        onSubmit={(e) => {
          e.preventDefault();
          const p = plan.passphrase ? passphrase : null;
          setPassphrase("");
          void model.restoreFromFile(p, name);
        }}
      >
        {plan.refusal ? (
          <p className="form-problem" role="alert" data-testid="restore-file-refusal">
            {refusalText(t, info, network)}
          </p>
        ) : (
          <>
            {saysHowToCopy(plan.kind) && (
              <p className="form-hint" role="note" data-testid="restore-file-copy">
                {t("settings.backups.files.walletDatCopy")}
              </p>
            )}
            {isCoreFile(plan.kind) && (
              <p className="form-hint" role="note" data-testid="restore-file-also-in-core">
                {t("settings.backups.files.alsoInCore")}
              </p>
            )}
            {plan.passphrase && (
              <div className="form-field">
                <label htmlFor={`${id}-pass`}>{t(backup ? "onboarding.file.backupPassphrase" : "onboarding.file.walletDatPassphrase")}</label>
                <input
                  ref={passphraseField}
                  id={`${id}-pass`}
                  type="password"
                  data-testid="restore-file-passphrase"
                  data-autofocus
                  autoComplete="off"
                  value={passphrase}
                  aria-describedby={backup ? `${id}-pass-help` : undefined}
                  onChange={(e) => {
                    setPassphrase(e.target.value);
                    file.edited();
                  }}
                />
                {backup && (
                  <p id={`${id}-pass-help`} className="form-hint">
                    {t("onboarding.file.backupPassphraseHelp")}
                  </p>
                )}
              </div>
            )}
            {plan.named && (
              <div className="form-field">
                <label htmlFor={`${id}-name`}>{t("onboarding.file.name")}</label>
                <input
                  id={`${id}-name`}
                  data-testid="restore-file-name"
                  autoComplete="off"
                  maxLength={64}
                  value={name}
                  onChange={(e) => {
                    setName(e.target.value);
                    file.edited();
                  }}
                />
              </div>
            )}
          </>
        )}
        {file.error && (
          <p className="form-problem" role="alert" data-testid="restore-file-error">
            {file.error}
          </p>
        )}
        {plan.refusal ? (
          <DashButton type="button" variant="filledBlue" size="large" fill data-autofocus data-testid="restore-file-other" onClick={() => file.back()}>
            {t("onboarding.file.otherFile")}
          </DashButton>
        ) : (
          <DashButton type="submit" variant="filledBlue" size="large" fill data-testid="restore-file-restore" disabled={model.busy}>
            {t("onboarding.file.restore")}
          </DashButton>
        )}
      </form>
    </>
  );
}

/** Focuses a step's first field, else its title, so screen readers hear the step; on a phone a
 * text field waits for a tap, and a control still disabled cannot take focus. */
function focusStepIn(body: HTMLElement | null, compact: boolean) {
  const first = body?.querySelector<HTMLElement>("[data-autofocus]:not(:disabled)");
  const typed = first?.matches("input:not([type=checkbox], [type=radio]), textarea, [contenteditable]") ?? false;
  (first && !(compact && typed) ? first : body?.querySelector<HTMLElement>("h1"))?.focus();
}

function ChoosePassphrase({ model }: { model: OnboardingModel }) {
  const t = useT();
  const compact = useCompact();
  // A phone's default is an app PIN, with its biometric offered next (briefs/pin-unlock.md); a
  // passphrase is under Advanced. A computer chooses a passphrase, as before.
  const unlock = useDeviceUnlock();
  const phone = unlock !== null && unlock.reason !== "notSupported";
  // Where the phone can't keep a PIN (no secure hardware), its lock or a passphrase. A phone shows
  // its choices once it knows them, never one and then the other; one that has not answered in
  // ONBOARDING_PIN_WAIT_MS gets the passphrase, for good (a late answer changes nothing here).
  const decided = usePinOfferDecided(ONBOARDING_PIN_WAIT_MS);
  const pinSupported = decided === true;
  const methodName = useUnlockMethodName();
  const [passphrase, setPassphrase] = useState(false);
  useLayoutEffect(() => model.setPassphraseRoute(passphrase || decided === "gaveUp"), [model, passphrase, decided]);
  // Never on a phone, even before the engine answers: it has no OS keyring to hold the key.
  const keyringOffered = !device.info.mobile && !phone;
  const waiting = decided === null && device.info.mobile;
  const choice = waiting ? "waiting" : decided === "gaveUp" ? "passphrase" : phone && !passphrase ? (pinSupported ? "pin" : unlock.available ? "device" : "passphrase") : "passphrase";
  useEffect(() => {
    if (choice !== "waiting") focusStepIn(document.querySelector<HTMLElement>(".onboarding-body"), compact);
  }, [choice, compact]);
  // The step's frame stays, with the loading line, never a blank step.
  if (choice === "waiting")
    return (
      <p className="onboarding-note" role="status" data-testid="onboarding-protect-waiting">
        {t("onboarding.loading")}
      </p>
    );
  if (choice === "pin") return <SetPin model={model} offerBiometric={unlock?.biometrics === true || device.info.capabilities.biometrics} onPassphrase={() => setPassphrase(true)} />;
  if (choice === "device")
    return (
      <>
        <span className="onboarding-protect-art" aria-hidden="true">
          <MethodGlyph method={unlockMethod(unlock)} />
        </span>
        <Title>{t("onboarding.device.title")}</Title>
        {model.passphraseError && (
          <p className="form-problem" role="alert" data-testid="onboarding-device-error">
            {model.passphraseError}
          </p>
        )}
        <div className="onboarding-actions">
          <DashButton variant="filledBlue" size="large" fill disabled={model.busy} data-autofocus data-testid="onboarding-device-lock" onClick={() => void model.chooseDeviceLock()}>
            {t("onboarding.device.useWith", { method: methodName })}
          </DashButton>
          <DashButton variant="tintedBlue" size="large" fill disabled={model.busy} data-testid="onboarding-use-passphrase" onClick={() => setPassphrase(true)}>
            {t("onboarding.device.usePassphrase")}
          </DashButton>
        </div>
      </>
    );
  return (
    <SecretStep>
      <Title>{t("onboarding.passphrase.title")}</Title>
      {phone && !pinSupported && !unlock.available ? (
        <p className="onboarding-warning" role="note" data-testid="onboarding-device-no-lock">
          {unlock.reason === "noSecureLockScreen" ? t("onboarding.device.noLock") : t("onboarding.device.unsupported")}
        </p>
      ) : (
        <p className="onboarding-text">{t(model.flow === "hardware" ? "onboarding.hardware.local" : "onboarding.passphrase.text")}</p>
      )}
      <NewPassphraseForm
        testId="onboarding-passphrase"
        error={model.passphraseError}
        submitLabel={t("onboarding.continue")}
        onEdit={() => model.passphraseEdited()}
        onSubmit={(text, confirmation) => model.submitPassphrase(text, confirmation)}
      >
        {phone && decided !== "gaveUp" && (pinSupported || unlock.available) && (
          <DashButton variant="tintedBlue" data-testid="onboarding-use-pin" onClick={() => setPassphrase(false)}>
            {pinSupported ? t("onboarding.pin.usePin") : t("onboarding.device.useWith", { method: methodName })}
          </DashButton>
        )}
        {model.flow === "hardware" && <p className="onboarding-note">{t("onboarding.hardware.recovery")}</p>}
      </NewPassphraseForm>
      {keyringOffered && (
      <AdvancedDisclosure testId="onboarding-passphrase-advanced" summary={t("onboarding.advanced")}>
        {(close) => (
          <>
            <p className="onboarding-note">{t(model.flow === "hardware" ? "onboarding.hardware.noPassphrase" : "onboarding.passphrase.noPassphrase")}</p>
            <DashButton
              variant="tintedGray"
              disabled={model.busy}
              data-testid="onboarding-skip-passphrase"
              onClick={() => {
                // A refusal shows on the step: the sheet goes first.
                close();
                void model.skipEncryption();
              }}
            >
              {t("onboarding.passphrase.skip")}
            </DashButton>
          </>
        )}
      </AdvancedDisclosure>
      )}
    </SecretStep>
  );
}

/** Set a PIN, then Confirm PIN: the first entry waits in a ref, never in state, and is dropped once
 * the two match or the step goes away. A mismatch shakes and asks the confirmation again. */
function SetPin({ model, offerBiometric, onPassphrase }: { model: OnboardingModel; offerBiometric: boolean; onPassphrase: () => void }) {
  const t = useT();
  const client = useQueryClient();
  // What was read of a wallet wiped before this one says nothing of the new PIN.
  useEffect(() => credentialChanged(client), [client]);
  const { entry, confirming, mismatch, choose } = useNewPin({ disabled: model.busy, onPin: (pin) => model.choosePin(pin, offerBiometric) });
  const asked = confirming ? t("lock.pin.confirm") : t("lock.pin.set");
  return (
    <div className="pin-step" data-testid="onboarding-pin">
      <div className="pin-step-head">
        <Title key={confirming ? "confirm" : "set"}>{asked}</Title>
        <PinAsked>{asked}</PinAsked>
        <PinDots entry={entry} testId="onboarding-pin" />
        <PinStatus testId="onboarding-pin-status" status={mismatch ? t("lock.pin.mismatch") : model.passphraseError} refusal={entry.shake} />
      </div>
      <PinKeys entry={entry} disabled={model.busy} testId="onboarding-pin" />
      <PinChoices testId="onboarding" length={entry.length} disabled={model.busy} onLength={choose} onPassphrase={onPassphrase} />
    </div>
  );
}

/** "Use Face ID?" once the PIN is set: the phone's prompt shows when the wallet is made with it. */
function BiometricOffer({ model }: { model: OnboardingModel }) {
  const t = useT();
  const method = biometricMethod();
  const name = t(`lock.method.${method}`);
  return (
    <>
      <span className="onboarding-protect-art" aria-hidden="true">
        <MethodGlyph method={method} />
      </span>
      <Title>{t("lock.pin.useBiometric", { method: name })}</Title>
      <div className="onboarding-actions">
        <DashButton variant="filledBlue" size="large" fill disabled={model.busy} data-autofocus data-testid="onboarding-biometric-yes" onClick={() => void model.answerBiometric(true)}>
          {t("lock.pin.useBiometricYes")}
        </DashButton>
        <DashButton variant="tintedBlue" size="large" fill disabled={model.busy} data-testid="onboarding-biometric-no" onClick={() => void model.answerBiometric(false)}>
          {t("lock.pin.notNow")}
        </DashButton>
      </div>
    </>
  );
}

/** A phone's new wallet: its backup now, or later from Home (the wallet is made either way). */
function BackupOffer({ model }: { model: OnboardingModel }) {
  const t = useT();
  return (
    <>
      <span className="onboarding-protect-art" aria-hidden="true">
        <VectorIcon name="key" size={48} stroke={1.2} className="onboarding-protect-key" />
      </span>
      <Title>{t("onboarding.backup.title")}</Title>
      <p className="onboarding-text" data-testid="onboarding-backup-why">
        {t("onboarding.backup.why")}
      </p>
      <div className="onboarding-actions">
        <DashButton variant="filledBlue" size="large" fill disabled={model.busy} data-autofocus data-testid="onboarding-backup-now" onClick={() => model.backUpNow()}>
          {t("onboarding.backup.now")}
        </DashButton>
        <DashButton variant="tintedBlue" size="large" fill disabled={model.busy} data-testid="onboarding-backup-later" onClick={() => void model.backUpLater()}>
          {t("lock.pin.notNow")}
        </DashButton>
      </div>
    </>
  );
}

function ShowPhrase({ model }: { model: OnboardingModel }) {
  const t = useT();
  const [writtenGen, setWrittenGen] = useState<number | null>(null);
  const [unsaved, setUnsaved] = useState(false);
  const written = writtenGen === model.phraseGeneration;
  return (
    <>
      <Title>{t("onboarding.showPhrase.title")}</Title>
      <p className="onboarding-text">{RecoveryText.writeDown}</p>
      <PhraseGrid words={model.phraseWords} testId="onboarding-phrase-words" />
      <PhraseCopy key={model.phraseGeneration} words={model.phraseWords} />
      {model.flow === "create" && <CreateAdvanced model={model} onUnsaved={setUnsaved} />}
      <label className="check-row">
        <input
          type="checkbox"
          data-testid="onboarding-written-down"
          checked={written}
          disabled={model.busy}
          onChange={(e) => setWrittenGen(e.target.checked ? model.phraseGeneration : null)}
        />
        {t("onboarding.showPhrase.writtenDown")}
      </label>
      <DashButton
        variant="filledBlue"
        size="large"
        fill
        disabled={!written || unsaved || model.busy}
        data-testid="onboarding-phrase-continue"
        onClick={() => model.confirmWrittenDown()}
      >
        {t("onboarding.continue")}
      </DashButton>
      {unsaved && (
        <p className="onboarding-note" data-testid="create-bip39-unsaved">
          {t("onboarding.createPassphrase.unsaved")}
        </p>
      )}
    </>
  );
}

export function CreateAdvanced({ model, onUnsaved }: { model: OnboardingModel; onUnsaved: (unsaved: boolean) => void }) {
  const t = useT();
  const compact = useCompact();
  const id = useId();
  const [open, setOpen] = useState(false);
  const [text, setText] = useState("");
  const [confirmation, setConfirmation] = useState("");
  const newField = useEmptied<HTMLInputElement>(text);
  const repeatField = useEmptied<HTMLInputElement>(confirmation);
  const [acknowledged, setAcknowledged] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const added = model.bip39Passphrase !== "";
  const customized = model.wordCount === 24 || added;
  const edit = (next: { text?: string; confirmation?: string }) => {
    const nextText = next.text ?? text;
    const nextConfirmation = next.confirmation ?? confirmation;
    setText(nextText);
    setConfirmation(nextConfirmation);
    setError(null);
    onUnsaved(nextText !== "" || nextConfirmation !== "");
  };
  const submit = (event: FormEvent) => {
    event.preventDefault();
    const problem = bip39PassphraseProblem(text, confirmation, acknowledged);
    if (problem) return setError(problem);
    model.setBip39Passphrase(text);
    edit({ text: "", confirmation: "" });
  };
  const renderAdded = (interactive: boolean) => (
    <div
      className="onboarding-advanced"
      data-testid={interactive ? "create-bip39-passphrase" : undefined}
      aria-hidden={interactive ? undefined : true}
      inert={interactive ? undefined : true}
    >
      <p className="onboarding-warning" role={interactive ? "note" : undefined} data-testid={interactive ? "create-bip39-warning" : undefined}>
        {t("onboarding.createPassphrase.warning")}
      </p>
      <p className="form-ok" role={interactive ? "status" : undefined} data-testid={interactive ? "create-bip39-added" : undefined}>
        {t("onboarding.createPassphrase.added")}
      </p>
      <DashButton
        variant="tintedGray"
        data-testid={interactive ? "create-bip39-remove" : undefined}
        disabled={!interactive}
        tabIndex={interactive ? undefined : -1}
        onClick={() => {
          setAcknowledged(false);
          model.setBip39Passphrase("");
        }}
      >
        {t("onboarding.createPassphrase.remove")}
      </DashButton>
    </div>
  );
  const warning = (
    <p className="onboarding-warning" role="note" data-testid="create-bip39-warning">
      {t("onboarding.createPassphrase.warning")}
    </p>
  );
  // On a phone the link sits behind the sheet, so its label stays steady while the sheet opens.
  const summary = t((compact ? customized : !open && customized) ? "onboarding.options.custom" : "onboarding.advanced");
  return (
    <>
      <AdvancedDisclosure testId="create-advanced" summary={summary} onOpenChange={setOpen}>
        <div className="onboarding-advanced-body">
          <label className="check-row">
            <SwitchInput
              data-testid="onboarding-24-words"
              checked={model.wordCount === 24}
              aria-disabled={model.busy || undefined}
              onChange={(e) => {
                if (!model.busy) void model.setWordCount(e.target.checked ? 24 : 12);
              }}
            />
            {t("onboarding.welcome.words24")}
          </label>
          {model.wordCountError && (
            <p className="form-problem" role="alert" data-testid="onboarding-wordcount-error">
              {model.wordCountError}
            </p>
          )}
          {added ? (
            open && <div className="onboarding-advanced-section">{renderAdded(true)}</div>
          ) : (
            <div className="onboarding-advanced-section" data-testid="create-bip39-passphrase">
              <span className="scan-start-title">{t("onboarding.createPassphrase.submit")}</span>
              <p className="onboarding-note">{t("onboarding.createPassphrase.text")}</p>
              {warning}
              <form className="secret-form" onSubmit={submit}>
                <div className="form-field">
                  <label htmlFor={`${id}-new`}>{t("components.phrase.bip39")}</label>
                  <input ref={newField} id={`${id}-new`} type="password" autoComplete="off" data-testid="create-bip39-new" value={text} onChange={(e) => edit({ text: e.target.value })} />
                </div>
                <div className="form-field">
                  <label htmlFor={`${id}-repeat`}>{t("components.passphrase.repeat")}</label>
                  <input ref={repeatField} id={`${id}-repeat`} type="password" autoComplete="off" data-testid="create-bip39-repeat" value={confirmation} onChange={(e) => edit({ confirmation: e.target.value })} />
                </div>
                <label className="check-row">
                  <input
                    type="checkbox"
                    data-testid="create-bip39-acknowledge"
                    checked={acknowledged}
                    onChange={(e) => {
                      setAcknowledged(e.target.checked);
                      setError(null);
                    }}
                  />
                  {t("onboarding.createPassphrase.acknowledgement")}
                </label>
                {error && (
                  <p className="form-problem" role="alert" data-testid="create-bip39-error">
                    {error}
                  </p>
                )}
                <DashButton type="submit" variant="tintedBlue" fill data-testid="create-bip39-submit" disabled={!text}>
                  {t("onboarding.createPassphrase.submit")}
                </DashButton>
              </form>
            </div>
          )}
        </div>
      </AdvancedDisclosure>
      {added && (compact || !open) && renderAdded(!open)}
    </>
  );
}

function VerifyPhrase({ model }: { model: OnboardingModel }) {
  const t = useT();
  return (
    <>
      <Title>{t("onboarding.verify.title")}</Title>
      <p className="onboarding-text">{t("onboarding.verify.text")}</p>
      <VerifyWords check={model} />
    </>
  );
}

/** The restore's options under Advanced on the phrase's screen: open from the start when they are
 * not the defaults. A phone keeps them in a sheet, so nothing on the screen moves. */
function RestoreAdvanced({ model }: { model: OnboardingModel }) {
  const t = useT();
  const compact = useCompact();
  const [open, setOpen] = useState(model.customRestoreOptions);
  // Outlives the options' closing, so a date already left keeps its error when they reopen.
  const touched = useState(false);
  const summary = t(!open && model.customRestoreOptions ? "onboarding.options.custom" : "onboarding.restore.advanced");
  if (compact)
    return (
      <AdvancedDisclosure testId="restore-advanced" summary={summary}>
        <RestoreOptionsFields model={model} touched={touched} />
      </AdvancedDisclosure>
    );
  return (
    <>
      <details className="onboarding-advanced" open={open} onToggle={(event) => setOpen(event.currentTarget.open)}>
        <summary data-testid="restore-advanced">{summary}</summary>
        {open && (
          <div className="onboarding-body" data-testid="restore-options">
            <RestoreOptionsFields model={model} touched={touched} />
          </div>
        )}
      </details>
      {!open && model.birthDateError && <p className="form-problem" role="alert">{model.birthDateError}</p>}
    </>
  );
}

/** A phone asks the wallet's age beside its phrase: a date spares most of the download. "I don't
 * know" is the default and scans everything. */
function FirstUsed({ model }: { model: OnboardingModel }) {
  const t = useT();
  const id = useId();
  const compact = useCompact();
  if (!model.phone) return null;
  const day = model.scanStart === "date" ? model.scanDate : "";
  return (
    <div className="form-field first-used">
      <span id={id}>{t("onboarding.options.firstUsed")}</span>
      <span className="first-used-field" onBlur={compact ? undefined : () => model.leftScanDate()}>
        <DateField
          label={t("onboarding.options.firstUsed")}
          labelledBy={id}
          describedBy={`${id}-hint`}
          placeholder={t("onboarding.options.firstUsedUnknown")}
          testId="restore-first-used"
          value={day}
          max={localToday()}
          onChange={(picked) => {
            // A tablet's own field can be emptied: that is "I don't know" again.
            if (picked === "") return model.setScanStart("genesis");
            model.setScanDate(picked);
            model.setScanStart("date");
          }}
        />
        {/* Its place is kept: the field does not change width with a date in it. */}
        <DashButton variant="tintedGray" disabled={day === ""} data-hidden={day === "" || undefined} data-testid="restore-first-used-clear" onClick={() => model.setScanStart("genesis")}>
          {t("onboarding.options.firstUsedClear")}
        </DashButton>
      </span>
      <p className="form-hint" id={`${id}-hint`}>
        {t("onboarding.options.firstUsedHint")}
      </p>
      {compact && model.birthDateError && <p className="form-problem" role="alert">{model.birthDateError}</p>}
    </div>
  );
}

/** A large download over a connection that may charge for data: asked once, before it starts. */
function AskDownload({ model }: { model: OnboardingModel }) {
  if (model.download === null) return null;
  return <DownloadSheet bytes={model.download} onAnswer={(answer) => void model.answerDownload(answer)} onClose={() => model.dismissDownload()} />;
}

/** Today on this device's calendar, as a date field's value. */
function localToday(): string {
  const now = new Date();
  return dayText({ year: now.getFullYear(), month: now.getMonth() + 1, day: now.getDate() });
}

/** The restore's options: the BIP39 passphrase, Dash Core compatibility and where the scan starts. */
function RestoreOptionsFields({ model, touched }: { model: OnboardingModel; touched: [boolean, (on: boolean) => void] }) {
  const t = useT();
  const id = useId();
  const scan = model.scanStart;
  const { birthHeight, coreCompat } = model.options;
  const [dateTouched, setDateTouched] = touched;
  const { locale } = useBackend();
  const compact = useCompact();
  const datePending = scan === "date" && ((!model.birthDateValid && !model.birthDateError) || (model.scanDate === "" && !dateTouched));
  // A phone's date is on the phrase's own screen (`FirstUsed`).
  const dated = model.phone && scan === "date" ? parseDay(model.scanDate) : null;
  return (
    <>
      <Bip39Field
        testId="restore-bip39"
        revealable
        hint={t("onboarding.options.bip39Hint")}
        value={model.bip39Passphrase}
        onChange={(text) => model.setBip39Passphrase(text)}
      />
      <label className="check-row">
        <SwitchInput
          data-testid="restore-core-compat"
          checked={coreCompat}
          disabled={model.entry.coreOnly}
          aria-describedby={coreCompat && !model.entry.coreOnly ? `${id}-also-in-core` : undefined}
          onChange={(e) => model.setCoreCompatible(e.target.checked)}
        />
        {t("onboarding.options.coreCompat")}
      </label>
      {/* A phrase that only Dash Core takes says it under the phrase. */}
      {coreCompat && !model.entry.coreOnly && (
        <p id={`${id}-also-in-core`} className="form-hint" role="note" data-testid="restore-option-also-in-core">
          {t("settings.backups.files.alsoInCore")}
        </p>
      )}
      <div className="scan-start" role="group" aria-labelledby={`${id}-scan-title`}>
        <span id={`${id}-scan-title`} className="scan-start-title">
          {t("onboarding.options.scanFrom")}
        </span>
        <label className="check-row">
          <input type="radio" name={`${id}-scan`} data-testid="restore-scan-genesis" checked={scan === "genesis" || dated !== null} onChange={() => model.setScanStart("genesis")} />
          {dated ? t("onboarding.options.fromDate", { date: dayLabel(dated, locale) }) : t("onboarding.options.genesis")}
        </label>
        {!model.phone && (
          <label className="check-row">
            <input type="radio" name={`${id}-scan`} data-testid="restore-scan-date" checked={scan === "date"} onChange={() => model.setScanStart("date")} />
            {t("onboarding.options.date")}
          </label>
        )}
        {scan === "date" && !model.phone && (
          // A computer's field counts as touched once left; a narrow window's opens a sheet, so only a pick does.
          <span
            className="scan-date"
            onBlur={
              compact
                ? undefined
                : () => {
                    setDateTouched(true);
                    model.leftScanDate();
                  }
            }
          >
            <DateField
              label={t("onboarding.options.dateLabel")}
              placeholder={t("onboarding.options.dateLabel")}
              testId="restore-date"
              value={model.scanDate}
              max={localToday()}
              onChange={(day) => {
                setDateTouched(true);
                model.setScanDate(day);
              }}
            />
          </span>
        )}
        <label className="check-row">
          <input type="radio" name={`${id}-scan`} data-testid="restore-scan-height" checked={scan === "height"} onChange={() => model.setScanStart("height")} />
          {t("onboarding.options.height")}
        </label>
        {scan === "height" && (
          <input
            type="number"
            min={0}
            step={1}
            className="scan-input"
            aria-label={t("onboarding.options.heightLabel")}
            data-testid="restore-height"
            value={model.scanHeight}
            onChange={(e) => model.setScanHeight(e.target.value)}
          />
        )}
        {datePending ? (
          // A narrow window's field says it in its own placeholder.
          !compact && (
            <p className="form-hint" data-testid="restore-date-hint">
              {t("onboarding.options.datePick")}
            </p>
          )
        ) : model.birthDateError ? (
          <p className="form-problem" role="alert">
            {model.birthDateError}
          </p>
        ) : (
          // A phone says only where a chosen date or height starts the scan; the beginning needs no line.
          <>
            {(!compact || scan !== "genesis") && (
              <p className="form-hint" data-testid="restore-scan-start">
                {birthHeight ? t("onboarding.options.startsAt", { height: birthHeight }) : t("onboarding.options.startsAtFirst")}
              </p>
            )}
            {!birthHeight && !compact && (
              <p className="form-hint" data-testid="restore-first-block-slow">
                {t("onboarding.options.firstBlockSlow")}
              </p>
            )}
          </>
        )}
      </div>
    </>
  );
}
