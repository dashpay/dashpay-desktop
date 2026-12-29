// The app PIN's names for the screens, from the native lane's contract (app/deviceUnlock.ts,
// docs/design/MOBILE-UNLOCK.md "App PIN (contract)").

import type { DeviceUnlockStatus } from "../api/generated/types";
import type { Translate } from "../i18n";

export { isPinCredential, isWellFormedPin, PIN_LENGTH, PIN_LENGTHS, pinCredential, pinLengthOf, type PinLength } from "./deviceUnlock";

/** The open (or locked) wallet is protected by an app PIN. */
/** From this many tries left, the line says what the last one does (U4). */
export const FEW_PIN_TRIES = 3;

/** The tries left before the PIN goes, as one short line: the count, and for the last few what
 * the last one does. */
export function triesLeftText(t: Translate, left: number): string {
  return t(left <= FEW_PIN_TRIES ? "lock.pin.lastTries" : "lock.pin.triesLeft", { count: left });
}

/** A wrong PIN's one line: "Wrong PIN" alone while more than a few tries remain; for the last few,
 * what the last try does ("2 tries, then you need your phrase"). */
export function wrongPinText(t: Translate, left: number): string {
  return left <= FEW_PIN_TRIES ? t("lock.pin.lastTries", { count: left }) : t("components.pin.wrong");
}

export const isPinWallet = (status: DeviceUnlockStatus | null | undefined): boolean => status?.pin === true;
