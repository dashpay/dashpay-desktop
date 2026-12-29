// dw-fixture-module: never in a production build (vite.config.ts, noFixtureModules).
// The fixture's phone (`?device=ios|android`; docs/design/MOBILE-UNLOCK.md): its screen lock, the
// kind of wallet the vault is, and the system prompt the real shell shows before it reads the
// device secret. A phone's default wallet is an app PIN with Face ID (or a fingerprint) on top, as
// the real app makes it (briefs/pin-unlock.md); the PIN is `FIXTURE_PIN`.
//
//   phoneLock=biometric|passcode|none   the phone's own lock (default: Face ID on iOS, a
//                                       fingerprint on Android, over a passcode)
//   unlock=pin|pin-nobio|device|passphrase|biometric
//                                       the wallet: a PIN with biometric unlock (default), a PIN
//                                       alone, protected by the phone's lock (wallets made before
//                                       the PIN), a passphrase, or a passphrase with biometric
//                                       unlock on (`biometrics=1` is kept as the last one)
//   pinDigits=4                         its PIN has four digits (`FIXTURE_SHORT_PIN`), not six
//   pinLengthUnread=<n>                 the first n statuses can't say how many digits it has
//   pinFailed=<n>                       wrong PINs so far: from 3 each attempt waits, at 10 the PIN and
//                                       biometric items are gone and only the recovery phrase opens
//                                       the wallet (the PIN's own counter, as the native lane keeps);
//                                       with `backup=pending` it stops at 9, the longest wait
//   keyGone=1                           the phone lost the key of an open wallet nobody wrote down:
//                                       a new PIN is due (`newPinDue`, `replace_lost_pin`)
//   pinInvalidated=1                    the phone invalidated the PIN's store key for good: the PIN
//                                       answers `app.pin_invalidated`; the biometric item still opens
//   prompt=ok|cancel|fail|lockedOut|timeout|hold   how the system prompts end (repeat the key
//                                       for a sequence; the last one stays); `hold` waits for
//                                       `answerPrompt`. `promptMs=<ms>` is how long a prompt shows.

import type { AppError, DevicePrompt, DeviceUnlockStatus, GrantPurposeSpec, PaymentTarget, PinProbeStatus } from "../api/generated/types";
import { sendWords } from "../components/sendWords";
import { pinOf } from "../app/deviceUnlock";
import { isPinCredential, pinCredential } from "../app/pin";
import { shortId } from "../contacts/model";
import type { World } from "./scenarios";
import { DEFAULT_UI_SETTINGS } from "./settings";
import { defaultAutoLockSecs } from "../settings/autoLock";

export type PhoneLock = "biometric" | "passcode" | "none";
export type PhoneWallet = "pin" | "pin-nobio" | "device" | "passphrase" | "biometric";
export type PromptAnswer = "ok" | "cancel" | "fail" | "lockedOut" | "timeout" | "hold";
export const PHONE_LOCKS: readonly PhoneLock[] = ["biometric", "passcode", "none"];
export const PHONE_WALLETS: readonly PhoneWallet[] = ["pin", "pin-nobio", "device", "passphrase", "biometric"];
export const PROMPT_ANSWERS: readonly PromptAnswer[] = ["ok", "cancel", "fail", "lockedOut", "timeout", "hold"];

export interface PhoneOptions {
  os: "ios" | "android";
  lock: PhoneLock;
  wallet: PhoneWallet;
  answers: PromptAnswer[];
  promptMs?: number;
  /** The wallet's PIN has four digits (`pinDigits=4`). */
  shortPin?: boolean;
  /** `pinLengthUnread=<n>`: statuses that can't say the PIN's length yet (the store failed to read). */
  pinLengthUnread?: number;
  /** Wrong PINs so far (`pinFailed`). */
  pinFailed?: number;
  /** The phone invalidated the PIN's store key for good (`pinInvalidated=1`). */
  pinInvalidated?: boolean;
  /** The phone lost the open wallet's key, and its phrase was never backed up (`keyGone=1`). */
  keyGone?: boolean;
  /** `pin=noHardware`: no secure hardware for a PIN's items or the lock's keys (the Android emulator). */
  noHardware?: boolean;
  /** `pinUnknown=<n>`: the first n PIN probe requests find the probe still out (`pinUnknown`). */
  pinUnknownReads?: number;
}

