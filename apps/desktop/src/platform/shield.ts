// Platform → Shielded in one step (C-routes C1a): an amount of the Platform addresses' credits, or Max,
// moves into the wallet's own shielded account in one Shield transition, with no hop through the Dash
// wallet. The quote (`platform_shield_quote`) names the amount, the fee and the grant; Confirm runs
// `platform_shield` under the quote's `platformOp` grant. Settled as a Platform move: `pending` holds the
// Platform balance until Activity shows the move settled. One flow per wallet, kept while the app runs.

import type { RefusalMasks } from "../api/pending";
import type { Backend } from "../api/backend";
import { isAppError } from "../api/backend";
import type { AuthGrant, PlatformActivity, PlatformShieldOutcome, PlatformShieldQuote, WithdrawAmount } from "../api/generated/types";
import { platformOp } from "../dashpay/topup";
import { t } from "../i18n";
import { Model } from "../onboarding/model";
import { GrantModel, PAYMENT_PROMPT } from "../tools/grant";
import { CORE_TO_PLATFORM_STAGES, MoveCheck, MoveProgress, type CheckEnd, type MoveProgressEvent } from "../transfer/progress";
import { moveCanRetry, moveErrorText, onMoveSettledNotify } from "./move";
import { quotedAmount } from "./quotedAmount";

export type PlatformShieldApi = Pick<Backend, "platformShieldQuote" | "platformShield" | "authorize" | "revokeGrant" | "lockStatus" | "paymentAuthentication" | "unlock" | "unlockMixingOnly"> & Partial<Pick<Backend, "cancelMoveCheck">>;

export const PLATFORM_SHIELD_COPY = {
  get intro() {
    return t("transfer.platformShield.intro");
  },
  get quoting() {
    return t("transfer.platformShield.quoting");
  },
  get back() {
    return t("transfer.platformShield.back");
  },
  get go() {
    return t("transfer.platformShield.go");
  },
  running: {
    get title() {
      return t("transfer.platformShield.running.title");
    },
    get text() {
      return t("transfer.platformShield.running.text");
    },
  },
  done: {
    get title() {
      return t("transfer.platformShield.done.title");
    },
    text: (amount: string) => t("transfer.platformShield.done.text", { amount }),
  },
  pending: {
    get title() {
      return t("transfer.platformShield.pending.title");
    },
    get text() {
      return t("transfer.platformShield.pending.text");
    },
  },
  get refused() {
    return t("transfer.platformShield.refused");
  },
  belowMinimum: (min: string) => t("transfer.platformShield.belowMinimum", { min }),
  get close() {
    return t("transfer.platformShield.close");
  },
};

/** A refusal of the quote or the move, by code: the least amount in plain words, else the move's text. */
export function platformShieldErrorText(e: unknown, credits: (c: string) => string, activity?: readonly PlatformActivity[] | null, masks: RefusalMasks = {}): string {
  if (isAppError(e) && e.code === "credits.send_out_of_range" && e.data?.kind === "creditMinimum") return PLATFORM_SHIELD_COPY.belowMinimum(credits(e.data.min));
  return moveErrorText(e, credits, activity, undefined, masks);
}

/** Whether two quotes of one amount take the same and bring the same. */
const sameShield = (a: PlatformShieldQuote, b: PlatformShieldQuote): boolean => a.credits === b.credits && a.debitCredits === b.debitCredits && a.poolFeeCredits === b.poolFeeCredits;

export type PlatformShieldStep = "form" | "confirm" | "running" | "done" | "refused";

export class PlatformShieldFlow extends Model {
  /** The sheet is shown. */
  open = false;
  step: PlatformShieldStep = "form";
  /** The amount field. */
  text = "";
  /** What Continue asked for, and its quote once read. */
  amount: WithdrawAmount | null = null;
  quote: PlatformShieldQuote | null = null;
  quoteError: unknown = null;
  outcome: PlatformShieldOutcome | null = null;
  error: unknown = null;
  running = false;
  /** The review's figures are read again: nothing is approved meanwhile. */
  rereading = false;
  /** Why the sheet came back to the form or the review with nothing sent. */
  notice: CheckEnd = null;
  readonly grants: GrantModel;
  private readonly progress = new MoveProgress();
  private readonly check: MoveCheck;
  private quoteGen = 0;

  constructor(
    private readonly api: PlatformShieldApi,
    readonly walletId: string,
  ) {
    super();
    this.check = new MoveCheck(api, walletId);
    this.grants = new GrantModel(api);
    this.grants.prompt = PAYMENT_PROMPT;
    this.grants.subscribe(() => this.changed());
  }

  /** A result that came while the sheet was hidden, not yet seen. */
  get unseen(): boolean {
    return !this.open && !this.running && !this.pending && (this.step === "done" || this.step === "refused");
  }

  /** The last move's result is `pending`: it holds the Platform balance until Activity shows it settled. */
  get pending(): boolean {
    return this.step === "done" && this.outcome?.state === "pending";
  }

  /** Drops a retained `pending` result once `activity` has its move settled (the sheet closed). */
  settle(activity: readonly PlatformActivity[] | null | undefined) {
    const id = this.outcome?.id;
    if (!this.pending || !activity || this.running || this.open) return;
    const row = activity.find((a) => a.id === id);
    if (row && row.state !== "pending") this.reset();
  }

  setText(text: string) {
    this.text = text;
    this.notice = null;
    this.changed();
  }

  recordProgress(event: MoveProgressEvent) {
    const ended = this.check.heard(event);
    if (this.progress.record(event) || ended) this.changed();
  }

