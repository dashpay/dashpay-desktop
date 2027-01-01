// The top-up flow (DASHPAY §4 `CreditsViewModel`'s top-up half, F8; DP1-10 T1–T8): the amount,
// the quote's confirm step, the call and its outcome, plus the pending top-ups' Finish and
// "Credits arrived" (D15). One per wallet, kept while the app runs, so the sheet can close while
// the call runs and reopen to its result (D14). Every grant goes through U-05's GrantModel.

import { type FundingDisplay, fundingMask, fundingSetAside, errorMessage, heldFundingText } from "../api/errorText";
import type { Backend } from "../api/backend";
import { hasCode, isAppError } from "../api/backend";
import { stoppedText } from "../api/stoppedText";
import { RESCAN_TEXT } from "../app/rescan";
import type { AuthGrant, CostTable, GrantRequest, PendingTopUp, PlatformActivity, PlatformAddressBalance, ShieldedSpendQuote, TopUpFromPlatformOutcome, TopUpFromPlatformQuote, TopUpOutcome, UnshieldToPlatformOutcome, WithdrawAmount } from "../api/generated/types";
import { CREDITS_PER_DUFF, creditsToDuffs, SHIELDED_CODES } from "../api/pending";
import { failureText, Model } from "../onboarding/model";
import { GrantModel, namedElsewhere, PAYMENT_PROMPT } from "../tools/grant";
import type { StepSummary } from "../components/stepSummary";
import { messageTable, t } from "../i18n";
import { platformAmount as formatPlatformAmount } from "./profile";
import { COPY, withTable } from "./status";
import { platformHoldText } from "../api/platformHold";
import { quotedAmount } from "../platform/quotedAmount";
import { outsideShieldedSpend, shieldedSettled } from "../shielded/flow";
import { isRescanFirst, RESCAN_HOLD_TEXT } from "../app/rescanHold";

export type TopUpApi = Pick<
  Backend,
  | "creditsTopUp"
  | "creditsTopUpFromPlatform"
  | "creditsResumeTopUp"
  | "creditsResolveTopUp"
  | "unshieldToPlatformQuote"
  | "unshieldToPlatform"
  | "platformAddressesSync"
  | "platformActivity"
  | "incomingTransfers"
  | "authorize"
  | "revokeGrant"
  | "lockStatus"
  | "paymentAuthentication"
  | "unlock"
  | "unlockMixingOnly"
>;

/** D5: the presets (duffs) and the custom amount's floor. */
export const PRESETS = [5_000_000, 10_000_000] as const;
const MIN_TOP_UP = 1_000_000;

/** The custom amount's floor: 0.01 Dash, or the engine's if higher (D5). */
export const minTopUp = (costs: Pick<CostTable, "topUpMinDuffs"> | undefined) => Math.max(MIN_TOP_UP, costs?.topUpMinDuffs ?? 0);

export function identityShortfall(error: unknown): bigint | null {
  if ((!hasCode(error, "platform.insufficient_credits") && !hasCode(error, "connect.credits") && !hasCode(error, "sign.credits")) || error.data?.kind !== "credits") return null;
  const { needed, available } = error.data;
  const shortfall = BigInt(needed) - BigInt(available);
  return shortfall > 0n ? shortfall : null;
}

export function topUpDuffs(shortfall: bigint, costs: Pick<CostTable, "creditsPerDuff" | "topUpFee" | "topUpMinDuffs">): number {
  const perDuff = BigInt(costs.creditsPerDuff);
  const duffs = (shortfall + BigInt(costs.topUpFee) + perDuff - 1n) / perDuff;
  return Math.max(minTopUp(costs), Number(duffs));
}

/** Credits to unshield to Platform for a Shielded top-up of `duffs`: the amount and what the engine
 * keeps beside it for the Platform top-up's fee. */
export const unshieldCreditsFor = (duffs: number, costs: Pick<CostTable, "platformTopUpReserve">): string => String(BigInt(duffs) * CREDITS_PER_DUFF + BigInt(costs.platformTopUpReserve));

/** What a top-up of `duffs` adds, as the quote estimates it: the lock in credits less the table's
 * fee, never below 0 (m4 §2.8). */
export const topUpCredits = (duffs: number, costs: Pick<CostTable, "creditsPerDuff" | "topUpFee">): bigint => {
  const credits = BigInt(duffs) * BigInt(costs.creditsPerDuff) - BigInt(costs.topUpFee);
  return credits > 0n ? credits : 0n;
};