export interface PhoneWorld {
  os: "ios" | "android";
  lock: PhoneLock;
  /** The vault's passphrase is the phone's secret: every credential is the system prompt. */
  protected: boolean;
  /** The vault opens with the app PIN (its passphrase is the PIN's credential marker). */
  pin: boolean;
  /** Wrong PINs since the last right one; the PIN's own counter, apart from the vault's. */
  pinFailed: number;
  /** No PIN attempt is taken before this (ms since the epoch). */
  pinWaitUntil: number | null;
  /** The last attempt failed: the PIN and biometric items are gone (`app.pin_destroyed`). */
  pinDestroyed: boolean;
  /** The phone invalidated the PIN's store key (`app.pin_invalidated`); the biometric item is kept. */
  pinInvalidated?: boolean;
  /** The vault can't be written (a full disk): a new PIN is not saved. */
  vaultFull?: boolean;
  /** Nor the backup record: a phrase written down counts, and that is not saved. */
  recordFull?: boolean;
  /** The unwritten phrase was shown while a new PIN was due: backed up, that PIN stays due. */
  newPinStays?: boolean;
  /** A new PIN took the lost one's place and the vault's write may not have landed: no key is lost, but that
   * PIN is not tried and the new one stays due. */
  pinUnproven?: boolean;
  /** The phone lost the secret (its screen lock was removed). */
  keyLost: boolean;
  /** No secure hardware: no app PIN and no device lock can be kept (`pin=noHardware`). */
  noHardware?: boolean;
  /** Android 10: PIN wallets, but the phone's lock can't be asked. */
  osTooOld?: boolean;
  /** PIN probe requests left that find the probe still out (`pinUnknown=<n>`). */
  pinUnknownReads?: number;
  /** Statuses left that can't say the PIN's length (`pinLengthUnread=<n>`). */
  pinLengthUnread?: number;
  /** The PIN probe has answered: a status says what it said. */
  pinProbed?: boolean;
  /** PIN probe requests so far, for e2e: none from a lock screen or a launch. */
  probeCalls: number;
  /** How the next prompts end; the last one stays. */
  answers: PromptAnswer[];
  /** System prompts shown so far, for e2e. */
  prompts: number;
  promptMs: number;
  recoveryUnfinished?: boolean;
}

/** The device secret a protected vault is encrypted with; no typed passphrase matches it. */
export const DEVICE_SECRET = "fixture: the phone's device secret";
/** The fixture PIN wallet's PIN. */
export const FIXTURE_PIN = "123456";
/** The same wallet's with `pinDigits=4`. */
export const FIXTURE_SHORT_PIN = "1234";
const PROMPT_MS = 450;

/** Turns a fresh world into the phone's: its lock, and the scenario's vault as `options.wallet`. */
export function applyPhone(world: World, options: PhoneOptions) {
  const secure = options.lock !== "none";
  const wallet = options.wallet === "device" && !secure ? "passphrase" : options.wallet;
  const encrypted = world.lock.encrypted && world.lock.state !== "noVault";
  const pin = encrypted && (wallet === "pin" || wallet === "pin-nobio");
  // A phone's signing window lasts until the lock or an away (shell::vault_lock::window_lasts).
  if (world.signingUntil !== null) world.signingUntil = Number.POSITIVE_INFINITY;
  world.phone = {
    os: options.os,
    lock: options.lock,
    protected: encrypted && wallet === "device",
    pin,
    pinFailed: 0,
    pinWaitUntil: null,
    pinDestroyed: false,
    pinInvalidated: pin && (options.pinInvalidated === true || options.keyGone === true),
    keyLost: wallet === "device" && options.keyGone === true,
    noHardware: options.noHardware,
    pinUnknownReads: options.pinUnknownReads,
    pinLengthUnread: options.pinLengthUnread,
    probeCalls: 0,
    answers: options.answers.length > 0 ? options.answers : ["ok"],
    prompts: 0,
    promptMs: options.promptMs ?? PROMPT_MS,
  };
  if (world.phone.protected) world.passphrase = DEVICE_SECRET;
  if (pin) world.passphrase = pinCredential(options.shortPin ? FIXTURE_SHORT_PIN : FIXTURE_PIN);
  if (pin && options.pinFailed) countPinFailures(world, options.pinFailed);
  if (options.keyGone) {
    world.phraseBackups = Object.fromEntries(world.lock.walletsWithSecrets.map((id) => [id, "pending" as const]));
    world.phraseBackupsMigrated = true;
  }
  // A phone's settings file starts with its own Auto-Lock default (settings/autoLock.ts).
  if (world.settings.ui.autoLockSecs === DEFAULT_UI_SETTINGS.autoLockSecs) world.settings.ui = { ...world.settings.ui, autoLockSecs: defaultAutoLockSecs(true) };
  // Slot B is the phone's biometric unlock: on only for the wallet that asks for it.
  world.lock = { ...world.lock, quickUnlockEnrolled: encrypted && (wallet === "biometric" || wallet === "pin") && options.lock === "biometric" && !world.phone.pinDestroyed };
}

