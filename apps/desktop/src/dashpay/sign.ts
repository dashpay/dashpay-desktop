// "Sign for an app" (`dashpay://sign`, DIP pasta-app-connect): loads the decoded transition
// review sheet for one inbox request, obtains an `appSign` passphrase/PIN grant bound to the
// exact `(identity, transitionHash, keyId)`, signs and broadcasts the transition as given,
// supports idempotent broadcast retry on transient failure, and opens the return link only
// after an explicit user action.

import type { Backend } from "../api/backend";
import { hasCode, isAppError } from "../api/backend";
import type { ErrorCode, SignDone, SignSheet, SignWarning } from "../api/generated/types";
import { shortId } from "../contacts/model";
import { t } from "../i18n";
import { networkName } from "../network/choice";
import { Model } from "../onboarding/model";
import { GrantModel } from "../tools/grant";
import { platformAmount } from "./profile";

export type SignApi = Pick<
  Backend,
  | "appSignSheet"
  | "appSignApprove"
  | "appSignRetryBroadcast"
  | "appSignDeny"
  | "appSignReturn"
  | "appSignDismiss"
  | "authorize"
  | "revokeGrant"
  | "lockStatus"
  | "paymentAuthentication"
  | "unlock"
  | "unlockMixingOnly"
>;

export interface WrongWalletInfo {
  walletId: string;
  walletName: string;
  identity: string;
  username: string | null;
}

const BY_CODE: Partial<Record<ErrorCode, string>> = {
  get "sign.unsupported"() {
    return t("dashpay.sign.err.unsupported");
  },
  get "sign.invalid"() {
    return t("dashpay.sign.err.invalid");
  },
  get "sign.stale"() {
    return t("dashpay.sign.err.stale");
  },
  get "sign.no_eligible_key"() {
    return t("dashpay.sign.err.noEligibleKey");
  },
  get "sign.fee_too_high"() {
    return t("dashpay.sign.err.feeTooHigh");
  },
  get "sign.answered"() {
    return t("dashpay.sign.err.answered");
  },
  get "sign.broadcast_failed"() {
    return t("dashpay.sign.err.broadcastFailed");
  },
  get "sign.outcome_unknown"() {
    return t("dashpay.sign.err.outcomeUnknown");
  },
  get "sign.nothing_to_retry"() {
    return t("dashpay.sign.err.nothingToRetry");
  },
  get "sign.rejected"() {
    return t("dashpay.sign.err.rejected");
  },
};

/** What a `dashpay://sign` refusal says, strictly from its error code and structured data. */
export function signErrorText(e: unknown, network: string, balance: (duffs: number) => string = String): string {
  if (!isAppError(e)) return t("dashpay.sign.err.check");
  if (e.code === "signer.no_secret") return t("home.keysFirst");
  if (e.code === "platform.restored") return t("dashpay.sign.err.platformRestored");
  if (e.code === "platform.unavailable" || e.code === "platform.timeout" || e.code === "platform.context_unavailable") return t("dashpay.sign.err.platformUnavailable");
  if (e.code === "sign.network" && e.data?.kind === "connectNetwork") {
    return t("dashpay.sign.err.network", { requested: networkName(e.data.requested), current: networkName(network) });
  }
  if (e.code === "sign.unknown_identity" && e.data?.kind === "signUnknownIdentity") {
    return t("dashpay.sign.err.unknownIdentity", { identity: shortId(e.data.identity) });
  }
  if (e.code === "sign.wrong_wallet" && e.data?.kind === "signWrongWallet") {
    const who = e.data.username ? `@${e.data.username}` : shortId(e.data.identity);
    return t("dashpay.sign.err.wrongWallet", { who, wallet: e.data.walletName });
  }
  if (e.code === "sign.credits" && e.data?.kind === "credits") {
    const short = BigInt(e.data.needed) - BigInt(e.data.available);
    return t("dashpay.sign.err.credits", { amount: platformAmount(short > 0n ? short : 0n, balance) });
  }
  return BY_CODE[e.code] ?? t("dashpay.sign.err.check");
}

