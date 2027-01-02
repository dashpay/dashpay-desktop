// Pay ▸ a two-step payment from the Shielded or Platform balance to a Dash address (see
// sendMatrix.ts): step 1 moves the funds to the user's own Dash wallet, step 2 pays the recipient
// from there as an ordinary Dash payment. The engine keeps the route's record (dw-engine
// `send::route`): it outlives the app, pays the recipient at most once, and never before step 1's
// funds can be spent. This module is the renderer's side: the grants each step asks for, the calls,
// and what a payment's sheet says of it in each state.

import { shieldPayee, TipChanged, TipPending, verifyTip, type TipRecipient } from "../../dashpay/tips";
import type { Backend } from "../../api/backend";
import { isAppError } from "../../api/backend";
import { errorMessage } from "../../api/errorText";
import type { AbandonedPayment, AppError, AuthGrant, OutPoint, ShieldOutcome, SendRouteQuote, SendRouteSource, SendRouteView } from "../../api/generated/types";
import { t } from "../../i18n";
import type { Chain, Unit } from "../../format/amount";
import { failureText, Model } from "../../onboarding/model";
import { moveErrorText } from "../../platform/move";
import { withRestart, type SyncOff } from "./paymentSync";
import { routeOpen, SHIELDED_CODES, type RefusalMasks } from "../../api/pending";
import { refusedForEarlier, shieldedErrorText, shieldedSettled } from "../../shielded/flow";
import { GrantModel, namedElsewhere, PAYMENT_PROMPT, type NamedRequest } from "../../tools/grant";
import type { StepSummary } from "../../components/stepSummary";
import { takenDuffs } from "../../components/ReviewSummary";
import { sendErrorText } from "./model";

export type SendRouteApi = Partial<Pick<Backend, "dashpayTipAddresses" | "shieldedStatus">> & Pick<Backend, "abandonedPayments" | "sendRoutes" | "authorizeSet" | "shieldPayment" | "sendRouteStart" | "sendRouteFinish" | "sendRouteResume" | "sendRouteCancel" | "sendRouteDismiss" | "authorize" | "revokeGrant" | "lockStatus" | "paymentAuthentication" | "unlock" | "unlockMixingOnly">;

/** The least a step-2 grant leaves for its fee: the route's quoted fee is for a payment of a few
 * coins, and the Dash wallet may sign more. */
const FINISH_FEE_ROOM = 10_000;

/** The approval's cap of step 2: the amount and room for its network fee. */
export const finishCap = (v: Pick<SendRouteView, "amountDuffs" | "step2FeeDuffs">): number => v.amountDuffs + Math.max(v.step2FeeDuffs * 10, FINISH_FEE_ROOM);

export type PaymentQuote = SendRouteQuote | {
  source: "core";
  paymentPlan: string;
  recipient: string;
  amountDuffs: number;
  totalDuffs: number;
  grant: SendRouteQuote["grant"];
  /** Coin control: the coins the quote pays from and no other; `null`, any of the wallet's. */
  coins: OutPoint[] | null;
};

/** What the payment takes in all, in duffs: a route's step 1 rounds up to the duff (never below what its grant
 * binds), and reads the source's balance shown when it takes all of it (`balance`, credits). */
export const paymentTotal = (quote: PaymentQuote, balance?: bigint) => quote.source === "core" ? quote.totalDuffs : Number(takenDuffs(BigInt(quote.step1Credits), balance));

/** Refusals of the figures that were confirmed, and of the Dash wallet's coins behind them. An earlier step holds coins
 * too: the form then says so itself, until that step has ended (`useEarlierStep`). */
const OF_FIGURES: ReadonlySet<string> = new Set<AppError["code"]>([
  "platform.grant_invalid", "platform.grant_exceeded", "send.grant_invalid", "send.grant_exceeded", "shielded.coins_changed",
  "shielded.funding_insufficient", "shielded.coins_locked", "shielded.too_many_inputs", "shielded.earlier_step",
]);

/** Whether a payment refused with `e` is to be worked out again. After any other refusal (the network, the sync,
 * another payment on its way) that could replace good figures by a refusal nothing takes back. So it could after too
 * little in Platform or Shielded: only the Dash wallet's quote is asked for again when its balance changes. */
