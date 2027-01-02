// Settings ▸ Security (UX-SPEC §4.13, QT-111, IOS-016, IOS-109): the Swift `SecurityViewModel`
// and dash-qt's `AskPassphraseDialog`, ported. Every check of the vault passphrase goes through
// `LockModel.attempt` (U-02 D12), as each counts a failure in the vault. Passphrases stay in the
// call that uses them; a model keeps none past its step.

import { LOCK_ON_LEAVE_SECS } from "./autoLock";
import { hasCode, type Backend } from "../api/backend";
import { lockUnanswered } from "../api/lockGate";
import { forgetWalletLocalState } from "../app/walletLocalState";
import type { CredentialSpec, LockStatus, WalletLoadStatus } from "../api/generated/types";
import { isolated, unitName, type Chain } from "../format/amount";
import { walletDisplayName } from "../format/walletName";
import { LockModel } from "../onboarding/lock";
import { accountOf } from "../onboarding/trezorPath";
import { withTable } from "../dashpay/status";
import { formatLocale, messageTable, t } from "../i18n";
import { settings } from "../i18n/catalog/settings";
import { failureText, Model } from "../onboarding/model";
import { passphraseProblem } from "../onboarding/passphrase";

const duration = (unit: "seconds" | "minutes" | "hours", n: number) => t(`settings.security.${unit}`, { count: n, amount: String(n) });

export const SecurityText = withTable(
  messageTable("settings.security", [
    "encrypted",
    "notEncrypted",
    "encryptHint",
    "encryptUnclear",
    "encryptedLocked",
    "oldKeyNotRemoved",
    "passphraseChanged",
    "sameAsOld",
    "quickUnlockUnavailable",
    "requireAuthentication",
    "spendLimit",
    "encryptFirst",
    "autohideBalance",
    "lockedAutomatically",
    "lockedMixingContinues",
    "wipeTitle",
    "wipeMessage",
    "wipeAcceptPhrase",
    "acceptPhraseMismatch",
    "wiped",
  ]),
  {
    autoLockSeconds: (secs: number) =>
      secs % 60 === 0 ? duration("minutes", secs / 60) : duration("seconds", secs),
    wipeKeeps: (dir: string) => t("settings.security.wipeKeeps", { dir }),
    /** Copies of earlier vaults a recovery left: deleting the vault keeps them (D47). */
    wipeKeepsCopies: (count: number) => t("settings.security.wipeKeepsCopies", { count }),
    wipeNoList: (why: string) => t("settings.security.wipeNoList", { reason: why }),
    /** The wallets are gone but not all of the vault: dw-vault deletes the vault file before its
     * older copies, so what is left on disk is not known (D33, D45). */
    vaultKept: (why: string) => (why ? t("settings.security.vaultKept", { reason: why }) : t("settings.security.vaultKeptNoReason")),
    wipeStopped: (name: string, why: string, removed: number) =>
      removed === 0 ? t("settings.security.wipeStoppedNone", { name, reason: why }) : t("settings.security.wipeStopped", { name, reason: why, count: removed }),
  },
);


const SPEND_LIMIT_DUFFS = [0, 10_000_000, 50_000_000, 100_000_000, 500_000_000];

/** The label Settings shows for a spend-limit value, in duffs, on `chain`. */
export function spendLimitLabel(duffs: number, chain: Chain): string {
  const unit = SPEND_LIMIT_DUFFS.includes(duffs) ? "DASH" : "duffs";
  const amount = unit === "DASH"
    ? new Intl.NumberFormat(formatLocale(undefined), { maximumFractionDigits: 8 }).format(duffs / 1e8)
    : String(duffs);
  const label = t("settings.security.amountWithUnit", { amount, unit: unitName(unit, chain) });
  return t.language.dir === "rtl" ? isolated(label) : label;
}

/** The iOS spending-limit options, in duffs, labelled for `chain`. */
export function spendLimits(chain: Chain): { duffs: number; label: string }[] {
  return SPEND_LIMIT_DUFFS.map((duffs) => ({ duffs, label: spendLimitLabel(duffs, chain) }));
}

/** The engine's default limit (dw-vault `DEFAULT_QUICK_UNLOCK_SPEND_LIMIT`, 0.5 DASH): what "Set limit
 * again…" offers for a limit that can't be read; the picker offers the others. */
export const DEFAULT_SPEND_LIMIT = 50_000_000;

