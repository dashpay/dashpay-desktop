// Pay ▸ To a contact ▸ From (C-funding D-C5, P13–P16): the Dash wallet, Mixed, the Shielded balance
// or the Platform balance, each with its balance and, when it cannot pay, its one reason. The form
// starts on the wallet's own choice, Shielded first (sendFunds.ts), or where Shielded can't pay on a source
// that can (defaultSource.ts), and does not keep a choice (P16). A non-Core
// source is one engine call (`contactPayQuote`, then `contactPay` under a `platformOp` grant the quote sizes);
// its flow is kept per contact while the app runs, so leaving Pay while it runs keeps its result.

import { createElement, type ReactNode } from "react";
import type { Backend } from "../../api/backend";
import { isAppError } from "../../api/backend";
import type { AppError, AuthGrant, CoinJoinStatus, ContactActivityItem, ContactPayOutcomeInfo, ContactPayQuoteInfo, LockResolutionName, NetworkInfo, PaymentLockInfo, PaymentSourceName, PlatformActivity, UiSettings } from "../../api/generated/types";
import { ui } from "../../app/ui";
import { isExperimentalEnabled } from "../../settings/experimental";
import { SHIELDED_CODES, type RefusalMasks } from "../../api/pending";
import type { ShieldedHold } from "../../api/queries";
import type { PoolReading } from "../../format/homeBalance";
import { t } from "../../i18n";
import { failureText, Model } from "../../onboarding/model";
import { ofBalance } from "../../transfer/ofBalance";
import { isHeldOp, moveErrorText, onMoveSettledNotify } from "../../platform/move";
import { recipientText } from "../../platform/send";
import { outsideShieldedSpend, shieldedErrorText } from "../../shielded/flow";
import { SHIELDED_SPENDS_COPY } from "../../shielded/spends";
import { GrantModel, namedElsewhere, PAYMENT_PROMPT } from "../../tools/grant";
import type { StepSummary } from "../../components/stepSummary";
import { platformHoldText } from "../../api/platformHold";
import type { CoinChoice } from "./model";
import { nextMove, pairNote, pairRoute, type SendDest } from "./sendMatrix";
import { kindFrom, knownContact, publishedKinds, type Published } from "../../dashpay/tips";
import { routeOf } from "../../transfer/model";

export type PaySource = PaymentSourceName | "mixed";

/** The sources this build's engine pays a contact from. */
export const LIVE_SOURCES: ReadonlySet<PaySource> = new Set<PaySource>(["core", "shielded", "platform"]);

const MAINNET_SOURCES: ReadonlySet<PaySource> = new Set<PaySource>(["core", "shielded"]);

export const liveSources = (
  network: NetworkInfo["kind"] | Pick<NetworkInfo, "kind" | "dirName">,
  prefs: Pick<UiSettings, "experimentalOverrides"> = ui.get().prefs,
): ReadonlySet<PaySource> => {
  const info = typeof network === "string" ? { kind: network } : network;
  return isExperimentalEnabled(prefs, info, "platformContactPayment") ? LIVE_SOURCES : MAINNET_SOURCES;
};

/** What Pay offers from any coins (Max and the available line): while the mixer runs, no more than
 * the Dash wallet row, which leaves out the funds Home shows set aside as Mixing. */
export const plainOffer = (available: number | undefined, coins: CoinChoice, pool: number | undefined, mixer: CoinJoinStatus["state"] | undefined): number | undefined =>
  available !== undefined && pool !== undefined && coins === "any" && mixer !== undefined && mixer !== "idle" ? Math.min(available, pool) : available;

/** The Dash wallet row's amount: the hand-picked coins' `available` under coin control, else the plain pool. */
export const coreRowDuffs = (handPicked: boolean, available: number | undefined, pool: number | undefined): number | undefined => (handPicked ? available : pool);