export const refusesFigures = (e: unknown): boolean =>
  isAppError(e) && (OF_FIGURES.has(e.code) || (e.code === "send.route_refused" && e.data?.kind === "reason" && e.data.reason === "changed"));

/** The source's name as Pay's From says it. */
const sourceName = (s: SendRouteSource) => (s === "shielded" ? t("pay.contact.from.shielded") : t("pay.contact.from.platform"));

/** How a refusal's amounts read: credits for step 1's move, duffs for step 2's payment. */
export interface RouteErrorFormat extends RefusalMasks {
  credits: (credits: string) => string;
  duffs: (duffs: number) => string;
  chain: Chain;
  unit: Unit;
}

/** Step 2's refusals that mean the Dash wallet lacks the funds: those step 1 moved were spent or
 * arrived short, and nothing else covers the payment. */
const SHORT = ["send.amount_exceeds_balance", "send.amount_with_fee_exceeds_balance", "send.insufficient_mixed_funds"];

/** Why a route call was refused, as the engine names it; `null` for any other refusal. */
const refusedAs = (e: unknown): string | null => (!isAppError(e) || e.code !== "send.route_refused" ? null : e.data?.kind === "reason" ? e.data.reason : "");

/** A refusal of a route call, as the payment's sheet says it. `call`: the call refused. Step 1's are the
 * move's own words; the others (Finish, Cancel, Dismiss) are the Send screen's, never a bare code.
 * `chosen`: the Dash wallet pays from coins the user chose, and a refusal of those coins says so. */
export function routeErrorText(e: unknown, call: Busy, f: RouteErrorFormat, source?: PaymentQuote["source"] | null, chosen = false): string {
  if (e instanceof TipChanged) return t("dashpay.tips.changed");
  if (e instanceof TipPending) return t("dashpay.tips.spendPending");
  const reason = refusedAs(e);
  if (reason !== null) {
    switch (reason) {
      case "open":
        return t("pay.route.refused.open");
      case "changed":
        return t("pay.route.refused.changed");
      case "moving":
        return t("pay.route.card.moving");
      case "sent":
        return t("pay.route.card.sent");
      case "cancelled":
        return t("pay.route.refused.cancelled");
      case "busy":
        return call === "cancel" ? t("pay.route.refused.cancelGaveUp") : t("pay.route.refused.retry");
      case "notMoved":
        return t("pay.route.card.notMoved");
      default:
        return t("pay.route.refused.retry");
    }
  }
  if (call === "start") {
    if (!isAppError(e)) return failureText(e);
    if (chosen) {
      const short = e.code === SHIELDED_CODES.fundingInsufficient && e.data?.kind === "duffs" ? e.data : null;
      if (short) return t("pay.route.coinsShort", { needed: f.needed ?? f.duffs(Number(short.needed)), available: f.balance ?? f.duffs(Number(short.available)) });
      if (e.code === SHIELDED_CODES.coinsLocked) return t("pay.route.coinsUnusable");
    }
    if (e.code.startsWith("shielded.")) return shieldedErrorText(e, f.credits, f.duffs, source === "core" ? "add" : "out", false, false, false, false, f);
    // Where the Dash wallet pays, its review takes the place of Send (SendRoute.tsx): "Try again."
    return (e.code.startsWith("send.") || (e.code === "platform.grant_invalid" && source !== "core") ? sendErrorText(e, f.chain, f.unit)?.text : null) ?? moveErrorText(e, f.credits, undefined, undefined, f);
  }
  // Neither says that the payment failed: it may have been sent.
  if (call === "resume" || (call === "cancel" && isAppError(e) && !e.code.startsWith("send.")))
    return (isAppError(e) && (e.code === "no_peers" || e.code === "send.no_peers") ? t("errors.noPeers") : isAppError(e) ? sendErrorText(e, f.chain, f.unit)?.text : null) ?? errorMessage(e, t("pay.route.refused.retry"));
  if (isAppError(e) && SHORT.includes(e.code)) return t("pay.route.refused.short");
  if (refusedForEarlier(e)) return shieldedErrorText(e, f.credits, f.duffs);
  if (isAppError(e) && e.code === "vault.credential_required") return t("pay.route.refused.passphrase");
  return sendErrorText(e, f.chain, f.unit)?.text ?? t("pay.route.refused.failed");
}

