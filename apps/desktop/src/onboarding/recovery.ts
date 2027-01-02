// Show Recovery Phrase (IOS-003, IOS-108, U-02 D13): a single-use `revealSecret` grant, then the
// phrase while the sheet shows it. Closing the sheet drops it. The passphrase goes through the
// lock screen's policy (`LockModel.attempt`): `authorize` counts a failure as `unlock` does. In an
// open wallet whose key the phone lost no PIN opens anything: a phrase that is not backed up is shown
// behind the phone's own lock instead, each time (`revealLostPhrase`).

import type { Backend } from "../api/backend";
import type { PhraseCheck, RevealedMnemonic } from "../api/generated/types";
import { groupName, phraseWallet } from "../format/accounts";
import { walletDisplayName } from "../format/walletName";
import { t } from "../i18n";
import { LockModel } from "./lock";
import { failureText, Model, type WalletChoice } from "./model";
import { drawChallenge, systemRandom, type VerifyChip } from "./phraseCheck";
import { wordsOf } from "./words";

export type RecoveryStep = "loading" | "wallet" | "confirm" | "working" | "shown" | "verifyPhrase" | "verified" | "unavailable" | "failed";

export const RecoveryText = {
  get title() {
    return t("onboarding.recovery.title");
  },
  get warning() {
    return t("onboarding.recovery.warning");
  },
  get writeDown() {
    return t("onboarding.recovery.writeDown");
  },
  get noPhrase() {
    return t("onboarding.recovery.noPhrase");
  },
};

type Api = Pick<Backend, "lockStatus" | "unlock" | "unlockMixingOnly" | "listWallets" | "authorize" | "revealMnemonic" | "revokeGrant"> &
  Partial<Pick<Backend, "confirmPhraseBackup" | "dropPhraseCheck" | "revealLostPhrase" | "phraseBackups">>;

export class RecoveryPhraseModel extends Model {
  step: RecoveryStep = "loading";
  wallets: WalletChoice[] = [];
  walletId: string | null = null;
  /** A passphrase is needed (encrypted vault). */
  encrypted = true;
  /** The chosen wallet's phrase is shown behind the phone's own lock, not the PIN. */
  byPhone = false;
  /** The backup counts, but the phone could not save that. */
  unsaved = false;
  /** The passphrase prompt's count, wait and copy. */
  readonly lock: LockModel;
  /** A failure outside the passphrase prompt (loading, an unencrypted vault's reveal). */
  error: string | null = null;
  /** The phrase while it shows; empty otherwise. */
  words: string[] = [];
  /** The wallet also has a BIP39 passphrase; the sheet says so but never shows it. */
  hasBip39 = false;
  /** The backup (Home's or Security's "Back up your wallet"): after the phrase, its check, which
   * marks the wallet backed up. */
  readonly backup: boolean;
  verifyChallenge: number[] = [];
  verifyChips: VerifyChip[] = [];
  verifiedWords: string[] = [];
  verifyMistake = false;
  verifyMistakes = 0;
  readonly busy = false;
  /** The phrase kept for its check while the chips show; dropped with the sheet or once checked. */
  #checking: string[] = [];
  /** dw-app's check from the reveal: the positions asked, and the ticket that records the answer. */
  #check: PhraseCheck | null = null;
  readonly #random: () => number;
  /** Reads the backup record again wherever it is drawn. */
  readonly #recorded: () => Promise<unknown>;
  /** While a new PIN is due: the wallets whose phrase is not backed up. */
  #pending = new Set<string>();
  /** Bumped when the sheet closes: a reveal started before is dropped (StrictMode closes and
   * opens the same model again, so not a flag). */
  #epoch = 0;

  constructor(
    private readonly api: Api,
    opts: { backup?: boolean; recorded?: () => Promise<unknown>; random?: () => number } = {},
  ) {
    super();
    this.lock = new LockModel(api);
    this.backup = opts.backup ?? false;
    this.#random = opts.random ?? systemRandom;
    this.#recorded = opts.recorded ?? (async () => {});
  }

  get verifiedCount(): number {
    return this.verifiedWords.length;
  }