export function signWarningText(warning: SignWarning, userFeeIncrease: number): string {
  switch (warning) {
    case "masterKey":
      return t("dashpay.sign.warn.masterKey");
    case "feeIncrease":
      return t("dashpay.sign.warn.feeIncrease", { percent: String(userFeeIncrease) });
    case "movesFunds":
      return t("dashpay.sign.warn.movesFunds");
    case "partialDescription":
      return t("dashpay.sign.warn.partialDescription");
  }
}

export function formatSignExpiry(expiresAtSecs: number, locale?: string): string {
  return new Date(expiresAtSecs * 1000).toLocaleTimeString(locale, { hour: "numeric", minute: "2-digit", second: "2-digit" });
}

const temporary = (e: unknown) => hasCode(e, "platform.timeout") || hasCode(e, "platform.unavailable") || hasCode(e, "platform.context_unavailable");

/** Whether `dw-app` recorded an `ac=<status>` answer on this refusal so Return to app can open `cb`. */
export function hasReturnAnswer(e: unknown): boolean {
  if (!isAppError(e)) return false;
  switch (e.code) {
    case "sign.network":
    case "sign.unsupported":
    case "sign.invalid":
    case "sign.stale":
    case "sign.unknown_identity":
    case "sign.no_eligible_key":
    case "sign.fee_too_high":
    case "sign.rejected":
      return true;
    default:
      return false;
  }
}

function wrongWalletOf(e: unknown): WrongWalletInfo | null {
  if (!isAppError(e) || e.code !== "sign.wrong_wallet" || e.data?.kind !== "signWrongWallet") return null;
  return {
    walletId: e.data.walletId,
    walletName: e.data.walletName,
    identity: e.data.identity,
    username: e.data.username,
  };
}

export type SignPhase = "loading" | "sheet" | "signing" | "broadcastFailed" | "retrying" | "done" | "denied" | "wrongWallet" | "refused";

export class SignFlow extends Model {
  phase: SignPhase = "loading";
  sheet: SignSheet | null = null;
  done: SignDone | null = null;
  wrongWallet: WrongWalletInfo | null = null;
  /** Terminal or load refusal. */
  error: unknown = null;
  /** In-sheet non-terminal error (insufficient credits, temporary Platform failure). */
  actionError: unknown = null;
  /** A load failed with a temporary Platform error and can be tried again. */
  canRetryLoad = false;
  /** The first Platform read is waiting for the Dash network to provide verification data. */
  waitingForNetwork = false;
  /** A retry of the broadcast failed again. */
  retryFailed = false;
  /** Opening the return link failed. */
  returnFailed = false;
  busy = false;
  readonly grants: GrantModel;
  #loads = 0;
  #startedLoad = false;
  #closed = false;
  #networkReady = false;
  #networkKnown = false;
  #waitingRetry: ReturnType<typeof setTimeout> | undefined;
  #waitingRetryActive = false;
  #loadInFlight = false;
  #mounted = true;

  constructor(
    private api: SignApi,
    public walletId: string,
    readonly linkId: string,
    readonly returnsTo: string | null,
    private onClose: () => void,
  ) {
    super();
    this.grants = new GrantModel(api);
    this.grants.subscribe(() => this.changed());
  }

  get closed(): boolean {
    return this.#closed;
  }

