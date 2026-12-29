import type { FormEvent, ReactNode, Ref } from "react";
import type { NetworkInfo } from "../../api/generated/types";
import { DashLogo, EyeIcon, NetworkCapsule } from "../../components/basics";
import { VectorIcon } from "../../components/icons/vector";
import { PinDots, PinKeys, PinStatus, type PinBiometricKey, type PinEntry } from "../../components/PinPad";
import { useT } from "../../i18n";
import type { scanPrompt } from "../LockScanToPay";
import { CaptureGuard } from "../../app/ui";

interface Pin {
  entry: PinEntry;
  wait: number | null;
  attemptsLeft?: number | null;
  gone: boolean;
  disabled: boolean;
  biometric: PinBiometricKey | null;
  reset?: () => void;
  setup: ReactNode;
}

interface Unlock {
  deviceLock: boolean;
  keyLost: boolean;
  biometric: boolean;
  fieldShown: boolean;
  blocked: boolean;
  working: boolean;
  glyph: ReactNode;
  label: string;
  promptUnlock: () => void;
  typePassphrase: () => void;
  field: Ref<HTMLInputElement>;
  passphrase: string;
  setPassphrase: (value: string) => void;
  shown: boolean;
  setShown: (value: boolean) => void;
  submit: (event: FormEvent) => void;
  mixing: ReactNode;
}

interface Feedback {
  scanned: ReturnType<typeof scanPrompt>;
  onForgot?: () => void;
  /** The phone lost the wallet's key: what a wallet without a recovery phrase comes back from. */
  onStartOver?: () => void;
  line: string | null;
  faded: boolean;
}

interface Props extends Feedback {
  root: Ref<HTMLDivElement>;
  covered: boolean;
  network: NetworkInfo;
  pending: boolean;
  report: ReactNode;
  mixingContinues: boolean;
  quick: ReactNode;
  pin?: Pin;
  unlock: Unlock;
}

function Dial({ children }: { children: ReactNode }) {
  return (
    <span className="phone-dial" aria-hidden="true">
      <span className="phone-dial-face">{children}</span>
    </span>
  );
}

/** The PIN lock: the entry, then the lock report (a payment signed before the lock may still go
 * out: it sits above the pad, as main's did, never pushed under it), then the pad. */
function PinLock({ pin, scanned, line, faded, onForgot, onStartOver, report }: Feedback & { pin: Pin; report: ReactNode }) {
  const t = useT();
  const status = faded ? null : line;
  if (pin.setup) return <><div className="phone-pin-setup" data-testid="lock-new-pin-step">{pin.setup}</div>{report}</>;
  if (pin.gone) return (
    <>
      <h1 className="sr-only">{t("lock.title")}</h1>
      <div className="phone-gone">
        {onForgot && (
          <button className="phone-unlock" type="button" data-testid="lock-forgot" onClick={onForgot}>
            <Dial><VectorIcon name="key" size={60} stroke={1.35} /></Dial>
            <span className="phone-unlock-label">{t("lock.device.restore")}</span>
          </button>
        )}
        {onStartOver && (
          <button className="phone-link" type="button" data-testid="lock-start-over" onClick={onStartOver}>
            {t(onForgot ? "onboarding.startOver.open" : "onboarding.startOver.title")}
          </button>
        )}
      </div>
      {report}
    </>
  );
  return (
    <>
      <div className="phone-pin">
        <h1 className="pin-title">{t("lock.pin.enter")}</h1>
        <PinDots entry={pin.entry} testId="lock-pin" />
        <div className="phone-pin-feedback">
          {pin.wait === null && status === null && !pin.entry.refused && scanned ? (
            <p className="pin-status" aria-live="polite" data-testid={scanned.testId}>{t(scanned.key)}</p>
          ) : (
            <PinStatus testId="lock-error" status={status} attemptsLeft={pin.attemptsLeft} waitSecs={pin.wait} wrong={pin.entry.refused} refusal={pin.entry.shake} />
          )}
        </div>
        <div className="phone-pin-links">
          {pin.reset && <button className="phone-link" type="button" data-testid="lock-set-new-pin" onClick={pin.reset}>{t("lock.pin.setNew")}</button>}
          {onForgot && <button className="phone-link" type="button" data-testid="lock-forgot" onClick={onForgot}>{t("lock.pin.forgot")}</button>}
        </div>
      </div>
      {report}
      <div className="phone-pad">
        <PinKeys entry={pin.entry} disabled={pin.disabled} biometric={pin.biometric} testId="lock-pin" />
      </div>
    </>
  );
}