export interface FromInputs {
  /** What the Dash wallet can spend, in duffs; `undefined` while unread. */
  coreDuffs: number | undefined;
  mixedDuffs?: number;
  /** What Mixed can send (`maxSpendable` of the fully mixed coins); `undefined` while unread or failed. */
  mixedAvailable?: number;
  /** The read of `mixedAvailable` failed. */
  mixedFailed?: boolean;
  /** CoinJoin coins held after a mixing session (`heldFromMixing`): counted in Mixed, never sent from it. */
  mixedHeld?: number;
  recipientPool?: "platform" | "shielded";
  /** Platform pays the recipient's Platform address no more: no balance reaches it, and no move comes first. */
  platformEnded?: boolean;
  directAddress?: boolean;
  /** The recipient is a username, paid at an address they publish: each balance pays its own kind of
   * address, so a row whose kind they do not publish names the balance that pays them. */
  payUser?: Published;
  /** The typed address's kind, once read: every source can be picked for it, and a pair this form
   * does not send says which move comes first (sendMatrix.ts). */
  dest?: SendDest;
  shielded: PoolReading;
  platform: PoolReading;
  /** Duffs with the unit. */
  amount: (duffs: number) => string;
  discreet: boolean;
  /** Review accepts the payee's request too: that payment is the Dash wallet's. */
  acceptsToo: boolean;
  /** What payments that may still go through hold of the Shielded balance. */
  shieldedHold?: ShieldedHold | null;
  live?: ReadonlySet<PaySource>;
  /** Shielded hasn't answered yet, as during a restored wallet's first scan. */
  shieldedSyncs?: boolean;
  /** This build cannot spend from Shielded (shielded/spends.ts). */
  shieldedSpendsOff?: boolean;
  /** What one payment from Shielded can take, in duffs, when it can't take every note; unset: all. */
  shieldedMost?: number | null;
  /** What of Home's Dash figure `coreDuffs` leaves out, in words (format/spendable.ts `coreGapText`). */
  coreGap?: string | null;
  /** What is in CoinJoin ("2.22 in CoinJoin"), said apart from `coreGap` on a phone, beside its action. */
  coreGapCoinJoin?: string | null;
  /** The source chosen now: Mixed stays listed while it is the choice, even with nothing to spend. */
  chosen?: PaySource;
  /** The compact layout: there Mixed is listed only while it can send something. */
  compact?: boolean;
}

export interface FromRow<S extends string = PaySource> {
  source: S;
  label: string;
  /** The balance with its unit; `null` while unread or in discreet mode. */
  balance: string | null;
  /** The balance in duffs; `undefined` while unread. */
  duffs?: number;
  /** Said in the balance's place while it is unread. */
  waits?: string;
  /** Listed, but not to be picked yet. */
  off?: boolean;
  /** Why this source cannot pay now; `null` when it can. It stays selectable all the same: a
   * picked row with a reason holds Review and says it. */
  reason: string | null;
  detail?: string;
  /** A phone's row takes a second line for a long `detail` instead of cutting it. */
  wraps?: boolean;
  /** What is in CoinJoin ("2.22 in CoinJoin"): the row offers the action that frees it beside it. */
  freeable?: string;
  /** The Transfer move that comes first when this source pays the recipient through another balance. */
  next?: ReturnType<typeof nextMove>;
}

const LABEL: Record<PaySource, string> = {
  get core() {
    return t("pay.contact.from.core");
  },
  get mixed() {
    return t("home.pools.mixed.title");
  },
  get shielded() {
    return t("pay.contact.from.shielded");
  },
  get platform() {
    return t("pay.contact.from.platform");
  },
};

export const sourceLabel = (source: PaySource): string => LABEL[source];

/** Why Mixed cannot pay, or `null`: no reason while what it can send is unread. A balance that none
 * of it can send says why, rather than that there are no mixed funds. */
function mixedUnsendable(duffs: number, available: number | undefined, failed = false, held = 0): string | null {
  if (available !== undefined && available > 0) return null;
  if (duffs === 0) return t("pay.contact.from.mixedEmpty");
  if (available === undefined) return failed ? t("pay.contact.from.mixedUnread") : null;
  return held > 0 ? t("pay.contact.from.mixedHeld") : t("pay.contact.from.mixedBusy");
}

/** Whether Mixed is a row. A phone lists it only while it can send something, its read failed (it says why), its
 * balance waits on that read, or it is the choice: never as "Mixed 0.00", nor as coins held after mixing that it
 * cannot send (those are in CoinJoin, said beside their action under the Dash wallet). A window lists it always. */
const mixedListed = (i: FromInputs): boolean =>
  i.mixedDuffs !== undefined &&
  (!i.compact || i.chosen === "mixed" || !!i.mixedFailed || (i.mixedAvailable ?? 0) > 0 || (i.mixedAvailable === undefined && i.mixedDuffs > 0));

/** What Pay's figure for one payment from Shielded is the most of: a payment to a contact or to a Dash
 * address is a withdrawal to Core (`pool::unshield_plan`), with its document fee and bounds; one to a
 * Shielded address is a send. */