/** The auto-lock choices (IOS-015 without "Immediately", D12): seconds, `null` = Never. A phone
 * also offers "Immediately" (`LOCK_ON_LEAVE_SECS`), first: `autoLockChoices`. */
export const AUTO_LOCK_CHOICES: { secs: number | null; label: string }[] = [
  {
    secs: null,
    get label() {
      return t("settings.security.never");
    },
  },
  ...[60, 300].map((secs) => ({
    secs,
    get label() {
      return duration("minutes", secs / 60);
    },
  })),
  ...[3600, 86_400].map((secs) => ({
    secs,
    get label() {
      return duration("hours", secs / 3600);
    },
  })),
];

const IMMEDIATELY = {
  secs: LOCK_ON_LEAVE_SECS,
  get label() {
    return t("settings.security.immediately");
  },
};

/** The choices the device offers: a phone's start with "Immediately" and end with "Never". */
export const autoLockChoices = (mobile: boolean): { secs: number | null; label: string }[] =>
  mobile ? [IMMEDIATELY, ...AUTO_LOCK_CHOICES.slice(1), AUTO_LOCK_CHOICES[0]] : AUTO_LOCK_CHOICES;

/** The ends of a typed sentence are trimmed and it is NFC-normalized; case and inner spacing must
 * match. The sentence in the app's language is read at check time, and English always works. */
const accepted = (s: string) => s.normalize("NFC").trim();
export const acceptsPhrase = (typed: string) =>
  [SecurityText.wipeAcceptPhrase, settings.security.wipeAcceptPhrase].some((phrase) => accepted(typed) === accepted(phrase));

type LockApi = Pick<Backend, "lockStatus" | "unlock" | "unlockMixingOnly">;
const passphrase = (p: string): CredentialSpec => ({ kind: "passphrase", passphrase: p });

/** The vault's own credential for `pass`: its passphrase, or none on an unencrypted vault. */
export const vaultCredential = (encrypted: boolean, pass: string): CredentialSpec => (encrypted ? passphrase(pass) : { kind: "unencrypted" });

/** Encrypt wallet (QT-111, D9): the new passphrase twice, a `changeCredential` grant with the
 * unencrypted vault's own credential, then `encryptVault`. The vault ends locked. */
export class EncryptModel extends Model {
  /** `unclear`: it failed, and the new passphrase may be in force all the same. */
  step: "form" | "working" | "done" | "unclear" = "form";
  error: string | null = null;
  /** The person closed the sheet with what it says now. */
  read = false;
  /** The engine was asked: what the sheet says is its answer, not a slip in the form. */
  asked = false;

  constructor(private readonly api: Pick<Backend, "authorize" | "encryptVault" | "revokeGrant">) {
    super();
  }

  edited() {
    this.error = null;
    this.changed();
  }

  async encrypt(text: string, confirmation: string) {
    if (this.step !== "form") return;
    this.asked = false;
    const problem = passphraseProblem(text, confirmation);
    if (problem) return this.#fail(problem);
    this.error = null;
    this.read = false;
    this.asked = true;
    this.step = "working";
    this.changed();
    let grant: string | null = null;
    try {
      grant = (await this.api.authorize({ kind: "changeCredential" }, null, { kind: "unencrypted" })).id;
      await this.api.encryptVault(text, grant);
      this.step = "done";
      this.changed();
    } catch (e) {
      if (grant) this.api.revokeGrant(grant).catch(() => {});
      this.step = hasCode(e, "vault.change_unclear") || lockUnanswered(e) ? "unclear" : "form";
      // There is no old passphrase to keep.
      this.#fail(this.step === "unclear" ? SecurityText.encryptUnclear : failureText(e));
    }
  }

  #fail(message: string) {
    this.error = message;
    this.changed();
  }
}

/** Change passphrase (QT-111, IOS-108, D10): the current passphrase and the new one twice. The new
 * one is checked first; `changePassphrase` then runs as one passphrase attempt. */
export class ChangePassphraseModel extends Model {
  readonly lock: LockModel;
  /** A problem with the new passphrase (the lock model words the current one's). */
  error: string | null = null;
  done = false;

  constructor(private readonly api: LockApi & Pick<Backend, "changePassphrase">) {
    super();
    this.lock = new LockModel(api);
  }

  load() {
    return this.lock.load();
  }

  get message(): string | null {
    return this.error ?? this.lock.message;
  }

  /** It failed, and either passphrase may be in force: `message` says to keep both. */
  get unclear(): boolean {
    return this.lock.code === "vault.change_unclear";
  }

