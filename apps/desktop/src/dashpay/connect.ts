// "Sign in to an app" (DashPay App Connect): the sheet of one request dw-app keeps by its inbox id,
// the identity, keys and funding limit the user picks, the quote, and the approval under an
// `appConnect` grant, which takes the passphrase every time. The request itself and its return link
// never reach the renderer: every call names the inbox id, and dw-app opens the return link.
// Refusals are said by their code alone, never by the engine's message.

import type { Backend } from "../api/backend";
import { hasCode, isAppError } from "../api/backend";
import type { AppEvent } from "../api/generated/commands";
import type { ConnectBinding, ConnectChoice, ConnectDone, ConnectFailureName, ConnectQuote, ConnectSheet, ConnectStep, ErrorCode } from "../api/generated/types";
import { shortId } from "../contacts/model";
import { messageTable, t } from "../i18n";
import { networkName } from "../network/choice";
import { Model } from "../onboarding/model";
import { GrantModel } from "../tools/grant";
import { CREDITS_PER_DUFF } from "../api/pending";
import { dashText, parseDash } from "../masternodes/shared";
import { platformAmount } from "./profile";

export type ConnectApi = Pick<
  Backend,
  | "appConnectSheet"
  | "appConnectQuote"
  | "appConnectApprove"
  | "appConnectRetrySend"
  | "appConnectDeny"
  | "appConnectReturn"
  | "appConnectDismiss"
  | "authorize"
  | "revokeGrant"
  | "lockStatus"
  | "paymentAuthentication"
  | "unlock"
  | "unlockMixingOnly"
>;

const FAILURE_NAMES = [
  "keyConflict",
  "notConfirmed",
  "noResponseKey",
  "nothingToSend",
  "scopeChanged",
  "unverifiedKey",
  "feeTooHigh",
  "disconnectConflict",
  "pendingFeeTooHigh",
  "pendingWrite",
] as const satisfies readonly ConnectFailureName[];

/** `connect.failed`'s detail, by where the approval stopped; `unknown` for anything else. */
const FAILURE: Readonly<Record<ConnectFailureName | "unknown", string>> = messageTable("dashpay.connect.failure", [...FAILURE_NAMES, "unknown"]);

/** What the engine proved about the identity when each failure stopped the approval: `scopeChanged`
 * comes only after the keys were read back on the identity. A `keyConflict` key can only come from
 * an earlier approval of the same request, and `noResponseKey` is raised both before and after the
 * update, so those, like the rest, say nothing. */
export const FAILURE_KEYS: Readonly<Record<ConnectFailureName | "unknown", "added" | null>> = {
  keyConflict: null,
  notConfirmed: null,
  noResponseKey: null,
  nothingToSend: null,
  scopeChanged: "added",
  unverifiedKey: null,
  feeTooHigh: null,
  disconnectConflict: null,
  pendingFeeTooHigh: null,
  pendingWrite: null,
  unknown: null,
};

function failureName(data: unknown): ConnectFailureName | "unknown" {
  const failure = typeof data === "object" && data !== null && (data as { kind?: unknown }).kind === "connectFailure" ? (data as { failure?: unknown }).failure : null;
  return (FAILURE_NAMES as readonly unknown[]).includes(failure) ? (failure as ConnectFailureName) : "unknown";
}

/** The detail `connect.failed` names: from the fixed list only, never from the error's text. */
export function failureDetail(data: unknown): string {
  return FAILURE[failureName(data)];
}

/** `connect.failed`'s whole text: the detail, then what is on the identity where that is known. */
function failedText(data: unknown): string {
  const keys = FAILURE_KEYS[failureName(data)];
  const text = t("dashpay.connect.err.failed", { detail: failureDetail(data) });
  return keys === null ? text : `${text} ${t("dashpay.connect.failed.added")}`;
}

/** Each refusal that says no more than its code. */
const BY_CODE: Partial<Record<ErrorCode, string>> = {
  get "connect.unsupported"() {
    return t("dashpay.connect.err.unsupported");
  },
  get "connect.invalid"() {
    return t("dashpay.connect.err.invalid");
  },
  get "connect.stale"() {
    return t("dashpay.connect.err.stale");
  },
  get "connect.protocol"() {
    return t("dashpay.connect.err.protocol");
  },
  get "connect.no_identity"() {
    return t("dashpay.connect.err.noIdentity");
  },
  get "connect.hint"() {
    return t("dashpay.connect.err.hint");
  },
  get "connect.owner"() {
    return t("dashpay.connect.err.owner");
  },
  get "connect.answered"() {
    return t("dashpay.connect.err.answered");
  },
  get "connect.send_failed"() {
    return t("dashpay.connect.sendFailed");
  },
  get "app.connect_expired_granted"() {
    return t("dashpay.connect.err.expiredGranted");
  },
};