  /** Whether Cancel may still stop the move that runs: nothing of it is signed yet. */
  get canCancel(): boolean {
    return this.running && this.step === "running" && this.check.canCancel;
  }

  /** Cancel was asked for and came too late. */
  get cancelTooLate(): boolean {
    return this.running && this.check.tooLate;
  }

  cancelCheck() {
    void this.check.cancel(() => this.changed());
  }

  /** The balance or the fee is not what the review showed any more: back to the form, which keeps what was typed. */
  sendBack() {
    if (this.running) return;
    this.back();
    this.notice = "changed";
    this.changed();
  }

  /** The Platform balance changed under the review: it is quoted again, and one that differs, or is refused, goes back to
   * the form. A read that fails for another reason leaves the review as it is: the move itself checks again. */
  async quoteAgain(): Promise<void> {
    const [shown, amount] = [this.quote, this.amount];
    if (this.running || this.step !== "confirm" || !shown || !amount) return;
    const gen = ++this.quoteGen;
    this.rereading = true;
    this.changed();
    const now = await this.api.platformShieldQuote(this.walletId, amount).then(
      (quote) => ({ quote }),
      (error: unknown) => ({ error }),
    );
    if (gen !== this.quoteGen) return;
    this.rereading = false;
    if ("error" in now ? moveCanRetry(now.error) || (isAppError(now.error) && now.error.code === "credits.send_out_of_range") : !sameShield(shown, now.quote)) return this.sendBack();
    if ("quote" in now) this.quote = now.quote;
    this.changed();
  }

  /** Opens the sheet: at a fresh form, or where a running or unseen call is. */
  begin() {
    this.open = true;
    if (!this.running && this.step !== "done" && this.step !== "refused") this.reset(false);
    this.changed();
  }

  /** Continue: the review of `amount`, quoted again now. */
  async next(amount: WithdrawAmount): Promise<void> {
    if (this.running) return;
    const gen = ++this.quoteGen;
    this.amount = amount;
    this.quote = null;
    this.quoteError = null;
    this.rereading = false;
    this.notice = null;
    this.step = "confirm";
    this.changed();
    try {
      const q = await this.api.platformShieldQuote(this.walletId, amount);
      if (gen !== this.quoteGen) return;
      this.quote = q;
    } catch (e) {
      if (gen !== this.quoteGen) return;
      this.quoteError = e;
    }
    this.changed();
  }

  /** Back to the form, keeping the amount typed. */
  back() {
    if (this.running) return;
    this.quoteGen++;
    this.step = "form";
    this.quote = null;
    this.quoteError = null;
    this.error = null;
    this.rereading = false;
    this.notice = null;
    this.grants.cancel();
    this.changed();
  }

  /** Hides the sheet; a running call goes on and its result waits. A `pending` result stays until
   * Activity shows the move settled. */
  close() {
    this.open = false;
    if (!this.running) {
      if (!this.pending) this.reset(false);
      this.grants.cancel();
    }
    this.changed();
  }

  /** Hides the sheet from an error fallback without cancelling grants or resetting state. */
  hide() {
    if (!this.open) return;
    this.open = false;
    this.changed();
  }

  /** Confirm & move: the quote's grant, then `platform_shield` of the amount it showed. */
  async confirm(): Promise<void> {
    // What the press that starts this named, taken before anything else is awaited.
    const named = this.grants.pressed();
    const q = this.quote;
    if (this.running || this.rereading || !q || !this.amount) return;
    const amount = quotedAmount(this.amount, q.credits, q.grant);
    let ran = false;
    this.running = true;
    this.error = null;
    this.notice = null;
    this.progress.clear();
    this.changed();
    try {
      const got = await this.grants.withGrant(platformOp(q.grant), this.walletId, (g: AuthGrant) => {
        ran = true;
        this.step = "running";
        const progressId = this.progress.start(CORE_TO_PLATFORM_STAGES);
        this.check.begin(progressId);
        this.changed();
        return this.api.platformShield(this.walletId, amount, g.id, progressId);
      }, undefined, undefined, named);
      if (got) {
        this.outcome = got.value;
        this.step = "done";
      } else this.step = "confirm";
    } catch (e) {
      const ended = this.open ? this.check.ended(e, moveCanRetry) : undefined;
      if (ended !== undefined) {
        // Nothing was signed: the approval is gone, what was typed stays.
        this.notice = ended;
        this.step = ended === "changed" ? "form" : "confirm";
      } else {
        this.error = e;
        this.step = "refused";
      }
    } finally {
      this.running = false;
      if (ran) onMoveSettledNotify();
      this.changed();
    }
  }

  private reset(notify = true) {
    this.quoteGen++;
    this.step = "form";
    this.text = "";
    this.amount = null;
    this.quote = null;
    this.quoteError = null;
    this.outcome = null;
    this.error = null;
    this.notice = null;
    if (notify) this.changed();
  }
}

const flows = new Map<string, PlatformShieldFlow>();

export function recordPlatformShieldProgress(event: MoveProgressEvent) {
  flows.get(event.walletId)?.recordProgress(event);
}

/** The wallet's Platform → Shielded flow, created on first use and kept while the app runs. */
export function platformShieldFor(api: PlatformShieldApi, walletId: string): PlatformShieldFlow {
  let f = flows.get(walletId);
  if (!f) {
    f = new PlatformShieldFlow(api, walletId);
    flows.set(walletId, f);
  }
  return f;
}

/** Tests: forget every flow (a fresh app). */
export function resetPlatformShields() {
  flows.clear();
}