export function shieldedMostKind(contact: boolean, route: string | undefined): "core" | "send" {
  return contact || route === "core" ? "core" : "send";
}

/** One row per source in the design order. */
export function fromRows(i: FromInputs): FromRow[] {
  const live = i.live ?? LIVE_SOURCES;
  const shown = (duffs: number | undefined) => (duffs === undefined || i.discreet ? null : i.amount(duffs));
  const routed = (source: PaySource): { reason: string | null; next?: FromRow["next"] } => {
    if (i.payUser) {
      const to = publishedKinds(i.payUser)[0];
      if (to === undefined || kindFrom(source, i.payUser) !== null) return { reason: null };
      if (to === "platform" && i.platformEnded) return { reason: recipientText("old_address") };
      if (source === "mixed") return { reason: to === "platform" ? t("pay.route.moveFirst.mixedToPlatform") : t("dashpay.tips.payFrom", { balance: LABEL[to] }), next: "mixedToShielded" };
      const move = routeOf(source, to);
      return { reason: t("dashpay.tips.payFrom", { balance: LABEL[to] }), next: move === "unsupported" ? null : move };
    }
    if (!i.directAddress || i.dest === undefined) return { reason: null };
    const route = pairRoute(source, i.dest);
    if (i.dest === "platform" && i.platformEnded && source !== "platform") return { reason: recipientText("old_address") };
    const reason = pairNote(route, LABEL[source]);
    return reason === null ? { reason } : { reason, next: nextMove(route) };
  };
  const poolReason = (source: "shielded" | "platform", duffs: number | undefined): string | null => {
    const route = routed(source).reason;
    if (route !== null) return route;
    if (source === "shielded" && i.shieldedSpendsOff) return SHIELDED_SPENDS_COPY.source;
    if (!i.directAddress && !live.has(source)) return t("pay.contact.from.notOffered");
    if (i.acceptsToo) return t("pay.contact.from.acceptsToo");
    if (duffs !== 0) return null;
    return source === "shielded" && i.shieldedHold ? t("pay.contact.from.shieldedHeld") : t("pay.contact.from.empty");
  };
  const pool = (source: "shielded" | "platform", reading: PoolReading): FromRow => {
    const duffs = typeof reading === "number" ? reading : reading === "absent" ? 0 : undefined;
    const most = source === "shielded" && !i.discreet && duffs !== undefined ? (i.shieldedMost ?? null) : null;
    // A figure read before the balance fell says nothing about it.
    const balance = most !== null && duffs !== undefined && most < duffs ? ofBalance(i.amount, most, duffs) : shown(duffs);
    const waits = source === "shielded" && i.shieldedSyncs ? t("shell.sync.items.syncing") : undefined;
    return { source, label: LABEL[source], balance, duffs, reason: poolReason(source, duffs), waits, next: routed(source).next };
  };
  const coreRoute = routed("core");
  const mixedRoute = routed("mixed");
  const coreReason = coreRoute.reason;
  const mixedReason = mixedRoute.reason ?? (i.mixedDuffs === undefined ? null : mixedUnsendable(i.mixedDuffs, i.mixedAvailable, i.mixedFailed, i.mixedHeld));
  const mixedDetail = !mixedReason && !i.discreet && i.mixedAvailable !== undefined && i.mixedAvailable !== i.mixedDuffs
    ? t("pay.contact.from.mixedAvailable", { amount: i.amount(i.mixedAvailable) })
    : undefined;
  return [
    { source: "core", label: LABEL.core, balance: shown(i.coreDuffs), duffs: i.coreDuffs, reason: coreReason, ...(i.coreGap && { detail: i.coreGap }), ...(i.coreGapCoinJoin && { freeable: i.coreGapCoinJoin }), next: coreRoute.next },
    ...(mixedListed(i) ? [{ source: "mixed" as const, label: LABEL.mixed, balance: shown(i.mixedDuffs), duffs: i.mixedAvailable, reason: mixedReason, detail: mixedDetail, next: mixedRoute.next }] : []),
    pool("shielded", i.shielded),
    pool("platform", i.platform),
  ];
}

/** Why the chosen source cannot pay now, or `null`. The form never moves a choice to another
 * source by itself: a balance that empties or is read late holds Review with this reason. */