function UnlockForm({ unlock, line, faded, scanned, onForgot, onStartOver }: Feedback & { unlock: Unlock }) {
  const t = useT();
  const typing = !unlock.deviceLock && unlock.fieldShown;
  return (
    <form className="phone-form" onSubmit={unlock.submit} data-testid="lock-form" data-typing={typing || undefined}>
      {/* The screen's heading for a screen reader where the dial's label stands for it. */}
      {!(typing && !unlock.biometric) && <h1 className="sr-only">{unlock.deviceLock ? t("lock.device.welcome") : t("lock.title")}</h1>}
      {unlock.keyLost && <Dial><VectorIcon name="key" size={60} stroke={1.35} /></Dial>}
      {unlock.mixing}
      {(unlock.deviceLock ? !unlock.keyLost : unlock.biometric) && (
        <button className="phone-unlock" type="button"
          disabled={unlock.blocked || (!unlock.deviceLock && unlock.working)} aria-busy={unlock.working || undefined}
          data-testid={unlock.deviceLock ? "lock-device" : "lock-biometric"} onClick={unlock.promptUnlock}>
          <Dial>{unlock.glyph}</Dial>
          <span className="phone-unlock-label">{unlock.label}</span>
        </button>
      )}
      {unlock.biometric && !typing && (
        <div className="phone-passphrase">
          <button className="phone-link" type="button" data-testid="lock-use-passphrase" onClick={unlock.typePassphrase}>
            {t("lock.device.usePassphrase")}
          </button>
        </div>
      )}
      {typing && (
        <div className="phone-passphrase">
          <CaptureGuard />
          {!unlock.biometric && <>
            <Dial><VectorIcon name="lock" size={32} stroke={1.65} /></Dial>
            <h1 className="phone-heading">{t("lock.title")}</h1>
          </>}
          <div className="phone-password">
            <input
              ref={unlock.field}
              className="lock-field"
              data-testid="lock-field"
              type="password"
              aria-label={t("lock.passphrase")}
              placeholder={t("lock.passphrase")}
              autoComplete="current-password"
              enterKeyHint="go"
              value={unlock.passphrase}
              disabled={unlock.blocked || unlock.working}
              aria-invalid={!!line && !faded}
              aria-describedby={line && !faded ? "lock-error" : undefined}
              onChange={(e) => unlock.setPassphrase(e.target.value)}
              {...(unlock.shown ? { type: "text", autoCapitalize: "none", autoCorrect: "off", spellCheck: false } : {})}
            />
            <button type="button" className="lock-reveal" data-testid="lock-reveal" aria-pressed={unlock.shown}
              aria-label={unlock.shown ? t("lock.hidePassphrase") : t("lock.showPassphrase")}
              disabled={unlock.blocked} onClick={() => unlock.setShown(!unlock.shown)}>
              <EyeIcon hidden={unlock.shown} />
            </button>
          </div>
          <button type="submit" className="phone-submit" disabled={unlock.working || !unlock.passphrase || unlock.blocked} data-testid="lock-submit">
            {unlock.working ? t("lock.unlocking") : t("lock.unlock")}
          </button>
        </div>
      )}
      <div className="phone-feedback">
        <p id="lock-error" className="lock-error" role="alert" data-testid="lock-error" data-faded={!unlock.keyLost && faded || undefined}>
          {unlock.keyLost ? t("lock.device.keyLost") : line}
        </p>
        {scanned && <p aria-live="polite" data-testid={scanned.testId}>{t(scanned.key)}</p>}
      </div>
      {onForgot && <button className="phone-link" type="button" data-testid="lock-forgot" onClick={onForgot}>
        {unlock.deviceLock ? t("lock.device.restore") : t("lock.forgot")}
      </button>}
      {onStartOver && <button className="phone-link" type="button" data-testid="lock-start-over" onClick={onStartOver}>{t("onboarding.startOver.open")}</button>}
    </form>
  );
}

export function PhoneLock(props: Props) {
  const t = useT();
  const { root, covered, network, pending, pin, unlock, mixingContinues, quick, report } = props;
  const kind = pin ? "pin" : unlock.deviceLock ? "device" : unlock.biometric ? "biometric" : "passphrase";
  return (
    <div ref={root} className="lock-screen phone-lock" role="dialog" aria-modal="true" aria-label={t(pin?.setup ? "lock.pin.setNew" : "lock.title")}
      data-testid="lock-screen" data-unlock={pending ? undefined : kind} aria-busy={pending || undefined} inert={covered}>
      <div className="phone-column" data-testid="lock-column">
        <div className="phone-brand" data-testid="lock-brand">
          <DashLogo className="lock-logo" />
          <NetworkCapsule network={network} testId="lock-network" />
        </div>
        {!pending && <>
          {mixingContinues && !pin?.gone && !pin?.setup && <p className="phone-mixing" role="status" data-testid="lock-mixing-continues">{t("lock.mixingContinues")}</p>}
          {pin ? <PinLock {...props} pin={pin} /> : <><UnlockForm {...props} />{report}</>}
          {quick && <div className="phone-quick" data-testid="lock-quick">{quick}</div>}
        </>}
      </div>
    </div>
  );
}
