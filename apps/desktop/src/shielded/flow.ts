// Shielded funds (0.1 release plan; lane E1's contract v41 §2.13): the moves in and out of the
// wallet's shielded pool. Add to Shielded (Core → Shielded), Move to Dash wallet (Shielded → Core),
// and Pay's sends from Shielded (to a Shielded address, or out to a Dash address) share one flow:
// the request, the quote's confirm step, the call under the quote's `platformOp` grant (U-05's
// GrantModel), its progress (proving a spend takes a while) and its outcome. A lock that was not
// applied is finished with `resume`. One flow per wallet, kept while the app runs, so the sheet can
// close while the call runs and reopen to its result (as withdraw does).

import { shieldPayee, verifyTip, TipChanged, TipPending, type TipRecipient } from "../dashpay/tips";
import { fundingSetAside, heldFundingText } from "../api/errorText";
import { isAppError, type Backend } from "../api/backend";
import type { AuthGrant, GrantRequest, PaidSince, PlatformPaymentTarget, ShieldedMoveOutcome, ShieldedPendingReason, ShieldedSpendOutcome, ShieldOutcome, MoveStage, ReviewedMove } from "../api/generated/types";
import { UNREAD_PAYMENTS } from "../api/errorText";
import { coreMaxRefusal, CREDITS_PER_DUFF, creditsToDuffs, fundAmount, SHIELDED_CODES, type RefusalMasks } from "../api/pending";
import { RESCAN_TEXT } from "../app/rescan";
import { platformOp } from "../dashpay/topup";
import { t } from "../i18n";
import { failureText, Model } from "../onboarding/model";
import { moveErrorText } from "../platform/move";
import { SHIELDED_SYNC_COPY, syncingRefusal, type ShieldedWait } from "./syncing";
import { spendsOffRefusal, spendsOffText } from "./spends";
import { forgetShieldMoves, shieldSending } from "./arrivals";
import { GrantModel, PAYMENT_PROMPT, type NamedRequest } from "../tools/grant";
import { toastPendingShieldedSpend, toastPendingTransfer, toastTransferFailure } from "../transfer/dispatch";
import { platformHoldText } from "../api/platformHold";
import { syncRefusalText } from "../screens/pay/paymentSync";
import { MoveCheck, moveSteps, type CheckEnd, type MoveProgressEvent, type MoveProgressUpdate, type MoveStep } from "../transfer/progress";
import { isRescanFirst, RESCAN_HOLD_TEXT } from "../app/rescanHold";

export type ShieldedApi = Pick<
  Backend,
  "shieldFromCore" | "resumeShield" | "shieldedSend" | "unshieldToCore" | "unshieldToPlatform" | "shieldedMove" | "shieldedMoveFinish" | "shieldedMoveDismiss" | "platformAddressesSync" | "authorize" | "revokeGrant" | "lockStatus" | "paymentAuthentication" | "unlock" | "unlockMixingOnly"
> & Partial<Pick<Backend, "dashpayTipAddresses" | "shieldedStatus" | "cancelMoveCheck">>;

/** Where a username receives, seen from the address an open payment to them goes to: at `another` one, `nowhere` in
 * Shielded any more, or `unread`, not known. */
export type ReceivesNow = "another" | "nowhere" | "unread";

/** How long a Finish waits for where its recipient receives now. */
export const LOOK_UP_MS = 5_000;

/** What the user sees before a payment is finished whose recipient was paid again since, or may have been, or no longer
 * receives at its address, or may not. */
export interface FinishReview {
  /** What its recipient gets; `null` where that is not known. */
  duffs: number | null;
  since: PaidSince | null;
  /** Unset for an address they still receive at, and for a payment to an address alone. */
  receives?: ReceivesNow;
  /** They were paid again after the last review; one with missing details may have gone elsewhere. */
  changed: boolean;
  /** What the approval's own step says of it. */
  named: NamedRequest;
}

/** The payment a Finish pays, as its button's list has it. */
export interface FinishedPayment {
  duffs: number | null;
  since?: PaidSince;
  /** The username it was made to, and what the lookup said of them. */
  user?: Pick<TipRecipient, "identity" | "username">;
  receives?: ReceivesNow;
  named: NamedRequest;
}

/** What a sheet is for: the moves, Pay's send from Shielded (`send`), and finishing a lock that was not
 * applied. `toPlatform` moves to the wallet's own Platform receive address. */
export type ShieldedKind = "add" | "send" | "out" | "toPlatform" | "resume";

/** What the confirm step quotes and sends. Credits are decimal strings, a duff is 1000 of them. */
export type ShieldedRequest =
  /** `all`: a Core Max, everything in the Dash wallet's account 0 with the fee out of it (`duffs`
   * is what its quote said the lock would be). */
  | { kind: "add"; duffs: number; all?: boolean }
  | { kind: "send"; tip?: TipRecipient; credits: string; to: string; memo: string | null; acceptEarlier?: string[] }
  /** `to`: the Dash address Pay sends to; without it, the wallet's next receive address (Transfer). */
  | { kind: "out"; credits: string; to?: string }
  | { kind: "toPlatform"; credits: string }
  | { kind: "resume"; txid: string; recipient?: string; paymentPlan?: string; recipientName?: string; amountDuffs?: number | null; review?: FinishReview };

export type ShieldedStep = "form" | "confirm" | "running" | "done" | "refused";

export type ShieldedResult = { kind: "shield"; outcome: ShieldOutcome } | { kind: "spend"; outcome: ShieldedSpendOutcome };

/** A move of several transitions that stopped after some went: what moved, and what stays in Shielded
 * (credits). Nothing more of it runs. */
export class ShieldedMoveStopped extends Error {
  constructor(readonly moved: string, readonly left: string, readonly cause: string | null) {
    super("the move stopped part way");
  }
}

/** A move's outcome as a spend's: one transfer, done or pending (the wallet finishes an unfinished one);
 * a stop after some of it went is `ShieldedMoveStopped`, one before anything went its refusal. */
export function moveSpend(o: ShieldedMoveOutcome): ShieldedSpendOutcome & { record?: string | null } {
  const v = o.view;
  if (v.state === "stopped") {
    if (BigInt(v.movedCredits) === 0n && o.stopped) throw { code: o.stopped, message: o.stopped, data: null };
    throw new ShieldedMoveStopped(v.movedCredits, v.leftCredits, o.stopped);
  }
  const done = v.state === "done";
  return {
    credits: v.credits,
    balance: o.balance,
    to: v.address,
    state: done ? "done" : "pending",
    ...(done ? {} : { pendingDispatch: o.pendingDispatch ?? "queued" }),
    unresolved: o.unresolved,
    pendingReason: o.pendingReason,
    ...(o.record ? { record: o.record } : {}),
  };
}

/** What a quiet finish (`finishQuietly`) came to. `refused.ran`: the call was made under a grant. */
export type QuietFinish<T> = { kind: "ran"; outcome: T } | { kind: "needsUser" } | { kind: "busy" } | { kind: "refused"; error: unknown; ran: boolean };

/** A flow's `resume` call (`call`) under a one-duff grant the vault issues with no credential:
 * `needsUser` where it would ask. Only a call that ran settles (`settled`). */
export async function quietResume<T>(grants: GrantModel, walletId: string, call: (grantId: string) => Promise<T>, settled: () => void, purpose = platformOp({ maxDuffs: 1, maxCredits: "0" })): Promise<QuietFinish<T>> {
  let ran = false;
  try {
    const grant = await grants.obtainQuietly(purpose, walletId);
    if (!grant) return { kind: "needsUser" };
    ran = true;
    try {
      return { kind: "ran", outcome: await call(grant.id) };
    } finally {
      // Single use: spent by the call, or dropped if the call never redeemed it.
      grants.revoke(grant);
    }
  } catch (error) {
    return { kind: "refused", error, ran };
  } finally {
    if (ran) settled();
  }
}