/** What a refusal says, for the window's network `network` (a directory name). */
export function connectErrorText(e: unknown, network: string, balance: (duffs: number) => string = String): string {
  if (!isAppError(e)) return t("dashpay.connect.err.check");
  if (e.code === "signer.no_secret") return t("home.keysFirst");
  if (e.code === "platform.restored") return t("dashpay.connect.err.platformRestored");
  if (e.code === "platform.unavailable" || e.code === "platform.context_unavailable") return t("dashpay.connect.err.platformUnavailable");
  if (e.code === "connect.network" && e.data?.kind === "connectNetwork")
    return t("dashpay.connect.err.network", { requested: networkName(e.data.requested), current: networkName(network) });
  if (e.code === "connect.failed") return failedText(e.data);
  if (e.code === "connect.credits" && e.data?.kind === "credits") {
    const short = BigInt(e.data.needed) - BigInt(e.data.available);
    return t("dashpay.connect.err.credits", { amount: platformAmount(short > 0n ? short : 0n, balance) });
  }
  return BY_CODE[e.code] ?? t("dashpay.connect.err.check");
}

/** A Platform error that may pass: a read of the request that failed with one keeps the sheet. */
const temporary = (e: unknown) => hasCode(e, "platform.timeout") || hasCode(e, "platform.unavailable") || hasCode(e, "platform.context_unavailable");

/** A `connect.*` refusal answered the request, except a credit shortfall: the sheet stays open. An
 * approval that finished after its WalletConnect request expired ends it too. */
const ends = (e: unknown) =>
  isAppError(e) &&
  ((e.code.startsWith("connect.") && e.code !== "connect.credits" && !(e.code === "connect.failed" && failureName(e.data) === "notConfirmed")) || e.code === "app.connect_expired_granted");

/** What a binding's row says. */
export function bindingText(b: Pick<ConnectBinding, "scope">): string {
  switch (b.scope.kind) {
    case "contract":
      return t("dashpay.connect.grant.contract");
    case "documentType":
      return t("dashpay.connect.grant.docType", { type: b.scope.documentType });
    case "profile":
      return t("dashpay.connect.grant.profile");
    case "group": {
      const count = b.scope.group.contracts.length;
      return b.scope.group.admins.length > 0 ? t("dashpay.connect.grant.groupAdmins", { count }) : t("dashpay.connect.grant.group", { count });
    }
  }
}

/** What the keys can't do, and can: with a DashPay profile key among them, "this wallet's Dash" is only
 * what is in it now, as that key can change where later payments go. */
export const cannotText = (sheet: Pick<ConnectSheet, "bindings">): string =>
  t(sheet.bindings.some((b) => b.scope.kind === "profile") ? "dashpay.connect.cannotProfile" : "dashpay.connect.cannot");

/** Whole days from the sheet's block time to the terms' end, at least 1. */
export function expiryDays(sheet: Pick<ConnectSheet, "blockTimeMs" | "terms">): number {
  return Math.max(1, Math.round((sheet.terms.expiresAtMs - sheet.blockTimeMs) / 86_400_000));
}

const DAY_MS = 86_400_000;
const HOUR_MS = 3_600_000;
/** Requests can be up to 10 min old plus 2 min skew, so a requested expiry within 15 min of a
 * preset matches that preset. */
const PRESET_TOLERANCE_MS = 15 * 60_000;

export const EXPIRY_PRESET_DAYS = [1, 7, 30, 90, 365] as const;
export type ExpiryPresetDays = (typeof EXPIRY_PRESET_DAYS)[number];
export type ExpiryMode = ExpiryPresetDays | "custom";
export type ExpiryProblemKind = "invalid" | "past" | "tooFar";

export type ParsedCustomExpiry =
  | { ok: true; expiresAtMs: number }
  | { ok: false; reason: ExpiryProblemKind };

/** Formats a UNIX-ms timestamp as a local `YYYY-MM-DD` string for `<input type="date">`. */
export function formatDateInput(ms: number): string {
  const d = new Date(ms);
  const year = String(d.getFullYear()).padStart(4, "0");
  const month = String(d.getMonth() + 1).padStart(2, "0");
  const day = String(d.getDate()).padStart(2, "0");
  return `${year}-${month}-${day}`;
}

