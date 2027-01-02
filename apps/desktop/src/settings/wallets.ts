// Settings ▸ Wallets (UX-SPEC §4.17, QT-101, QT-114, IOS-110): the Swift
// `WalletManagementViewModel`, ported. The list is every registered wallet from
// `walletLoadStates` (D17); Open and Close also set the load-on-startup list, as dash-qt's File
// menu does, the last open wallet cannot be closed, and the last wallet on the startup list stays
// on it (issue 113).

import { hasCode, type Backend } from "../api/backend";
import { forgetWalletLocalState } from "../app/walletLocalState";
import type { ShieldedHoldReason, WalletAccount } from "../api/generated/types";
import { withTable } from "../dashpay/status";
import { hasRefusedNameCharacter } from "../format/walletName";
import { messageTable, t } from "../i18n";
import { LockModel } from "../onboarding/lock";
import { failureText, Model } from "../onboarding/model";
import { vaultCredential } from "./security";

export { needsItsKeys } from "../app/needsItsKeys";

export const WalletsText = withTable(
  messageTable("settings.wallets", [
    "openAnotherFirst",
    "openAnotherToClose",
    "openAnotherToRemove",
    "openAnotherToCloseOrRemove",
    "noLoadStates",
    "nameRule",
    "nameCharacters",
    "xpubTitle",
    "xpubHint",
    "watchOnlyEmpty",
    "unnamed",
    "removeHeldTitle",
    "removeHeldOk",
    "removeAwaitingTitle",
    "removeAnyway",
  ]),
  {
    get oneOpensAtStart() {
      return t("onboarding.failure.last_startup_wallet");
    },
    removeQuestion: (row: Pick<WalletRow, "name" | "watchOnly" | "hasMnemonic" | "legacyIssued">) => t(removeQuestionKey(row), { name: row.name }),
    removed: (name: string) => t("settings.wallets.removed", { name }),
    /** Why `remove_wallet` refused (`shielded_spend_unresolved`, its `shieldedHold` reason). One
     * without a reason is the removal's last check, after the wallet's keys were deleted. */
    removeHeld: (reason: ShieldedHoldReason | null) =>
      t(reason === "inFlight" ? "settings.wallets.removeHeldInFlight" : reason === "carriedOver" ? "settings.wallets.removeHeldCarriedOver" : "settings.wallets.removeHeldKeysRemoved"),
    watchOnlyAdded: (name: string) => t("settings.wallets.watchOnlyAdded", { name }),
  },
);

/** The Remove wallet question that fits the wallet: watch-only, restorable from its phrase, or only from a backup.
 * `phraseOnly`: no backup file of it opens anywhere but on this phone, which forgets it. */
export function removeQuestionKey({ watchOnly, trezor, hasMnemonic, legacyIssued }: Pick<WalletRow, "watchOnly" | "hasMnemonic" | "legacyIssued"> & { trezor?: boolean }, phraseOnly = false) {
  if (trezor) return "settings.wallets.removeTrezorQuestion" as const;
  if (watchOnly) return "settings.wallets.removeWatchOnlyQuestion" as const;
  if (phraseOnly) {
    if (hasMnemonic === null || legacyIssued === null) return "settings.wallets.removeUnknownOnlyQuestion" as const;
    return hasMnemonic && !legacyIssued ? ("settings.wallets.removePhraseOnlyQuestion" as const) : ("settings.wallets.removeKeysOnlyQuestion" as const);
  }
  if (hasMnemonic && legacyIssued === false) return "settings.wallets.removeQuestion" as const;
  return "settings.wallets.removeBackupQuestion" as const;
}

const FUNDED_KEY = {
  "settings.wallets.removeTrezorQuestion": "settings.wallets.removeFundedTrezor",
  "settings.wallets.removeQuestion": "settings.wallets.removeFunded",
  "settings.wallets.removeBackupQuestion": "settings.wallets.removeFundedBackup",
  "settings.wallets.removeWatchOnlyQuestion": "settings.wallets.removeFundedWatchOnly",
  "settings.wallets.removePhraseOnlyQuestion": "settings.wallets.removeFundedPhraseOnly",
  "settings.wallets.removeKeysOnlyQuestion": "settings.wallets.removeFundedKeysOnly",
  // Only a loaded wallet's funds are read, and a loaded wallet's phrase is known.
  "settings.wallets.removeUnknownOnlyQuestion": "settings.wallets.removeFundedPhraseOnly",
} as const;