/** Whether `v` goes on by itself only while the wallet syncs: its first step is on its way, or in and to be paid from. */
export const routeWaitsForSync = (v: SendRouteView): boolean => v.state.kind === "moving" || (v.state.kind === "ready" && v.auto.kind === "armed");

/** What a route's sheet says of its state, claiming of step 1 and of the funds only what the engine
 * saw (`step1Known`, `arrivedDuffs`). An armed ready route waits for the next unlock on an `encrypted`
 * wallet (a fresh signing window), for the network otherwise. */
export function routeText(v: SendRouteView, amount: (duffs: number) => string, encrypted = true, syncOff: SyncOff | null = null): string {
  const source = sourceName(v.source);
  switch (v.state.kind) {
    case "moving":
      if (syncOff) return withRestart(t("pay.route.card.movingSyncOff", { resume: t("pay.route.card.finish") }), syncOff);
      return v.auto.kind === "armed" ? t("pay.route.card.movingAuto") : t("pay.route.card.moving");
    case "ready":
      // Ready stays ready once the funds arrived: they may have been spent since, or arrived short.
      // Below the amount itself, step 2 needs other coins for more than its fee.
      if (v.arrivedDuffs < v.amountDuffs) return t("pay.route.card.readyShort", { amount: amount(v.amountDuffs) });
      if (v.auto.kind === "awaitingPassphrase") return t("pay.route.card.awaitingPassphrase", { resume: t("pay.route.card.finish") });
      if (v.auto.kind !== "armed") return t("pay.route.card.ready");
      if (syncOff) return withRestart(t("pay.route.card.readySyncOff", { resume: t("pay.route.card.finish") }), syncOff);
      return encrypted ? t("pay.route.card.readyAuto") : t("pay.route.card.readyAutoOpen");
    case "sending":
      return t("pay.route.card.movingAuto");
    case "sent":
      return t("pay.route.card.sent");
    case "unknown":
      return v.state.held ? t("pay.route.card.unknown", { resume: t("pay.route.card.finish") }) : t("pay.route.card.unknownGone");
    case "notMoved":
      if (v.arrivedDuffs > 0) return t("pay.route.card.notMovedArrived");
      return v.step1Known ? t("pay.route.card.notMoved") : t("pay.route.card.notMovedUnknown", { source });
    case "cancelled":
      if (!v.step1Known) return v.state.moved ? t("pay.route.card.cancelledUnknown") : t("pay.route.card.cancelledNoRecord", { source });
      return v.state.moved ? t("pay.route.card.cancelledMoved") : t("pay.route.card.cancelledNotMoved");
  }
}

/** The refusals that say how a payment stood when its call was made, with that state. */
const STOOD: Partial<Record<string, SendRouteView["state"]["kind"]>> = { moving: "moving", ready: "ready", sent: "sent", unsure: "unknown", notMoved: "notMoved", cancelled: "cancelled" };

/** Whether the last call on `v` has something to say beside its state: not that no answer came, which the state says,
 * nor how it stood then, once that has changed. */
export function refusalAdds(v: SendRouteView, e: unknown): boolean {
  const stood = STOOD[refusedAs(e) ?? ""];
  if (stood) return v.state.kind === stood;
  return !(v.state.kind === "unknown" && isAppError(e) && (e.code === "send.broadcast_unknown" || e.code === "send.held_until_restart"));
}

/** Why step 2 did not run on its own, as Finish's refusal reads; `null` unless it was refused
 * while the route is still open (Finish is offered). */
export function autoRefusalText(v: SendRouteView, f: RouteErrorFormat): string | null {
  if (v.auto.kind !== "refused" || !routeOpen(v)) return null;
  return t("pay.route.card.autoRefused", { reason: routeErrorText(v.auto.error, "finish", f) });
}

/** Why Resume could not hand a payment without an answer over again, where that took it a while; `null` for no such
 * refusal. */
export const resumeRefusalText = (v: SendRouteView, f: RouteErrorFormat): string | null =>
  v.state.kind === "unknown" && v.auto.kind === "refused" && refusalAdds(v, v.auto.error) ? routeErrorText(v.auto.error, "resume", f) : null;