  /** The phrase was written down: it hides, and four of its words are asked. */
  confirmWrittenDown() {
    if (this.step !== "shown" || !this.backup || this.words.length === 0) return;
    const { challenge, chips } = drawChallenge(this.words, this.#random, this.#check?.positions);
    this.#checking = this.words;
    this.words = [];
    this.verifyChallenge = challenge;
    this.verifyChips = chips;
    this.verifiedWords = [];
    this.verifyMistake = false;
    this.#go("verifyPhrase");
  }

  /** Picks a chip for the next asked word; the last right one has dw-app record the wallet as
   * backed up (its check's ticket), then the sheet says so. */
  select(chipId: number) {
    if (this.step !== "verifyPhrase" || !this.walletId) return;
    const chip = this.verifyChips.find((c) => c.id === chipId && !c.used);
    if (!chip) return;
    const position = this.verifyChallenge[this.verifiedCount];
    if (this.#checking[position] !== chip.word) {
      this.verifyMistake = true;
      this.verifyMistakes++;
      return this.changed();
    }
    this.verifyChips = this.verifyChips.map((c) => (c === chip ? { ...c, used: true } : c));
    this.verifiedWords = [...this.verifiedWords, chip.word];
    this.verifyMistake = false;
    if (this.verifiedCount < this.verifyChallenge.length) return this.changed();
    void this.#record(this.verifiedWords);
  }

  async #record(words: string[]) {
    const check = this.#check;
    const epoch = this.#epoch;
    this.#check = null;
    this.#dropCheck();
    this.#go("working");
    try {
      if (!check || !this.api.confirmPhraseBackup) throw new Error("no check to answer");
      this.unsaved = (await this.api.confirmPhraseBackup(check.ticket, words)) === false;
      const recorded = this.#recorded().catch(() => null);
      // The new PIN's sheet is what comes back: it says what is true then. Elsewhere the sheet closes at once,
      // and Home's own shortcut fades in where it is seen.
      if (this.byPhone) await recorded;
      if (epoch !== this.#epoch) return;
      this.#go("verified");
    } catch (e) {
      if (epoch !== this.#epoch) return;
      // The check went unrecorded (it expired): the phrase is shown again from a new reveal.
      this.error = failureText(e);
      this.#go("confirm");
    }
  }

  /** Back from the check to the phrase; behind the phone's lock, to its prompt again. */
  showAgain() {
    if (this.step !== "verifyPhrase") return;
    if (this.byPhone) {
      this.#forgetCheck();
      this.#dropCheck();
      return this.#go("confirm");
    }
    this.words = this.#checking;
    this.#dropCheck();
    this.#go("shown");
  }

  #dropCheck() {
    this.#checking = [];
    this.verifyChallenge = [];
    this.verifyChips = [];
    this.verifiedWords = [];
    this.verifyMistake = false;
  }

  /** `preferred` is chosen when it has a phrase (the window's wallet). `newPinDue`: no PIN opens the
   * wallet any more (`DeviceUnlockStatus`). */
  async load(preferred: string | null = null, newPinDue = false) {
    const epoch = this.#epoch;
    if (this.step !== "loading") this.#go("loading");
    try {
      const [status, summaries] = await Promise.all([this.api.lockStatus(), this.api.listWallets()]);
      const byPhone = newPinDue && this.api.revealLostPhrase && this.api.phraseBackups ? await this.api.phraseBackups() : [];
      // Loaded again meanwhile, by another credential's rule: nothing of this one counts.
      if (epoch !== this.#epoch) return;
      const secrets = new Set(status.walletsWithSecrets);
      this.encrypted = status.encrypted;
      const held = summaries.filter((s) => s.hasMnemonic && !s.watchOnly && secrets.has(s.walletId));
      // An account's phrase is its wallet's, which restores all of its accounts, also while that one is closed.
      const byPhrase = new Map<string, { walletId: string; name: string; accounts: string | null }>();
      for (const s of held) {
        const walletId = phraseWallet(s);
        const wallet = held.find((w) => w.walletId === walletId);
        const accounts = held.some((a) => a.account?.walletId === walletId) ? (wallet ? groupName(wallet) : s.account!.walletName) : null;
        byPhrase.set(walletId, { walletId, name: accounts ?? walletDisplayName(s), accounts });
      }
      this.wallets = [...byPhrase.values()];
      const wanted = held.find((s) => s.walletId === preferred);
      if (wanted) preferred = phraseWallet(wanted);
      this.#pending = new Set(byPhone.filter((b) => b.state === "pending").map((b) => b.walletId));
    } catch (e) {
      if (epoch !== this.#epoch) return;
      this.error = failureText(e);
      return this.#go("failed");
    }
    if (this.encrypted) await this.lock.load();
    if (epoch !== this.#epoch) return;
    if (this.wallets.length === 0) this.#go("unavailable");
    else if (preferred && this.wallets.some((w) => w.walletId === preferred)) this.choose(preferred);
    // The backup checks the wallet it was opened for, never another one in its place.
    else if (this.backup) this.#go("unavailable");
    else if (this.wallets.length === 1) this.choose(this.wallets[0].walletId);
    else this.#go("wallet");
  }

  choose(walletId: string) {
    this.walletId = walletId;
    this.byPhone = this.#pending.has(walletId);
    this.error = null;
    this.#go("confirm");
  }

  /** Checks the passphrase (ignored on an unencrypted vault) and shows the phrase. */
  async reveal(passphrase: string) {
    const walletId = this.walletId;
    if (this.step !== "confirm" || !walletId || this.lock.working) return;
    const epoch = this.#epoch;
    this.error = null;
    if (this.byPhone) {
      // Out of `confirm` at once: the button takes no second click.
      this.#go("working");
      return this.#show(epoch, () => this.api.revealLostPhrase!(walletId));
    }
    let grant: string | null = null;
    const authorize = async (p: string) => {
      const credential = this.encrypted ? ({ kind: "passphrase", passphrase: p } as const) : ({ kind: "unencrypted" } as const);
      grant = (await this.api.authorize({ kind: "revealSecret" }, walletId, credential)).id;
    };
    let authorized: boolean;
    if (this.encrypted) authorized = await this.lock.attempt(passphrase, authorize);
    else {
      // Out of `confirm` at once: the button takes no second click.
      this.#go("working");
      authorized = await authorize("").then(
        () => true,
        (e) => {
          this.error = failureText(e);
          return false;
        },
      );
      if (!authorized) this.#go("confirm");
    }
    if (!authorized || !grant) return this.changed();
    if (epoch !== this.#epoch) return this.#revoke(grant);
    this.#go("working");
    const issued = grant;
    // An issued grant that did not reach the reveal is revoked, not left to expire.
    await this.#show(epoch, () => this.api.revealMnemonic(walletId, issued), () => this.#revoke(issued));
  }

  async #show(epoch: number, read: () => Promise<RevealedMnemonic>, failed?: () => void) {
    try {
      const revealed = await read();
      // The sheet closed meanwhile: the phrase is not kept, nor its check.
      if (epoch !== this.#epoch) {
        if (revealed.check) void this.api.dropPhraseCheck?.(revealed.check.ticket).catch(() => null);
        return;
      }
      this.words = wordsOf(revealed.phrase);
      this.#check = revealed.check ?? null;
      this.hasBip39 = revealed.bip39Passphrase !== "";
      this.#go("shown");
    } catch (e) {
      failed?.();
      if (epoch !== this.#epoch) return;
      this.error = failureText(e);
      this.#go("confirm");
    }
  }

  /** Hides the phrase (the sheet closed); a reveal still in flight is dropped. */
  dispose() {
    this.#epoch++;
    this.words = [];
    this.hasBip39 = false;
    this.#forgetCheck();
    this.#dropCheck();
  }

  /** The check goes from dw-app's memory too, unanswered. */
  #forgetCheck() {
    const check = this.#check;
    this.#check = null;
    if (check) void this.api.dropPhraseCheck?.(check.ticket).catch(() => null);
  }

  #revoke(grant: string) {
    this.api.revokeGrant(grant).catch(() => {});
  }

  #go(step: RecoveryStep) {
    this.step = step;
    this.changed();
  }
}