/** D15: Finish's grant: the apply signs with the lock's funding key, which a funding budget
 * unlocks; nothing is spent (m4 §2.8). */
export const FINISH_GRANT: GrantRequest = { maxDuffs: 1, maxCredits: "0" };

const top = <K extends string>(prefix: string, keys: readonly K[]) => messageTable(`dashpay.topUp.${prefix}`, keys);

export const TOPUP_COPY = withTable(messageTable("dashpay.topUp", ["title", "done", "close"]), {
  amount: withTable(top("amount", ["field", "invalid", "first", "next", "cancel"]), {
    get other() {
      return t("dashpay.topUp.amount.custom");
    },
    fieldUnit: (unit: string) => t("dashpay.topUp.amount.fieldUnit", { unit }),
    below: (min: string) => t("dashpay.topUp.amount.below", { min }),
    /** The chosen source holds less than the amount; `null` in discreet mode. */
    over: (available: string | null) => (available === null ? t("dashpay.topUp.amount.overHidden") : t("dashpay.topUp.amount.over", { available })),
  }),
  confirm: withTable(top("confirm", ["from", "amount", "fee", "total", "quoting", "back", "pay"]), {
    /** What the credits buy follows it, in its own span. */
    adds: (amount: string) => t("dashpay.topUp.confirm.adds", { amount }),
  }),
  running: top("running", ["title", "text"]),
  get repair() {
    return COPY.repair.action;
  },
});

export type TopUpStep = "amount" | "confirm" | "running" | "done" | "refused";

/** Which amount T1 has chosen; `max` only when paying from Platform. */
export type AmountChoice = { kind: "preset"; duffs: number } | { kind: "other"; text: string } | { kind: "max" };

/** Where the top-up is paid from (C-routes D-C3): the Dash wallet, or the Platform addresses. */
export type TopUpSource = "core" | "platform" | "shielded";

/** Phase of a two-step Shielded top-up: `unshield` sends credits to Platform, then
 * `platformTopUp` runs the existing top-up from Platform. `null` for a non-shielded source. */
export type ShieldedPhase = "unshield" | "platformTopUp";

/** A move from Shielded that a top-up made as its first step, the second still to come (#2701). */
export interface OpenMove {
  /** Its Activity row's id. */
  id: string;
  state: "pending" | "done";
  /** What the identity is to gain. */
  duffs: number;
  /** What the move takes to Platform: `duffs` and the fee's reserve. */
  credits: string;
  /** A smaller top-up of the identity from Platform came after it: it waits for Shielded to be chosen. */
  followed: boolean;
}

type MoveRow = Pick<PlatformActivity, "id" | "kind" | "state" | "credits" | "to" | "at" | "mayLand" | "topUp">;

/** `identity`'s open move, as `activity` (newest first) has it, with no top-up of that identity from Platform
 * after it that gave as much: one still pending, else the newest that arrived. The engine keeps the row, so a
 * restart between the two steps finds it. */
export function openMove(activity: readonly MoveRow[], identity: string): OpenMove | null {
  const topUps = activity.filter((a) => a.kind === "toIdentity" && a.to === identity && (a.state === "done" || a.state === "pending" || a.mayLand));
  const moves = activity.flatMap((a): OpenMove[] => {
    const { state, topUp } = a;
    if (a.kind !== "fromShielded" || topUp?.identity !== identity || (state !== "pending" && state !== "done")) return [];
    const later = topUps.filter((t) => t.at >= a.at);
    if (later.some((t) => BigInt(t.credits) >= BigInt(topUp.credits))) return [];
    return [{ id: a.id, state, duffs: creditsToDuffs(topUp.credits), credits: a.credits, followed: later.length > 0 }];
  });
  return moves.find((m) => m.state === "pending") ?? moves[0] ?? null;
}

/** Whether the second step can still take what `open` brought: it is on its way, or Platform holds as much. */
const moveHeld = (open: OpenMove, platform: Pick<PlatformAddressBalance, "credits"> | null | undefined): boolean =>
  open.state === "pending" || (!!platform && BigInt(platform.credits) >= BigInt(open.credits));

/** What a top-up from Platform asks for: `duffs` in credits, or everything (`null`). */
export const platformAmount = (duffs: number | null): WithdrawAmount => (duffs === null ? { kind: "all" } : { kind: "credits", credits: String(BigInt(duffs) * CREDITS_PER_DUFF) });