  edited() {
    this.error = null;
    this.changed();
  }

  async change(current: string, text: string, confirmation: string) {
    if (this.done || this.lock.working) return;
    const problem = passphraseProblem(text, confirmation) ?? (text === current ? SecurityText.sameAsOld : null);
    this.error = problem;
    this.changed();
    if (problem) return;
    if (await this.lock.attempt(current, (old) => this.api.changePassphrase(old, text))) {
      this.done = true;
      this.changed();
    }
  }
}

/** Require authentication for every payment (IOS-016, D13): a change either way asks for the
 * passphrase and takes a `changeCredential` grant. */
export class PaymentAuthModel extends Model {
  on: boolean | null = null;
  /** The value the prompt is asking to set; `null` while no change is asked for. */
  pending: boolean | null = null;
  error: string | null = null;
  readonly lock: LockModel;

  constructor(private readonly api: LockApi & Pick<Backend, "paymentAuthentication" | "setPaymentAuthentication" | "authorize" | "revokeGrant">) {
    super();
    this.lock = new LockModel(api);
  }

  async load() {
    try {
      this.on = await this.api.paymentAuthentication();
    } catch (e) {
      this.error = failureText(e);
    }
    this.changed();
  }

  ask(on: boolean) {
    if (on === this.on || this.busy) return;
    this.#round++;
    this.pending = on;
    this.error = null;
    this.changed();
    void this.lock.load();
  }

  /** Closes the sheet. Refused while the passphrase is checked or the change written (D31). */
  cancel() {
    if (this.busy) return;
    this.#round++;
    this.pending = null;
    this.changed();
  }

  /** The card is gone: a passphrase still being checked changes nothing. */
  dispose() {
    this.#round++;
  }

  /** Writing the change, after the passphrase was accepted. */
  saving = false;
  /** Each question is a round; closing it ends the round, and a late grant is revoked. */
  #round = 0;

  get busy(): boolean {
    return this.lock.working || this.saving;
  }

  async confirm(p: string) {
    const on = this.pending;
    if (on === null || this.busy) return;
    const round = this.#round;
    let grant: string | null = null;
    const authorized = await this.lock.attempt(p, async (pass) => {
      grant = (await this.api.authorize({ kind: "changeCredential" }, null, passphrase(pass))).id;
    });
    if (!authorized || !grant) return;
    // The question was closed meanwhile: nothing changes (D31).
    if (round !== this.#round) return void this.api.revokeGrant(grant).catch(() => {});
    this.saving = true;
    this.changed();
    try {
      await this.api.setPaymentAuthentication(on, grant);
      this.on = on;
      this.pending = null;
    } catch (e) {
      this.api.revokeGrant(grant).catch(() => {});
      this.error = failureText(e);
    }
    this.saving = false;
    this.changed();
  }
}

/** The spend limit of the signing window (and of quick unlock). A change asks for the passphrase
 * and takes a `changeCredential` grant, the same as the payment setting. */
export class SpendLimitModel extends Model {
  limit: number | null = null;
  /** The engine can't read the sealed limit (`spendLimitUnreadable`): `limit` is the 0 in force,
   * and any value, the one shown before included, can be set again. */
  unreadable = false;
  /** The limit the prompt is asking to set; `null` while none is. */
  pending: number | null = null;
  error: string | null = null;
  saving = false;
  readonly lock: LockModel;
  #round = 0;

  constructor(
    private readonly api: LockApi & Pick<Backend, "quickUnlockPolicy" | "setQuickUnlockSpendLimit" | "authorize" | "revokeGrant">,
  ) {
    super();
    this.lock = new LockModel(api);
  }

  async load() {
    try {
      const policy = await this.api.quickUnlockPolicy();
      this.limit = policy.spendLimitDuffs;
      this.unreadable = policy.spendLimitUnreadable === true;
    } catch (e) {
      this.error = failureText(e);
    }
    this.changed();
  }

  ask(duffs: number) {
    if ((duffs === this.limit && !this.unreadable) || this.busy) return;
    this.#round++;
    this.pending = duffs;
    this.error = null;
    this.changed();
    void this.lock.load();
  }

  cancel() {
    if (this.busy) return;
    this.#round++;
    this.pending = null;
    this.changed();
  }

  dispose() {
    this.#round++;
  }

  get busy(): boolean {
    return this.lock.working || this.saving;
  }