/** Formats a UNIX-ms expiry date in the backend's locale. */
export function formatExpiryDate(ms: number, locale?: string): string {
  return new Date(ms).toLocaleDateString(locale, { year: "numeric", month: "short", day: "numeric" });
}

/** Earliest selectable calendar date for custom access end: tomorrow relative to `blockTimeMs`. */
export function minCustomExpiryDate(blockTimeMs: number): string {
  const d = new Date(blockTimeMs);
  d.setDate(d.getDate() + 1);
  return formatDateInput(d.getTime());
}

/** Latest selectable calendar date for custom access end. */
export function maxCustomExpiryDate(maxExpiresAtMs: number): string {
  return formatDateInput(maxExpiresAtMs);
}

/** Matches an expiry timestamp against the preset durations (within request-age tolerance). */
export function matchExpiryPreset(expiresAtMs: number, blockTimeMs: number): ExpiryPresetDays | null {
  const delta = expiresAtMs - blockTimeMs;
  for (const days of EXPIRY_PRESET_DAYS) {
    if (Math.abs(delta - days * DAY_MS) <= PRESET_TOLERANCE_MS) return days;
  }
  return null;
}

/** Parses and validates a local `YYYY-MM-DD` end date against `(blockTimeMs, maxExpiresAtMs]`.
 * The chosen day expires at end of local day, clamped to `maxExpiresAtMs` on the last allowed day. */
export function parseCustomExpiryDate(dateStr: string, blockTimeMs: number, maxExpiresAtMs: number): ParsedCustomExpiry {
  const match = /^(\d{4})-(\d{2})-(\d{2})$/.exec(dateStr.trim());
  if (!match) return { ok: false, reason: "invalid" };
  const year = Number(match[1]);
  const month = Number(match[2]);
  const day = Number(match[3]);
  const start = new Date(year, month - 1, day, 0, 0, 0, 0);
  if (start.getFullYear() !== year || start.getMonth() !== month - 1 || start.getDate() !== day) {
    return { ok: false, reason: "invalid" };
  }
  const end = new Date(year, month - 1, day, 23, 59, 59, 999);
  if (start.getTime() <= blockTimeMs || end.getTime() <= blockTimeMs + HOUR_MS) {
    return { ok: false, reason: "past" };
  }
  if (start.getTime() > maxExpiresAtMs) {
    return { ok: false, reason: "tooFar" };
  }
  return { ok: true, expiresAtMs: Math.min(end.getTime(), maxExpiresAtMs) };
}

export function expiryPresetLabel(days: ExpiryPresetDays): string {
  switch (days) {
    case 1:
      return t("dashpay.connect.expiryPreset.day1");
    case 7:
      return t("dashpay.connect.expiryPreset.days7");
    case 30:
      return t("dashpay.connect.expiryPreset.days30");
    case 90:
      return t("dashpay.connect.expiryPreset.days90");
    case 365:
      return t("dashpay.connect.expiryPreset.year1");
  }
}

export function expiryProblemText(reason: ExpiryProblemKind, maxExpiresAtMs: number, locale?: string): string {
  switch (reason) {
    case "invalid":
      return t("dashpay.connect.expiryError.invalid");
    case "past":
      return t("dashpay.connect.expiryError.past");
    case "tooFar":
      return t("dashpay.connect.expiryError.tooFar", { max: formatExpiryDate(maxExpiresAtMs, locale) });
  }
}

/** The funding limit as typed, in Dash, as credits; `null` when it isn't a positive amount or has
 * more than 8 decimals. */
export const limitCredits = (text: string): bigint | null => {
  const duffs = parseDash(text);
  return duffs === null || duffs <= 0 ? null : BigInt(duffs) * CREDITS_PER_DUFF;
};
/** A limit as typed is valid up to `max` credits, the sheet's `maxFundingLimit`. */
export const validLimit = (text: string, max: string) => {
  const credits = limitCredits(text);
  return credits !== null && credits <= BigInt(max);
};
/** The limit is quoted once typing pauses: each quote reads Platform. */
const LIMIT_QUOTE_DELAY_MS = 400;
export const limitText = (credits: string) => dashText(Number(BigInt(credits) / CREDITS_PER_DUFF));