/** The outcome screens (T4–T7), and the result line of a pending row's Finish. */
export function outcomeText(o: TopUpOutcome, balance: (credits: string) => string, amount: (duffs: number) => string = (duffs) => String(duffs)): { title: string; text: string } {
  switch (o.state.kind) {
    case "applied":
    case "alreadyApplied": {
      const added = o.state.kind === "applied" && o.state.creditsAdded !== null ? formatPlatformAmount(o.state.creditsAdded, amount) : null;
      const now = o.state.balance === null ? null : balance(o.state.balance);
      const text =
        added === null
          ? now === null
            ? ""
            : t("dashpay.topUp.outcome.balance", { balance: now })
          : now === null
            ? t("dashpay.topUp.outcome.plus", { amount: added })
            : t("dashpay.topUp.outcome.plusBalance", { amount: added, balance: now });
      return { title: t("dashpay.topUp.outcome.added"), text };
    }
    case "proofWaiting":
      return { title: t("dashpay.topUp.outcome.sent.title"), text: t("dashpay.topUp.outcome.sent.text") };
    case "notApplied":
      return { title: t("dashpay.topUp.outcome.notApplied.title"), text: t("dashpay.topUp.outcome.notApplied.text") };
    case "consumptionUnknown":
      return { title: t("dashpay.topUp.outcome.unknown.title"), text: t("dashpay.topUp.outcome.unknown.text") };
  }
}

/** D17: a top-up's refusal, by code. */
export function topUpErrorText(e: unknown, amount: (duffs: number) => string, discreet = false, display?: FundingDisplay): string {
  const held = platformHoldText(e);
  if (held) return held;
  if (isRescanFirst(e)) return RESCAN_HOLD_TEXT.text;
  if (!isAppError(e)) return failureText(e);
  switch (e.code) {
    case "credits.funding_insufficient": {
      if (e.data?.kind !== "duffs" || e.data.needed === null) return t("dashpay.topUp.error.short");
      const needed = amount(e.data.needed);
      const base = discreet ? t("dashpay.topUp.error.needed", { needed }) : t("dashpay.topUp.error.neededAvailable", { needed, available: amount(e.data.available) });
      const held = heldFundingText(e, amount, fundingMask(discreet, display));
      return held === null ? base : `${base} ${held}`;
    }
    case "credits.below_minimum":
      return e.data?.kind === "limit" ? t("dashpay.topUp.error.belowMin", { min: amount(e.data.duffs) }) : t("dashpay.topUp.error.below");
    case "credits.top_up_pending":
      return t("dashpay.credits.pendingFirst");
    case "credits.coins_locked":
      return fundingSetAside(display?.chain);
    case "platform.broadcast_unknown":
      return t("dashpay.topUp.error.maybeSent");
    case "platform.will_be_sent":
      return t("dashpay.topUp.error.willBeSent");
    case "platform.context_unavailable":
      return t("dashpay.topUp.error.context");
    case "rescan_interrupted":
      return RESCAN_TEXT.interrupted;
    case "platform.trust_mismatch":
      return t("dashpay.topUp.error.trust");
    case "platform.unavailable":
    case "platform.timeout":
      return t("dashpay.topUp.error.unavailable");
    case "platform.signer_unavailable":
      return t("dashpay.topUp.error.signer");
    case "platform.grant_exceeded":
      return t("dashpay.topUp.error.grantExceeded");
    case "credits.coins_changed":
      return t("transfer.maxChanged");
    case "invalid_argument": {
      // The advice, where there is some: a payment takes at most 50 coins.
      return errorMessage(e, t("dashpay.topUp.error.stoppedWith", { code: e.code }));
    }
    default:
      return stoppedText("dashpay.topUp.error.stoppedWith", e.code);
  }
}

/** T8: Back is offered when another amount may pass (D17). */
export const amountCanChange = (e: unknown) =>
  hasCode(e, "credits.funding_insufficient") || hasCode(e, "credits.below_minimum") || hasCode(e, "platform.grant_exceeded") || hasCode(e, "credits.quote_changed") || hasCode(e, "credits.coins_changed");

/** T8: the refusal routes to Tools ▸ Repair (D16). */
export const routesToRepair = (e: unknown) => hasCode(e, "platform.broadcast_unknown") || isRescanFirst(e);