// A move ends on Platform's confirmation: the Shielded balance refreshes after it, in the background (Home's Shielded row says so).
const SPEND_STAGES: readonly MoveStage[] = ["checkTransfer", "shieldedProof", "platformSubmission"];
const SHIELD_STAGES: readonly MoveStage[] = ["checkTransfer", "coreAssetLock", "shieldedProof", "platformSubmission"];

function moveStages(kind: ShieldedKind): readonly MoveStage[] {
  if (kind === "add") return SHIELD_STAGES;
  if (kind === "out" || kind === "toPlatform") return SPEND_STAGES;
  return [];
}

export const SHIELDED_COPY = {
  card: {
    get inactive() {
      return t("transfer.shielded.card.inactive");
    },
    get finish() {
      return t("transfer.shielded.card.finish");
    },
    /** A lock that may already be applied: the same outpoint is read again, never a new lock. */
    get checkAgain() {
      return t("transfer.shielded.card.checkAgain");
    },
    why: {
      get empty() {
        return t("transfer.shielded.card.why.empty");
      },
      get busy() {
        return t("transfer.shielded.card.why.busy");
      },
      get refreshing() {
        return t("transfer.shielded.card.why.refreshing");
      },
    },
  },
  /** What payments that may still go through hold of the balance. */
  held: (amount: string, count: number) => t("transfer.shielded.held", { amount, count }),
  titles: {
    get add() {
      return t("transfer.shielded.titles.add");
    },
  },
  /** Transfer's route lines. */
  form: {
    get add() {
      return t("transfer.shielded.form.add");
    },
    get out() {
      return t("transfer.shielded.form.out");
    },
    get toPlatform() {
      return t("transfer.shielded.form.toPlatform");
    },
  },
  confirm: {
    get quoting() {
      return t("transfer.shielded.confirm.quoting");
    },
    get quoteFailed() {
      return t("transfer.shielded.confirm.quoteFailed");
    },
    get fee() {
      return t("transfer.shielded.confirm.fee");
    },
    get coreFee() {
      return t("transfer.shielded.confirm.coreFee");
    },
    get poolFee() {
      return t("transfer.shielded.confirm.poolFee");
    },
    get total() {
      return t("transfer.shielded.confirm.total");
    },
    get totalFromWallet() {
      return t("transfer.shielded.confirm.totalFromWallet");
    },
    get gain() {
      return t("transfer.shielded.confirm.gain");
    },
    get receive() {
      return t("transfer.shielded.confirm.receive");
    },
    get to() {
      return t("transfer.shielded.confirm.to");
    },
    get memo() {
      return t("transfer.shielded.confirm.memo");
    },
    get slow() {
      return t("transfer.shielded.confirm.slow");
    },
    get slowFirst() {
      return t("transfer.shielded.confirm.slowFirst");
    },
    get back() {
      return t("transfer.shielded.confirm.back");
    },
    get go() {
      return t("transfer.shielded.confirm.go");
    },
    /** The confirm button names the move when it is the wallet's own: Shield or Unshield. */
    goFor(request: ShieldedRequest | null): string {
      if (request?.kind === "add") return t("transfer.shielded.confirm.shield");
      if (request?.kind === "toPlatform" || (request?.kind === "out" && !request.to)) return t("transfer.shielded.confirm.unshield");
      return t("transfer.shielded.confirm.go");
    },
  },
  running: {
    get title() {
      return t("transfer.shielded.running.title");
    },
    get prove() {
      return t("transfer.shielded.running.prove");
    },
    get lock() {
      return t("transfer.shielded.running.lock");
    },
  },
  done: {
    add: {
      get title() {
        return t("transfer.shielded.done.add.title");
      },
      get text() {
        return t("transfer.shielded.done.add.text");
      },
    },
    waiting: {
      get title() {
        return t("transfer.shielded.done.waiting.title");
      },
      get text() {
        return t("transfer.shielded.done.waiting.text");
      },
    },
    checking: {
      get title() {
        return t("transfer.shielded.done.checking.title");
      },
      get text() {
        return t("transfer.shielded.done.checking.text");
      },
    },
    notApplied: {
      get title() {
        return t("transfer.shielded.done.notApplied.title");
      },
      text: (why: string) => t("transfer.shielded.done.notApplied.text", { why }),
    },
    send: {
      get title() {
        return t("transfer.shielded.done.send.title");
      },
      text: (amount: string) => t("transfer.shielded.done.send.text", { amount }),
    },
    /** A hooked unshield refused for the pool's outgoing note floor while its notes stay held until proof settles it. */
    poolTooSmall: {
      get title() {
        return t("transfer.shielded.done.poolTooSmall.title");
      },
      get text() {
        return t("transfer.shielded.done.poolTooSmall.text");
      },
    },
    out: {
      get title() {
        return t("transfer.shielded.done.out.title");
      },
      text: (amount: string) => t("transfer.shielded.done.out.text", { amount }),
    },
    toPlatform: {
      get title() {
        return t("transfer.shielded.done.toPlatform.title");
      },
      text: (addr: string) => t("transfer.shielded.done.toPlatform.text", { addr }),
    },
  },
  /** The confirmation a send or move from a wallet with an unrecorded spend needs (DEC-1057). */
  unrecorded: {
    get title() {
      return t("transfer.shielded.unrecorded.title");
    },
    get text() {
      return t("transfer.shielded.unrecorded.text");
    },
    go: {
      get send() {
        return t("transfer.shielded.unrecorded.go.send");
      },
      get out() {
        return t("transfer.shielded.unrecorded.go.out");
      },
    },
    get back() {
      return t("transfer.shielded.unrecorded.back");
    },
    /** The engine's refusal when no confirmation came with the call. */
    get refused() {
      return t("transfer.shielded.unrecorded.refused");
    },
  },
  /** A shield's or a move of mixed coins' lock that signed and may be out (`platform.broadcast_unknown`):
   * its step refuses the next one until Tools ▸ Repair settles it. */
  get fundingUnknown() {
    return t("transfer.shielded.fundingUnknown");
  },
  /** A shield refused while this install's own funding step is still to be sent (`platform.will_be_sent`
   * with a step or unknown artifact): a restart resends it, and Tools ▸ Repair can settle it. */
  get fundingWillBeSent() {
    return t("transfer.shielded.fundingWillBeSent");
  },
  /** A shield refused while an earlier lock row has not been resumed yet (`platform.will_be_sent`
   * with a 64-hex txid artifact, e.g. reconstructed by a restore): Tools ▸ Repair has no record
   * for it; it clears on the next ChainLock, once Platform proves it used, or on restart. */
  get fundingWillBeSentRow() {
    return t("transfer.shielded.fundingWillBeSentRow");
  },
  get close() {
    return t("transfer.shielded.close");
  },
  get show() {
    return t("transfer.shielded.show");
  },
  get unseen() {
    return t("transfer.shielded.unseen");
  },
  get unseenSend() {
    return t("transfer.shielded.unseenSend");
  },
  receive: {
    get copy() {
      return t("transfer.shielded.receive.copy");
    },
    get loading() {
      return t("transfer.shielded.receive.loading");
    },
    get early() {
      return t("transfer.shielded.receive.early");
    },
    get locked() {
      return t("transfer.shielded.receive.locked");
    },
    get unlock() {
      return t("transfer.shielded.receive.unlock");
    },
    get mixingOnly() {
      return t("transfer.shielded.receive.mixingOnly");
    },
    get watchOnly() {
      return t("transfer.shielded.receive.watchOnly");
    },
  },
};

