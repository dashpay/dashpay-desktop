// Tools ▸ PSBT (QT-076…079): the Swift `PSBTViewModel`, ported. Load a PSBT from a file (binary
// or base64, under 100 MiB) or a pasted base64 text (U-05 D16), or take the one Pay's Create
// Unsigned made (D18); dash-qt's PSBT Operations lines and status; Sign under a payment grant that
// covers what leaves the wallet (D17); Broadcast; Copy; Save as a binary `.psbt` (D2).

import { hasCode, isAppError, type Backend } from "../api/backend";
import type { OpenedFile, PsbtAnalysis } from "../api/generated/types";
import { base64ToBytes, saveBase64 } from "../app/files";
import { isRescanFirst, RESCAN_HOLD_TEXT } from "../app/rescanHold";
import { exactWithUnit, type Chain, type Unit } from "../format/amount";
import { t } from "../i18n";
import { failureText, Model } from "../onboarding/model";
import { namedElsewhere, type GrantModel } from "./grant";

export const PsbtText = {
  sends: (amount: string, to: string) => t("tools.psbt.sends", { amount, to }),
  sendsOwn: (amount: string, to: string) => t("tools.psbt.sendsOwn", { amount, to }),
  get unknownAddress() {
    return t("tools.psbt.unknownAddress");
  },
  get feeUnknown() {
    return t("tools.psbt.feeUnknown");
  },
  paysFee: (fee: string) => t("tools.psbt.paysFee", { fee }),
  total: (amount: string) => t("tools.psbt.total", { amount }),
  unsignedInputs: (n: number) => t("tools.psbt.unsignedInputs", { count: n }),
  get missingInputInfo() {
    return t("tools.psbt.missingInputInfo");
  },
  get needsSignatures() {
    return t("tools.psbt.needsSignatures");
  },
  get noWallet() {
    return t("tools.psbt.noWallet");
  },
  get cannotSign() {
    return t("tools.psbt.cannotSign");
  },
  get noMatchingKeys() {
    return t("tools.psbt.noMatchingKeys");
  },
  get complete() {
    return t("tools.psbt.complete");
  },
  get signedComplete() {
    return t("tools.psbt.signedComplete");
  },
  signedPartially: (n: number) => t("tools.psbt.signedPartially", { count: n }),
  get couldNotSign() {
    return t("tools.psbt.couldNotSign");
  },
  broadcastSucceeded: (txid: string) => t("tools.psbt.broadcastSucceeded", { txid }),
  broadcastFailed: (why: string) => t("tools.psbt.broadcastFailed", { why }),
  get broadcastUnknown() {
    return t("tools.psbt.broadcastUnknown");
  },
  get broadcastPending() {
    return t("tools.psbt.broadcastPending");
  },
  broadcastEarlier: (txid: string) => t("tools.psbt.broadcastEarlier", { txid }),
  get copied() {
    return t("tools.psbt.copied");
  },
  get saved() {
    return t("tools.psbt.saved");
  },
  get saveFailed() {
    return t("tools.psbt.saveFailed");
  },
  loadFailed: (why: string) => t("tools.psbt.loadFailed", { why }),
  get pasteInvalid() {
    return t("tools.psbt.pasteInvalid");
  },
  get unsignedCopied() {
    return t("tools.psbt.unsignedCopied");
  },
  get noExternalAmount() {
    return t("tools.psbt.noExternalAmount");
  },
  get invalid() {
    return t("tools.psbt.invalid");
  },
  get tooLarge() {
    return t("tools.psbt.tooLarge");
  },
};

/** {@link psbtErrorText} where the PSBT was to be signed. */
export const psbtSignErrorText = (e: unknown): string => (hasCode(e, "psbt.coin_held") ? t("tools.psbt.errors.coinHeldSign") : psbtErrorText(e));