export const chosenReason = (rows: readonly FromRow[], chosen: PaySource): string | null => rows.find((r) => r.source === chosen)?.reason ?? null;

/** The payee's name as typed. A contact with no alias is shown under its username. */
const ownName = (name: string) => createElement("span", { className: "verbatim" }, name);

/** What leaves the balance in all: the amount and the quoted Platform fee (the engine takes the fee
 * on top, D-C5). `credit` formats credits with the unit. */
export function totalText(quote: ContactPayQuoteInfo, contact: string, credit: (credits: string) => string): ReactNode {
  return t.rich("pay.contact.from.total", { ...totalParts(quote, credit), contact: ownName(contact) });
}

/** `totalText` as plain words. */
export const totalWords = (quote: ContactPayQuoteInfo, contact: string, credit: (credits: string) => string): string => t("pay.contact.from.total", { ...totalParts(quote, credit), contact });

const totalParts = (quote: ContactPayQuoteInfo, credit: (credits: string) => string) => ({
  total: credit(String(BigInt(quote.credits) + BigInt(quote.feeCredits))),
  source: sourceLabel(quote.source),
  amount: credit(quote.credits),
  fee: credit(quote.feeCredits),
});

/** Whether a Shielded refusal for too little is the hold's: what is held would cover the shortfall. */
const heldShort = (e: AppError, hold: ShieldedHold | null): boolean =>
  hold !== null && e.data?.kind === "credits" && BigInt(e.data.needed) <= BigInt(e.data.available) + BigInt(hold.credits);

/** A quote's or a payment's refusal, as the D-C5 Copy table says it. `credits` is what was asked;
 * `hold` what payments that may still go through hold of the Shielded balance. */
export function fromErrorText(e: unknown, credits: string | null, amount: (credits: string) => string, hold: ShieldedHold | null = null, masks?: RefusalMasks): string {
  const held = platformHoldText(e);
  if (held) return held;
  if (!isAppError(e)) return failureText(e);
  if (e.code === SHIELDED_CODES.insufficientFunds && heldShort(e, hold)) return t("pay.contact.from.shieldedHeld");
  if (e.code.startsWith("shielded.")) return shieldedErrorText(e, amount, (d) => amount(String(BigInt(d) * 1000n)), "out", false, false, false, false, masks);
  switch (e.code) {
    case "credits.withdrawal_out_of_range":
      if (e.data?.kind === "creditRange" && credits !== null && BigInt(credits) < BigInt(e.data.min)) return t("pay.contact.from.belowMinimum", { min: amount(e.data.min) });
      return moveErrorText(e, amount, undefined, undefined, masks);
    case "credits.move_pending":
      return t("pay.contact.from.movePending");
    case "platform.feature_off":
      return t("pay.contact.from.notOffered");
    case "contact.payment_locked":
      return t("pay.contact.banner.paymentLock");
    case "platform.grant_invalid":
      return t("pay.error.grantInvalid");
    default:
      return moveErrorText(e, amount, undefined, undefined, masks);
  }
}

/** What the result says of an outcome. */
export function outcomeText(state: ContactPayOutcomeInfo["state"], name: string): { title: string; text: ReactNode } {
  switch (state) {
    case "sent":
      return { title: t("pay.result.title.sent"), text: t.rich("pay.contact.from.sent", { name: ownName(name) }) };
    case "pending":
      return { title: t("pay.result.title.unknown"), text: t("pay.contact.from.unknown") };
    case "notSent":
      return { title: t("pay.result.title.failed"), text: t("pay.contact.from.notSent") };
  }
}

export type ContactPayApi = Pick<Backend, "contactPay" | "platformActivity" | "dashpayContact" | "contactActivity" | "authorize" | "revokeGrant" | "lockStatus" | "paymentAuthentication" | "unlock" | "unlockMixingOnly">;

/** `lost`: the call failed after it was sent, without a definitive refusal: it may have paid. */
export type FromStep = "confirm" | "running" | "done" | "refused" | "lost";

/** Codes that say the payment may already be out: the engine could not confirm its outcome. A
 * Shielded payout refused for the pool's note floor is held by the engine unless its journal proves
 * the spend never went out (shielded_payout.rs). */
const MAYBE_OUT: ReadonlySet<string> = new Set(["internal", "platform.broadcast_unknown", "platform.will_be_sent", SHIELDED_CODES.poolTooSmall]);

/** A refusal the engine answered before anything was signed (every coded refusal but `MAYBE_OUT`'s). */
const definitive = (e: unknown) => isAppError(e) && !MAYBE_OUT.has(e.code);

