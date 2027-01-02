// A transfer in flight (Dash → Shielded, Add to Platform) is pending until its second step lands.
// The wallet finishes that step by itself (`finishQuietly`) once the lock has its proof: only a lock
// this install signed, only with a grant the vault issues without a credential, never one whose
// apply may already have run (Checking), and at most `MAX_TRIES` times a session. What it can't
// finish says why: `needsUser` (the vault asks for a credential: the pending line's Finish asks),
// `failed` (a refusal or an unknown outcome), `checking` (Check again), `unconfirmed` (a payment whose
// Dash was used, with no sign that its recipient got it: only they can say), `late` (still pending
// `LATE_MS` after this device first saw it, across restarts).

import { isAppError } from "../api/backend";
import type { PaidSince, PaymentAnswer, PendingPlatformFund, PendingShield, PlatformFundOutcome, ShieldOutcome, TxCounterparty } from "../api/generated/types";
import { SHIELDED_CODES } from "../api/pending";
import { Model } from "../onboarding/model";
import { shieldFinishing, type FinishedAs } from "../shielded/arrivals";
import type { QuietFinish } from "../shielded/flow";

export type PendingKind = "shielded" | "platform";

export type PendingState = "pending" | "needsUser" | "checking" | "unconfirmed" | "failed" | "late";

export interface PendingTransfer {
  kind: PendingKind;
  txid: string;
  duffs: number;
  /** What a payment to someone else pays them: `duffs` less the network's fee. Unset where that is not known. */
  delivers?: number;
  state: PendingState;
  /** The lock is proved on the chain: the Dash wallet has given its coins up. */
  proved: boolean;
  /** A `failed` transfer's refusal: an app error, or the engine's code of a `notApplied`. */
  error: unknown;
  /** A Shielded payment's recipient and the plan its finish is bound to (only the user's Finish, under
   * a grant for that plan, pays it); `recipientUnavailable`: the wallet can't verify it yet. */
  recipient?: string | null;
  paymentPlan?: string | null;
  recipientUnavailable?: boolean;
  /** The username Send paid `recipient` as: the payment names them, never the address. */
  recipientUser?: TxCounterparty | null;
  /** What the user said of an `unconfirmed` payment (`answerEarlierPayment`). */
  said?: PaymentAnswer;
  /** What this device paid the recipient after it: its Finish shows that first. */
  paidSince?: PaidSince;
}

/** A Shielded payment to someone else: its amount is on its way to them, not to a balance of this wallet. */
export function paysOther(p: Pick<PendingTransfer, "recipient" | "recipientUnavailable">): boolean {
  return !!p.recipient || !!p.recipientUnavailable;
}

/** The amount a line names: what a payment's recipient gets, where that is known, or what this wallet moves. */
export const amountNamed = (p: PendingTransfer): number | undefined => (paysOther(p) ? p.delivers : p.duffs);

/** What Home's total keeps of the transfers to Shielded and Platform: out of the Dash wallet and in no
 * balance yet. This device's locks once proved on the chain (before that the Dash wallet still holds their
 * coins), in any state but `checking` (a balance may hold them already); a restore's locks the chain shows
 * `ready` or `confirming`. A payment to someone else is never this wallet's. */
export function inFlightDuffs(
  transfers: readonly Pick<PendingTransfer, "duffs" | "proved" | "state" | "recipient" | "recipientUnavailable">[],
  restored: readonly { duffs: number; state: string }[],
): number {
  let sum = 0;
  for (const p of transfers) if (p.proved && p.state !== "checking" && !paysOther(p)) sum += p.duffs;
  for (const l of restored) if (l.state === "ready" || l.state === "confirming") sum += l.duffs;
  return sum;
}

/** `inFlightDuffs` from the lists as the engine answers them: a wallet that isn't shown has no finisher at work. */
export function listedInFlight(shields: readonly PendingShield[] | null | undefined, funds: readonly PendingPlatformFund[] | null | undefined, restored: readonly { duffs: number; state: string }[]): number {
  const listed = [...(shields ?? []), ...finishableFunds(funds)].map((l) => ({ ...l, state: l.consumptionUnknown ? ("checking" as const) : ("pending" as const) }));
  return inFlightDuffs(listed, restored);
}

/** The two flows' quiet finish, as the finisher calls it. */
export interface QuietFinisher<T> {
  /** The flow is the user's now (a call, its sheet, a result not seen yet): no quiet finish starts. */
  readonly quietBlocked: boolean;
  finishQuietly(txid: string): Promise<QuietFinish<T>>;
  subscribe?: (listener: () => void) => () => void;
}