/** Copy for the `psbt.*` refusals (the Swift `L10n.M2Errors`). */
export function psbtErrorText(e: unknown): string {
  if (!isAppError(e)) return failureText(e);
  if (isRescanFirst(e)) return RESCAN_HOLD_TEXT.text;
  switch (e.code) {
    case "psbt.invalid":
      return PsbtText.invalid;
    case "psbt.too_large":
    case "app.file_too_large":
      return PsbtText.tooLarge;
    case "psbt.not_complete":
      return t("tools.psbt.errors.notComplete");
    case "psbt.fee_rate_too_high":
      return t("tools.psbt.errors.feeRateTooHigh");
    case "psbt.fee_unknown":
      return t("tools.psbt.errors.feeUnknown");
    case "psbt.absurd_fee":
      return t("tools.psbt.errors.absurdFee");
    case "psbt.watch_only":
      return t("tools.psbt.errors.watchOnly");
    case "psbt.grant_exceeded":
      return t("tools.psbt.errors.grantExceeded");
    case "psbt.no_peers":
      return t("tools.psbt.errors.noPeers");
    case "psbt.broadcast_rejected":
      return t("tools.psbt.errors.broadcastRejected");
    case "psbt.broadcast_unknown":
      return PsbtText.broadcastUnknown;
    case "psbt.coin_held":
      return t("tools.psbt.errors.coinHeld");
    case "psbt.coin_spent":
      return t("tools.psbt.errors.coinSpent");
    case "psbt.coin_in_use":
      return t("tools.psbt.errors.coinInUse");
    case "psbt.coin_in_use_no_abandon":
      return t("tools.psbt.errors.coinInUseNoAbandon");
    case "send.held_until_restart":
      return t("tools.psbt.errors.heldUntilRestart");
    case "send.outpoint_unavailable":
      return t("errors.send.outpoint_unavailable");
    case "vault.locked":
    case "vault.mixing_only":
      return t("tools.psbt.errors.walletLocked");
    case "app.file_read":
      return t("tools.psbt.errors.fileRead");
    case "rescan_in_progress":
      return t("errors.rescan_in_progress");
    case "rescan_interrupted":
      return t("errors.rescan_interrupted");
    default:
      return failureText(e);
  }
}

const MAGIC = [0x70, 0x73, 0x62, 0x74, 0xff];

/** A loaded file as the base64 PSBT the engine takes: a binary PSBT (`psbt\xff…`) is the file's
 * bytes, anything else is read as base64 text. */
export function psbtOfFile(file: OpenedFile): string {
  const head = base64ToBytes(file.data.slice(0, 8));
  if (MAGIC.every((b, i) => head[i] === b)) return file.data;
  return new TextDecoder().decode(base64ToBytes(file.data)).trim();
}

const BASE64 = /^[A-Za-z0-9+/]+={0,2}$/;

export type PsbtStep = "empty" | "loading" | "ready" | "signing" | "broadcasting" | "broadcast";

type Api = Pick<Backend, "analyzePsbt" | "signPsbt" | "trezorSignPsbt" | "broadcastPsbt" | "saveFileAs">;

/** A broadcast of a payment: waiting for the network, sent with its txid, or handed over with an
 * unknown outcome, which offers no second broadcast either (D17). */
export type Broadcast = { kind: "pending" } | { kind: "sent"; txid: string } | { kind: "unknown" };

/** The PSBT broadcasts of a session by the payment's unsigned txid, which the engine reads from the
 * PSBT: signatures and other PSBT fields leave it alone (D40). A broadcast is pending before its
 * request goes out, and every PSBT tab reads the same log as it changes, so neither another tab nor
 * the payment loaded again can broadcast it a second time (D30). */
export class BroadcastLog extends Model {
  readonly #byTx = new Map<string, Broadcast>();

  get(unsignedTxid: string): Broadcast | null {
    return this.#byTx.get(unsignedTxid) ?? null;
  }

  set(unsignedTxid: string, broadcast: Broadcast | null) {
    if (broadcast === null) this.#byTx.delete(unsignedTxid);
    else this.#byTx.set(unsignedTxid, broadcast);
    this.changed();
  }
}

/** The log of this session, whichever tab or wallet broadcast. */
export const SESSION_BROADCASTS = new BroadcastLog();

export class PsbtModel extends Model {
  step: PsbtStep = "empty";
  /** The PSBT, base64. */
  psbt: string | null = null;
  analysis: PsbtAnalysis | null = null;
  /** dash-qt's result line after sign, broadcast, copy or save. */
  message: string | null = null;
  error: string | null = null;
  constructor(
    private readonly api: Api,
    /** Whose prompt a Sign asks through: the one the Tools page shows (Psbt.tsx sets it). */
    public grants: GrantModel,
    /** The wallet that signs; `null`: no wallet is loaded. */
    readonly walletId: string | null,
    /** The display settings (U-04 D4): amounts are said in this unit. */
    private readonly shown: { chain: Chain; amountUnit: Unit },
    /** The broadcasts so far; the screen passes `SESSION_BROADCASTS`, which outlives the tab and
     * re-renders on its changes. */
    readonly broadcasts: BroadcastLog = new BroadcastLog(),
  ) {
    super();
  }