  setNetworkReady(networkReady: boolean) {
    const changed = this.#networkReady !== networkReady;
    this.#networkReady = networkReady;
    this.#networkKnown = true;
    if (!changed) return;
    if (networkReady && this.#waitingRetryActive && this.phase === "loading" && !this.sheet && !this.#closed) void this.load();
    else if (!networkReady && this.phase === "loading" && !this.sheet && !this.#closed) {
      this.waitingForNetwork = true;
      this.changed();
    }
  }

  stop() {
    if (this.#closed) return;
    this.#mounted = false;
    clearTimeout(this.#waitingRetry);
    this.#waitingRetry = undefined;
  }

  attach() {
    this.#mounted = true;
    if (this.phase === "loading" && !this.#loadInFlight && !this.#closed) void this.load();
    else if (this.phase === "loading" && this.#waitingRetryActive && !this.#waitingRetry && !this.#closed) this.#scheduleWaitingRetry();
  }

  get closable(): boolean {
    return this.phase !== "signing" && this.phase !== "retrying";
  }

  /** Re-attaches a mounted sheet to an existing flow (e.g. after wallet lock/unlock or wallet switch). */
  rebind(api: SignApi, walletId: string, onClose: () => void) {
    this.api = api;
    this.onClose = onClose;
    if (this.walletId !== walletId) {
      this.walletId = walletId;
      if (this.phase === "wrongWallet" || !this.#startedLoad) {
        void this.load();
      }
    }
  }

  /** Loads the sheet once; preserves in-progress/finished/retryable states across lock/unlock remounts. */
  ensureLoaded(networkReady?: boolean) {
    if (!this.#startedLoad) {
      void this.load(networkReady);
    } else if (this.phase === "loading" && !this.#loadInFlight && !this.#closed) {
      void this.load(networkReady);
    }
  }

  clearActionError() {
    if (this.actionError === null) return;
    this.actionError = null;
    this.changed();
  }

  async load(networkReady?: boolean): Promise<void> {
    if (networkReady !== undefined) {
      this.#networkReady = networkReady;
      this.#networkKnown = true;
    }
    this.#startedLoad = true;
    const startedNetworkReady = this.#networkReady;
    this.#loadInFlight = true;
    const n = ++this.#loads;
    clearTimeout(this.#waitingRetry);
    this.#waitingRetry = undefined;
    this.#waitingRetryActive = false;
    this.phase = "loading";
    this.waitingForNetwork = !this.sheet && this.#networkKnown && !this.#networkReady;
    this.error = null;
    this.actionError = null;
    this.wrongWallet = null;
    this.canRetryLoad = false;
    this.returnFailed = false;
    this.changed();
    try {
      const sheet = await this.api.appSignSheet(this.walletId, this.linkId);
      if (n !== this.#loads || this.#closed) return;
      this.sheet = sheet;
      this.phase = "sheet";
      this.changed();
    } catch (e) {
      if (n !== this.#loads || this.#closed) return;
      const wrong = wrongWalletOf(e);
      if (wrong) {
        this.wrongWallet = wrong;
        this.error = e;
        this.phase = "wrongWallet";
        this.changed();
        return;
      }
      if (temporary(e) && this.#networkKnown && !startedNetworkReady && !this.sheet) {
        this.waitingForNetwork = true;
        this.#waitingRetryActive = true;
        this.phase = "loading";
        this.changed();
        if (this.#networkReady) void this.load();
        else this.#scheduleWaitingRetry();
        return;
      }
      this.error = e;
      this.canRetryLoad = temporary(e);
      this.phase = "refused";
      this.changed();
    } finally {
      if (n === this.#loads) this.#loadInFlight = false;
    }
  }

  #scheduleWaitingRetry() {
    if (this.#waitingRetry || !this.#mounted || this.#closed) return;
    this.#waitingRetry = setTimeout(() => {
      this.#waitingRetry = undefined;
      if (this.waitingForNetwork && !this.#closed) void this.load();
    }, 10_000);
  }

  async approve(): Promise<void> {
    const { sheet } = this;
    if (this.phase !== "sheet" || this.busy || !sheet) return;
    this.busy = true;
    this.actionError = null;
    this.returnFailed = false;
    this.changed();
    try {
      const got = await this.grants.withGrant(sheet.grant, this.walletId, (g) => {
        this.phase = "signing";
        this.changed();
        return this.api.appSignApprove(this.walletId, this.linkId, g.id);
      });
      if (this.#closed) return;
      if (got) {
        this.done = got.value;
        this.phase = "done";
      }
    } catch (e) {
      if (this.#closed) return;
      if (hasCode(e, "sign.broadcast_failed")) {
        this.phase = "broadcastFailed";
        this.actionError = null;
        this.retryFailed = false;
      } else if (hasCode(e, "sign.credits")) {
        this.phase = "broadcastFailed";
        this.actionError = e;
        this.retryFailed = false;
      } else {
        const wrong = wrongWalletOf(e);
        if (wrong) {
          this.wrongWallet = wrong;
          this.error = e;
          this.phase = "wrongWallet";
        } else if (temporary(e)) {
          this.phase = "sheet";
          this.actionError = e;
        } else {
          this.phase = "refused";
          this.error = e;
          this.canRetryLoad = false;
        }
      }
    } finally {
      this.busy = false;
      this.changed();
    }
  }

  async retryBroadcast(): Promise<void> {
    if (this.phase !== "broadcastFailed" || this.busy) return;
    this.busy = true;
    this.phase = "retrying";
    this.actionError = null;
    this.retryFailed = false;
    this.changed();
    try {
      const done = await this.api.appSignRetryBroadcast(this.walletId, this.linkId);
      if (this.#closed) return;
      this.done = done;
      this.phase = "done";
    } catch (e) {
      if (this.#closed) return;
      if (hasCode(e, "sign.broadcast_failed")) {
        this.phase = "broadcastFailed";
        this.actionError = null;
        this.retryFailed = true;
      } else if (hasCode(e, "sign.credits") || temporary(e)) {
        this.phase = "broadcastFailed";
        this.actionError = e;
        this.retryFailed = true;
      } else {
        this.phase = "refused";
        this.error = e;
        this.canRetryLoad = false;
      }
    } finally {
      this.busy = false;
      this.changed();
    }
  }

  async deny(): Promise<void> {
    if (this.busy || (this.phase !== "sheet" && this.phase !== "loading" && this.phase !== "wrongWallet")) return;
    this.busy = true;
    this.#loads++;
    this.grants.cancel();
    this.changed();
    try {
      await this.api.appSignDeny(this.linkId);
      if (this.#closed) return;
      if (this.returnsTo === null) return this.close();
      this.phase = "denied";
    } catch (e) {
      if (this.#closed) return;
      this.error = e;
      this.canRetryLoad = false;
      this.phase = "refused";
    } finally {
      this.busy = false;
      this.changed();
    }
  }

  async returnToApp(): Promise<void> {
    if (this.busy || this.returnsTo === null) return;
    this.busy = true;
    this.returnFailed = false;
    this.changed();
    try {
      await this.api.appSignReturn(this.linkId);
      this.close();
    } catch {
      this.returnFailed = true;
    } finally {
      this.busy = false;
      this.changed();
    }
  }

  close() {
    if (this.#closed || !this.closable) return;
    this.#closed = true;
    this.#loads++;
    this.grants.cancel();
    signFlows.delete(this.linkId);
    void this.api.appSignDismiss(this.linkId).catch(() => null);
    this.onClose();
  }
}

const signFlows = new Map<string, SignFlow>();

/** Returns the active `SignFlow` for `linkId`, preserving signing/done/retry state across lock/unlock remounts. */
export function signFlowFor(api: SignApi, walletId: string, linkId: string, returnsTo: string | null, onClose: () => void): SignFlow {
  const existing = signFlows.get(linkId);
  if (existing && !existing.closed) {
    existing.rebind(api, walletId, onClose);
    return existing;
  }
  const flow = new SignFlow(api, walletId, linkId, returnsTo, onClose);
  signFlows.set(linkId, flow);
  return flow;
}

/** Tests: forget every cached signing flow. */
export function resetSignFlows() {
  signFlows.clear();
}