export const platformOp = (g: GrantRequest) => ({ kind: "platformOp" as const, maxDuffs: g.maxDuffs, maxCredits: g.maxCredits });

/** What a pending row's call came to: its result or refusal, shown under the row. */
export type RowResult = { txid: string; outcome: TopUpOutcome | null; error: unknown };

const settledListeners = new Set<() => void>();

/** D22: called whenever a top-up or a row's call ends, whatever screen is shown (events.ts
 * re-reads `["dashpay"]` from it). Returns the unsubscribe. */
export function onTopUpSettled(f: () => void): () => void {
  settledListeners.add(f);
  return () => settledListeners.delete(f);
}

export class TopUpFlow extends Model {
  /** The sheet is shown. */
  open = false;
  step: TopUpStep = "amount";
  /** The identity the flow tops up. */
  identity: string | null = null;
  choice: AmountChoice = { kind: "preset", duffs: PRESETS[0] };
  /** The choice before "Other amount": a phone's Back from the custom step returns to it, after Confirm too. */
  beforeOther: Exclude<AmountChoice, { kind: "other" }> = { kind: "preset", duffs: PRESETS[0] };
  /** "Pay with": the Dash wallet every time the sheet opens, never kept (C3-8). */
  source: TopUpSource = "core";
  /** The amount the confirm step quotes; `null` with `source` Platform is Max. */
  duffs: number | null = null;
  outcome: TopUpOutcome | null = null;
  /** A top-up from Platform's result. */
  platformOutcome: TopUpFromPlatformOutcome | null = null;
  error: unknown = null;
  /** `top_up` runs (D14); the grant is asked for under it too. */
  running = false;
  /** A pending row's call runs: its txid. */
  rowRunning: string | null = null;
  rowResult: RowResult | null = null;
  /** Locks a call this session answered `consumptionUnknown`: "Credits arrived" is offered for
   * them before the library marks them final (D15, m4 §2.8 `resolve_top_up`). */
  readonly answeredUnknown = new Set<string>();
  readonly grants: GrantModel;

  /** Two-step Shielded top-up: which phase the flow is in. */
  shieldedPhase: ShieldedPhase | null = null;
  /** The unshield-to-platform outcome between phases, for resumability. */
  unshieldOutcome: UnshieldToPlatformOutcome | null = null;
  /** The first step's Activity row, made in this run or found by `resume`. */
  move: string | null = null;
  /** Whether that move arrived: the call said so, or its row since does. */
  moveState: OpenMove["state"] | null = null;
  /** The attempt whose move out of Shielded waits for `#toContinue`: nothing has been asked for or sent yet. */
  #check: symbol | null = null;
  /** The user chose something at the amount step, or went Back to it: it stays until the sheet opens anew. */
  #choosing = false;
  /** The arrived move the user went Back from: Shielded, once chosen, moves anew. */
  #passed: string | null = null;
  /** The last top-up from Platform made here, for `openMove` until Activity lists it. */
  #made: MoveRow | null = null;

  constructor(
    private readonly api: TopUpApi,
    readonly walletId: string,
  ) {
    super();
    this.grants = new GrantModel(api);
    this.grants.prompt = PAYMENT_PROMPT;
    this.grants.subscribe(() => this.changed());
  }

  /** Confirm was pressed and an earlier move is looked for first. */
  get checking(): boolean {
    return this.#check !== null;
  }

  /** A result for `identity` that came while the sheet was hidden, not yet seen (D14): its page offers it.
   *  The flow is per wallet, so another main identity's page does not (D31): its Show would discard it. */
  unseenFor(identity: string): boolean {
    if (!this.open && !this.running && this.identity === identity) {
      if (this.step === "done" || this.step === "refused") return true;
      if (this.shieldedPhase === "platformTopUp") return true;
    }
    return false;
  }

  /** Opens the sheet for `identity`: at T1, or where a running, unseen, or between-phases call is (D14). */
  begin(identity: string) {
    this.open = true;
    if (this.running || (this.identity === identity && (this.step === "done" || this.step === "refused" || this.shieldedPhase === "platformTopUp"))) {
      this.changed();
      return;
    }
    this.identity = identity;
    this.step = "amount";
    this.choice = { kind: "preset", duffs: PRESETS[0] };
    this.beforeOther = { kind: "preset", duffs: PRESETS[0] };
    this.source = "core";
    this.duffs = null;
    this.outcome = null;
    this.platformOutcome = null;
    this.error = null;
    this.shieldedPhase = null;
    this.unshieldOutcome = null;
    this.move = null;
    this.moveState = null;
    this.#choosing = false;
    this.changed();
  }