/** What the sheet that started a payment shows of it: on its way with nothing asked of the user,
 * paid, or stopped with the words its card says. A stopped payment waits for the user (`resume`:
 * Resume sends it now), ended unpaid (`ended`), or may have been sent (`unknown`). */
export type RouteProgress = { kind: "sending" } | { kind: "sent" } | { kind: "stopped"; text: string; resume: boolean; ended: boolean; unknown?: true };

/** Whether Resume is offered: the funds are ready and nothing sends them on its own, or the payment has no answer and
 * can be handed over again. */
export const routeResumable = (v: SendRouteView): boolean => (v.state.kind === "ready" ? v.auto.kind !== "armed" : v.state.kind === "unknown" && v.state.held);

/** Whether Cancel is offered: the payment is not sent, or has no answer and can be abandoned. */
export const routeCancellable = (v: SendRouteView): boolean => routeOpen(v) || (v.state.kind === "unknown" && v.state.held);

export function routeProgress(v: SendRouteView, f: RouteErrorFormat, syncOff: SyncOff | null = null): RouteProgress {
  if (v.state.kind === "sent" || v.state.kind === "sending") return { kind: v.state.kind };
  const unknown = v.state.kind === "unknown";
  const stopped = (text: string): RouteProgress => ({ kind: "stopped", text, resume: routeResumable(v), ended: !routeOpen(v) && !unknown, ...(unknown && { unknown }) });
  const refused = autoRefusalText(v, f);
  if (refused !== null) return stopped(refused);
  // Armed, and step 2 pays from what step 1 moved: nothing is asked of the user.
  const short = v.state.kind === "ready" && v.arrivedDuffs < v.amountDuffs;
  // While the sync is off nothing sees what step 1 moved, and nothing is sent.
  const waits = syncOff !== null && routeWaitsForSync(v);
  if (routeOpen(v) && v.auto.kind === "armed" && !short && !waits) return { kind: "sending" };
  return stopped(routeText(v, f.duffs, true, syncOff));
}

/** The payment step 2 makes, which Start and Finish approve. */
const step2Of = (r: Pick<SendRouteView, "recipient" | "amountDuffs">) => ({ kind: "address" as const, address: r.recipient, amountDuffs: r.amountDuffs, receivedDuffs: null });

export type Busy = "start" | "finish" | "resume" | "cancel" | "dismiss";

/** A wallet's two-step payments: one call at a time, each under the grant it needs. */
export class SendRouteFlow extends Model {
  busy: Busy | null = null;
  /** The route the last call was for, which call it was, and its refusal; `null` when it ended well. `outdated`: a new
   * quote is refused too, so the figures shown can't be approved any more. */
  error: { id: string | null; call: Busy; error: unknown; outdated?: boolean } | null = null;
  /** Why the last Cancel of a route was refused, until the next call for that route: whoever left its sheet reads it when
   * they open the payment again, whatever they did meanwhile. */
  readonly cancelRefused = new Map<string, unknown>();
  /** The route the sheet that started it is showing: its card stays out of the way meanwhile. */
  watched: string | null = null;
  /** Start has its authorization and is sending. */
  sending = false;
  /** A paid route its sheet let go of while another call still ran: forgotten once that call ends,
   * and kept out of the card until then. */
  forgetting: string | null = null;
  #forget: { view: SendRouteView; after: () => void } | null = null;
  /** Finish waits for the user's answer about earlier payments to its recipient. */
  asking: { view: SendRouteView; warns: AbandonedPayment[]; answer: (goes: boolean) => void } | null = null;
  #hosts = 0;
  /** How often the last host went, as a lock has it. */
  #left = 0;
  readonly grants: GrantModel;

  constructor(
    private readonly api: SendRouteApi,
    readonly walletId: string,
  ) {
    super();
    this.grants = new GrantModel(api);
    this.grants.prompt = PAYMENT_PROMPT;
    this.grants.subscribe(() => this.changed());
  }

  private async run<T>(busy: Busy, id: string | null, call: () => Promise<T>): Promise<T | null> {
    if (this.busy !== null) return null;
    this.busy = busy;
    this.error = null;
    if (id !== null) this.cancelRefused.delete(id);
    this.changed();
    try {
      return await call();
    } catch (e) {
      this.error = { id, call: busy, error: e };
      if (busy === "cancel" && id !== null) this.cancelRefused.set(id, e);
      return null;
    } finally {
      this.busy = null;
      this.changed();
      const later = this.#forget;
      this.#forget = null;
      if (later) void this.#forgetNow(later.view, later.after);
    }
  }