/** Whether this probe request still finds the probe out: counts the requests `pinUnknown=<n>` allows. */
function unknownRead(phone: PhoneWorld): boolean {
  if (!phone.pinUnknownReads) return false;
  phone.pinUnknownReads -= 1;
  return true;
}

/** What this status says of the PIN's length: nothing while it can't be read (`pinLengthUnread`). */
function pinLengthRead(world: World): { pinLength?: number } {
  if (world.phone!.pinLengthUnread) {
    world.phone!.pinLengthUnread -= 1;
    return {};
  }
  // dw-app: a PIN the phone dropped takes the shortest entry, which says so.
  if (world.phone!.pinInvalidated) return { pinLength: 4 };
  return isPinCredential(world.passphrase) ? { pinLength: pinOf(world.passphrase).length } : {};
}

/** dw-app `way_back_in`: nothing opens the wallet after its next lock. */
export function wayBackIn(world: World): "open" | "newPin" | "phrase" {
  const phone = world.phone;
  if (!phone || !world.lock.encrypted) return "open";
  const lost = phone.pin ? phone.pinDestroyed || phone.pinUnproven || (phone.pinInvalidated === true && !world.lock.quickUnlockEnrolled) : phone.protected && phone.keyLost;
  if (!lost) return "open";
  return world.lock.state === "unlocked" && !phone.pinDestroyed && (phone.newPinStays || !everyPhraseBackedUp(world)) ? "newPin" : "phrase";
}

/** dw-app `start_over_allowed`: the phone lost a locked PIN wallet's key, and no phrase is backed up
 * (the fixture has no `phraseOnly`, install mark or attempt of an earlier process). */
export function startOverDue(world: World): boolean {
  const { phone, lock } = world;
  if (!phone?.pin || lock.state === "unlocked" || phone.pinDestroyed || phone.pinInvalidated !== true || lock.quickUnlockEnrolled) return false;
  return lock.walletsWithSecrets.every((id) => (world.phraseBackups?.[id] ?? (world.phraseBackupsMigrated ? "pending" : null)) === "pending");
}

/** dw-app `earlier_backup`: of a locked wallet whose key is lost. */
function earlierBackup({ lock, settings, wallets }: World, keyLost: boolean): Pick<DeviceUnlockStatus, "earlierBackup"> {
  if (lock.state === "unlocked" || !keyLost) return {};
  if (settings.backupsUnread) return { earlierBackup: "unknown" };
  return settings.backups.some((b) => wallets.some((w) => w.summary.walletId === b.walletId)) ? { earlierBackup: "here" } : {};
}

const newPinDue = (world: World) => wayBackIn(world) === "newPin";

/** Refuses a wallet that would go with the vault at its next lock, as dw-app's `adding_wallet`. */
export function refuseWithoutWayBack(world: World) {
  const way = wayBackIn(world);
  if (way === "newPin") throw fail("app.new_pin_needed", "fixture: set a new PIN first");
  if (way === "phrase") throw fail("app.restore_needed", "fixture: only the recovery phrase opens this wallet again");
}