  async confirm(p: string) {
    const limit = this.pending;
    if (limit === null || this.busy) return;
    const round = this.#round;
    let grant: string | null = null;
    const authorized = await this.lock.attempt(p, async (pass) => {
      grant = (await this.api.authorize({ kind: "changeCredential" }, null, passphrase(pass))).id;
    });
    if (!authorized || !grant) return;
    if (round !== this.#round) return void this.api.revokeGrant(grant).catch(() => {});
    this.saving = true;
    this.changed();
    try {
      const policy = await this.api.setQuickUnlockSpendLimit(grant, limit);
      this.limit = policy.spendLimitDuffs;
      this.unreadable = policy.spendLimitUnreadable === true;
      this.pending = null;
    } catch (e) {
      this.api.revokeGrant(grant).catch(() => {});
      this.error = failureText(e);
    }
    this.saving = false;
    this.changed();
  }
}

export interface WipeWallet {
  walletId: string;
  name: string;
  loaded: boolean;
}

type WipeApi = LockApi &
  Pick<Backend, "walletLoadStates" | "loadWallet" | "authorize" | "removeWallet" | "destroyVault" | "revokeGrant">;

/** Wipe wallet (IOS-009, IOS-109, D16): the typed sentence, the passphrase, then every wallet
 * removed with its `wipe` grant and the vault destroyed. A failed removal stops before the vault
 * goes, and says which wallet. */
export class WipeModel extends Model {
  step: "sentence" | "passphrase" | "working" | "done" | "stopped" = "sentence";
  error: string | null = null;
  encrypted = true;
  /** A closed wallet goes too, and whether a phrase brings it back is not known; nor is it for a list that can't be read. */
  anyClosed = false;
  /** Where each Trezor keeps an account past the first (`path` null: it can't be read): the wipe forgets it. */
  trezors: { walletId: string; name: string; path: string | null; account: number | null }[] = [];
  /** The first step showed `trezors`. */
  #listed = false;
  readonly lock: LockModel;

  constructor(
    private readonly api: WipeApi,
    private readonly network: string,
  ) {
    super();
    this.lock = new LockModel(api);
  }

  async load() {
    try {
      this.encrypted = (await this.api.lockStatus()).encrypted;
    } catch (e) {
      this.error = failureText(e);
    }
    const states = await this.api.walletLoadStates().catch(() => null);
    this.anyClosed = states === null || states.some((w) => !w.loaded);
    if (states && this.step === "sentence") this.#list(states);
    if (this.encrypted) await this.lock.load();
    this.changed();
  }

  #list(states: WalletLoadStatus[]) {
    this.trezors = states
      .filter((w) => w.trezor)
      .map((w) => ({ walletId: w.walletId, name: walletDisplayName(w), path: w.trezorPath, account: w.trezorPath === null ? null : accountOf(this.network, w.trezorPath) }))
      .filter((w) => w.account !== 1);
    this.#listed = true;
  }

  /** The sentence must be typed exactly (whitespace at the ends aside). */
  accept(sentence: string) {
    if (this.step !== "sentence") return;
    if (!acceptsPhrase(sentence)) {
      this.error = SecurityText.acceptPhraseMismatch;
      return this.changed();
    }
    this.error = null;
    this.step = "passphrase";
    this.changed();
  }

  /** Runs the wipe; `p` is ignored on an unencrypted vault. The first grant checks the
   * passphrase under the lockout policy; the other wallets reuse it. */
  async wipe(p: string) {
    if (this.step !== "passphrase" || this.busy) return;
    this.#running = true;
    // The sheet shows it at once: Close and the button are off while the list is read (D41).
    this.changed();
    try {
      await this.#wipe(p);
    } finally {
      this.#running = false;
      this.changed();
    }
  }