  #amount(duffs: number) {
    return exactWithUnit(this.shown.amountUnit, duffs, this.shown.chain);
  }

  /** Each output's amount and address, for a screen that draws the address itself (a phone states
   * it whole, on a line of its own when it fits). */
  get outputs(): { amount: string; address: string | null; own: boolean }[] {
    return (this.analysis?.outputs ?? []).map((o) => ({ amount: this.#amount(o.amount), address: o.address, own: o.isMine }));
  }

  /** dash-qt `renderTransaction`: one line per output, the fee and total, unsigned inputs. */
  get lines(): string[] {
    return [...this.outputs.map((o) => (o.own ? PsbtText.sendsOwn : PsbtText.sends)(o.amount, o.address ?? PsbtText.unknownAddress)), ...this.restLines];
  }

  /** The lines after the outputs: the fee and total, unsigned inputs. */
  get restLines(): string[] {
    const a = this.analysis;
    if (!a) return [];
    const lines: string[] = [];
    if (a.fee !== null) {
      lines.push(PsbtText.paysFee(this.#amount(a.fee)));
      if (a.total !== null) lines.push(PsbtText.total(this.#amount(a.total)));
    } else lines.push(PsbtText.feeUnknown);
    // The engine signs without finalizing, so its count stays above 0 once complete; dash-qt's
    // fillPSBT finalizes and shows no such line then (D26).
    if (a.unsignedInputs > 0 && a.status !== "complete") lines.push(PsbtText.unsignedInputs(a.unsignedInputs));
    return lines;
  }

  /** dash-qt's status line for the PSBT's role and this wallet. */
  get status(): string | null {
    const a = this.analysis;
    if (!a) return null;
    if (a.status === "missingInputInfo") return PsbtText.missingInputInfo;
    if (a.status === "complete") return PsbtText.complete;
    const but = { noWallet: PsbtText.noWallet, watchOnly: PsbtText.cannotSign, noMatchingKeys: PsbtText.noMatchingKeys, canSign: null, trezor: null }[a.signability];
    return but ? `${PsbtText.needsSignatures} ${but}` : PsbtText.needsSignatures;
  }

  get canSign(): boolean {
    return this.step === "ready" && this.walletId !== null && this.analysis?.status === "needsSignatures" && this.analysis.signability === "canSign";
  }

  get canSignOnDevice(): boolean {
    return this.step === "ready" && this.earlier === null && this.walletId !== null && this.analysis?.status === "needsSignatures" && this.analysis.signability === "trezor";
  }

  /** This payment's broadcast, by this tab or another. */
  get earlier(): Broadcast | null {
    return this.analysis ? this.broadcasts.get(this.analysis.unsignedTxid) : null;
  }

  get canBroadcast(): boolean {
    return this.step === "ready" && this.earlier === null && this.analysis?.status === "complete";
  }

  /** A note on an earlier or running broadcast of this payment; an unknown outcome is said as a
   * note, not a failure (D17). This tab's own success is its result line instead. */
  get notice(): string | null {
    const b = this.earlier;
    if (b === null || this.step === "broadcasting" || this.step === "broadcast") return null;
    if (b.kind === "pending") return PsbtText.broadcastPending;
    if (b.kind === "sent") return PsbtText.broadcastEarlier(b.txid);
    return PsbtText.broadcastUnknown;
  }

  /** dash-qt's Save suggestion: `<address>-<amount>` per paid output, `.psbt`. */
  get suggestedFileName(): string {
    const paid = (this.analysis?.outputs ?? []).filter((o) => !o.isMine);
    const parts = paid.map((o) => `${o.address ?? "unknown address"}-${this.#amount(o.amount)}`);
    return (parts.length ? parts.join(" - ") : "transaction") + ".psbt";
  }

  get #locked(): boolean {
    return this.step === "signing" || this.step === "broadcasting";
  }

  /** A file the open dialog read. */
  async loadFile(file: OpenedFile) {
    if (this.#locked) return;
    let psbt: string;
    try {
      psbt = psbtOfFile(file);
    } catch {
      return this.#loadFailed(PsbtText.invalid);
    }
    await this.#open(psbt);
  }

  /** A failed open dialog (too large, unreadable). */
  fileFailed(e: unknown) {
    if (this.#locked) return;
    this.#loadFailed(psbtErrorText(e));
  }

  /** A pasted base64 PSBT. */
  async loadText(text: string) {
    if (this.#locked) return;
    const t = text.replace(/\s+/g, "");
    if (t === "" || !BASE64.test(t)) return this.#fail(PsbtText.pasteInvalid);
    await this.#open(t);
  }

  /** Pay's Create Unsigned (QT-077): the PSBT, and whether it is on the clipboard already. */
  async loadUnsigned(psbt: string, copied: boolean) {
    if (this.#locked) return;
    if ((await this.#open(psbt)) && copied) this.#say(PsbtText.unsignedCopied);
  }

  async sign(device = false) {
    const a = this.analysis;
    if (!(device ? this.canSignOnDevice : this.canSign) || !a || !this.psbt || this.walletId === null) return;
    // `null` while the fee is unknown; the engine refuses to sign then (review H1).
    if (a.total === null) return this.#fail(PsbtText.noExternalAmount);
    const { walletId, psbt, grants } = this;
    const since = grants.epoch;
    this.#to("signing");
    try {
      if (device) {
        const current = await this.api.analyzePsbt(walletId, psbt);
        if (this.psbt !== psbt || this.walletId !== walletId) return;
        this.analysis = current;
        if (current.signability !== "trezor" || current.status !== "needsSignatures" || current.total !== a.total || current.unsignedTxid !== a.unsignedTxid || this.earlier !== null) {
          this.#fail(PsbtText.cannotSign);
          return this.#to("ready");
        }
      }
      const said = namedElsewhere({ head: t("components.pinStep.signTotal", { amount: this.#amount(a.total) }), tail: "" });
      const signed = await grants.withGrant(
        { kind: "payment", maxDuffs: a.total, to: { kind: "psbt", psbt } },
        walletId,
        (grant) => (device ? this.api.trezorSignPsbt(walletId, psbt, grant.id) : this.api.signPsbt(walletId, psbt, grant.id)),
        since,
        undefined,
        said,
      );
      if (signed) {
        // The signatures are kept even if reading them back fails; the old analysis is dropped
        // then, so neither Sign nor Broadcast acts on it (Copy and Save still do).
        this.psbt = signed.value;
        this.analysis = null;
        const after = await this.api.analyzePsbt(walletId, signed.value);
        this.analysis = after;
        this.error = null;
        this.message =
          after.status === "complete"
            ? PsbtText.signedComplete
            : after.unsignedInputs < a.unsignedInputs
              ? PsbtText.signedPartially(a.unsignedInputs - after.unsignedInputs)
              : PsbtText.couldNotSign;
      }
    } catch (e) {
      this.#fail(psbtSignErrorText(e));
    }
    this.#to("ready");
  }

  async broadcast() {
    const tx = this.analysis?.unsignedTxid;
    if (!this.canBroadcast || !this.psbt || tx === undefined) return;
    // Pending before the request: a second tab, or this payment loaded again, waits on it.
    this.broadcasts.set(tx, { kind: "pending" });
    this.error = null;
    this.message = null;
    this.#to("broadcasting");
    try {
      const txid = await this.api.broadcastPsbt(this.psbt);
      this.broadcasts.set(tx, { kind: "sent", txid });
      this.message = PsbtText.broadcastSucceeded(txid);
      this.#to("broadcast");
    } catch (e) {
      // An unknown outcome is not a failure: it may have been sent (D17).
      if (hasCode(e, "psbt.broadcast_unknown")) this.broadcasts.set(tx, { kind: "unknown" });
      else {
        this.broadcasts.set(tx, null);
        this.error = PsbtText.broadcastFailed(psbtErrorText(e));
      }
      this.#to("ready");
    }
  }

  /** The screen copied `psbt`. */
  copied() {
    this.#say(PsbtText.copied);
  }

  /** Save…: the binary PSBT, owner-only, where the save dialog says. */
  async save() {
    if (!this.psbt) return;
    try {
      if ((await saveBase64(this.api, "psbt", this.suggestedFileName, this.psbt)) !== null) this.#say(PsbtText.saved);
    } catch {
      this.#fail(PsbtText.saveFailed);
    }
  }

  close() {
    this.psbt = null;
    this.analysis = null;
    this.message = null;
    this.error = null;
    this.#to("empty");
  }

  async #open(psbt: string): Promise<boolean> {
    if (this.#locked) return false;
    const had = this.psbt !== null;
    this.step = "loading";
    this.message = null;
    this.error = null;
    this.changed();
    try {
      const analyzed = await this.api.analyzePsbt(this.walletId, psbt);
      if (this.#locked) return false;
      this.analysis = analyzed;
      this.psbt = psbt;
      this.#to("ready");
      return true;
    } catch (e) {
      if (this.#locked) return false;
      const why = psbtErrorText(e);
      this.error = hasCode(e, "psbt.invalid") || hasCode(e, "psbt.too_large") ? PsbtText.loadFailed(why) : why;
      this.#to(had ? "ready" : "empty");
      return false;
    }
  }

  #loadFailed(why: string) {
    this.#fail(PsbtText.loadFailed(why));
  }

  #fail(text: string) {
    this.error = text;
    this.message = null;
    this.changed();
  }

  #say(text: string) {
    this.message = text;
    this.error = null;
    this.changed();
  }

  #to(step: PsbtStep) {
    this.step = step;
    this.changed();
  }
}