/** The line that says what a funded wallet holds, worded like its Remove question. */
export const removeFundedKey = (row: Pick<WalletRow, "watchOnly" | "hasMnemonic" | "legacyIssued">, phraseOnly = false) => FUNDED_KEY[removeQuestionKey(row, phraseOnly)];

export interface WalletRow {
  walletId: string;
  name: string;
  customName: string | null;
  dpnsUsername: string | null;
  loaded: boolean;
  loadOnStartup: boolean;
  watchOnly: boolean;
  trezor: boolean;
  trezorPath: string | null;
  hasMnemonic: boolean | null;
  /** Its phrase came from elsewhere: it may have had accounts that aren't here. */
  restored: boolean;
  canHaveAccounts: boolean;
  legacyIssued: boolean | null;
  account: WalletAccount | null;
}

/** Whether accounts can be added to `row` now: the engine says which wallets can have them, and it must be open. */
export const canHaveAccounts = (row: Pick<WalletRow, "loaded" | "canHaveAccounts">) => row.loaded && row.canHaveAccounts;

const MAX_NAME = 64;

/** The trimmed name, `""` when clearing, or `null` when it breaks the engine's rule (length,
 * control and bidi formatting characters). */
export function walletName(text: string): string | null {
  const t = text.trim();
  return [...t].length <= MAX_NAME && !hasRefusedNameCharacter(t) ? t : null;
}

/** Why `walletName` refused `text`. */
export const nameRuleBroken = (text: string) => (hasRefusedNameCharacter(text.trim()) ? WalletsText.nameCharacters : WalletsText.nameRule);

/** An optional name field: `null` when blank, the trimmed name, `undefined` when it breaks the rule. */
export function optionalName(text: string): string | null | undefined {
  return text.trim() === "" ? null : (walletName(text) ?? undefined);
}

type ListApi = Pick<Backend, "walletLoadStates" | "listWallets" | "accountXpub" | "loadWallet" | "unloadWallet" | "setLoadOnStartup" | "renameWallet">;

export class WalletsModel extends Model {
  rows: WalletRow[] = [];
  loading = true;
  /** `walletLoadStates` did not answer: the open wallets only, without Open and Close. */
  fallback = false;
  error: string | null = null;
  /** The wallet whose call runs. */
  busy: string | null = null;
  #seq = 0;
  /** `error` is a failed read's: the next read that works clears it. An action's refusal is not
   * cleared by a read (every wallet event reads the list again), only by the next action. */
  #readFailed = false;

  constructor(private readonly api: ListApi) {
    super();
  }

