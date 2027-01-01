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
import { moveErrorText, onMoveSettledNotify } from "./move";

export type PlatformShieldApi = Pick<Backend, "platformShieldQuote" | "platformShield" | "authorize" | "revokeGrant" | "lockStatus" | "paymentAuthentication" | "unlock" | "unlockMixingOnly">;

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
  readonly grants: GrantModel;
  private quoteGen = 0;

  constructor(
    private readonly api: PlatformShieldApi,
    readonly walletId: string,
  ) {
    super();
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

  /** Confirm & move: the quote's grant, then `platform_shield` of the amount Continue asked for. */
  async confirm(): Promise<void> {
    // What the press that starts this named, taken before anything else is awaited.
    const named = this.grants.pressed();
    const q = this.quote;
    const amount = this.amount;
    if (this.running || !q || !amount) return;
    let ran = false;
    this.running = true;
    this.error = null;
    this.changed();
    try {
      const got = await this.grants.withGrant(platformOp(q.grant), this.walletId, (g: AuthGrant) => {
        ran = true;
        this.step = "running";
        this.changed();
        return this.api.platformShield(this.walletId, amount, g.id);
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
    if (notify) this.changed();
  }
}

const flows = new Map<string, PlatformShieldFlow>();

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