/** Pending Shielded spend outcome copy for a known `ShieldedPendingReason`, or `null` for a
 * generic pending spend (which closes with a toast instead of keeping the sheet open).
 * Exhaustive over `ShieldedPendingReason["kind"]` so a new kind fails to compile until wired. */
export function pendingSpendOutcome(reason: ShieldedPendingReason | null | undefined): { title: string; text: string } | null {
  if (reason == null) return null;
  switch (reason.kind) {
    case "poolTooSmall":
      return SHIELDED_COPY.done.poolTooSmall;
    default: {
      const _exhaustive: never = reason.kind;
      return _exhaustive;
    }
  }
}

/** An error as dw-app sends it: its code (the generated `ErrorCode` lists the shielded ones) and data. */
function errorLike(e: unknown): { code: string; data: Record<string, unknown> | null } | null {
  if (!isAppError(e)) return null;
  const data = e.data;
  return { code: e.code, data: typeof data === "object" && data !== null ? (data as Record<string, unknown>) : null };
}

/** Whether `e` is the app error `code`. */
export const isCode = (e: unknown, code: string): boolean => errorLike(e)?.code === code;

/** The review that `e` refused a Finish for (`shielded.paid_since`), read with the refusal: a status may not come to it
 * in time. */
const refusedFor = (e: unknown) => (isAppError(e) && e.data?.kind === "finishReview" ? e.data : null);

/** The engine refused a payment for an earlier one to the same person: nothing was sent. Its review is to be shown
 * again, with what the user has yet to answer for, or to be warned of, in it. */
export const refusedForEarlier = (e: unknown): boolean =>
  [SHIELDED_CODES.earlierOpen, SHIELDED_CODES.earlierUnconfirmed, SHIELDED_CODES.earlierArrived, SHIELDED_CODES.earlierUnchecked].some((c) => isCode(e, c));

/** Why the Shielded store stays closed this session (`shielded.store_closed`): the engine's reasons;
 * one it does not name reads as `failed`. */
export type ShieldedClosedReason = "in_use" | "damaged" | "failed" | "no_upgrade_copy";

/** Each reason's text (MG). */
export const SHIELDED_CLOSED_TEXT = {
  in_use: "transfer.shielded.closed.inUse",
  damaged: "transfer.shielded.closed.damaged",
  failed: "transfer.shielded.closed.failed",
  no_upgrade_copy: "transfer.shielded.closed.noUpgradeCopy",
} as const satisfies Record<ShieldedClosedReason, string>;

/** Why `e` says the Shielded store stays closed, or `null` for any other error. */
export function shieldedClosedReason(e: unknown): ShieldedClosedReason | null {
  const err = errorLike(e);
  if (err?.code !== SHIELDED_CODES.storeClosed) return null;
  const reason = err.data?.reason;
  return typeof reason === "string" && reason in SHIELDED_CLOSED_TEXT ? (reason as ShieldedClosedReason) : "failed";
}

/** `shielded.too_many_notes`: the spend takes more notes than one move carries; how much fits, when
 * anything does (`credits` shows the figure as Dash). */
export function tooManyNotesText(e: unknown, credits: (c: string) => string): string {
  const d = isAppError(e) ? e.data : null;
  return d?.kind === "spendNotes" && BigInt(d.most) > 0n ? t("transfer.shielded.error.tooManyNotes", { amount: credits(d.most) }) : t("transfer.shielded.error.tooManyNotesShort");
}

/** A 64-hex txid artifact names an unresumed tracked lock row (`FundingBlock::Row(txid)`), which
 * Tools ▸ Repair does not list; any step name (`shield/<k>/funding`, `shield/pay-…`) or an unknown
 * / missing artifact falls through to the step copy that also points to Tools ▸ Repair. */
const TXID_ARTIFACT = /^[0-9a-f]{64}$/i;

function willBeSentText(data: Record<string, unknown> | null): string {
  const artifact = (data?.kind === "artifact" || data?.kind === "earlierStep") && typeof data.artifact === "string" ? data.artifact : null;
  return artifact !== null && TXID_ARTIFACT.test(artifact) ? SHIELDED_COPY.fundingWillBeSentRow : SHIELDED_COPY.fundingWillBeSent;
}

/** A shielded refusal, by code. `credits` shows a credit figure as Dash, `duffs` a duff figure. `max`:
 * the refusal of a Core Max. `brief`: a phone's held two lines, where a spend's shortfall and the most
 * one move takes say only what to do. */