  async load() {
    const seq = ++this.#seq;
    try {
      const [states, summaries] = await Promise.all([this.api.walletLoadStates().catch(() => null), this.api.listWallets()]);
      const paths = new Map<string, string>();
      if (!states)
        await Promise.all(summaries.filter((s) => s.trezor).map(({ walletId }) => this.api.accountXpub(walletId, 0).then((x) => void paths.set(walletId, x.derivationPath), () => {})));
      if (seq !== this.#seq) return;
      const open = new Map(summaries.map((s) => [s.walletId, s]));
      this.fallback = states === null;
      this.rows = states
        ? states.map((s) => {
            const summary = open.get(s.walletId);
            return { ...s, hasMnemonic: summary?.hasMnemonic ?? null, legacyIssued: summary?.legacyIssued ?? null, restored: summary?.restored ?? false, canHaveAccounts: summary?.canHaveAccounts ?? false };
          })
        : summaries.map(({ walletId, name, customName, dpnsUsername, watchOnly, trezor, hasMnemonic, legacyIssued, account, restored, canHaveAccounts }) => ({ walletId, name, customName, dpnsUsername, loaded: true, loadOnStartup: true, watchOnly, trezor, trezorPath: paths.get(walletId) ?? null, hasMnemonic, legacyIssued, account, restored, canHaveAccounts }));
      if (this.#readFailed) this.error = null;
      this.#readFailed = false;
    } catch (e) {
      if (seq !== this.#seq) return;
      this.error = failureText(e);
      this.#readFailed = true;
    }
    this.loading = false;
    this.changed();
  }

  get openCount(): number {
    return this.rows.filter((r) => r.loaded).length;
  }

  /** Close is refused for the last open wallet (D17). */
  canClose(row: WalletRow): boolean {
    return !this.fallback && row.loaded && this.openCount > 1;
  }

  /** Remove is refused when only closed wallets would be left: onboarding would open with no way
   * back to them (D26). A wallet's accounts go with it. */
  canRemove(row: WalletRow): boolean {
    const left = this.rows.filter((r) => r.walletId !== row.walletId && r.account?.walletId !== row.walletId);
    return row.loaded && (left.length === 0 || left.some((r) => r.loaded));
  }

  /** The last wallet on the load-on-startup list stays on it: with no wallet open at start, closed ones cannot be reached. */
  canUntickStartup(row: WalletRow): boolean {
    return !row.loadOnStartup || this.rows.some((r) => r.walletId !== row.walletId && r.loadOnStartup);
  }

  open(walletId: string) {
    return this.#run(walletId, async () => {
      await this.api.loadWallet(walletId);
      await this.api.setLoadOnStartup(walletId, true);
    });
  }

  async close(walletId: string): Promise<boolean> {
    const row = this.rows.find((r) => r.walletId === walletId);
    if (!row || !this.canClose(row)) {
      this.error = WalletsText.openAnotherFirst;
      this.#readFailed = false;
      this.changed();
      return false;
    }
    // The last wallet on the startup list hands it to the wallet the app shows next.
    const next = this.canUntickStartup(row) ? null : this.rows.find((r) => r.walletId !== walletId && r.loaded);
    return this.#run(walletId, async () => {
      await this.api.unloadWallet(walletId);
      if (next) await this.api.setLoadOnStartup(next.walletId, true);
      await this.api.setLoadOnStartup(walletId, false);
    });
  }

  setStartup(walletId: string, on: boolean) {
    return this.#run(walletId, () => this.api.setLoadOnStartup(walletId, on));
  }

  /** `false` when the name breaks the rule or the engine refused it (the error says why). */
  async rename(walletId: string, text: string): Promise<boolean> {
    const name = walletName(text);
    if (name === null) {
      this.error = nameRuleBroken(text);
      this.#readFailed = false;
      this.changed();
      return false;
    }
    return this.#run(walletId, () => this.api.renameWallet(walletId, name));
  }

  async #run(walletId: string, call: () => Promise<unknown>): Promise<boolean> {
    if (this.busy) return false;
    this.busy = walletId;
    this.error = null;
    this.#readFailed = false;
    this.changed();
    let problem: string | null = null;
    try {
      await call();
    } catch (e) {
      problem = failureText(e);
    }
    this.busy = null;
    await this.load();
    // The reload clears `error` on success: a refusal (a shielded payment still being confirmed, a
    // wallet still opening) must still be said once the list is read again.
    if (problem !== null) {
      this.error = problem;
      this.#readFailed = false;
      this.changed();
    }
    return problem === null;
  }
}

type RemoveApi = Pick<Backend, "lockStatus" | "unlock" | "unlockMixingOnly" | "authorize" | "removeWallet" | "revokeGrant" | "balance" | "loadWallet">;

/** Remove wallet (IOS-110, D18): the confirmation, a fresh `heldAwaiting` check, the passphrase for
 * a `wipe` grant, then `removeWallet`. */
export class RemoveWalletModel extends Model {
  /** `awaiting`: a held coin is still awaiting finality and needs an explicit Remove anyway.
   * `held`: the engine refused, a shielded payment of the wallet unresolved; nothing was removed. */
  step: "confirm" | "awaiting" | "working" | "done" | "held" = "confirm";
  encrypted = true;
  error: string | null = null;
  /** Why it was refused, once `held`. */
  held: string | null = null;
  readonly lock: LockModel;

  constructor(
    private readonly api: RemoveApi,
    readonly walletId: string,
    private readonly loaded = true,
    /** The wallet's further accounts, which go with it: the closed ones are opened first, as the engine asks. */
    private readonly accounts: readonly Pick<WalletRow, "walletId" | "loaded">[] = [],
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
    if (this.encrypted) await this.lock.load();
    this.changed();
  }

  get message(): string | null {
    return this.error ?? this.lock.message;
  }

  /** The awaiting check, passphrase check or wallet removal is running: the sheet stays open (D31). */
  get busy(): boolean {
    return this.#checking || this.#authorizing || this.lock.working || this.step === "working";
  }

  #checking = false;
  #authorizing = false;
  #pendingGrant: string | null = null;
  // Not a flag: StrictMode cancels and mounts the same model again (D37).
  #epoch = 0;

  /** The sheet is gone: an authorization still running removes nothing, and any held grant is revoked. */
  cancel() {
    const grant = this.#pendingGrant;
    this.#pendingGrant = null;
    if (grant) void this.api.revokeGrant(grant).catch(() => {});
    this.#epoch++;
  }