/** The longest a payment waits for the list of the ones before it. */
const LIST_WAIT_MS = 5000;

/** One payment from a balance: the grant the quote sizes, then `contactPay` (one call at a time). */
export class ContactPayFlow extends Model {
  step: FromStep = "confirm";
  outcome: ContactPayOutcomeInfo | null = null;
  /** A payment whose reply was lost: the contact stays held, after the sheet closes too, until a
   * read taken after the loss settles it (`reconcile`, `reconcileShielded`). `source`: the balance it
   * paid from. `known`: the payout rows to this contact the last read before the attempt listed (none
   * of them is this payment); `null` when there was no such read, and then a row from `since` on
   * (seconds) counts. `lostAt`: when the reply was lost (ms). */
  unresolved: { source: PaymentSourceName; known: ReadonlySet<string> | null; since: number; lostAt: number } | null = null;
  /** How a lost reply settled, while its result is still the one shown (`step` "lost"). */
  settled: Exclude<LockResolutionName, "unknown"> | null = null;
  error: unknown = null;
  running = false;
  /** A read for `recheck` is running. */
  checking = false;
  readonly grants: GrantModel;

  constructor(
    private readonly api: ContactPayApi,
    readonly walletId: string,
    readonly identity: string,
    readonly contact: string,
  ) {
    super();
    this.grants = new GrantModel(api);
    this.grants.prompt = PAYMENT_PROMPT;
    this.grants.subscribe(() => this.changed());
  }

  /** Settles a lost reply from a Platform activity read that started at `startedAt` (ms): a payout
   * to this contact since the attempt that is done was sent, and one that failed and can no longer
   * land, or none at all, was not (the engine records a payout before it signs). While one may
   * still land, or the read started before the loss or failed, the contact stays held: `null`. */
  reconcile(rows: readonly PlatformActivity[] | null | undefined, startedAt: number): Exclude<LockResolutionName, "unknown"> | null {
    const u = this.unresolved;
    if (u === null || u.source !== "platform" || !rows || startedAt < u.lostAt) return null;
    const mine = rows.filter((r) => this.isMine(r) && (u.known ? !u.known.has(r.id) : r.at >= u.since));
    if (mine.some(isHeldOp)) return null;
    return this.settle(mine.some((r) => r.state === "done") ? "sent" : "notSent");
  }

  /** Settles a lost Shielded reply from reads that started at `startedAt` (ms): the contact's lock
   * and its payments (Shielded payouts are never Platform activity). The engine claims the lock
   * before anything is signed and keeps it while the payout may still land, so while it holds, so
   * does the form. With the lock gone, a payout row the read before the attempt did not list was
   * sent, and none was not (a payout never sent is left out of the contact's payments). A failed
   * read, or one started before the loss, settles nothing: `null`. */
  reconcileShielded(lock: PaymentLockInfo | null | undefined, items: readonly ContactActivityItem[] | null | undefined, startedAt: number): Exclude<LockResolutionName, "unknown"> | null {
    const u = this.unresolved;
    if (u === null || u.source !== "shielded" || u.known === null || lock === undefined || !items || startedAt < u.lostAt || lock !== null) return null;
    const known = u.known;
    const mine = items.filter((i) => i.source === "shielded" && i.direction === "sent" && !known.has(i.reference));
    return this.settle(mine.length > 0 ? "sent" : "notSent");
  }

  private settle(r: Exclude<LockResolutionName, "unknown">) {
    this.unresolved = null;
    if (this.step === "lost") this.settled = r;
    this.changed();
    return r;
  }

  /** This contact's Shielded payouts as read now. */
  private async shieldedPayouts(): Promise<ContactActivityItem[]> {
    return (await this.api.contactActivity(this.walletId, this.identity, this.contact, null, "sent")).items.filter((i) => i.source === "shielded");
  }

  /** The ids of the Platform activity as read now, every row's: one named for another contact may come back unnamed.
   * `null` when the read fails or takes too long to hold a payment for. */
  private async platformRows(): Promise<ReadonlySet<string> | null> {
    let late: ReturnType<typeof setTimeout> | undefined;
    try {
      const rows = await Promise.race([this.api.platformActivity(this.walletId), new Promise<null>((done) => (late = setTimeout(done, LIST_WAIT_MS, null)))]);
      return rows && new Set(rows.map((r) => r.id));
    } catch {
      return null;
    } finally {
      clearTimeout(late);
    }
  }