export function shieldedErrorText(e: unknown, credits: (c: string) => string, duffs: (d: number) => string, kind?: ShieldedKind, wait: boolean | ShieldedWait | null = false, max = false, spendsOff = false, brief = false, masks: RefusalMasks = {}): string {
  if (e instanceof TipChanged) return t("dashpay.tips.changed");
  if (e instanceof TipPending) return t("dashpay.tips.spendPending");
  if (e instanceof ShieldedMoveStopped) return BigInt(e.left) > 0n ? t("transfer.shielded.error.movedPart", { moved: credits(e.moved), left: masks.balance ?? credits(e.left) }) : t("transfer.shielded.error.movedOnly", { moved: credits(e.moved) });
  const held = platformHoldText(e);
  if (held) return held;
  if (isRescanFirst(e)) return RESCAN_HOLD_TEXT.text;
  const err = errorLike(e);
  if (!err) return failureText(e);
  const d = err.data;
  if (spendsOffRefusal(err.code, kind, spendsOff)) return spendsOffText(kind);
  if (syncingRefusal(err.code, wait !== false && wait !== null)) return SHIELDED_SYNC_COPY.wait(typeof wait === "string" ? wait : "syncing");
  const maxText = coreMaxRefusal(err, max, duffs, masks.balance);
  if (maxText) return maxText;
  switch (err.code) {
    case SHIELDED_CODES.notActive:
      return SHIELDED_COPY.card.inactive;
    case SHIELDED_CODES.poolTooSmall:
      return t("transfer.shielded.error.poolTooSmall");
    case SHIELDED_CODES.invalidAddress:
      return t("transfer.shielded.error.invalidAddress");
    case SHIELDED_CODES.insufficientFunds:
      if (brief) return t("transfer.shielded.error.insufficientShort");
      return d?.kind === "credits" ? t("transfer.shielded.error.insufficient", { needed: masks.needed ?? credits(String(d.needed)), available: masks.balance ?? credits(String(d.available)) }) : t("transfer.shielded.error.insufficientShort");
    case SHIELDED_CODES.fundingInsufficient:
      if (d?.kind !== "duffs") return t("transfer.shielded.error.fundingInsufficientShort");
      const base = t("transfer.shielded.error.fundingInsufficient", { needed: masks.needed ?? duffs(Number(d.needed)), available: masks.balance ?? duffs(Number(d.available)) });
      const held = heldFundingText(e, duffs, masks.balance);
      return held === null ? base : `${base} ${held}`;
    case SHIELDED_CODES.belowMinimum:
      // A move whose last transition would fall under the minimum: the most under it that moves.
      if (d?.kind === "creditRange") return t("transfer.shielded.error.moveUpTo", { amount: masks.balance ?? credits(String(d.max)) });
      // The engine's minimum is in duffs for a shield, in credits for a spend.
      if (d?.kind !== "number") return t("transfer.shielded.error.largerAmount");
      return kind === "add" ? t("transfer.shielded.error.belowMinimumAdd", { amount: duffs(Number(d.value)) }) : t("transfer.shielded.error.belowMinimum", { amount: credits(String(d.value)) });
    case SHIELDED_CODES.coinsLocked:
      return fundingSetAside(masks.chain);
    case SHIELDED_CODES.unrecordedSpend:
      return SHIELDED_COPY.unrecorded.refused;
    case SHIELDED_CODES.tipPending:
      return t("dashpay.tips.spendPending");
    case SHIELDED_CODES.earlierOpen:
      return t("pay.earlier.reviewAgain");
    case SHIELDED_CODES.earlierUnconfirmed:
      return t("pay.earlier.unconfirmedAgain");
    case SHIELDED_CODES.earlierArrived:
      return t("pay.earlier.arrivedAfterAll");
    case SHIELDED_CODES.earlierUnchecked:
      return t(d?.kind === "txid" && d.txid === UNREAD_PAYMENTS ? "pay.earlier.unread.refused" : "pay.earlier.unchecked");
    // Which of them came since is said by the review that follows, never by the refusal.
    case SHIELDED_CODES.paidSince:
    case SHIELDED_CODES.paidSinceUnread:
      return t("pay.finish.unread");
    case SHIELDED_CODES.spendRefused:
      return t("transfer.shielded.error.spendRefused");
    case SHIELDED_CODES.storeClosed:
      return t(SHIELDED_CLOSED_TEXT[shieldedClosedReason(e) ?? "failed"]);
    case SHIELDED_CODES.tooManyInputs:
      return t("transfer.shielded.error.tooManyInputs");
    case SHIELDED_CODES.tooManyNotes:
      if (brief && d?.kind === "spendNotes" && BigInt(d.most as string) > 0n) return t("transfer.shielded.error.moveUpTo", { amount: masks.balance ?? credits(String(d.most)) });
      return tooManyNotesText(e, (c) => masks.balance ?? credits(c));
    case SHIELDED_CODES.shieldPending:
      return t("transfer.shielded.error.pending");
    case SHIELDED_CODES.earlierStep:
      return d?.sending === true ? willBeSentText(d) : t("errors.shielded.earlier_step");
    case "platform.sync_not_ready":
      return syncRefusalText(e)!;
    case "platform.context_unavailable":
      return t("transfer.shielded.error.contextUnavailable");
    case "rescan_interrupted":
      return RESCAN_TEXT.interrupted;
    case "platform.trust_mismatch":
      return t("transfer.shielded.error.trustMismatch");
    case "platform.feature_off":
      return t("transfer.shielded.error.featureOff");
    case "platform.broadcast_unknown":
      if (kind === "add") return SHIELDED_COPY.fundingUnknown;
      return kind === "toPlatform" ? t("transfer.shielded.error.toPlatformUnknown") : moveErrorText(e, credits, undefined, undefined, masks);
    case "platform.will_be_sent":
      return kind === "add" ? willBeSentText(d) : moveErrorText(e, credits, undefined, undefined, masks);
    case "platform.grant_invalid":
      return kind === "send" ? t("pay.error.grantInvalid") : moveErrorText(e, credits, undefined, undefined, masks);
    default:
      return moveErrorText(e, credits, undefined, undefined, masks);
  }
}

/** Back is offered when another amount or address may pass. */
export const shieldedCanChange = (e: unknown): boolean =>
  [SHIELDED_CODES.invalidAddress, SHIELDED_CODES.insufficientFunds, SHIELDED_CODES.tooManyNotes, SHIELDED_CODES.fundingInsufficient, SHIELDED_CODES.belowMinimum, SHIELDED_CODES.coinsChanged, "platform.grant_exceeded", "invalid_argument", SHIELDED_CODES.unrecordedSpend].some((c) => isCode(e, c));

/** The engine's last check found the balance, the notes or the fee unlike what was approved, before it signed. */
export const balanceMoved = (e: unknown): boolean =>
  [SHIELDED_CODES.insufficientFunds, SHIELDED_CODES.tooManyNotes, SHIELDED_CODES.fundingInsufficient, SHIELDED_CODES.coinsChanged, "platform.grant_exceeded"].some((c) => isCode(e, c));

export interface OptimisticShieldedMove {
  deltaDuffs: number;
  amountCredits: string;
  /** Pre-move Shielded balance in duffs captured before broadcast; prevents double-counting when
   * `shieldedStatus` refetches mid-refresh while spent notes are already excluded. */
  baselineDuffs?: number;
  /** When the status read `baselineDuffs` came from was taken (ms). */
  baselineReadAt?: number;
}

export interface ShieldedSettledHint {
  walletId: string;
  balance: string;
}

const settledListeners = new Set<(confirmed?: ShieldedSettledHint) => void>();
const optimisticListeners = new Set<() => void>();

function notifyOptimistic() {
  for (const f of optimisticListeners) f();
}

export function onOptimisticShieldedChange(f: () => void): () => void {
  optimisticListeners.add(f);
  return () => optimisticListeners.delete(f);
}

export function optimisticShieldedMove(walletId: string): OptimisticShieldedMove | null {
  return flows.get(walletId)?.activeOptimisticMove ?? null;
}

export function optimisticShieldedDelta(walletId: string): number {
  return flows.get(walletId)?.optimisticDeltaDuffs ?? 0;
}

/** Computes the displayed Shielded balance during a background refresh using the pre-move baseline
 * snapshot so mid-refresh status refetches never double-subtract spent input notes or double-count
 * newly scanned notes. */
export function applyOptimisticShielded(liveDuffs: number, move: OptimisticShieldedMove | null): number {
  if (!move || move.deltaDuffs === 0 || move.baselineDuffs === undefined) return liveDuffs;
  return Math.max(0, move.baselineDuffs + move.deltaDuffs);
}

/** Clears any optimistic balance or pending-progress hold across flows (e.g. on network switch). */
export function clearOptimisticShielded() {
  let changed = estimates.size > 0;
  estimates.clear();
  forgetShieldMoves();
  for (const flow of flows.values()) {
    if (flow.clearBackgroundRefresh()) changed = true;
  }
  if (changed) notifyOptimistic();
}

/** Called whenever a shielded call that ran has ended (events.ts re-reads `["dashpay"]` from it, so
 * the balances and Activity follow even when Home is not shown). Returns the unsubscribe. */
export function onShieldedSettled(f: (confirmed?: ShieldedSettledHint) => void): () => void {
  settledListeners.add(f);
  return () => settledListeners.delete(f);
}

let settledOnce = false;
/** Whether a shielded call ran since the app started. */
export const shieldedMoved = (): boolean => settledOnce;

/** Tells the listeners a shielded call ran (a move of mixed coins to Shielded too). */
export function shieldedSettled(confirmed?: ShieldedSettledHint) {
  settledOnce = true;
  for (const f of settledListeners) queueMicrotask(() => f(confirmed));
}

function defaultOptimisticMove(request: ShieldedRequest): OptimisticShieldedMove | null {
  switch (request.kind) {
    case "add":
      return { deltaDuffs: request.duffs, amountCredits: String(BigInt(request.duffs) * CREDITS_PER_DUFF) };
    case "out":
    case "toPlatform":
      return { deltaDuffs: -creditsToDuffs(request.credits), amountCredits: request.credits };
    default:
      return null;
  }
}