const CREDITS_PER_DASH = 100_000_000_000n;
/** Credits as Dash, every digit kept: what the quote writes to Platform. */
export function creditsDash(credits: bigint): string {
  const frac = String(credits % CREDITS_PER_DASH).padStart(11, "0").replace(/0+$/, "");
  return frac ? `${credits / CREDITS_PER_DASH}.${frac}` : String(credits / CREDITS_PER_DASH);
}
const planOf = (quote: ConnectQuote | null) => (quote?.grant.kind === "appConnect" ? quote.grant.plan : null);

/** The funding limit the quote writes to Platform: its keys' budgets together. */
export const quotedLimit = (quote: ConnectQuote) => creditsDash(quote.budgets.reduce((sum, b) => sum + BigInt(b), 0n));

/** Only a CRITICAL key can sign a token transition, and only one bound to a whole contract or a
 * group can reach tokens; a group always counts, since its owner can add contracts with tokens. */
const signsTokens = (b: Pick<ConnectBinding, "level" | "scope">) =>
  b.level === "critical" && (b.scope.kind === "group" || (b.scope.kind === "contract" && b.scope.tokens));

export function criticalText(b: Pick<ConnectBinding, "level" | "scope">): string | null {
  if (b.level !== "critical") return null;
  return signsTokens(b) ? t("dashpay.connect.critical") : t("dashpay.connect.criticalNoTokens");
}

/** Formats a token's base-unit amount with `decimals` fractional places, trimming trailing zeros. */
export function tokenAmountText(amount: string, decimals: number): string {
  const digits = BigInt(amount).toString();
  if (decimals <= 0) return digits;
  const padded = digits.padStart(decimals + 1, "0");
  const whole = padded.slice(0, padded.length - decimals);
  const frac = padded.slice(padded.length - decimals).replace(/0+$/, "");
  return frac ? `${whole}.${frac}` : whole;
}

/** A document type can charge a token cost, even in another contract's token, which any key's
 * document writes pay. Shows only when the contract's document types in scope can charge tokens
 * (or couldn't be verified), and the critical warning already names tokens where the key can sign
 * token transitions. */
export function tokenCostText(b: ConnectBinding): { text: string; charges: string[] } | null {
  if (b.scope.kind === "profile" || signsTokens(b)) return null;
  switch (b.tokenCost.kind) {
    case "none":
      return null;
    case "known": {
      if (b.tokenCost.charges.length === 0) return { text: t("dashpay.connect.tokenCost"), charges: [] };
      return {
        text: t(b.tokenCost.mutable ? "dashpay.connect.tokenCostKnownMutable" : "dashpay.connect.tokenCostKnown"),
        charges: b.tokenCost.charges.map((c) => t("dashpay.connect.tokenCostLine", { amount: tokenAmountText(c.maxAmount, c.decimals), token: c.tokenName })),
      };
    }
    case "unknown":
      return { text: t("dashpay.connect.tokenCost"), charges: [] };
  }
}

/** An app inside a sentence: the name it gives itself, or its ID where that can't be shown (the engine's `label` is empty). */
export const appName = (app: { label: string; appId: string }) => app.label || t("dashpay.connect.app.byId", { id: shortId(app.appId) });

/** The app's name as its own claim. */
export const appClaim = (label: string) => (label ? t("dashpay.connect.app.claim", { label }) : t("dashpay.connect.app.nameless"));

export type ConnectPhase = "loading" | "sheet" | "approving" | "sendFailed" | "sending" | "done" | "denied" | "refused";

export const CONNECT_STEPS = ["keys", "confirm", "send"] as const satisfies readonly ConnectStep[];
export type ConnectStepState = "pending" | "active" | "done";
export type ConnectStepsState = Readonly<Record<ConnectStep, ConnectStepState>>;
export type ConnectProgressEvent = Pick<Extract<AppEvent, { kind: "appConnectProgress" }>, "walletId" | "request" | "step" | "status">;

const pendingSteps = (): ConnectStepsState => ({ keys: "pending", confirm: "pending", send: "pending" });
const sendingSteps = (): ConnectStepsState => ({ keys: "done", confirm: "done", send: "active" });

const activeFlows = new Set<ConnectFlow>();

export function recordConnectProgress(event: ConnectProgressEvent) {
  for (const flow of activeFlows) flow.recordProgress(event);
}