/** Between two automatic tries of one lock. */
export const RETRY_MS = 30_000;
/** Automatic tries of one lock in a session. */
export const MAX_TRIES = 3;
/** Between two checks of whether the vault would now issue a grant with no credential. */
export const NEEDS_USER_RECHECK_MS = 120_000;
/** A transfer still pending this long after this device first saw it asks for attention. */
export const LATE_MS = 20 * 60_000;
/** How long a first-seen time is kept for a lock no longer listed. */
const SEEN_KEEP_MS = 30 * 86_400_000;

/** Refusals a later try may pass: Shielded still syncing (refused before the grant is redeemed), and,
 * for a call that never ran under a grant, the engine not ready yet. */
const TRANSIENT_ALWAYS = new Set<string>([SHIELDED_CODES.notSynced]);
const TRANSIENT_BEFORE_CALL = new Set<string>(["platform.unavailable", "platform.context_unavailable"]);

type Stop = { kind: "needsUser" } | { kind: "failed"; error: unknown } | { kind: "done" };

interface Entry {
  tries: number;
  lastTry: number;
  stop: Stop | null;
}

export interface PendingInputs {
  /** `null` while not read. */
  shields: readonly PendingShield[] | null;
  funds: readonly PendingPlatformFund[] | null;
  /** Shielded is established and not syncing: a resume would not be refused for sync. */
  shieldReady: boolean;
}

/** When this device first saw each transfer (ms), kept across restarts. */
export interface SeenStore {
  load(): Record<string, number>;
  save(seen: Record<string, number>): void;
}

/** The browser's storage for one wallet; a store that can't be read or written keeps the session's only. */
export function localSeenStore(walletId: string): SeenStore {
  const key = `dw.pendingSeen.${walletId}`;
  return {
    load: () => {
      try {
        const v = JSON.parse(globalThis.localStorage?.getItem(key) ?? "{}");
        return v && typeof v === "object" ? (v as Record<string, number>) : {};
      } catch {
        return {};
      }
    },
    save: (seen) => {
      try {
        globalThis.localStorage?.setItem(key, JSON.stringify(seen));
      } catch {
        // A private window or blocked storage: the session's times still hold.
      }
    },
  };
}

const key = (kind: PendingKind, txid: string) => `${kind}:${txid}`;

type Outcome = ShieldOutcome | PlatformFundOutcome;

/** What a finish the user ran came to. */
export type UserFinish = Exclude<QuietFinish<Outcome>, { kind: "busy" | "needsUser" }>;

export class PendingFinisher extends Model {
  /** Per lock, for the whole session: a lock that leaves a list and comes back (an empty read while
   * the engine loads its journal) keeps its tries and what stopped them. */
  readonly #entries = new Map<string, Entry>();
  readonly #seen: Record<string, number>;
  #inputs: PendingInputs = { shields: null, funds: null, shieldReady: false };
  #busy = false;
  #timer: ReturnType<typeof setTimeout> | null = null;