export class ShieldedFlow extends Model {
  /** The sheet is shown. */
  open = false;
  kind: ShieldedKind = "add";
  fromMax = false;
  step: ShieldedStep = "form";
  /** Transfer's amount as typed, in the display unit. */
  text = "";
  request: ShieldedRequest | null = null;
  result: ShieldedResult | null = null;
  error: unknown = null;
  running = false;
  /** Why the sheet came back to the form or the review with nothing sent. */
  notice: CheckEnd = null;
  readonly grants: GrantModel;
  private readonly check: MoveCheck;
  private progressId: number | undefined;
  private progress: MoveProgressUpdate | null = null;
  private progressInterrupted = false;
  private optimisticMove: OptimisticShieldedMove | null = null;
  private dismissedWhileRefreshing = false;
  private awaitingFinalProgress = false;

  constructor(
    private readonly api: ShieldedApi,
    readonly walletId: string,
  ) {
    super();
    this.check = new MoveCheck(api, walletId);
    this.grants = new GrantModel(api);
    this.grants.prompt = PAYMENT_PROMPT;
    this.grants.subscribe(() => this.changed());
  }

  /** The user's own move between the wallet's balances: not Pay's send, nor the finish of an earlier lock. */
  get ownMove(): boolean {
    const r = this.request;
    return r?.kind === "add" || r?.kind === "toPlatform" || (r?.kind === "out" && !r.to);
  }