/** `device_unlock_status`: on the desktop, no device-protected wallets. */
export function deviceUnlockStatus(world: World): DeviceUnlockStatus {
  const phone = world.phone;
  const biometricUnlock = world.lock.encrypted && world.lock.quickUnlockEnrolled;
  if (!phone) return { available: false, reason: "notSupported", biometrics: false, protected: false, keyLost: false, biometricUnlock, pin: false, pinWaitSecs: null, pinAttemptsLeft: null, pinUnknown: false };
  const secure = phone.lock !== "none" && !phone.noHardware && !phone.osTooOld;
  const pin = phone.pin && world.lock.encrypted;
  const keyLost = (phone.protected && phone.keyLost) || (pin && (phone.pinDestroyed || (phone.pinInvalidated === true && !biometricUnlock)));
  // `protected` stays true for a PIN wallet (docs/design/MOBILE-UNLOCK.md "App PIN (contract)"); the
  // fixture reads a destroyed PIN as `keyLost`, as nothing else in the status says so.
  return {
    available: secure,
    reason: phone.noHardware ? "noHardware" : phone.osTooOld ? "osTooOld" : secure ? null : "noSecureLockScreen",
    biometrics: phone.lock === "biometric",
    protected: (phone.protected || pin) && world.lock.encrypted,
    keyLost,
    biometricUnlock,
    pin,
    pinWaitSecs: pin ? pinWait(world) : null,
    pinAttemptsLeft: pin && !phone.pinDestroyed && everyPhraseBackedUp(world) && phone.pinFailed > 0 ? PIN_ATTEMPTS - phone.pinFailed : null,
    ...(pin ? pinLengthRead(world) : {}),
    ...(newPinDue(world) ? { newPinDue: true } : {}),
    ...(startOverDue(world) ? { startOverDue: true } : {}),
    ...earlierBackup(world, keyLost),
    // Only what the probe already answered: a status never starts it.
    pinUnknown: phone.pinProbed !== true,
    ...(phone.pinProbed && phone.noHardware ? { pinReason: "noHardware" as const } : {}),
  };
}

/** `device_unlock_pin_probe`: answers at once, for a screen about to offer a new PIN. */
export function pinProbeStatus(world: World): PinProbeStatus {
  const phone = world.phone;
  if (!phone) return { pinReason: "notSupported", pinUnknown: false };
  phone.probeCalls += 1;
  if (unknownRead(phone)) return { pinUnknown: true };
  phone.pinProbed = true;
  return phone.noHardware ? { pinReason: "noHardware", pinUnknown: false } : { pinUnknown: false };
}


const fail = (code: AppError["code"], message: string): AppError => ({ code, message, data: null });

/** dw-app `pin_unlock`: the tenth counted failure destroys the PIN. */
const PIN_ATTEMPTS = 10;

/** dw-app's facts in force (`phrase_backups`): a wallet with no record is pending once the earlier
 * list was taken (`adopt_phrase_backups`). */
export function phraseBackupFacts(world: World): Record<string, "verified" | "pending"> {
  const facts = { ...world.phraseBackups };
  if (world.phraseBackupsMigrated) for (const id of world.lock.walletsWithSecrets) facts[id] ??= "pending";
  return facts;
}

/** dw-app `save_unsaved`: what a full disk did not take is saved, if it takes it now. */
export function savePhraseBackups(world: World) {
  if (!world.phone?.recordFull) world.phraseBackupsSaved = undefined;
}

/** dw-app's cap (src/phrase_backup.rs): the last attempt destroys the PIN only while every wallet's
 * phrase is backed up, and that is saved (`savePhraseBackups`). */
export function pinLastDestroys(world: World): boolean {
  return !world.phraseBackupsSaved && everyPhraseBackedUp(world);
}

/** Before the one-time migration a wallet with no record reads as backed up here, as the migration
 * records it at start; dw-app itself waits until it is recorded. */
function everyPhraseBackedUp(world: World): boolean {
  const ids = world.lock.walletsWithSecrets;
  const facts = phraseBackupFacts(world);
  return ids.length > 0 && ids.every((id) => (facts[id] ?? "verified") === "verified");
}

/** Seconds before the next PIN attempt; `null` for none. */
export function pinWait(world: World): number | null {
  const until = world.phone?.pinWaitUntil ?? null;
  const left = until === null ? 0 : Math.ceil((until - Date.now()) / 1000);
  return left > 0 ? left : null;
}

/** `failures` wrong PINs: from the third, each next attempt waits as the vault's throttle does;
 * at the last, the PIN and biometric items are gone. */