  /** The identity's open move, from `activity` and what this run has done since. */
  openMove(activity: readonly PlatformActivity[] | null | undefined): OpenMove | null {
    if (!activity || this.identity === null) return null;
    const made = this.#made;
    return openMove(made && !activity.some((a) => a.id === made.id) ? [made, ...activity] : activity, this.identity);
  }

  /** The move to go on with rather than make another: one on its way, or one that arrived, was not passed and
   * is still held on Platform. All is read afresh; unread, this throws and nothing moves. */
  async #toContinue(): Promise<OpenMove | null> {
    const open = this.openMove(await this.api.platformActivity(this.walletId));
    if (open === null || open.state === "pending") return open;
    if (open.id === this.#passed) return null;
    // The balance may be from before it arrived: until it shows the move, the move is listed as arriving. Listed
    // first, so a pass that ends between the two reads is in the balance.
    const arriving = (await this.api.incomingTransfers(this.walletId)).some((t) => t.id === open.id);
    return moveHeld(open, await this.api.platformAddressesSync(this.walletId)) || arriving ? open : null;
  }

  /** At the amount step, before anything is chosen there, goes on with the open move an earlier try or an
   * earlier run of the app made. */
  resume(activity: readonly PlatformActivity[] | null | undefined, platform: PlatformAddressBalance | null | undefined) {
    if (!this.open || this.running || this.step !== "amount" || this.#choosing) return;
    const open = this.openMove(activity);
    if (open === null || open.followed || open.id === this.#passed || !moveHeld(open, platform)) return;
    this.#continueMove(open);
    this.changed();
  }

  #continueMove(open: OpenMove) {
    this.source = "shielded";
    this.duffs = open.duffs;
    const preset = PRESETS.find((p) => p === open.duffs);
    if (preset) this.choice = { kind: "preset", duffs: preset };
    this.shieldedPhase = "platformTopUp";
    this.unshieldOutcome = null;
    this.move = open.id;
    this.moveState = open.state;
    this.step = "confirm";
    this.error = null;
  }

  /** The first step's move as Activity now has it. Failed, it can never land: nothing left Shielded. */
  moveRead(state: PlatformActivity["state"]) {
    if (this.running || this.shieldedPhase !== "platformTopUp" || this.moveState !== "pending" || state === "pending") return;
    if (state === "done") {
      this.moveState = "done";
      this.changed();
      return;
    }
    this.shieldedPhase = "unshield";
    this.move = null;
    this.moveState = null;
    this.error = { code: SHIELDED_CODES.spendRefused, message: "" };
    this.step = "refused";
    this.changed();
  }

  choose(choice: AmountChoice) {
    if (choice.kind === "other" && this.choice.kind !== "other") this.beforeOther = this.choice;
    this.choice = choice;
    this.#choosing = true;
    this.changed();
  }

  /** "Pay with". Max is Platform's alone: leaving Platform or Shielded goes back to the first preset. */
  chooseSource(source: TopUpSource) {
    if (this.running) return;
    this.source = source;
    this.#choosing = true;
    if (source !== "platform" && this.choice.kind === "max") this.choice = { kind: "preset", duffs: PRESETS[0] };
    if (source !== "platform" && this.beforeOther.kind === "max") this.beforeOther = { kind: "preset", duffs: PRESETS[0] };
    this.shieldedPhase = null;
    this.unshieldOutcome = null;
    this.changed();
  }

  /** T1 → T2 for an amount the screen has checked against the floor; `null`: Max from Platform. */
  next(duffs: number | null) {
    this.duffs = duffs;
    this.step = "confirm";
    this.error = null;
    this.changed();
  }

  back() {
    if (this.running) return;
    // Step 1 already moved the amount to Platform: another try pays from there, never from Shielded again.
    if (this.shieldedPhase === "platformTopUp") {
      this.source = "platform";
      if (this.moveState === "done") this.#passed = this.move;
    }
    this.step = "amount";
    this.#choosing = true;
    this.error = null;
    this.shieldedPhase = null;
    this.unshieldOutcome = null;
    this.move = null;
    this.moveState = null;
    this.grants.cancel();
    this.changed();
  }

  /** Hides the sheet; a running call goes on and its result waits (D14). A shielded top-up
   * between phases keeps its state so reopening picks up at step 2, a refused step 2 at its review. */
  close() {
    this.open = false;
    if (this.checking) {
      this.#check = null;
      this.running = false;
    }
    if (!this.running) {
      if (this.shieldedPhase !== "platformTopUp") this.#dropResult();
      else if (this.step === "refused") {
        this.step = "confirm";
        this.error = null;
      }
      this.grants.cancel();
    }
    this.changed();
  }

  /** Drops an unseen result that a later call or Repair has overtaken (D14). */
  forget() {
    if (this.open || this.running) return;
    this.#dropResult();
    this.changed();
  }

  #dropResult() {
    if (this.step === "done" || this.step === "refused") {
      this.step = "amount";
      this.shieldedPhase = null;
      this.unshieldOutcome = null;
    }
  }