export class ConnectFlow extends Model {
  phase: ConnectPhase = "loading";
  /** The first Platform read is waiting for the Dash network to provide verification data. */
  waitingForNetwork = false;
  /** A temporary first read failed after the network was ready and can be started again by the user. */
  retryableLoad = false;
  steps: ConnectStepsState = pendingSteps();
  sheet: ConnectSheet | null = null;
  identity: string | null = null;
  /** The funding limit as typed, in Dash. */
  limit = "";
  /** Selected access duration preset, or `"custom"` for a calendar date. */
  expiryMode: ExpiryMode = 90;
  /** Custom end date (`YYYY-MM-DD`, local calendar day). */
  customExpiryDate = "";
  quote: ConnectQuote | null = null;
  quoteError: unknown = null;
  quoting = false;
  /** Approve, Deny or Return is being answered. */
  busy = false;
  /** Why the sheet ended; `null` while it did not. */
  error: unknown = null;
  /** The request changed on Platform during an approval: the sheet was read again. */
  planChanged = false;
  /** A retry of the send failed again. */
  retryFailed = false;
  /** The return link did not open. */
  returnFailed = false;
  /** An approval of this request reached the engine and did not finish, here or on an earlier
   * sheet: keys may be on the identity, so the choice is kept as it was approved and Deny claims
   * nothing about them. */
  attempted: ConnectChoice | null = null;
  done: ConnectDone | null = null;
  readonly grants: GrantModel;
  /** The non-primary bindings left out, by index. */
  #off = new Set<number>();
  #initialExpiresAtMs: number | null = null;
  #expiryDirty = false;
  #typing: ReturnType<typeof setTimeout> | undefined;
  #quotes = 0;
  #loads = 0;
  /** Quotes in a row that read other group facts than the sheet shows, since one that matched. */
  #mismatches = 0;
  /** Try again reads the request first: a quote read other group facts again, or that read failed. */
  #refresh = false;
  #closed = false;
  #waitingRetry: ReturnType<typeof setTimeout> | undefined;
  #waitingRetryActive = false;
  #networkReady = false;

  constructor(
    private readonly api: ConnectApi,
    readonly walletId: string,
    readonly linkId: string,
    readonly returnsTo: string | null,
    private readonly onClose: () => void,
  ) {
    super();
    this.grants = new GrantModel(api);
    this.grants.subscribe(() => this.changed());
  }

  get closed() {
    return this.#closed;
  }

  /** Updates readiness without disturbing an approval, completed request, or an open form. */
  setNetworkReady(networkReady: boolean) {
    const changed = this.#networkReady !== networkReady;
    this.#networkReady = networkReady;
    if (!changed) return;
    if (networkReady && this.#waitingRetryActive && this.phase === "loading" && this.sheet === null && !this.#closed) {
      void this.load();
    } else if (!networkReady && this.phase === "loading" && this.sheet === null && !this.#closed) {
      this.waitingForNetwork = true;
      this.changed();
    }
  }