  async remove(passphrase: string) {
    if (this.step !== "confirm" || this.busy) return;
    let grant: string | null = null;
    const authorize = async (p: string) => {
      grant = (await this.api.authorize({ kind: "wipe" }, this.walletId, vaultCredential(this.encrypted, p))).id;
    };
    this.error = null;
    const epoch = this.#epoch;
    this.#authorizing = true;
    this.changed();
    let ok: boolean;
    try {
      ok = this.encrypted
        ? await this.lock.attempt(passphrase, authorize)
        : await authorize("").then(
            () => true,
            (e) => {
              this.error = failureText(e);
              return false;
            },
          );
    } finally {
      this.#authorizing = false;
    }
    if (!ok || !grant) return this.changed();
    // The sheet went away while the passphrase was checked: the wallet stays (D31).
    if (epoch !== this.#epoch) return void this.api.revokeGrant(grant).catch(() => {});
    if (this.loaded) {
      this.#checking = true;
      this.changed();
      let awaiting = false;
      try {
        for (const a of this.accounts) if (!a.loaded) await this.api.loadWallet(a.walletId);
        for (const id of [this.walletId, ...this.accounts.map((a) => a.walletId)]) awaiting ||= (await this.api.balance(id))?.heldAwaiting ?? false;
      } catch (e) {
        this.#checking = false;
        void this.api.revokeGrant(grant).catch(() => {});
        if (epoch !== this.#epoch) return;
        this.error = failureText(e);
        return this.changed();
      }
      this.#checking = false;
      if (epoch !== this.#epoch) return void this.api.revokeGrant(grant).catch(() => {});
      if (awaiting) {
        this.#pendingGrant = grant;
        this.step = "awaiting";
        return this.changed();
      }
    }
    await this.#executeRemove(grant);
  }

  async removeAnyway() {
    if (this.step !== "awaiting" || this.busy || !this.#pendingGrant) return;
    const grant = this.#pendingGrant;
    this.#pendingGrant = null;
    await this.#executeRemove(grant);
  }

  async #executeRemove(grant: string) {
    this.step = "working";
    this.changed();
    try {
      const accounts = this.accounts.map((a) => a.walletId);
      await this.api.removeWallet(this.walletId, grant, accounts);
      for (const id of [this.walletId, ...accounts]) forgetWalletLocalState(id);
      this.step = "done";
    } catch (e) {
      this.api.revokeGrant(grant).catch(() => {});
      if (hasCode(e, "shielded_spend_unresolved")) {
        this.held = WalletsText.removeHeld(e.data?.kind === "shieldedHold" ? e.data.reason : null);
        this.step = "held";
      } else {
        this.error = hasCode(e, "accounts_changed") ? t("accounts.remove.changed") : failureText(e);
        this.step = "confirm";
      }
    }
    this.changed();
  }
}

/** Add account: the wallet it is added to, and an optional name. */
export class AddAccountModel extends Model {
  error: string | null = null;
  working = false;
  added: string | null = null;

  constructor(private readonly api: Pick<Backend, "addAccount">) {
    super();
  }

  async add(walletId: string, name: string) {
    if (this.working) return;
    const given = optionalName(name);
    if (given === undefined) {
      this.error = nameRuleBroken(name);
      return this.changed();
    }
    this.working = true;
    this.error = null;
    this.changed();
    try {
      this.added = await this.api.addAccount(walletId, given);
    } catch (e) {
      this.error = hasCode(e, "empty_accounts") ? t("accounts.add.empty") : hasCode(e, "accounts_not_synced") ? t("accounts.add.notSynced") : hasCode(e, "account_limit") ? t("accounts.add.limit") : failureText(e);
    }
    this.working = false;
    this.changed();
  }
}

/** Add watch-only wallet (QT-114): an account xpub and an optional name. */
export class WatchOnlyModel extends Model {
  error: string | null = null;
  working = false;
  added: { walletId: string; name: string } | null = null;

  constructor(private readonly api: Pick<Backend, "importWatchOnly">) {
    super();
  }

  /** Shows why it did not begin. */
  refuse(message: string) {
    this.#fail(message);
  }

  async add(xpub: string, nameText: string) {
    if (this.working) return;
    const name = optionalName(nameText);
    if (name === undefined) return this.#fail(nameRuleBroken(nameText));
    if (xpub.trim() === "") return this.#fail(WalletsText.watchOnlyEmpty);
    this.working = true;
    this.error = null;
    this.changed();
    try {
      const walletId = await this.api.importWatchOnly(xpub.trim(), { name, birthHeight: null, lookahead: null });
      this.added = { walletId, name: name ?? WalletsText.unnamed };
    } catch (e) {
      this.error = failureText(e);
    }
    this.working = false;
    this.changed();
  }

  #fail(message: string) {
    this.error = message;
    this.changed();
  }
}