  #settled(outcome: TopUpOutcome | null) {
    if (outcome?.state.kind === "consumptionUnknown") this.answeredUnknown.add(outcome.txid);
    for (const f of settledListeners) queueMicrotask(f);
  }

  /** Confirm & pay: the quote's grant, then `top_up` (one call at a time, D14). */
  async pay(grant: GrantRequest): Promise<void> {
    // What the press that starts this named, taken before anything else is awaited.
    const named = this.grants.pressed();
    const { identity, duffs } = this;
    if (this.running || this.rowRunning !== null || identity === null || duffs === null || this.source !== "core") return;
    let ran = false;
    this.running = true;
    this.error = null;
    this.platformOutcome = null;
    this.changed();
    try {
      const got = await this.grants.withGrant(platformOp(grant), this.walletId, (g: AuthGrant) => {
        ran = true;
        this.step = "running";
        this.changed();
        return this.api.creditsTopUp(this.walletId, identity, duffs, g.id);
      }, undefined, undefined, named);
      if (got) {
        this.outcome = got.value;
        this.step = "done";
      } else this.step = "confirm";
    } catch (e) {
      this.error = e;
      this.step = "refused";
    } finally {
      this.running = false;
      // A cancelled passphrase ran nothing: nothing to read again.
      if (ran) this.#settled(this.step === "done" ? this.outcome : null);
      this.changed();
    }
  }

  /** Confirm & pay from Shielded: step 1 unshields the quoted credits to Platform, step 2 tops up
   * from Platform. The two steps each need a grant. The sheet can close between them. A move already
   * made for this identity is continued instead: Activity is read afresh before anything leaves, and closing
   * the sheet meanwhile ends the attempt. */
  async payFromShielded({ credits, grant }: Pick<ShieldedSpendQuote, "credits" | "grant">): Promise<void> {
    // What the press that starts this named, taken before anything else is awaited.
    const named = this.grants.pressed();
    const { identity, duffs } = this;
    if (this.running || this.rowRunning !== null || identity === null || duffs === null || this.source !== "shielded") return;
    const since = this.grants.epoch;
    const check = Symbol();
    let ran = false;
    this.#check = check;
    this.running = true;
    this.error = null;
    this.shieldedPhase = "unshield";
    this.changed();
    const found = await this.#toContinue().then((open) => ({ open }), (error: unknown) => ({ error }));
    if (this.#check !== check) return;
    this.#check = null;
    try {
      if ("error" in found) throw found.error;
      if (found.open !== null) {
        this.#continueMove(found.open);
        return;
      }
      this.changed();
      const topUp = { identity, credits: String(BigInt(duffs) * CREDITS_PER_DUFF) };
      const got = await this.grants.withGrant(platformOp(grant), this.walletId, (g: AuthGrant) => {
        ran = true;
        this.step = "running";
        this.changed();
        return outsideShieldedSpend(this.walletId, () => this.api.unshieldToPlatform(this.walletId, credits, null, g.id, false, undefined, topUp));
      }, since, undefined, named);
      if (got) {
        this.unshieldOutcome = got.value;
        this.move = got.value.record;
        this.#made = null;
        this.moveState = got.value.record === null ? null : got.value.state;
        await this.api.platformAddressesSync(this.walletId).catch(() => {});
        this.shieldedPhase = "platformTopUp";
        this.step = "confirm";
      } else {
        this.step = "confirm";
        this.shieldedPhase = "unshield";
      }
    } catch (e) {
      this.error = e;
      this.step = "refused";
    } finally {
      this.running = false;
      if (ran) shieldedSettled();
      this.changed();
    }
  }

  /** Confirm & pay from Platform: the quote's grant, then `top_up_from_platform` of the quoted
   * credits, Max as the quote showed it, with the quote's input 0 (the fee source and its claim), so the engine
   * credits what Confirm showed and takes the fee as it showed, or refuses. */
  async payFromPlatform({ credits, grant, inputs }: Pick<TopUpFromPlatformQuote, "credits" | "grant" | "inputs">): Promise<void> {
    // What the press that starts this named, taken before anything else is awaited.
    const named = this.grants.pressed();
    const { identity } = this;
    const asked: WithdrawAmount = this.source === "platform" && this.duffs === null ? { kind: "all" } : { kind: "credits", credits };
    if (this.running || this.rowRunning !== null || identity === null || (this.source !== "platform" && this.shieldedPhase !== "platformTopUp")) return;
    let ran = false;
    this.running = true;
    this.error = null;
    this.platformOutcome = null;
    this.changed();
    try {
      const got = await this.grants.withGrant(platformOp(grant), this.walletId, (g: AuthGrant) => {
        ran = true;
        this.step = "running";
        this.changed();
        return this.api.creditsTopUpFromPlatform(this.walletId, identity, quotedAmount(asked, credits, grant), inputs[0] ?? null, g.id);
      }, undefined, undefined, named);
      if (got) {
        this.platformOutcome = got.value;
        const { id, state, mayLand } = got.value;
        this.#made = { id, kind: "toIdentity", state, credits: got.value.credits, to: identity, at: Infinity, mayLand };
        this.step = "done";
        this.shieldedPhase = null;
      } else this.step = "confirm";
    } catch (e) {
      this.error = e;
      this.step = "refused";
    } finally {
      this.running = false;
      if (ran) this.#settled(null);
      this.changed();
    }
  }

  /** Finish (D15): `resume_top_up` under a one-duff funding budget. `said`: what its PIN step names,
   * in the row's words (no review hosts this request). */
  async finish(row: PendingTopUp, said?: StepSummary): Promise<void> {
    await this.#row(row.txid, async () => {
      const got = await this.grants.withGrant(platformOp(FINISH_GRANT), this.walletId, (g) => this.api.creditsResumeTopUp(this.walletId, row.txid, g.id), undefined, undefined, said && namedElsewhere(said));
      return got ? got.value : null;
    });
  }

  /** "Credits arrived" (D15): `resolve_top_up`, no grant; a proved row only. Refused as pending,
   * Platform proved the payment unused, whatever a call was answered before. */
  async creditsArrived(row: PendingTopUp): Promise<void> {
    if (!row.proved) return;
    await this.#row(row.txid, async () => {
      try {
        await this.api.creditsResolveTopUp(this.walletId, row.txid);
        this.answeredUnknown.delete(row.txid);
      } catch (e) {
        if (hasCode(e, "credits.top_up_pending")) this.answeredUnknown.delete(row.txid);
        throw e;
      }
      return null;
    });
  }

  dismissRow() {
    this.rowResult = null;
    this.changed();
  }

  async #row(txid: string, run: () => Promise<TopUpOutcome | null>) {
    if (this.rowRunning !== null || this.running) return;
    this.rowRunning = txid;
    this.rowResult = null;
    // A row's call overtakes the sheet's unseen result (D14).
    if (!this.open) this.#dropResult();
    this.changed();
    try {
      const outcome = await run();
      this.rowResult = outcome ? { txid, outcome, error: null } : null;
    } catch (e) {
      this.rowResult = { txid, outcome: null, error: e };
    } finally {
      this.rowRunning = null;
      this.#settled(this.rowResult?.outcome ?? null);
      this.changed();
    }
  }
}

const flows = new Map<string, TopUpFlow>();

/** The wallet's top-up flow, created on first use and kept while the app runs (D14). */
export function topUpFor(api: TopUpApi, walletId: string): TopUpFlow {
  let f = flows.get(walletId);
  if (!f) {
    f = new TopUpFlow(api, walletId);
    flows.set(walletId, f);
  }
  return f;
}

/** Repair resolved one of the wallet's top-up fundings: an unseen result is overtaken (D14). */
export function forgetTopUp(walletId: string) {
  flows.get(walletId)?.forget();
}

/** Tests: forget every flow (a fresh app). */
export function resetTopUps() {
  flows.clear();
}