  constructor(
    private readonly flows: { shielded: QuietFinisher<ShieldOutcome>; platform: QuietFinisher<PlatformFundOutcome> },
    private readonly now: () => number = Date.now,
    private readonly store: SeenStore = { load: () => ({}), save: () => undefined },
    /** A finish of a move into this wallet's Shielded balance starts; returns its end. */
    private readonly finishing: (lock: { txid: string; duffs: number; waits: boolean; checking: boolean }) => (came: FinishedAs) => void = () => () => undefined,
  ) {
    super();
    this.#seen = store.load();
    // A flow the user was using is free again: a finish waiting on it may run.
    for (const flow of [flows.shielded, flows.platform]) flow.subscribe?.(() => !flow.quietBlocked && void this.#next());
  }

  /** Every pending transfer of this install, finishable or not, in the lists' order. */
  get transfers(): PendingTransfer[] {
    const now = this.now();
    const out: PendingTransfer[] = [];
    for (const s of this.#inputs.shields ?? [])
      out.push({ ...this.#view("shielded", s.txid, s.duffs, s.consumptionUnknown, s.proved, now), ...(s.used && { state: "unconfirmed" as const }), recipient: s.recipient ?? null, paymentPlan: s.paymentPlan ?? null, delivers: s.delivers, recipientUnavailable: s.recipientUnavailable === true, ...(s.said && { said: s.said }), ...(s.paidSince && { paidSince: s.paidSince }), recipientUser: s.recipientUser ?? null });
    for (const f of finishableFunds(this.#inputs.funds)) out.push(this.#view("platform", f.txid, f.duffs, f.consumptionUnknown, f.proved, now));
    return out;
  }

  /** Whether the listed `s` goes on by itself or at the user's Finish, whether it takes that Finish, late or not
   * (the vault asked for a credential), and when it turns late (ms). */
  shieldWaits(s: PendingShield): { waits: boolean; asks: boolean; lateAt: number } {
    const { state } = this.#view("shielded", s.txid, s.duffs, s.consumptionUnknown, s.proved, this.now());
    return { waits: state === "pending" || state === "needsUser", asks: !s.consumptionUnknown && this.#entries.get(key("shielded", s.txid))?.stop?.kind === "needsUser", lateAt: this.seenAt(key("shielded", s.txid)) + LATE_MS };
  }

  /** When this device first saw `id` (ms): now, the first time it is asked. Kept across restarts. */
  seenAt(id: string): number {
    const at = this.#seen[id];
    if (at !== undefined) return at;
    const now = this.now();
    this.#seen[id] = now;
    this.#saveSeen(now);
    return now;
  }

  /** The lists as read now; starts the next automatic finish. */
  update(inputs: PendingInputs) {
    this.#inputs = inputs;
    for (const s of inputs.shields ?? []) this.#entry("shielded", s.txid);
    for (const f of finishableFunds(inputs.funds)) this.#entry("platform", f.txid);
    this.changed();
    void this.#next();
  }

  /** The user chose Finish, Try again or Check again: `run` is the visible flow's call (its sheet,
   * its prompt), `null` when the user cancelled. The finisher never tries this lock again by itself
   * this session, and keeps what the user's try came to. */
  async byUser(kind: PendingKind, txid: string, run: () => Promise<UserFinish | null>): Promise<void> {
    const e = this.#entry(kind, txid);
    e.tries = MAX_TRIES;
    const got = await this.#watched(kind, txid, run);
    if (got) e.stop = stopFor(got);
    this.changed();
  }

  /** Tests: stop the wake-up timer. */
  dispose() {
    if (this.#timer) clearTimeout(this.#timer);
    this.#timer = null;
  }

  #entry(kind: PendingKind, txid: string): Entry {
    const k = key(kind, txid);
    let e = this.#entries.get(k);
    if (!e) this.#entries.set(k, (e = { tries: 0, lastTry: 0, stop: null }));
    this.seenAt(k);
    return e;
  }

  /** `run`, a finish of `txid`: a move into this wallet's Shielded balance is told of its start and end,
   * its amount taken first, as the lists may drop the lock before the call returns. The wallet's own look
   * whether the vault still asks (`quiet`) is no finish of one that waits for the user. */
  async #watched<T extends QuietFinish<Outcome> | null>(kind: PendingKind, txid: string, run: () => Promise<T>, quiet = false): Promise<T> {
    const s = kind === "shielded" ? this.#inputs.shields?.find((l) => l.txid === txid && !paysOther(l)) : undefined;
    const at = s && this.shieldWaits(s);
    const ended = s && this.finishing({ txid, duffs: s.duffs, waits: at!.waits && !(quiet && at!.asks), checking: s.consumptionUnknown });
    let came: FinishedAs = null;
    try {
      const got = await run();
      if (got?.kind === "ran") came = (got.outcome as ShieldOutcome).state.kind;
      return got;
    } finally {
      ended?.(came);
    }
  }

  #saveSeen(now: number) {
    for (const [k, at] of Object.entries(this.#seen)) if (now - at > SEEN_KEEP_MS) delete this.#seen[k];
    this.store.save(this.#seen);
  }

  /** When `e`'s lock may be tried next (ms), or `null` for never by itself. */
  #nextTry(e: Entry): number | null {
    if (e.stop?.kind === "needsUser") return e.lastTry + NEEDS_USER_RECHECK_MS;
    if (e.stop !== null || e.tries >= MAX_TRIES) return null;
    return e.tries === 0 ? 0 : e.lastTry + RETRY_MS;
  }

  /** The locks whose automatic finish may run, in the lists' order. */
  #candidates(): { kind: PendingKind; txid: string; e: Entry }[] {
    const out: { kind: PendingKind; txid: string }[] = [];
    // A Shielded payment to someone else is never finished quietly: its finish is bound to its plan's
    // grant, which only the user's Finish asks for.
    if (this.#inputs.shieldReady) for (const s of this.#inputs.shields ?? []) if (s.proved && !s.consumptionUnknown && !s.used && !s.recipient && !s.recipientUnavailable) out.push({ kind: "shielded", txid: s.txid });
    for (const f of this.#inputs.funds ?? []) if (f.state === "ready" && f.proved && !f.consumptionUnknown) out.push({ kind: "platform", txid: f.txid });
    return out.map((c) => ({ ...c, e: this.#entries.get(key(c.kind, c.txid))! }));
  }

  async #next(): Promise<void> {
    if (this.#busy) return;
    const now = this.now();
    const due = this.#candidates().find(({ kind, e }) => {
      const at = this.#nextTry(e);
      return at !== null && at <= now && !this.flows[kind].quietBlocked;
    });
    if (!due) return this.#schedule();
    const { e } = due;
    this.#busy = true;
    try {
      const got = await this.#watched(due.kind, due.txid, () => (this.flows[due.kind] as QuietFinisher<Outcome>).finishQuietly(due.txid), true);
      if (got.kind === "busy") return;
      e.lastTry = this.now();
      // A check that no grant can be had without a credential signs nothing: no try is spent on it.
      if (got.kind !== "needsUser") e.tries += 1;
      e.stop = stopFor(got);
    } finally {
      this.#busy = false;
      this.changed();
    }
    void this.#next();
  }

  /** Wakes at the next moment something changes by time alone: a retry falls due, a transfer turns late. */
  #schedule() {
    if (this.#timer) clearTimeout(this.#timer);
    this.#timer = null;
    const now = this.now();
    const times: number[] = [];
    for (const { e } of this.#candidates()) {
      const at = this.#nextTry(e);
      if (at !== null) times.push(at);
    }
    for (const p of this.transfers) if (p.state === "pending" || p.state === "needsUser") times.push(this.seenAt(key(p.kind, p.txid)) + LATE_MS);
    const at = Math.min(...times.filter((t) => t > now));
    if (!Number.isFinite(at)) return;
    this.#timer = setTimeout(() => {
      this.#timer = null;
      this.changed();
      void this.#next();
    }, at - now);
  }

  #view(kind: PendingKind, txid: string, duffs: number, consumptionUnknown: boolean, proved: boolean, now: number): PendingTransfer {
    const e = this.#entries.get(key(kind, txid));
    const base = { kind, txid, duffs, proved, error: null };
    if (consumptionUnknown) return { ...base, state: "checking" };
    if (e?.stop?.kind === "failed") return { ...base, state: "failed", error: e.stop.error };
    if (now - this.seenAt(key(kind, txid)) >= LATE_MS) return { ...base, state: "late" };
    if (e?.stop?.kind === "needsUser") return { ...base, state: "needsUser" };
    return { ...base, state: "pending" };
  }
}

/** The adds to Platform still on their way: waiting for the network, ready to finish, or Checking.
 * One this version can't finish (`tooSmall`, `unsupported`) is named by Transfer's Add to Platform; a
 * refused one with value left (`recoverable`) is Home's Recover line; neither is pending. */
export function finishableFunds(funds: readonly PendingPlatformFund[] | null | undefined): PendingPlatformFund[] {
  return (funds ?? []).filter((f) => f.state === "confirming" || f.state === "ready" || f.state === "checking");
}

/** What a quiet finish leaves for the user: nothing while the lock may still pend (a proof not in,
 * a refusal before any signing a later try may pass), Finish where the vault asks, else the refusal.
 * A Checking outcome is no stop: the list marks the lock `consumptionUnknown`, never tried again. */
export function stopFor(got: Exclude<QuietFinish<Outcome>, { kind: "busy" }>): Stop | null {
  if (got.kind === "needsUser") return { kind: "needsUser" };
  if (got.kind === "refused") {
    const code = isAppError(got.error) ? got.error.code : null;
    const transient = code !== null && (TRANSIENT_ALWAYS.has(code) || (!got.ran && TRANSIENT_BEFORE_CALL.has(code)));
    return transient ? null : { kind: "failed", error: got.error };
  }
  const state = got.outcome.state;
  if (state.kind === "proofWaiting") return null;
  if (state.kind === "notApplied") return { kind: "failed", error: state.error };
  return { kind: "done" };
}

const finishers = new Map<string, PendingFinisher>();

/** The wallet's finisher, created on first use and kept while the app runs. */
export function pendingFinisherFor(walletId: string, flows: ConstructorParameters<typeof PendingFinisher>[0]): PendingFinisher {
  let f = finishers.get(walletId);
  if (!f) {
    f = new PendingFinisher(flows, Date.now, localSeenStore(walletId), (lock) => shieldFinishing(walletId, lock));
    finishers.set(walletId, f);
  }
  return f;
}

/** Tests: forget every finisher (a fresh app). */
export function resetPendingFinishers() {
  for (const f of finishers.values()) f.dispose();
  finishers.clear();
}