  /** A payout row of this contact; one the engine could not name may be this one too. */
  private isMine = (r: PlatformActivity) => r.kind === "contactPayment" && (!r.contact || r.contact.identity === this.contact);

  /** Reads Platform activity now, after the loss, and settles the lost reply from it. */
  async recheck(): Promise<Exclude<LockResolutionName, "unknown"> | null> {
    if (this.unresolved === null || this.checking) return null;
    const startedAt = Date.now();
    this.checking = true;
    this.changed();
    try {
      if (this.unresolved.source !== "shielded") return this.reconcile(await this.api.platformActivity(this.walletId), startedAt);
      const detail = await this.api.dashpayContact(this.walletId, this.identity, this.contact);
      const lock = detail ? detail.paymentLock : undefined;
      return this.reconcileShielded(lock, lock === null ? await this.shieldedPayouts().catch(() => null) : null, startedAt);
    } catch {
      return null;
    } finally {
      this.checking = false;
      this.changed();
    }
  }

  /** Back to the form: drops a seen result or refusal (not a running call). A lost reply's hold stays. */
  reset() {
    if (this.running) return;
    this.step = "confirm";
    this.outcome = null;
    this.settled = null;
    this.error = null;
    this.grants.cancel();
    this.changed();
  }

  /** `acceptEarlier`: the earlier payments to the contact that the user was warned of (txids). `confirmUnrecorded`: they
   * chose to send although a Shielded payment from before a restart may still go through. */
  async pay(quote: ContactPayQuoteInfo, note: string | null, acceptEarlier: string[], confirmUnrecorded = false, said?: StepSummary): Promise<void> {
    // What the press that starts this named (or the words its caller passed), taken before anything
    // else is awaited.
    const named = said ? namedElsewhere(said) : this.grants.pressed();
    if (this.running || this.unresolved !== null) return;
    let ran = false;
    const shielded = quote.source === "shielded";
    const since = Math.floor(Date.now() / 1000) - 1;
    this.running = true;
    this.error = null;
    this.changed();
    let known: ReadonlySet<string> | null = null;
    try {
      // A lost reply is settled against the payouts listed now, never a list from before the last payment, whose row
      // would pass for this one's. Without that read nothing is sent from Shielded; from Platform the rows' times tell.
      if (shielded) known = new Set((await this.shieldedPayouts()).map((i) => i.reference));
      const listed = shielded ? null : this.platformRows();
      const to = { kind: "contact" as const, identity: this.identity, contact: this.contact, credits: quote.credits, source: quote.source };
      const grant = { kind: "platformOp" as const, maxDuffs: quote.grant.maxDuffs, maxCredits: quote.grant.maxCredits, to };
      const got = await this.grants.withGrant(grant, this.walletId, async (g: AuthGrant) => {
        this.step = "running";
        this.changed();
        if (listed) known = await listed;
        ran = true;
        const pay = () => this.api.contactPay(this.walletId, this.identity, this.contact, { credits: quote.credits, source: quote.source, note, confirmUnrecorded, payee: knownContact(this.contact), acceptEarlier }, g.id);
        return shielded ? outsideShieldedSpend(this.walletId, pay) : pay();
      }, undefined, undefined, named);
      if (got) {
        this.outcome = got.value;
        this.step = "done";
      } else this.step = "confirm";
    } catch (e) {
      this.error = e;
      this.step = ran && !definitive(e) ? "lost" : "refused";
      if (this.step === "lost") {
        this.unresolved = { source: quote.source, known, since, lostAt: Date.now() };
        this.settled = null;
      }
    } finally {
      this.running = false;
      // Balances, Activity and the contact's lock follow a payment as they follow a move.
      if (ran) onMoveSettledNotify();
      this.changed();
    }
  }
}

const flows = new Map<string, ContactPayFlow>();

/** The contact's payment flow, created on first use and kept while the app runs. */
export function contactPayFor(api: ContactPayApi, walletId: string, identity: string, contact: string): ContactPayFlow {
  const key = `${walletId}:${identity}:${contact}`;
  let f = flows.get(key);
  if (!f) {
    f = new ContactPayFlow(api, walletId, identity, contact);
    flows.set(key, f);
  }
  return f;
}

/** Tests: forget every flow (a fresh app). */
export function resetContactPays() {
  flows.clear();
}