function countPinFailures(world: World, failures: number) {
  const phone = world.phone!;
  phone.pinFailed = Math.min(failures, pinLastDestroys(world) ? PIN_ATTEMPTS : PIN_ATTEMPTS - 1);
  phone.pinDestroyed = phone.pinFailed >= PIN_ATTEMPTS;
  phone.pinWaitUntil = !phone.pinDestroyed && phone.pinFailed >= 3 ? Date.now() + 60 * 6 ** (phone.pinFailed - 3) * 1000 : null;
}

/** One PIN attempt against a PIN wallet, counted before it is judged (the native lane's rule):
 * the contract's `app.pin_wait`, `app.pin_wrong` and `app.pin_destroyed`. */
export function checkPin(world: World, pin: string) {
  const phone = world.phone;
  if (!phone?.pin) throw fail("app.pin_not_protected", "fixture: this wallet has no PIN");
  if (phone.pinDestroyed) throw fail("app.pin_destroyed", "fixture: the PIN is gone");
  if (phone.pinUnproven) {
    // dw-app `settled`: a restart only once the wallet is locked and there is no key left to lose.
    throw fail(world.lock.state === "locked" ? "app.device_unlock_restart" : "app.new_pin_unsaved", "fixture: the vault may not open with this PIN");
  }
  if (phone.pinInvalidated) throw fail("app.pin_invalidated", "fixture: the PIN's store key was invalidated");
  const wait = pinWait(world);
  if (wait !== null) throw { code: "app.pin_wait", message: "fixture: wait", data: { kind: "retryAfter", secs: wait } } satisfies AppError;
  // Not one digit fewer or more: it can't be this PIN, and it is not counted.
  if (isPinCredential(world.passphrase) && pin.length !== pinOf(world.passphrase).length) throw fail("app.pin_rejected", "fixture: this wallet's PIN has another length");
  if (everyPhraseBackedUp(world)) savePhraseBackups(world);
  if (pinCredential(pin) === world.passphrase) {
    phone.pinFailed = 0;
    phone.pinWaitUntil = null;
    return;
  }
  countPinFailures(world, phone.pinFailed + 1);
  if (phone.pinDestroyed) {
    world.lock = { ...world.lock, quickUnlockEnrolled: false };
    throw fail("app.pin_destroyed", "fixture: the PIN is gone");
  }
  const left = PIN_ATTEMPTS - phone.pinFailed;
  // dw-app tells the count from the first wrong PIN where the last one destroys it.
  const told = pinLastDestroys(world);
  throw { code: "app.pin_wrong", message: "fixture: wrong PIN", data: { kind: "pinWrong", attemptsLeft: told ? left : null } } satisfies AppError;
}

const ANSWER_ERRORS: Record<Exclude<PromptAnswer, "ok" | "hold">, AppError> = {
  cancel: fail("app.device_unlock_cancelled", "fixture: the prompt was cancelled"),
  fail: fail("app.device_unlock_failed", "fixture: the secure store failed"),
  lockedOut: fail("app.device_unlock_locked_out", "fixture: too many attempts"),
  timeout: fail("app.device_unlock_timeout", "fixture: the prompt timed out"),
};

/** dw-app's `payment_words`: a payment's prompt says the amount and whom it pays, read from the payment
 * itself, not the words the window sent. */
function paymentPrompt(world: World, payload: Record<string, unknown>, prompt: DevicePrompt): DevicePrompt {
  const purposes = [payload.purpose, ...((payload.purposes as unknown[] | undefined) ?? [])] as (GrantPurposeSpec | undefined)[];
  const payment = purposes.find((p) => p?.kind === "payment");
  if (payment?.kind !== "payment") return prompt;
  const { duffs, payees } = paidBy(world, payment.to);
  // Not in this world: the handler answers.
  if (duffs === 0) return prompt;
  const unit = world.launch.network.kind === "mainnet" ? "DASH" : "tDASH";
  const [whole, frac] = (duffs / 1e8).toFixed(8).split(".");
  const amount = `${whole}.${frac.replace(/0+$/, "").padEnd(2, "0")} ${unit}`;
  const short = (s: string) => (s.startsWith("@") || s.includes("…") || s.length <= 17 ? s : `${s.slice(0, 8)}…${s.slice(-8)}`);
  const who = payees.length === 0 ? "" : short(payees[0]) + (payees.length > 1 ? ` +${payees.length - 1}` : "");
  const { head, tail } = sendWords(amount, who);
  return { ...prompt, title: head, subtitle: who ? tail : undefined };
}