  async #forgetNow(v: SendRouteView, after: () => void) {
    await this.dismiss(v);
    this.forgetting = null;
    this.changed();
    after();
  }

  /** Forgets the paid route `v` (Dismiss) as soon as no call runs: at once, or when the running one
   * ends. Start may still be settling its own records after the recipient was paid. `after` runs
   * once it was tried; a refusal is kept for the route's card. One at a time: no payment can start
   * while a call runs, so no second one is asked for before the first was tried. */
  forgetWhenIdle(v: SendRouteView, after: () => void): void {
    this.forgetting = v.id;
    this.changed();
    if (this.busy === null) void this.#forgetNow(v, after);
    else this.#forget = { view: v, after };
  }

  /** `acceptEarlier`: the earlier payments the user was warned of. `named`: what the press that asked named, taken before anything was awaited (by default, now). */
  start(quote: PaymentQuote, confirmUnrecorded = false, tip?: TipRecipient, acceptEarlier: string[] = [], ...said: [named?: NamedRequest]) {
    // A caller that took what its press named is taken at its word, even when it is nothing.
    const named = said.length > 0 ? said[0] : this.grants.pressed();
    return this.run("start", null, async () => {
      // A username is paid from the Dash wallet only: the two-step routes sign their payment later.
      if (tip && quote.source !== "core") throw new TipChanged();
      const move = { kind: "platformOp" as const, ...quote.grant };
      const purpose = quote.source === "core" ? { kind: "shieldPayment" as const, maxDuffs: quote.totalDuffs, plan: quote.paymentPlan } : { ...move, pays: { maxDuffs: quote.amountDuffs + quote.step2FeeDuffs, to: step2Of(quote) } };
      let submitted = false;
      try {
        const got = await this.grants.withGrant<SendRouteView | ShieldOutcome>(purpose, this.walletId, async (grant) => {
          this.sending = true;
          this.changed();
          if (quote.source === "core") {
            if (tip) await verifyTip(this.api, this.walletId, tip, quote.recipient);
            submitted = true;
            return this.api.shieldPayment(this.walletId, quote.recipient, quote.amountDuffs, grant.id, quote.coins, tip ? shieldPayee(tip) : null, acceptEarlier);
          }
          if (!grant.spendGrant) throw new Error("missing payment authorization");
          submitted = true;
          return this.api.sendRouteStart(this.walletId, quote.source, quote.recipient, quote.amountDuffs, quote.step1Credits, grant.spendGrant.id, grant.id, quote.source === "shielded" && confirmUnrecorded, acceptEarlier);
        }, undefined, undefined, named);
        return got?.value ?? null;
      } catch (error) {
        if (submitted && (!isAppError(error) || ["internal", "storage", "platform.broadcast_unknown", "platform.will_be_sent"].includes(error.code))) return "unknown" as const;
        throw error;
      } finally {
        this.sending = false;
        if (submitted && quote.source === "shielded") shieldedSettled();
      }
    });
  }

  /** Step 2 of a ready route under a `payment` grant of its amount and fee room. `said`: what its PIN
   * step names when no review that hosts this flow asked (a row on another sheet). */
  finish(v: SendRouteView, said?: StepSummary): Promise<SendRouteView | null> {
    const named = said ? namedElsewhere(said) : this.grants.pressed();
    return this.run("finish", v.id, async () => {
      // One that arrived, or can't be read, is the engine's to say.
      const standing = () => this.api.abandonedPayments(this.walletId, [v.recipient], null).then((all) => all.filter((p) => !p.arrived), () => []);
      const unwarned = (of: SendRouteView, all: AbandonedPayment[]) => all.filter((p) => !of.acceptEarlier.includes(p.txid));
      const left = this.#left;
      let now = v;
      let warns = unwarned(v, await standing());
      if (warns.length > 0) {
        // Read again before the user is asked: with that the engine leaves the payment to them, whatever they answer.
        // One that goes by itself all the same, was sent or was cancelled asks them nothing: its card says how it stands.
        const read = (await this.api.sendRoutes(this.walletId)).find((r) => r.id === v.id);
        // Nor does a press from before a lock: what was read under it is not left to them.
        if (read?.state.kind !== "ready" || !routeResumable(read) || left !== this.#left) return null;
        now = read;
        // Of those that stood before it, the ones that still do: a newer one is the engine's to say.
        const before = new Set(warns.map((p) => p.txid));
        warns = unwarned(now, await standing()).filter((p) => before.has(p.txid));
        if (left !== this.#left || (warns.length > 0 && !(await this.#ask(now, warns)))) return null;
      }
      const got = await this.grants.withGrant({ kind: "payment", maxDuffs: finishCap(now), to: step2Of(now) }, this.walletId, (g: AuthGrant) => this.api.sendRouteFinish(this.walletId, now.id, g.id, warns.map((p) => p.txid)), undefined, undefined, named);
      return got?.value ?? null;
    });
  }

  /** Something shows `asking` until the returned release runs. Once nothing does (another page or wallet, a lock), the
   * answer is no. */
  host(): () => void {
    this.#hosts++;
    return () => {
      if (--this.#hosts > 0) return;
      this.#left++;
      this.asking?.answer(false);
    };
  }

  async #ask(view: SendRouteView, warns: AbandonedPayment[]): Promise<boolean> {
    if (this.#hosts === 0) return false;
    try {
      return await new Promise<boolean>((answer) => {
        this.asking = { view, warns, answer };
        this.changed();
      });
    } finally {
      this.asking = null;
      this.changed();
    }
  }

  /** Resume: hands the transaction of a payment without an answer over again, which signs nothing; any other is sent
   * by Finish. */
  resume(v: SendRouteView, said?: StepSummary): Promise<SendRouteView | null> {
    if (v.state.kind !== "unknown") return this.finish(v, said);
    return this.run("resume", v.id, () => this.api.sendRouteResume(this.walletId, v.id));
  }

  /** `v`: as it stood when the user was asked. One that was handed over since is not cancelled for that answer. */
  cancel(v: SendRouteView): Promise<SendRouteView | null> {
    return this.run("cancel", v.id, () => this.api.sendRouteCancel(this.walletId, v.id, v.state.kind === "unknown" ? v.state.txid : null));
  }

  dismiss(v: SendRouteView): Promise<null> {
    return this.run("dismiss", v.id, () => this.api.sendRouteDismiss(this.walletId, v.id));
  }

  /** The route whose sheet is open (Home, Activity, Pay), `null` for none. */
  shown: string | null = null;

  show(id: string | null) {
    this.shown = id;
    this.changed();
  }

  /** The sheet shows route `id` on its way, or (`null`) let go of it. */
  watch(id: string | null) {
    if (this.watched === id) return;
    this.watched = id;
    this.changed();
  }

  /** The refusal of route `id`'s last call, where it is still known. */
  refusalOf(id: string): { call: Busy; error: unknown } | null {
    if (this.error?.id === id) return this.error;
    return this.cancelRefused.has(id) ? { call: "cancel", error: this.cancelRefused.get(id) } : null;
  }

  /** The shown refusal of a payment, as it stands by now. */
  refusedNow(error: unknown, outdated: boolean) {
    if (this.error === null) return;
    this.error = { ...this.error, error, outdated };
    this.changed();
  }

  /** Drops a shown refusal. */
  clearError() {
    if (this.error === null) return;
    this.error = null;
    this.changed();
  }
}

/** `all` with the payment as a call just answered it: shown at once, before the list is read again. */
export const withRoute = (all: SendRouteView[] | undefined, v: SendRouteView | null) => (v ? all?.map((r) => (r.id === v.id ? v : r)) : all);

const flows = new Map<string, SendRouteFlow>();

/** The wallet's route flow, kept while the app runs (a call's result outlives Pay). */
export function sendRouteFor(api: SendRouteApi, walletId: string): SendRouteFlow {
  let f = flows.get(walletId);
  if (!f) {
    f = new SendRouteFlow(api, walletId);
    flows.set(walletId, f);
  }
  return f;
}

/** Tests: forget every flow (a fresh app). */
export function resetSendRoutes() {
  flows.clear();
}