  async #wipe(p: string) {
    this.error = null;
    const epoch = this.#epoch;
    let wallets: WipeWallet[];
    try {
      // Every registered wallet, closed ones too. `listWallets` holds only the open ones, so a
      // wipe built on it would delete some wallets and keep the rest (D32).
      const states = await this.api.walletLoadStates();
      if (!this.#listed) {
        this.#list(states);
        if (this.trezors.length > 0) {
          this.step = "sentence";
          return this.changed();
        }
      }
      wallets = states.map((s) => ({ walletId: s.walletId, name: walletDisplayName(s), loaded: s.loaded }));
    } catch (e) {
      return this.#stop(SecurityText.wipeNoList(failureText(e)));
    }
    let first = null as string | null;
    // The engine's answer to the vault's deletion (D43), or why it failed (D44).
    let status = null as LockStatus | null;
    let kept = null as unknown;
    // No wallet left (an earlier wipe stopped after its last removal): only the vault goes. Only
    // a passphrase refusal stays on the passphrase step; any other failure stops the wipe (D44).
    const check = (pass: string) =>
      wallets.length > 0
        ? this.api.authorize({ kind: "wipe" }, wallets[0].walletId, vaultCredential(this.encrypted, pass)).then((g) => void (first = g.id))
        : this.api.destroyVault(vaultCredential(this.encrypted, pass)).then(
            (s) => void (status = s),
            (e: unknown) => {
              if (hasCode(e, "vault.wrong_passphrase") || hasCode(e, "vault.throttled")) throw e;
              // The lock then counts the passphrase as good, which the engine may not have
              // checked; harmless, as the step stops and Try again reads the count again.
              kept = e;
            },
          );
    if (this.encrypted) {
      if (!(await this.lock.attempt(p, check))) return this.changed();
    } else {
      this.step = "working";
      this.changed();
      const failed = await check("").then(
        () => null,
        (e: unknown) => e,
      );
      if (failed) return this.#stop(failureText(failed));
    }
    // The sheet went away while the passphrase was checked: nothing is deleted (D31).
    if (epoch !== this.#epoch) {
      if (first) this.api.revokeGrant(first).catch(() => {});
      return;
    }
    if (wallets.length > 0) {
      this.#go("working");
      // The engine removes only loaded wallets. Every closed one is opened before the first
      // removal, so a wallet that cannot open stops the wipe with nothing deleted (D26).
      for (const w of wallets.filter((w) => !w.loaded)) {
        try {
          await this.api.loadWallet(w.walletId);
        } catch (e) {
          if (first) this.api.revokeGrant(first).catch(() => {});
          return this.#stop(SecurityText.wipeStopped(w.name, failureText(e), 0));
        }
      }
      // From here the wipe runs to its end or its first failure, whoever watches.
      const left = [...wallets];
      let removed = 0;
      // How many in a row waited for others: once all of those left did, none can go.
      let waited = 0;
      while (left.length > 0) {
        const w = left.shift()!;
        let grant: string | null = w === wallets[0] && waited === 0 && removed === 0 ? first : null;
        try {
          grant ??= (await this.api.authorize({ kind: "wipe" }, w.walletId, vaultCredential(this.encrypted, p))).id;
          await this.api.removeWallet(w.walletId, grant, []);
          forgetWalletLocalState(w.walletId);
          removed++;
          waited = 0;
        } catch (e) {
          if (grant) this.api.revokeGrant(grant).catch(() => {});
          // A wallet goes after its accounts, each of which is in this list too.
          if (hasCode(e, "accounts_changed") && waited < left.length) {
            left.push(w);
            waited++;
            continue;
          }
          return this.#stop(SecurityText.wipeStopped(w.name, failureText(e), removed));
        }
      }
      try {
        status = await this.api.destroyVault(vaultCredential(this.encrypted, p));
      } catch (e) {
        kept = e;
      }
    }
    if (kept) return this.#stop(SecurityText.vaultKept(failureText(kept)));
    // Done only once the engine says there is no vault (D33), in its answer to the deletion: a
    // separate read that failed would report a deleted vault as kept (D43).
    if (status?.state !== "noVault") return this.#stop(SecurityText.vaultKept(""));
    this.#go("done");
  }

  /** After a stop: the passphrase again, then the wipe goes on with what is left. */
  retry() {
    if (this.step !== "stopped") return;
    this.error = null;
    this.#go("passphrase");
    if (this.encrypted) void this.lock.load();
  }

  // A wipe is under way, from its first engine call (a second click starts none, D41).
  #running = false;
  // Not a flag: StrictMode cancels and mounts the same model again (D37).
  #epoch = 0;

  /** A wipe is under way: the sheet stays open (D31, D41). */
  get busy(): boolean {
    return this.#running || this.lock.working || this.step === "working";
  }

  /** The sheet is gone: a wipe still checking the passphrase deletes nothing. */
  cancel() {
    this.#epoch++;
  }

  #go(step: WipeModel["step"]) {
    this.step = step;
    this.changed();
  }

  #stop(message: string) {
    // The stop ends the run before it renders: Close is offered with it (D39).
    this.#running = false;
    this.error = message;
    this.step = "stopped";
    this.changed();
  }
}