/** Whom a payment pays and how much: a contact by its username once a lookup found it with them, else by its short id. */
function paidBy(world: World, to: PaymentTarget): { duffs: number; payees: string[] } {
  if (to.kind === "address") return { duffs: to.receivedDuffs ?? to.amountDuffs, payees: [to.address] };
  if (to.kind === "psbt") {
    const psbt = world.tools.psbts[to.psbt];
    const out = psbt?.outputs.filter((o) => !o.isMine) ?? [];
    return { duffs: out.reduce((n, o) => n + o.amount, psbt?.fee ?? 0), payees: out.map((o) => o.address ?? "") };
  }
  const d = world.send.drafts[to.draft];
  const contact = d?.contact && world.dashpay.contacts.find((c) => c.summary.contact === d.contact!.contact);
  const name = contact?.summary.username;
  const payees = contact ? [name && world.dashpay.provedNames?.[name] === contact.summary.contact ? `@${name}` : shortId(contact.summary.contact)] : (d?.recipients.map((r) => r.address) ?? []);
  return { duffs: d ? to.receivedDuffs : 0, payees };
}

/** The commands that show the system prompt, with its text; `null` for none (the handler then
 * answers, refusing a device credential the vault does not take). Biometric-only prompts are a
 * passphrase wallet's biometric unlock. */
export function promptFor(world: World, cmd: string, payload: Record<string, unknown>): { prompt: DevicePrompt; biometricOnly: boolean } | null {
  const phone = world.phone;
  if (!phone || phone.lock === "none") return null;
  const prompt = payload.prompt as DevicePrompt | undefined;
  const credential = payload.credential as { kind?: string; prompt?: DevicePrompt } | undefined;
  const isProtected = phone.protected && !phone.keyLost;
  switch (cmd) {
    // Asked only once a new PIN may be set.
    case "replace_lost_pin":
    case "reveal_lost_phrase":
      return prompt && wayBackIn(world) === "newPin" ? { prompt, biometricOnly: false } : null;
    case "start_over_with_pin":
      return prompt && startOverDue(world) ? { prompt, biometricOnly: false } : null;
    case "create_vault_with_device":
    case "recover_with_device":
      return prompt ? { prompt, biometricOnly: false } : null;
    case "unlock_with_device":
      return prompt && isProtected ? { prompt, biometricOnly: false } : null;
    case "add_passphrase":
      return prompt && isProtected && !phone.recoveryUnfinished ? { prompt, biometricOnly: false } : null;
    case "reset_pin_with_biometric":
      return prompt && phone.pin && world.lock.quickUnlockEnrolled && phone.lock === "biometric" ? { prompt, biometricOnly: true } : null;
    case "unlock_with_biometrics":
      return prompt && world.lock.quickUnlockEnrolled && phone.lock === "biometric" ? { prompt, biometricOnly: true } : null;
    case "enroll_biometric_unlock":
      return prompt && phone.lock === "biometric" ? { prompt, biometricOnly: true } : null;
  }
  // A PIN wallet's biometric item (`CredentialSpec::Biometric`).
  if (credential?.kind === "biometric" && credential.prompt && phone.pin && world.lock.quickUnlockEnrolled && phone.lock === "biometric") return { prompt: paymentPrompt(world, payload, credential.prompt), biometricOnly: true };
  return credential?.kind === "device" && credential.prompt && isProtected ? { prompt: paymentPrompt(world, payload, credential.prompt), biometricOnly: false } : null;
}

/** Held prompts (`prompt=hold`), oldest first. */
const held: ((answer: PromptAnswer) => void)[] = [];

/** Answers the oldest held prompt. */
export function answerPrompt(answer: Exclude<PromptAnswer, "hold">) {
  held.shift()?.(answer);
}

/** Shows the system prompt for a moment and ends it as the next answer says: resolves on success,
 * throws the engine's device error otherwise. */
export async function systemPrompt(phone: PhoneWorld, prompt: DevicePrompt, biometricOnly: boolean): Promise<void> {
  phone.prompts++;
  const planned = phone.answers.length > 1 ? phone.answers.shift()! : phone.answers[0] ?? "ok";
  const sheet = showPrompt(phone, prompt, biometricOnly);
  let answer: PromptAnswer = planned;
  try {
    if (planned === "hold") answer = await new Promise<PromptAnswer>((r) => held.push(r));
    else await new Promise((r) => setTimeout(r, phone.promptMs));
  } finally {
    sheet?.remove();
  }
  if (answer !== "ok" && answer !== "hold") throw ANSWER_ERRORS[answer];
}