  /** Whether Cancel may still stop the move that runs: nothing of it is signed yet. */
  get canCancel(): boolean {
    return this.running && this.step === "running" && this.ownMove && this.check.canCancel;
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

  /** Dash Platform confirmed the move; the ~20s Shielded note scan now runs in the background. */
  get refreshingInBackground(): boolean {
    if (this.progress?.stage !== "refreshShielded") return false;
    if (this.running) return this.progress.status.kind === "running" || this.progress.status.kind === "done";
    return this.awaitingFinalProgress && !this.progressInterrupted && this.progress.status.kind === "running";
  }

  get activeOptimisticMove(): OptimisticShieldedMove | null {
    return this.refreshingInBackground ? this.optimisticMove : null;
  }

  get optimisticDeltaDuffs(): number {
    return this.refreshingInBackground ? (this.optimisticMove?.deltaDuffs ?? 0) : 0;
  }

  quotedAmountCredits: string | null = null;

  clearBackgroundRefresh(): boolean {
    const had = this.optimisticMove !== null || this.awaitingFinalProgress;
    if (!had) return false;
    this.awaitingFinalProgress = false;
    this.dismissedWhileRefreshing = false;
    this.optimisticMove = null;
    this.changed();
    return true;
  }

  /** A result that came while the sheet was hidden, not yet seen. */
  get unseen(): boolean {
    return !this.open && !this.running && !this.refreshingInBackground && (this.step === "done" || this.step === "refused");
  }

  get displayStep(): ShieldedStep | "confirmedRefreshing" | "checkActivity" | "balanceUnavailable" {
    if (this.refreshingInBackground) return "confirmedRefreshing";
    if (this.step !== "done" || this.progressId === undefined || this.progress?.status.kind === "done") return this.step;
    const result = this.result;
    const confirmed = result?.kind === "shield" ? result.outcome.state.kind === "applied" : result?.outcome.state === "done";
    if (!confirmed) return this.step;
    if (this.progress?.stage === "refreshShielded" && this.progress.status.kind === "pending") return "balanceUnavailable";
    return this.progressInterrupted ? "checkActivity" : "running";
  }

  /** The stages of the call: its request's, so Pay's unshield to a Dash address (`send`, an `out`
   * request) reports the steps of Transfer's move to the Dash wallet. */
  private get stages(): readonly MoveStage[] {
    return moveStages(this.request?.kind ?? this.kind);
  }

  get moveSteps(): MoveStep[] {
    if (this.step === "form" || this.step === "confirm" || !this.progress) return [];
    const { stage, status } = this.progress;
    if (status.kind === "running" && this.displayStep === "done") return [];
    return moveSteps(this.stages, stage, status);
  }

  private confirmedBalanceOf(result: ShieldedResult | null): string | undefined {
    if (result?.kind === "shield" && result.outcome.state.kind === "applied") return result.outcome.state.balance;
    if (result?.kind === "spend" && result.outcome.state === "done") return result.outcome.balance;
    return undefined;
  }

  private clearOptimisticAfterSettle(move: OptimisticShieldedMove | null) {
    if (!move) return;
    queueMicrotask(() => {
      if (this.optimisticMove === move) {
        this.optimisticMove = null;
        notifyOptimistic();
      }
    });
  }

  recordProgress(progress: MoveProgressUpdate) {
    if (this.check.heard(progress)) this.changed();
    if (progress.progressId !== this.progressId || !this.stages.includes(progress.stage)) return;
    const wasRefreshing = this.refreshingInBackground;
    this.progress = progress;
    if (this.awaitingFinalProgress && progress.stage === "refreshShielded" && (progress.status.kind === "done" || progress.status.kind === "pending")) {
      this.awaitingFinalProgress = false;
      const move = this.optimisticMove;
      if (progress.status.kind === "done") {
        const balance = this.confirmedBalanceOf(this.step === "done" ? this.result : null);
        if (this.dismissedWhileRefreshing && !this.open && balance !== undefined) {
          this.step = "form";
          this.result = null;
        }
        this.dismissedWhileRefreshing = false;
        shieldedSettled(balance !== undefined ? { walletId: this.walletId, balance } : undefined);
        this.clearOptimisticAfterSettle(move);
      } else {
        this.dismissedWhileRefreshing = false;
        this.optimisticMove = null;
        if (wasRefreshing) notifyOptimistic();
      }
      this.changed();
      return;
    }
    if (wasRefreshing !== this.refreshingInBackground) notifyOptimistic();
    this.changed();
  }

  moveEventsOverflowed() {
    if (this.progressId === undefined || this.progress?.status.kind === "done") return;
    const wasRefreshing = this.refreshingInBackground;
    this.progressInterrupted = true;
    if (this.awaitingFinalProgress) {
      this.awaitingFinalProgress = false;
      this.dismissedWhileRefreshing = false;
      this.optimisticMove = null;
    }
    if (wasRefreshing !== this.refreshingInBackground) notifyOptimistic();
    this.changed();
  }

  /** Opens the sheet for `kind`: at a fresh form, or where a running or unseen call is. */
  begin(kind: ShieldedKind) {
    this.decideFinish(false);
    this.open = true;
    if (this.refreshingInBackground) this.dismissedWhileRefreshing = false;
    if (!this.running && this.step !== "done" && this.step !== "refused") {
      this.kind = kind;
      this.step = "form";
      this.text = "";
      this.request = null;
      this.result = null;
      this.error = null;
      this.notice = null;
    }
    this.changed();
  }

  /** Pay's Review of a send from Shielded: the sheet opens at the confirm step of `request`. A running
   * or unseen call shows instead. */
  pay(request: Extract<ShieldedRequest, { kind: "send" | "out" }>, fromMax = false) {
    this.begin("send");
    if (this.running || this.step !== "form") return;
    this.fromMax = fromMax;
    this.next(request);
  }

  setText(text: string) {
    this.text = text;
    this.notice = null;
    this.changed();
  }

  /** Form → confirm for a request the screen has checked. */
  next(request: ShieldedRequest) {
    this.notice = null;
    this.request = request;
    this.step = "confirm";
    this.error = null;
    this.changed();
  }

  /** Back to the form; Pay's form is the page's, so a send's sheet closes. */
  back() {
    if (this.running) return;
    this.decideFinish(false);
    if (this.kind === "send") this.open = false;
    this.step = "form";
    this.error = null;
    this.notice = null;
    this.grants.cancel();
    this.changed();
  }

  /** Hides the sheet; a running call goes on and its result waits. A result seen is dropped. */
  close() {
    this.decideFinish(false);
    const seen = this.open && this.displayStep !== "running" && !this.refreshingInBackground;
    if (this.open && this.refreshingInBackground) this.dismissedWhileRefreshing = true;
    this.open = false;
    if (!this.running) {
      if (seen && (this.step === "done" || this.step === "refused")) this.step = "form";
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

  /** Drops a toasted pending outcome and closes the sheet, even if hidden while running, so
   * reopening never lands on an empty `done` view. */
  private dismissPending() {
    this.open = false;
    this.step = "form";
    this.result = null;
    this.grants.cancel();
    this.changed();
  }

  /** The open payment whose Finish looks up where its recipient receives now: its button is busy meanwhile. */
  looking: string | null = null;

  /** Where the user a payment to `address` was made to receives now: `same`, or what its review says of it. `dropped`
   * once nobody waits for it any more (`stopLooking`). */
  async lookUp(txid: string, user: Pick<TipRecipient, "identity" | "username">, address: string): Promise<ReceivesNow | "same" | "dropped"> {
    const look = (this.#look = {});
    this.looking = txid;
    this.changed();
    let timer!: ReturnType<typeof setTimeout>;
    const late = new Promise<undefined>((resolve) => (timer = setTimeout(() => resolve(undefined), LOOK_UP_MS)));
    const published = Promise.resolve(this.api.dashpayTipAddresses?.(this.walletId, user.identity, user.username)).catch(() => undefined);
    const now = await Promise.race([published, late]);
    clearTimeout(timer);
    if (this.#look !== look) return "dropped";
    this.stopLooking();
    if (!now) return "unread";
    if (now.shielded === address) return "same";
    return now.shielded ? "another" : "nowhere";
  }

  #look: object | null = null;

  /** The sheet or page that asked is left, or the flow is used for something else: the answer is not waited for. */
  stopLooking() {
    if (this.#look === null) return;
    this.#look = null;
    this.looking = null;
    this.changed();
  }

  /** Finishes the lock `txid` that was not applied: a grant of one duff (its one-time key), no confirm.
   * `recipientName`: the username a payment to `recipient` was sent to, which its result names. */
  async resume(txid: string, recipient?: string, paymentPlan?: string, recipientName?: string, payment?: FinishedPayment): Promise<void> {
    if (!!recipient !== !!paymentPlan) return;
    this.decideFinish(false);
    this.open = true;
    if (this.running) return this.changed();
    let receives = payment?.receives;
    const reviewed = (duffs: number | null, since: PaidSince | undefined, changed: boolean): FinishReview | undefined => {
      const { named } = payment!;
      return since || receives ? { duffs, since: since ?? null, ...(receives && { receives }), changed, named } : undefined;
    };
    let [seen, plan] = [payment && reviewed(payment.duffs, payment.since, false), paymentPlan];
    for (;;) {
      this.kind = "resume";
      this.step = seen ? "confirm" : "form";
      this.result = null;
      this.error = null;
      this.request = { kind: "resume", txid, ...(recipient && plan && { recipient, paymentPlan: plan, ...(recipientName && { recipientName }), ...(payment && { amountDuffs: payment.duffs }), ...(seen && { review: seen }) }) };
      this.changed();
      if (seen && !(await new Promise<boolean>((decide) => (this.#decide = decide)))) return;
      await this.run({ maxDuffs: 1, maxCredits: "0" });
      const step = (): ShieldedStep => this.step;
      if (!payment || step() !== "refused" || !isCode(this.error, SHIELDED_CODES.paidSince)) return;
      // What came after the payment has changed: it is reviewed again, with where they receive by now, or, with nothing left
      // to show, approved again. Until that is known nothing is said of it.
      const [asked, refusal, now] = [this.request, this.error as object, refusedFor(this.error)];
      if (payment.user && recipient && this.open && now && now.paymentPlan !== plan) {
        this.step = "running";
        this.error = null;
        this.changed();
        const looked = await this.lookUp(txid, payment.user, recipient);
        receives = looked === "same" ? undefined : looked === "dropped" ? "unread" : looked;
        if (this.request !== asked || step() !== "running") return;
      }
      if (!this.open || !now || now.paymentPlan === plan) {
        this.step = this.open ? "refused" : "form";
        this.error = this.open ? { ...refusal, code: SHIELDED_CODES.paidSinceUnread } : null;
        return this.changed();
      }
      // One whose details were missing may be the one that is known now, and a review that said nothing of later ones may
      // not have known them: then nothing was paid since the review.
      seen = reviewed(now.delivers, now.paidSince ?? undefined, !!seen?.since && !seen.since.unnamed && !!now.paidSince && now.paidSince.count > seen.since.count);
      plan = now.paymentPlan;
      if (!seen) this.grants.name(payment.named);
    }
  }

  /** What the user decides at a Finish's review. */
  #decide: ((go: boolean) => void) | null = null;

  /** The review's "Finish payment", or its "Go back" (closing it is the same). */
  decideFinish(go: boolean) {
    this.stopLooking();
    const decide = this.#decide;
    this.#decide = null;
    if (!decide) return;
    if (go && this.request?.kind === "resume" && this.request.review) this.grants.name(this.request.review.named);
    if (!go) {
      this.open = false;
      this.step = "form";
      this.changed();
    }
    decide(go);
  }

  /** A quiet finish running (`finishQuietly`): the user's own calls wait for it, nothing else shows it. */
  private quiet: Promise<unknown> | null = null;

  get quietRunning(): boolean {
    return this.quiet !== null;
  }

  /** The flow is the user's now (a call, its sheet, a result not seen yet): no quiet finish starts. */
  get quietBlocked(): boolean {
    return this.running || this.quiet !== null || this.open || this.unseen;
  }

  /** The wallet's own finish of the lock `txid`, with no sheet and no prompt: `resume`'s call under
   * a grant the vault issues with no credential. `needsUser` where it would ask (the pending line's
   * Finish then asks), `busy` while the flow is the user's. Leaves the flow's step, result and
   * `running` alone; the user's own calls wait for it. Only a call that ran settles. */
  finishQuietly(txid: string): Promise<QuietFinish<ShieldOutcome>> {
    if (this.quietBlocked) return Promise.resolve({ kind: "busy" });
    const call = quietResume(this.grants, this.walletId, (grantId) => this.api.resumeShield(this.walletId, txid, grantId), shieldedSettled);
    this.quiet = call;
    this.changed();
    return call.finally(() => {
      this.quiet = null;
      this.changed();
    });
  }

  /** The rest of the unfinished move `id`, under a grant of exactly what is left of its reviewed total
   * (`remainingCredits`, the engine's figure): with no prompt (`quiet`, a grant the vault issues with no
   * credential, `needsUser` where it would ask), or the user's Finish, which asks. Waits for the flow's
   * own calls; `busy` while the flow is the user's for a quiet one. */
  async finishMove(id: string, remainingCredits: string, quiet: boolean, to?: string, named?: NamedRequest): Promise<QuietFinish<ShieldedMoveOutcome>> {
    if (quiet && this.quietBlocked) return { kind: "busy" };
    while (this.quiet) await this.quiet.catch(() => undefined);
    const purpose = platformOp({ maxDuffs: 0, maxCredits: remainingCredits });
    const run = async (): Promise<QuietFinish<ShieldedMoveOutcome>> => {
      if (quiet) return quietResume(this.grants, this.walletId, (g) => this.api.shieldedMoveFinish(this.walletId, id, g), shieldedSettled, purpose);
      try {
        const got = await this.grants.withGrant(purpose, this.walletId, (g: AuthGrant) => this.api.shieldedMoveFinish(this.walletId, id, g.id), undefined, to, named);
        return got ? { kind: "ran", outcome: got.value } : { kind: "needsUser" };
      } catch (error) {
        return { kind: "refused", error, ran: true };
      } finally {
        shieldedSettled();
      }
    };
    const call = run();
    this.quiet = call;
    this.changed();
    try {
      const got = await call;
      // A Finish that moved credits to Platform: the address balance is read now, as a done move's is.
      if (got.kind === "ran" && got.outcome.view.to === "platform" && BigInt(got.outcome.view.movedCredits) > 0n) this.readPlatform();
      return got;
    } finally {
      this.quiet = null;
      this.changed();
    }
  }

  /** Stops the move `id`: no transition of it runs again, and what is left stays in Shielded. */
  async dismissMove(id: string): Promise<unknown> {
    const view = await this.api.shieldedMoveDismiss(this.walletId, id);
    shieldedSettled();
    return view;
  }

  /** Confirm: the quote's grant, then the call (one at a time). `confirmUnrecorded`: the user
   * confirmed going on while the wallet holds a spend whose record was lost (DEC-1057). */
  async run(grant: GrantRequest, confirmUnrecorded = false, coinSet?: string, optimistic?: OptimisticShieldedMove | null, reviewed?: ReviewedMove): Promise<void> {
    // What the press that starts this named, taken before anything else is awaited.
    const named = this.grants.pressed();
    // A quiet finish of the wallet's own runs first: the call waits for it, never beside it.
    while (this.quiet) await this.quiet.catch(() => undefined);
    const request = this.request;
    if (this.running || request === null) return;
    let ran = false;
    let sent: ReturnType<typeof shieldSending> | null = null;
    const atStart = outsideOf(this.walletId);
    const generationAtStart = atStart.generation;
    const outsideAtStart = outsideBusy(atStart);
    this.running = true;
    this.error = null;
    this.notice = null;
    this.progressId = undefined;
    this.progress = null;
    this.progressInterrupted = false;
    this.optimisticMove = optimistic !== undefined ? optimistic : defaultOptimisticMove(request);
    // A Max add credits what its drain leaves, not its quote: no amount is said for it.
    this.quotedAmountCredits = request.kind === "add" && request.all ? null : (this.optimisticMove?.amountCredits ?? null);
    this.dismissedWhileRefreshing = false;
    this.awaitingFinalProgress = false;
    this.changed();
    try {
      const purpose = request.kind === "resume" && request.paymentPlan ? { kind: "shieldPayment" as const, maxDuffs: 1, plan: request.paymentPlan, ...(request.review && { handsOver: true }) } : { ...platformOp(grant), ...paysOut(request) };
      const got = await this.grants.withGrant(purpose, this.walletId, async (g: AuthGrant) => {
        if (request.kind === "send" && request.tip) {
          await verifyTip(this.api, this.walletId, request.tip, request.to);
        }
        ran = true;
        if (request.kind === "add") sent = shieldSending(this.walletId, this.optimisticMove?.deltaDuffs ?? request.duffs);
        this.step = "running";
        if (moveStages(request.kind).length) this.progressId = crypto.getRandomValues(new Uint32Array(1))[0];
        this.check.begin(this.progressId);
        this.changed();
        return this.call(request, g.id, confirmUnrecorded, coinSet, reviewed);
      }, undefined, undefined, named);
      if (got) {
        this.result = got.value;
        this.step = "done";
        if (request.kind === "toPlatform" && got.value.kind === "spend" && got.value.outcome.state === "done") this.readPlatform();
      } else if (request.kind === "resume") {
        // A cancelled passphrase: there is no form to go back to.
        this.open = false;
        this.step = "form";
      } else this.step = "confirm";
    } catch (e) {
      const ended = this.ownMove && this.open ? this.check.ended(e, balanceMoved) : undefined;
      if (ended !== undefined) {
        // Nothing was signed: the approval is gone, what was typed stays.
        this.notice = ended;
        this.step = ended === "changed" ? "form" : "confirm";
      } else {
        this.error = e;
        this.step = "refused";
      }
      if (isCode(e, SHIELDED_CODES.spendRefused)) toastTransferFailure();
    } finally {
      const hadOptimistic = this.optimisticDeltaDuffs !== 0;
      const move = this.optimisticMove;
      const result = this.step === "done" ? this.result : null;
      const latestProgress = this.progress as MoveProgressUpdate | null;
      const confirmedBalance = this.confirmedBalanceOf(result);
      const waitingOnRefreshEvent =
        this.progressId !== undefined &&
        confirmedBalance !== undefined &&
        !this.progressInterrupted &&
        latestProgress?.stage === "refreshShielded" &&
        latestProgress.status.kind === "running";
      const progressSettled = this.progressId !== undefined && latestProgress?.status.kind === "done";
      // A done or applied result is Platform's confirmation, whichever of it and its progress came first.
      // A spend outside the sheet that began or ended since, runs now, ran when this move began, or
      // ended after its baseline was read is not in that baseline.
      const outside = outsideOf(this.walletId);
      const baseFresh = estimates.has(this.walletId) || outside.endedAt === 0 || (move?.baselineReadAt ?? 0) > outside.endedAt;
      if (confirmedBalance !== undefined && !outsideAtStart && !outsideBusy(outside) && outside.generation === generationAtStart && baseFresh) stackEstimate(this.walletId, move);
      else if (confirmedBalance !== undefined) dropEstimate(this.walletId);
      // A move that ran but is not confirmed may land later: no estimate can say what it did.
      else if (ran) dropEstimate(this.walletId);
      (sent as ReturnType<typeof shieldSending> | null)?.(result?.kind === "shield" ? result.outcome : null);
      this.running = false;
      if (waitingOnRefreshEvent) {
        this.awaitingFinalProgress = true;
        if (ran) shieldedSettled();
      } else {
        this.awaitingFinalProgress = false;
        const verifiedBalance = progressSettled ? confirmedBalance : undefined;
        if (this.dismissedWhileRefreshing && !this.open && verifiedBalance !== undefined) {
          this.step = "form";
          this.result = null;
        }
        this.dismissedWhileRefreshing = false;
        if (ran) shieldedSettled(verifiedBalance !== undefined ? { walletId: this.walletId, balance: verifiedBalance } : undefined);
        if (hadOptimistic && verifiedBalance !== undefined) {
          this.clearOptimisticAfterSettle(move);
        } else {
          this.optimisticMove = null;
          if (hadOptimistic) notifyOptimistic();
        }
      }
      const shownResult = this.step === "done" ? this.result : null;
      if (shownResult?.kind === "spend" && shownResult.outcome.state === "pending" && pendingSpendOutcome(shownResult.outcome.pendingReason) === null) {
        toastPendingShieldedSpend(shownResult.outcome.pendingDispatch, () => this.dismissPending());
      } else if (shownResult?.kind === "shield" && shownResult.outcome.state.kind === "proofWaiting") {
        toastPendingTransfer(shownResult.outcome.pendingDispatch, () => this.dismissPending());
      } else this.changed();
    }
  }

  /** The Platform address a done move credited is read now, not at the next pass: Home's total
   * follows it. A failed read changes nothing of the move. */
  private readPlatform() {
    this.api.platformAddressesSync(this.walletId).then(() => shieldedSettled(), () => undefined);
  }

  private async call(r: ShieldedRequest, grant: string, confirmUnrecorded: boolean, coinSet?: string, reviewed?: ReviewedMove): Promise<ShieldedResult> {
    switch (r.kind) {
      case "add":
        return { kind: "shield", outcome: await this.api.shieldFromCore(this.walletId, fundAmount(r, coinSet), grant, this.progressId) };
      case "resume":
        return { kind: "shield", outcome: await this.api.resumeShield(this.walletId, r.txid, grant) };
      case "send":
        return { kind: "spend", outcome: await this.api.shieldedSend(this.walletId, r.to, r.credits, r.memo, grant, confirmUnrecorded, r.tip ? shieldPayee(r.tip) : null, r.acceptEarlier ?? []) };
      case "out":
        // Pay's send to a Dash address is one transition; Transfer's move to the wallet's own takes as many as it needs.
        if (r.to) return { kind: "spend", outcome: await this.api.unshieldToCore(this.walletId, r.credits, r.to, grant, confirmUnrecorded, this.progressId, "own") };
        return { kind: "spend", outcome: moveSpend(await this.api.shieldedMove(this.walletId, "core", r.credits, grant, confirmUnrecorded, this.progressId, undefined, "own", reviewed)) };
      case "toPlatform":
        return { kind: "spend", outcome: moveSpend(await this.api.shieldedMove(this.walletId, "platform", r.credits, grant, confirmUnrecorded, this.progressId, undefined, "own", reviewed)) };
    }
  }
}

/** The payment to someone else `r` is, for its grant to name; a move of the wallet's own is none. */
function paysOut(r: ShieldedRequest): { to?: PlatformPaymentTarget } {
  if (r.kind === "send") return { to: { kind: "shielded", to: r.to, credits: r.credits } };
  return r.kind === "out" && r.to ? { to: { kind: "core", to: r.to, credits: r.credits } } : {};
}

const flows = new Map<string, ShieldedFlow>();

export function recordMoveProgress(event: MoveProgressEvent) {
  flows.get(event.walletId)?.recordProgress(event);
}

export function moveEventsOverflowed() {
  for (const flow of flows.values()) flow.moveEventsOverflowed();
}

/** The wallet's shielded flow, created on first use and kept while the app runs. */
export function shieldedFor(api: ShieldedApi, walletId: string): ShieldedFlow {
  let f = flows.get(walletId);
  if (!f) {
    f = new ShieldedFlow(api, walletId);
    flows.set(walletId, f);
  }
  return f;
}

/** The Shielded balance a wallet's confirmed moves leave, while the engine's figure lacks their change
 * or new notes: each move stacks its delta on the one before, and `settledAt` (ms) is the last move's. */
export interface ShieldedEstimate {
  duffs: number;
  settledAt: number;
}

const estimates = new Map<string, ShieldedEstimate>();

export function shieldedEstimate(walletId: string): ShieldedEstimate | null {
  return estimates.get(walletId) ?? null;
}

/** A confirmed `move`: the estimate from before it (or its own baseline) plus its delta. */
function stackEstimate(walletId: string, move: OptimisticShieldedMove | null) {
  if (!move || move.deltaDuffs === 0) return;
  const base = estimates.get(walletId)?.duffs ?? move.baselineDuffs;
  if (base === undefined) return;
  estimates.set(walletId, { duffs: Math.max(0, base + move.deltaDuffs), settledAt: Date.now() });
  notifyOptimistic();
}

function dropEstimate(walletId: string) {
  if (estimates.delete(walletId)) notifyOptimistic();
}

/** Per wallet: how many Shielded spends outside the sheet's flow began or ended (`generation`), how
 * many calls are still running (`running`), when the last one ended (`endedAt`, ms), and the
 * registrations paid from Shielded whose funding has not spent yet (`registrations`: draft → when
 * it was first known). */
interface OutsideSpends {
  generation: number;
  running: number;
  endedAt: number;
  registrations: Map<string, number>;
}
const outsideSpends = new Map<string, OutsideSpends>();

function outsideOf(walletId: string): OutsideSpends {
  let o = outsideSpends.get(walletId);
  if (!o) outsideSpends.set(walletId, (o = { generation: 0, running: 0, endedAt: 0, registrations: new Map() }));
  return o;
}

const outsideBusy = (o: OutsideSpends) => o.running > 0 || o.registrations.size > 0;

function outsideEnded(walletId: string, o: OutsideSpends) {
  o.generation += 1;
  o.endedAt = Date.now();
  // Its quotes and status read before it: read again.
  shieldedSettled();
  dropEstimate(walletId);
}

/** A registration paid from Shielded spends in its background run, after its start or resume
 * returned: it counts as an outside spend until a read of its row shows the funding past. */
export function shieldedRegistrationStarted(walletId: string, draft: string) {
  const o = outsideOf(walletId);
  if (!o.registrations.has(draft)) o.registrations.set(draft, Date.now());
  o.generation += 1;
  dropEstimate(walletId);
}

/** The wallet's registration rows as read at `takenAt` (ms): a Shielded-funded row before its
 * funding spent (an engine re-run's too) counts as an outside spend; one past it, or gone from a
 * read taken after it was known, no longer does. */
export function noteShieldedRegistrations(
  walletId: string,
  rows: readonly { draft: string; fromShielded: boolean; fundsCommitted: boolean; phase: string }[],
  takenAt: number,
) {
  const o = outsideOf(walletId);
  let ended = false;
  const seen = new Set<string>();
  for (const r of rows) {
    seen.add(r.draft);
    const unspent = r.fromShielded && !r.fundsCommitted && r.phase !== "done" && r.phase !== "failed";
    if (unspent && !o.registrations.has(r.draft)) {
      o.registrations.set(r.draft, takenAt);
      o.generation += 1;
      dropEstimate(walletId);
    } else if (!unspent && o.registrations.delete(r.draft)) ended = true;
  }
  for (const [draft, knownAt] of o.registrations) {
    if (!seen.has(draft) && takenAt > knownAt && o.registrations.delete(draft)) ended = true;
  }
  if (ended) outsideEnded(walletId, o);
}

/** A Shielded spend made outside the sheet's flow (a top-up, a contact payment, a registration paid from
 * Shielded) is in no estimate: it drops the wallet's estimate, and a sheet move running beside it or
 * started while it runs drops instead of stacking on a baseline that still counts its notes. Home then
 * shows the engine's figure, which never over-reports. Returns its end, for when the spend's call returns. */
export function startOutsideShieldedSpend(walletId: string): () => void {
  const o = outsideOf(walletId);
  o.generation += 1;
  o.running += 1;
  dropEstimate(walletId);
  let ended = false;
  return () => {
    if (ended) return;
    ended = true;
    o.running -= 1;
    outsideEnded(walletId, o);
  };
}

/** `fn`, as a Shielded spend outside the sheet's flow. */
export function outsideShieldedSpend<T>(walletId: string, fn: () => Promise<T>): Promise<T> {
  const end = startOutsideShieldedSpend(walletId);
  return Promise.resolve().then(fn).finally(end);
}

/** A sync read taken at `takenAt` (ms) says the pass after the wallet's last move ended. */
export function endShieldedRefresh(walletId: string, takenAt: number) {
  const estimate = estimates.get(walletId);
  if (estimate && takenAt > estimate.settledAt) dropEstimate(walletId);
}

/** Tests: forget every flow (a fresh app). */
export function resetShielded() {
  flows.clear();
  estimates.clear();
  forgetShieldMoves();
  outsideSpends.clear();
  notifyOptimistic();
}
