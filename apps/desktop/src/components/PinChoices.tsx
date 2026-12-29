// The other ways to protect a wallet where a new PIN is typed (first run, the new PIN after a reset
// with the recovery phrase, Change PIN): quiet links under the pad, the PIN's other length and a
// passphrase, the same at every step. They are buttons in the step, so they move nothing and every
// screen reader reaches them.

import { PIN_LENGTHS, type PinLength } from "../app/pin";
import { useT } from "../i18n";
import { WalletName } from "./walletName";

export function PinChoices({
  testId,
  length,
  disabled = false,
  hidden = false,
  onLength,
  onPassphrase,
  onPhrase,
  phraseOf,
}: {
  testId: string;
  /** The length being typed: the link offers the other one. */
  length: PinLength;
  disabled?: boolean;
  /** Holds the links' room on a step that has none (the current PIN), so the next step moves nothing. */
  hidden?: boolean;
  onLength: (length: PinLength) => void;
  onPassphrase?: () => void;
  /** The recovery phrase, still to be written down, in the wallet the phone lost the key of. */
  onPhrase?: () => void;
  /** That wallet's name, where it is not the one shown. */
  phraseOf?: string;
}) {
  const t = useT();
  const other = PIN_LENGTHS.find((n) => n !== length)!;
  return (
    <div className="pin-choices" data-hidden={hidden || undefined} inert={hidden}>
      <button type="button" className="pin-step-foot" disabled={disabled} data-testid={`${testId}-length`} onClick={() => onLength(other)}>
        {t("lock.pin.useDigits", { digits: String(other) })}
      </button>
      {onPassphrase && (
        <button type="button" className="pin-step-foot" disabled={disabled} data-testid={`${testId}-use-passphrase`} onClick={onPassphrase}>
          {t("lock.pin.usePassphrase")}
        </button>
      )}
      {onPhrase && (
        <button type="button" className="pin-step-foot" disabled={disabled} data-testid={`${testId}-phrase`} onClick={onPhrase}>
          {t("onboarding.recovery.show")}{" "}
          {phraseOf && <WalletName name={phraseOf} className="pin-choice-name" />}
        </button>
      )}
    </div>
  );
}