const FACE_ID =
  '<svg viewBox="0 0 48 48" width="64" height="64" fill="none" stroke="currentColor" stroke-width="2.6" stroke-linecap="round"><path d="M6 16V10a4 4 0 0 1 4-4h6M32 6h6a4 4 0 0 1 4 4v6M42 32v6a4 4 0 0 1-4 4h-6M16 42h-6a4 4 0 0 1-4-4v-6"/><path d="M17 18v3M31 18v3M24 18v8h-2M18 32c3 2.5 9 2.5 12 0"/></svg>';
const FINGERPRINT =
  '<svg viewBox="0 0 48 48" width="56" height="56" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round"><path d="M12 14a16 16 0 0 1 24 0M9 24a15 15 0 0 1 30 0v3M15 38a24 24 0 0 0 2-9v-5a7 7 0 0 1 14 0v4M24 24v5a20 20 0 0 1-4 12M31 33a30 30 0 0 1-2 8M39 32a26 26 0 0 1-1 5"/></svg>';

/** The OS's own prompt, drawn over the page as the phone draws it: iOS's Face ID badge, Android's
 * BiometricPrompt sheet. Test id `fixture-system-prompt`. */
function showPrompt(phone: PhoneWorld, prompt: DevicePrompt, biometricOnly: boolean): HTMLElement | null {
  if (typeof document === "undefined") return null;
  const el = document.createElement("div");
  el.dataset.testid = "fixture-system-prompt";
  el.setAttribute("role", "alertdialog");
  el.setAttribute("aria-label", prompt.title);
  const font = "-apple-system, system-ui, Roboto, sans-serif";
  const passcode = phone.lock === "passcode" && !biometricOnly;
  if (phone.os === "ios") {
    el.style.cssText = `position:fixed;inset:0;z-index:2147483647;display:grid;place-items:center;font-family:${font}`;
    el.innerHTML = passcode
      ? `<div style="width:270px;border-radius:14px;background:color-mix(in srgb, whitesmoke 96%, transparent);color:black;text-align:center;padding:20px 16px;box-shadow:0 10px 40px color-mix(in srgb, black 30%, transparent)"><div style="font-weight:600;font-size:17px">Enter iPhone Passcode</div><div style="font-size:13px;margin-top:4px">for “DashPay”</div><div style="font-size:24px;letter-spacing:10px;margin-top:16px">○○○○○○</div></div>`
      : `<div style="width:156px;height:156px;border-radius:24px;background:color-mix(in srgb, black 80%, transparent);backdrop-filter:blur(20px);-webkit-backdrop-filter:blur(20px);color:white;display:grid;place-items:center;align-content:center;gap:14px">${FACE_ID}<div style="font-size:15px;font-weight:500">${["Face", "ID"].join(" ")}</div></div>`;
  } else {
    el.style.cssText = `position:fixed;inset:0;z-index:2147483647;background:color-mix(in srgb, black 42%, transparent);display:flex;align-items:flex-end;font-family:${font}`;
    const body = passcode
      ? `<div style="margin:20px auto 8px;width:200px;border-bottom:2px solid royalblue;height:32px"></div><div style="font-size:13px;color:dimgray">Enter your PIN</div>`
      : `<div style="color:royalblue;margin:20px 0 8px">${FINGERPRINT}</div><div style="font-size:13px;color:dimgray">Touch the fingerprint sensor</div>`;
    el.innerHTML = `<div style="width:100%;background:white;color:black;border-radius:28px 28px 0 0;padding:24px 24px 20px;text-align:center"><div style="font-size:22px">${escape(prompt.title)}</div>${prompt.subtitle ? `<div style="font-size:14px;color:dimgray;margin-top:8px">${escape(prompt.subtitle)}</div>` : ""}${body}<div style="text-align:right;color:royalblue;font-weight:500;font-size:14px;margin-top:18px">${escape(prompt.cancel)}</div></div>`;
  }
  document.body.appendChild(el);
  return el;
}

function escape(text: string): string {
  return text.replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]!);
}