  /** Stops work owned by an unmounted sheet while leaving the request on the inbox. */
  stop() {
    if (this.#closed) return;
    activeFlows.delete(this);
    this.#stop();
  }

  /** Reads the sheet; a sheet read again keeps what the user picked where it still applies. */
  async load(networkReady = this.#networkReady): Promise<void> {
    this.#networkReady = networkReady;
    const startedNetworkReady = this.#networkReady;
    const n = ++this.#loads;
    clearTimeout(this.#waitingRetry);
    this.#waitingRetry = undefined;
    this.#waitingRetryActive = false;
    const again = this.sheet !== null;
    this.phase = "loading";
    this.waitingForNetwork = !again && !this.#networkReady;
    this.retryableLoad = false;
    this.error = null;
    this.quote = null;
    this.changed();
    try {
      const sheet = await this.api.appConnectSheet(this.walletId, this.linkId);
      if (n !== this.#loads || this.#closed) return;
      this.sheet = sheet;
      if (!sheet.identities.some((i) => i.identity === this.identity)) this.identity = sheet.identities[0]?.identity ?? null;
      // The DashPay profile key is the user's to add: it can change the addresses people pay them at.
      this.#off = new Set(sheet.bindings.filter((b) => !b.primary && (again ? this.#off.has(b.index) : b.scope.kind === "profile")).map((b) => b.index));
      if (!again || !this.limitValid()) this.limit = limitText(sheet.terms.fundingLimit);
      if (!again || !this.expiryValid()) this.#syncExpiryFrom(sheet, sheet.terms.expiresAtMs);
      const earlier = this.attempted ?? sheet.earlierApproval;
      if (earlier) {
        this.attempted = earlier;
        this.identity = earlier.identity;
        this.#off = new Set(sheet.bindings.filter((b) => !b.primary && !earlier.selection.includes(b.index)).map((b) => b.index));
        this.limit = limitText(earlier.terms.fundingLimit);
        this.#syncExpiryFrom(sheet, earlier.terms.expiresAtMs);
      }
      this.#refresh = false;
      this.phase = "sheet";
      this.changed();
      void this.requote();
    } catch (e) {
      if (n !== this.#loads || this.#closed) return;
      if (!temporary(e)) return this.#fail(e);
      if (!again) {
        if (startedNetworkReady) {
          this.retryableLoad = true;
          return this.#fail(e);
        }
        this.waitingForNetwork = true;
        this.#waitingRetryActive = true;
        this.phase = "loading";
        this.changed();
        if (this.#networkReady) void this.load();
        else {
          this.#waitingRetry = setTimeout(() => {
            this.#waitingRetry = undefined;
            if (this.waitingForNetwork && !this.#closed) void this.load();
          }, 10_000);
        }
        return;
      }
      clearTimeout(this.#typing);
      this.#quotes++;
      this.quoting = false;
      this.#refresh = true;
      this.quoteError = e;
      this.phase = "sheet";
      this.changed();
    }
  }

  /** Retries a temporary first read after the network became ready. */
  retryLoad() {
    if (this.phase !== "refused" || !this.retryableLoad || this.busy) return;
    void this.load(true);
  }

  /** The choice may still change: the sheet is open, no approval of it is outstanding, and it needs
   * no read of the request first (Try again's). */
  get editable(): boolean {
    return this.phase === "sheet" && !this.busy && this.attempted === null && !this.#refresh;
  }

  /** The limit as typed is within the sheet's maximum. */
  limitValid(): boolean {
    return this.sheet !== null && validLimit(this.limit, this.sheet.maxFundingLimit);
  }

  /** The selected expiry timestamp (UNIX ms), or `null` while invalid. */
  expiresAtMs(): number | null {
    if (this.attempted) return this.attempted.terms.expiresAtMs;
    const { sheet } = this;
    if (!sheet) return null;
    if (!this.#expiryDirty && this.#initialExpiresAtMs !== null) {
      if (this.#initialExpiresAtMs > sheet.blockTimeMs + HOUR_MS && this.#initialExpiresAtMs <= sheet.maxExpiresAtMs) {
        return this.#initialExpiresAtMs;
      }
    }
    if (this.expiryMode !== "custom") {
      const ms = sheet.blockTimeMs + this.expiryMode * DAY_MS;
      return ms > sheet.blockTimeMs + HOUR_MS && ms <= sheet.maxExpiresAtMs ? ms : null;
    }
    const parsed = parseCustomExpiryDate(this.customExpiryDate, sheet.blockTimeMs, sheet.maxExpiresAtMs);
    return parsed.ok ? parsed.expiresAtMs : null;
  }

  /** Whether the selected expiry is valid for the current sheet. */
  expiryValid(): boolean {
    return this.expiresAtMs() !== null;
  }

  /** Inline problem for an invalid custom expiry date, or `null` when valid. */
  expiryProblem(locale?: string): string | null {
    if (this.attempted || !this.sheet || this.expiryMode !== "custom") return null;
    if (!this.#expiryDirty && this.#initialExpiresAtMs !== null) return null;
    const parsed = parseCustomExpiryDate(this.customExpiryDate, this.sheet.blockTimeMs, this.sheet.maxExpiresAtMs);
    return parsed.ok ? null : expiryProblemText(parsed.reason, this.sheet.maxExpiresAtMs, locale);
  }

  selected(b: ConnectBinding): boolean {
    return b.primary || !this.#off.has(b.index);
  }

  /** Ticks or unticks a binding; the primary one stays. */
  toggle(b: ConnectBinding) {
    if (b.primary || !this.editable) return;
    if (this.#off.has(b.index)) this.#off.delete(b.index);
    else this.#off.add(b.index);
    void this.requote();
  }

  setIdentity(identity: string) {
    if (!this.editable) return;
    this.identity = identity;
    void this.requote();
  }

  setLimit(text: string) {
    if (!this.editable) return;
    this.limit = text;
    clearTimeout(this.#typing);
    this.#quotes++;
    this.quote = null;
    this.quoteError = null;
    this.quoting = this.limitValid() && this.expiryValid();
    this.#typing = setTimeout(() => void this.requote(), LIMIT_QUOTE_DELAY_MS);
    this.changed();
  }

  setExpiryPreset(days: ExpiryPresetDays) {
    if (!this.editable || !this.sheet) return;
    clearTimeout(this.#typing);
    this.expiryMode = days;
    this.#expiryDirty = true;
    this.customExpiryDate = formatDateInput(this.sheet.blockTimeMs + days * DAY_MS);
    void this.requote();
  }

  selectCustomExpiry() {
    if (!this.editable || !this.sheet) return;
    clearTimeout(this.#typing);
    const current = this.expiresAtMs() ?? this.sheet.terms.expiresAtMs;
    this.expiryMode = "custom";
    this.customExpiryDate = formatDateInput(current);
    this.#expiryDirty = true;
    void this.requote();
  }

  setCustomExpiryDate(date: string) {
    if (!this.editable) return;
    clearTimeout(this.#typing);
    this.expiryMode = "custom";
    this.customExpiryDate = date;
    this.#expiryDirty = true;
    if (this.expiryValid()) {
      void this.requote();
    } else {
      this.#quotes++;
      this.quote = null;
      this.quoteError = null;
      this.quoting = false;
      this.changed();
    }
  }

  #syncExpiryFrom(sheet: ConnectSheet, targetMs: number) {
    this.#initialExpiresAtMs = targetMs;
    this.#expiryDirty = false;
    this.expiryMode = matchExpiryPreset(targetMs, sheet.blockTimeMs) ?? "custom";
    this.customExpiryDate = formatDateInput(targetMs);
  }

  /** What Approve approves: `null` until an identity is picked and the limit and expiry are valid;
   * after an approval that did not finish, that approval's choice. */
  choice(): ConnectChoice | null {
    if (this.attempted) return this.attempted;
    const { sheet, identity } = this;
    const expiresAtMs = this.expiresAtMs();
    if (!sheet || identity === null || !this.limitValid() || expiresAtMs === null) return null;
    return {
      identity,
      selection: sheet.bindings.filter((b) => this.selected(b)).map((b) => b.index),
      terms: { fundingLimit: String(limitCredits(this.limit)), expiresAtMs },
    };
  }

  /** Quotes the current choice; only the latest quote's answer counts. A quote that read other group
   * facts than the sheet shows reads the request again, once: if the next one disagrees too, the quote
   * fails and the user's retry reads it again. */
  async requote(): Promise<void> {
    const n = ++this.#quotes;
    const choice = this.choice();
    this.quote = null;
    this.quoteError = null;
    this.quoting = choice !== null;
    this.changed();
    if (!choice) return;
    try {
      const quote = await this.api.appConnectQuote(this.walletId, this.linkId, choice);
      if (n !== this.#quotes || this.#closed) return;
      if (quote.groups !== this.sheet?.groups) {
        if (this.#mismatches++ === 0) return this.#reread();
        this.#refresh = true;
        this.quoteError = new Error("group facts changed");
        return;
      }
      this.#mismatches = 0;
      this.#refresh = false;
      this.quote = quote;
    } catch (e) {
      if (n !== this.#quotes || this.#closed) return;
      if (hasCode(e, "connect.plan_changed")) return this.#reread();
      if (ends(e)) return this.#fail(e);
      this.quoteError = e;
    } finally {
      if (n === this.#quotes) {
        this.quoting = false;
        this.changed();
      }
    }
  }

  /** The quote's Try again: after a quote whose group facts disagreed again, or a failed read of
   * the request, it reads the request first. */
  retryQuote() {
    if (this.#refresh) this.#reread();
    else void this.requote();
  }

  /** Approve: a fresh quote, its grant under the passphrase, then the approval. A fresh quote that
   * read anything other than what the sheet showed (its plan, or the group facts the sheet lists)
   * reads the request again instead. */
  async approve(): Promise<void> {
    // What the press that starts this named, taken before anything else is awaited.
    const named = this.grants.pressed();
    const choice = this.choice();
    const shown = this.quote;
    if (this.phase !== "sheet" || this.busy || !choice) return;
    this.busy = true;
    this.planChanged = false;
    this.changed();
    let approving = false;
    try {
      const quote = await this.api.appConnectQuote(this.walletId, this.linkId, choice);
      if (this.#closed) return;
      if (!shown || planOf(quote) !== planOf(shown) || quote.groups !== this.sheet?.groups || BigInt(quote.fee) > BigInt(shown.fee)) {
        this.busy = false;
        return this.#reread();
      }
      const got = await this.grants.withGrant(quote.grant, this.walletId, (g) => {
        this.steps = pendingSteps();
        this.phase = "approving";
        activeFlows.add(this);
        this.changed();
        approving = true;
        return this.api.appConnectApprove(this.walletId, this.linkId, choice, g.id);
      }, undefined, undefined, named);
      if (this.#closed) return;
      if (got) {
        this.done = got.value;
        this.phase = "done";
      }
    } catch (e) {
      if (this.#closed) return;
      if (hasCode(e, "connect.send_failed")) this.phase = "sendFailed";
      else if (hasCode(e, "connect.plan_changed")) {
        this.busy = false;
        return this.#reread();
      } else if (ends(e)) this.#fail(e);
      else {
        if (approving) this.attempted = choice;
        this.phase = "sheet";
        this.quoteError = e;
        if (hasCode(e, "connect.credits")) this.quote = null;
      }
    } finally {
      activeFlows.delete(this);
      this.busy = false;
      this.changed();
    }
  }

  recordProgress(event: ConnectProgressEvent) {
    if ((this.phase !== "approving" && this.phase !== "sending") || this.#closed) return;
    if (event.walletId !== this.walletId || event.request !== this.sheet?.request) return;
    const target = CONNECT_STEPS.indexOf(event.step);
    if (target < 0) return;
    const next: Record<ConnectStep, ConnectStepState> = { ...this.steps };
    let changed = false;
    for (let i = 0; i < target; i++) {
      const earlier = CONNECT_STEPS[i]!;
      if (next[earlier] !== "done") {
        next[earlier] = "done";
        changed = true;
      }
    }
    if (event.status === "done") {
      if (next[event.step] !== "done") {
        next[event.step] = "done";
        changed = true;
      }
    } else if (next[event.step] === "pending") {
      next[event.step] = "active";
      changed = true;
    }
    if (!changed) return;
    this.steps = next;
    this.changed();
  }

  async retrySend(): Promise<void> {
    if (this.phase !== "sendFailed") return;
    this.steps = sendingSteps();
    this.phase = "sending";
    this.retryFailed = false;
    activeFlows.add(this);
    this.changed();
    try {
      const done = await this.api.appConnectRetrySend(this.walletId, this.linkId);
      if (this.#closed) return;
      this.done = done;
      this.phase = "done";
    } catch (e) {
      if (this.#closed) return;
      if (hasCode(e, "connect.send_failed")) {
        this.phase = "sendFailed";
        this.retryFailed = true;
      } else this.#fail(e);
    } finally {
      activeFlows.delete(this);
      this.changed();
    }
  }

  async deny(): Promise<void> {
    if (this.busy || (this.phase !== "sheet" && this.phase !== "loading")) return;
    this.busy = true;
    this.#stop();
    this.grants.cancel();
    this.changed();
    try {
      await this.api.appConnectDeny(this.linkId);
      if (this.returnsTo === null && this.attempted === null) return this.close();
      this.phase = "denied";
    } catch (e) {
      this.#fail(e);
    } finally {
      this.busy = false;
      this.changed();
    }
  }

  /** Back to the app: dw-app opens its return link with the answer; the sheet then closes. */
  async returnToApp(): Promise<void> {
    if (this.busy || this.returnsTo === null) return;
    this.busy = true;
    this.returnFailed = false;
    this.changed();
    try {
      await this.api.appConnectReturn(this.linkId);
      this.close();
    } catch {
      this.returnFailed = true;
    } finally {
      this.busy = false;
      this.changed();
    }
  }

  /** Whether the sheet may close: not while an approval or a send runs. */
  get closable(): boolean {
    return this.phase !== "approving" && this.phase !== "sending";
  }

  /** Closes the sheet and forgets the request. */
  close() {
    if (this.#closed || !this.closable) return;
    this.#closed = true;
    activeFlows.delete(this);
    this.#stop();
    this.grants.cancel();
    void this.api.appConnectDismiss(this.linkId).catch(() => null);
    this.onClose();
  }

  /** No quote or read still outstanding answers. */
  #stop() {
    clearTimeout(this.#typing);
    clearTimeout(this.#waitingRetry);
    this.#waitingRetry = undefined;
    this.#waitingRetryActive = false;
    this.#quotes++;
    this.#loads++;
    this.quoting = false;
  }

  #reread() {
    this.planChanged = true;
    void this.load();
  }

  #fail(e: unknown) {
    if (this.#closed) return;
    this.#quotes++;
    this.quoting = false;
    this.phase = "refused";
    this.error = e;
    this.changed();
  }
}
