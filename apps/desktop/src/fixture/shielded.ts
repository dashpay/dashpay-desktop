// dw-fixture-module: never in a production build (vite.config.ts, noFixtureModules).
// The fixture's shielded pool (lane E1's contract, m4-dashpay-engine v41 §2.13): the account's
// status, receive address, the three moves (Core → Shielded, Shielded → Shielded, Shielded → Core)
// with their quotes and grants, and the activity rows. A scenario switches the network off
// (`active`), makes the next spend end unknown or refused, or the pool too small to withdraw from.

import type { AbandonedPayment, KnownPayee, AppError, EarlierPayment, EarlierState, PaymentArrival, MovePurposeName, OutPoint, PurchaseIntent, PurchaseMove, ReviewedMove, TopUpIntent, UnshieldToPlatformOutcome, ContactPayQuoteInfo, PayoutStateName, PlatformPaymentTarget, TxCounterparty, PendingShield, ShieldedActivity, ShieldedSyncInfo, ShieldedAccount, ShieldedAddress, ShieldedFundraising, ShieldedViewingKey, ShieldedScanProgress, ShieldedPendingReason, ShieldedSpendOutcome, ShieldedSpendQuote, ShieldedSpendState, ShieldedStatus, UnrecordedSpend, UnresolvedSpend, HeldSpend, ShieldOutcome, ShieldPayee, FundAmount, ShieldQuote, MixedShieldQuote, Utxo, ShieldedMost, ShieldedMoveOutcome, ShieldedMoveTo, ShieldedMoveView, ShieldedSpendKind } from "../api/generated/types";
import { activityTxid, creditsToDuffs, SHIELDED_CODES, withoutPrivateDetails } from "../api/pending";
import { UNREAD_PAYMENTS } from "../api/errorText";
import { EXP, experimentalOverride } from "../settings/experimental";
import { coinJoinMovable, DRAIN_STEP, isCoinJoinCoin, mixedMoveBrings, mixerBusy, SHIELD_LOCK_FLOOR, SHIELD_LOCK_INPUTS, sweepToLock } from "./coinjoin";
import { checkGrant, HANDLERS, refuseUnsynced, requireNamed, useGrant, wallet, type Ctx } from "./handlers";
import { shieldedSeam } from "./shieldedSeam";
import { nextRowAt, type PlatformWorld } from "./pending";
import type { FixtureWallet, World } from "./scenarios";
import { fundingHeld, moveCoreBalance, paysALock, refusesFunding } from "./send";
import { arriveLater } from "./incoming";
import { drainFee, FIXTURE_NOW, LOCK_FEE_DUFFS, LOCK_INPUT_FEE, lockCoins } from "./wallet";

const CREDITS_PER_DUFF = 1000n;
/** Platform's flat fee for a shield, in credits. */
const POOL_FEE_CREDITS = 10_000_000n;
/** Platform's storage rate (disk 27,000 + processing 400 credits/byte) and v13 shielded spend fee constants
 * matching `dpp::shielded::compute_minimum_shielded_fee`, `compute_shielded_unshield_fee`, and
 * `compute_shielded_withdrawal_fee` (protocol version 13). */
const STORAGE_CREDIT_PER_BYTE = 27_400n;
const PROOF_VERIFICATION_FEE_CREDITS = 100_000_000n;
const PER_ACTION_PROCESSING_FEE_CREDITS = 22_000_000n;
const STORAGE_BYTES_PER_ACTION = 344n;
const PROTOCOL_PER_ACTION_FEE_CREDITS = PER_ACTION_PROCESSING_FEE_CREDITS + STORAGE_BYTES_PER_ACTION * STORAGE_CREDIT_PER_BYTE;
/** An unshield to Platform's flat cost on top of the spend's fee (`compute_shielded_unshield_fee`): the
 * address it credits, 222 bytes at 27,000 + 400 credits a byte. */
export const UNSHIELD_ADDRESS_FEE_CREDITS = 222n * STORAGE_CREDIT_PER_BYTE;
/** A withdrawal to Core's flat cost on top of the spend's fee (`compute_shielded_withdrawal_fee`): the
 * withdrawal document it writes, 4,100 bytes at 27,000 + 400 credits a byte. */
export const WITHDRAWAL_DOCUMENT_FEE_CREDITS = 4_100n * STORAGE_CREDIT_PER_BYTE;
/** The smallest lock whose credits clear the pool fee. */
const MIN_SHIELD_DUFFS = 20_000;
const NOW = Math.floor(FIXTURE_NOW.getTime() / 1000);

/** What the next spend (a send, an unshield or a shield) comes to. */
export type SpendResult = "done" | "unknown" | "refused";

export interface ShieldedWorld {
  /** The network takes shielded transitions; `false`: every call but the status is `shielded.not_active`. */
  active: boolean;
  /** The upgrade could not move the old Shielded records, and why: every call, the status's
   * included, is `shielded.store_closed`. */
  closed?: "in_use" | "damaged" | "failed" | "no_upgrade_copy";
  /** The records of the open payments can't be read (`open_sends.rs`). */
  sendsUnread?: boolean;
  /** Keys bound and the notes scanned. */
  ready: boolean;
  /** A sync pass is running on a ready account. */
  scanning?: boolean;
  /** A confirmed move's background refresh runs until this time (ms): the sync reads say syncing. */
  refreshUntil?: number;
  /** The fee limit of a move or payment from the Dash wallet, which grows with its coins; unset: the usual one. */
  lockFeeDuffs?: number;
  /** The move's change or new note the refresh has not found yet: the ledger's balance lacks it until then. */
  unseenCredits?: string;
  /** The status can't say what is still to come. */
  unseenUnread?: boolean;
  /** Whether this device found Dash in the balance or recorded an operation of it; `null`: that can't be read. Unset: it
   * didn't, as just after a restore from the recovery phrase. */
  used?: boolean | null;
  /** A pass looked through all of it on this device, at this start or an earlier one; `null`: that can't be read. Unset:
   * none did, as just after a restore from the recovery phrase. */
  lookedBefore?: boolean | null;
  /** Where the viewing key stands; unset: bound. Not bound, nothing scans and no address reads. */
  account?: ShieldedAccount;
  /** The running first scan's progress through the pool's tree. */
  scan?: ShieldedScanProgress;
  /** The last pass failed. */
  lastPassFailed?: boolean;
  /** The quote of a registration paid from Shielded fails. */
  quoteFails?: boolean;
  /** It never answers, as while a pass holds the store. */
  quoteHangs?: boolean;
  /** `shielded_sync_info` fails (the status bar's read of it). */
  syncInfoFails?: boolean;
  /** When the last completed pass ended (Unix seconds); 20 s before the fixture's now if unset. */
  lastSyncAt?: number;
  /** The notes the balance is made of (credits): a spend is then priced per action, as the engine's
   * note selection prices it. Unset: one flat fee. */
  notes?: string[];
  /** The notes the account has received, spent ones and change included (the fundraising count).
   * Unset: one per Activity row that did not fail (a payment in or a shield brings a note, a payment
   * out its change). Unknown while not `ready`. */
  receivedNotes?: number;
  /** The notes of an identity's tip account, which a spend takes from after account 0's (credits each);
   * part of `balance`. */
  tipNotes?: string[];
  proverReady: boolean;
  /** Spendable credits. */
  balance: string;
  /** `false`: this build cannot spend from Shielded, so a send or unshield refuses `platform.unavailable`. Unset: it can. */
  spendsAvailable?: boolean;
  address: string;
  /** How many times New address was asked for one. */
  newAddresses?: number;
  pendingShields: PendingShield[];
  /** Payments the wallet has no record of the lock of: the status does not list them (their txids). */
  unlisted?: string[];
  /** The pool's fee is not known, so neither is what an open payment delivers. */
  poolFeeUnknown?: boolean;
  /** What `earlier_payments` says of an open payment, by its lock's txid; unset: by its state. */
  earlier?: Partial<Record<string, EarlierState>>;
  /** What the next look at an earlier payment comes to: its arrival, for one the user answered or was warned of or
   * (`meanwhile`) for any, or no answer. */
  look?: "arrived" | "unchecked" | "meanwhile";
  /** Payments that arrived after the user had been told that it is not known, or had said that they didn't, until they
   * were shown that. */
  untold?: PendingShield[];
  /** The open payments that Send warned the user of. */
  warned?: string[];
  /** What a Finish comes to before it uses its approval: its Dash had been used, or later payments can't be read. */
  finish?: "arrived" | "used" | "unread";
  activity: ShieldedActivity[];
  next: SpendResult;
  /** The next gift card's Shielded payment goes out and its record can't be read. */
  recordLost?: boolean;
  /** Spends whose result is not confirmed (`pending`): the library re-sends them itself. */
  unresolved: UnresolvedSpend[];
  /** Spends of unknown result whose record was lost (DEC-1057). */
  unrecorded: UnrecordedSpend[];
  /** Spends that may still go through, whose notes are held (out of `balance`). */
  held?: HeldSpend[];
  /** Credits the `held` spends hold. */
  heldCredits?: string;
  /** How a shield ends: applied, the lock waiting for its proof, proved with its apply unknown
   * (`checking`), or locked and refused by Platform (`notApplied`). */
  shield: "applied" | "proofWaiting" | "checking" | "notApplied";
  /** Platform still refuses to apply a resumed lock. */
  resumeNotApplied?: boolean;
  /** What a resumed shield comes to when it is not applied at once: still waiting on its proof, or unknown. */
  resumeStays?: "proofWaiting" | "checking";
  /** A lock left waiting for its proof gets it this long after (ms): its pending shield turns proved. */
  proofAfterMs?: number;
  /** When each waiting lock gets its proof (ms since the epoch). */
  proofDue?: Record<string, number>;
  /** The pool has too few notes to withdraw from (`shielded.pool_too_small`). */
  poolTooSmall: boolean;
  /** How many of the next reads of the Dash moved for a gift card order fail. */
  purchasesUnread?: number;
  /** A hooked unshield refused for the pool's note floor whose signed spend and notes stay held. */
  poolTooSmallHeld?: boolean;
  /** The pool's proved note count a registration's readiness reads (C-funding F16); unset: 120
   * while `poolTooSmall`, else unknown, which passes. */
  poolNotes?: number;
  /** The notes are resting until then (Unix seconds; C-funding F17): a registration cannot use
   * them yet. Unset: rested. */
  restingUntil?: number;
  /** A shield from the main balance whose lock signed and got no verdict (`SHIELD_STEP`): Tools ▸
   * Repair lists it, priced on every spendable coin of the main balance. `"blocked"`: Repair lists it
   * and can never settle it (no known lock). */
  shieldUnknown?: boolean | "blocked";
  /** An earlier lock of the wallet is still being sent (`platform.will_be_sent`): `"row"` names an
   * unresumed lock row by its 64-hex txid (not listed in Repair); `"step"` names `SHIELD_STEP` and
   * `"drainStep"` names `DRAIN_STEP` (both listed in Tools ▸ Repair). */
  shieldWillBeSent?: "row" | "step" | "drainStep";
  /** The moves of several transitions out of the pool (the engine's `shielded-move:` records). */
  moves?: FixtureMove[];
  /** The next move of several transitions stops before its transition of this index (0-based), as a
   * lapsed grant leaves it: unfinished, the rest in Shielded. */
  moveStopsAt?: number;
  /** The next move of several transitions finds this transition's notes spent elsewhere: it stops for good. */
  moveBlocksAt?: number;
  /** A payment authorised now signs with a lease's own key, whatever the vault's state: a move plans at most
   * `MAX_TRANSITIONS_OWN_KEY` transitions (`ceilingOf`). */
  ownKey?: boolean;
  /** The withdrawals made for a payment (the engine's `shielded-purchase:` links), by activity row;
   * `arrived` once the Dash wallet can spend what it brought; `maybePaid` once the payment may have been sent. */
  purchases?: (PurchaseIntent & { activity: string; address: string; at: number; brings: number; arrived?: boolean; maybePaid?: boolean })[];
  /** Every quote of a move out of the pool is refused so, as the engine refuses one (its code and data). */
  quoteRefusal?: { code: string; data?: unknown };
}

/** Another address of the wallet's Shielded balance, a different one each time. */
export function newShieldedAddress(s: ShieldedWorld): string {
  s.newAddresses = (s.newAddresses ?? 0) + 1;
  // Hex, without the two digits a bech32 address never holds.
  const end = s.newAddresses.toString(16).padStart(4, "0").replaceAll("1", "q").replaceAll("b", "z");
  return s.address.slice(0, -end.length) + end;
}

/** A move of several transitions as the fixture keeps it. */
export interface FixtureMove {
  id: string;
  to: ShieldedMoveTo;
  address: string;
  createdAt: number;
  /** `source`: the account a transition's notes are of, 0 or the tip account (1). */
  steps: { credits: string; fee: string; taken: string[]; done: boolean; activity?: string; source?: number }[];
  dismissed: boolean;
  /** The gift card payment it is made for. */
  purchase?: PurchaseIntent | null;
  /** A transition's notes were spent elsewhere: no more run. */
  blocked?: boolean;
  /** A note received since takes the next transition's notes' place: a finish would refuse. */
  pickTaken?: boolean;
  /** Another version of the app wrote the record: shown, never run. */
  unreadable?: boolean;
  /** The move's address is not the wallet's yet (a sync resolves it): a finish would refuse. */
  resolving?: boolean;
}

/** Dashfund's public test vector (`dashfund-view`): a testnet incoming viewing key and its address at
 * diversifier index 1, the fundraising address (pinned in dw-engine `shielded_fundraising.rs`). */
export const FUNDRAISING_KEY = "tdashivk1vx46806p6t3sswj6pqvykdys6v8xenq2gwuv8v4kue0gdqtvg3evvxmp09j5sdeesgurvk8uqy2p26cnw239hfxdjazdtpnf0sgwggcdshq3q";
export const FUNDRAISING_ADDRESS = "tdash1zzutgzpgyatzyf0whmp70tc9p5nxsq762hh6wljwanqa3kenhn0kkkm2q39t4jkcjq7dxxqe4u7vt";

/** The step of the shield `shieldUnknown` leaves possibly sent. */
export const SHIELD_STEP = "shield/1/funding";

/** The txid of the unresumed lock row `shieldWillBeSent: "row"` names. */
export const SHIELD_ROW_TXID = "9f".repeat(32);

export const newShieldedWorld = (): ShieldedWorld => ({
  active: true,
  ready: true,
  proverReady: true,
  balance: "125000000000",
  address: "tdash1zq0k8yv6m2e3x9n4c5w7a8s0d2f4g6h8j0k2l4m6n8p0q2r4s6t8u0v2w4x6y8z0a2c4e6g8j0m2",
  pendingShields: [],
  activity: [
    { id: "sh-3", kind: "received", direction: "in", credits: "50000000000", feeCredits: null, counterparty: null, memo: "Lunch", blockHeight: 1_200_100, status: "confirmed", createdAt: NOW - 2 * 86_400 },
    { id: "sh-2", kind: "sent", direction: "out", credits: "10000000000", feeCredits: "20000000", counterparty: "tdash1zxyz", memo: null, blockHeight: 1_200_050, status: "confirmed", createdAt: NOW - 4 * 86_400 },
    { id: "sh-1", kind: "shieldFromCore", direction: "selfTransfer", credits: "85000000000", feeCredits: "10000000", counterparty: null, memo: null, blockHeight: 1_200_000, status: "confirmed", createdAt: NOW - 6 * 86_400 },
  ],
  next: "done",
  unresolved: [],
  unrecorded: [],
  shield: "applied",
  poolTooSmall: false,
});

/** `n` payments that may still go through hold notes of `s`: 0.3 DASH each, sent an hour apart. */
export function holdShielded(s: ShieldedWorld, n: number): void {
  const held = Array.from({ length: n }, (_, i) => ({ activityId: `sh-held-${i + 1}`, transition: String(i + 1).repeat(64), credits: "30000000000" }));
  s.held = held;
  s.heldCredits = String(30_000_000_000n * BigInt(n));
  const rows: ShieldedActivity[] = held.map((h, i) => ({ id: h.activityId, kind: "sent", direction: "out", credits: "29980000000", feeCredits: "20000000", counterparty: "tdash1zxyz", memo: null, blockHeight: null, status: i === 0 ? "failed" : "unknown", createdAt: NOW - 3600 * (i + 1) }));
  s.activity = [...rows, ...s.activity];
}

const raise = (code: string, message: string, data: unknown = null): never => {
  throw { code, message, data } as unknown as AppError;
};
const absent = (call: string) => ({ code: "platform.not_implemented", message: `the fixture backend has no handler for ${call}`, data: { kind: "call", call } });

function shieldedOf(ctx: Ctx, walletId: string, call: string, gated = true): ShieldedWorld {
  const s = ctx.world.pending.shielded;
  if (s === null) throw absent(call);
  wallet(ctx.world, walletId);
  if (s.closed) raise(SHIELDED_CODES.storeClosed, "the shielded store stays closed this session", { kind: "reason", reason: s.closed });
  if (gated && !s.active) raise(SHIELDED_CODES.notActive, "the fixture network takes no shielded transitions", { kind: "protocol", protocolVersion: 11, activationVersion: 12 });
  return s;
}

/** How long the fixture's background refresh after a confirmed move runs. */
export const FIXTURE_REFRESH_MS = 8_000;

/** As the engine after a confirmed move: the refresh runs in the background, after the move ends, and
 * until it finds the move's `unseen` note the ledger's balance lacks it. Its find is an event. */
function refreshLater(ctx: Ctx, walletId: string, s: ShieldedWorld, unseen: bigint) {
  s.refreshUntil = Date.now() + FIXTURE_REFRESH_MS;
  s.unseenCredits = String(unseen);
  if (unseen <= 0n) return;
  const timer: unknown = setTimeout(() => shieldedChanged(ctx, walletId), FIXTURE_REFRESH_MS + 10);
  (timer as { unref?: () => void }).unref?.();
}

const refreshing = (s: ShieldedWorld) => s.refreshUntil !== undefined && Date.now() < s.refreshUntil;

/** What a running refresh has not found yet. */
const unseenNow = (s: ShieldedWorld): bigint => (refreshing(s) ? BigInt(s.unseenCredits ?? "0") : 0n);

/** The ledger's spendable balance: without the note a running refresh has not found yet. */
function ledgerBalance(s: ShieldedWorld): string {
  const balance = BigInt(s.balance) - unseenNow(s);
  return String(balance > 0n ? balance : 0n);
}

/** The waiting locks whose proof landed by now. */
function landProofs(s: ShieldedWorld) {
  const due = s.proofDue ?? {};
  if (!s.pendingShields.some((p) => !p.proved && due[p.txid] !== undefined && Date.now() >= due[p.txid])) return;
  s.pendingShields = s.pendingShields.map((p) => (!p.proved && due[p.txid] !== undefined && Date.now() >= due[p.txid] ? { ...p, proved: true } : p));
}

function effectiveSpendsAvailable(world: World, s: ShieldedWorld): boolean {
  const override = experimentalOverride(world.settings.ui, world.launch.network.dirName, EXP.shieldedSpends);
  if (override !== undefined) return override;
  return s.spendsAvailable ?? true;
}

/** What a lock delivers: its value less the pool's fee. */
const delivers = (s: ShieldedWorld, p: Pick<PendingShield, "duffs">): number | undefined => (s.poolFeeUnknown ? undefined : p.duffs - Number(POOL_FEE_CREDITS / CREDITS_PER_DUFF));

function status(world: World, s: ShieldedWorld): ShieldedStatus {
  landProofs(s);
  const spendsAvailable = effectiveSpendsAvailable(world, s);
  if (!s.active) return { active: false, protocolVersion: 11, activationVersion: 12, ready: false, balance: "0", unseen: "0", pending: "0", pendingShields: [], unresolvedSpends: [], heldSpends: [], held: "0", unrecordedSpends: [], syncedIndex: null, lastSyncAt: null, syncing: false, proverReady: false, spendsAvailable, account: null, scan: null, lastPassFailed: false };
  const pending = s.activity.filter((a) => a.status === "pending").reduce((n, a) => n + BigInt(a.credits), 0n);
  const account = s.account ?? "bound";
  const established = s.ready && account === "bound";
  const syncing = account === "bound" && ((s.scanning ?? (!established && !s.lastPassFailed)) || refreshing(s));
  return { active: true, protocolVersion: 13, activationVersion: 12, ready: established, balance: ledgerBalance(s), unseen: s.unseenUnread ? null : established ? String(unseenNow(s)) : "0", pending: String(pending), pendingShields: s.pendingShields.filter((p) => !s.unlisted?.includes(p.txid)).map((p) => ({ ...p, delivers: delivers(s, p) })), unresolvedSpends: account === "bound" ? s.unresolved : [], heldSpends: account === "bound" ? (s.held ?? []) : [], held: account === "bound" ? (s.heldCredits ?? "0") : "0", unrecordedSpends: s.unrecorded, syncedIndex: established ? 4096 : null, lastSyncAt: established ? (s.lastSyncAt ?? NOW - 20) : null, syncing, proverReady: s.proverReady, spendsAvailable, account, scan: syncing ? (s.scan ?? null) : null, lastPassFailed: !!s.lastPassFailed };
}

const ready = (s: ShieldedWorld) => {
  if (!s.ready) raise(SHIELDED_CODES.notSynced, "Shielded is not synced yet");
};

/** The spend's grant: a `platformOp` whose credit budget covers `needed`, issued for `pays` where it pays someone
 * else, and for no payment where it stays in the wallet. */
function spendGrant(ctx: Ctx, walletId: string, grant: string, needed: bigint, pays?: PlatformPaymentTarget) {
  const g = checkGrant(ctx.world, grant, walletId, ["platformOp"]);
  if (pays) requireNamed(g, pays);
  if (g?.grant.purpose.kind !== "platformOp" || (!pays && g.grant.purpose.to)) return raise("platform.grant_invalid", "grant invalid");
  if (BigInt(g.grant.purpose.maxCredits) < needed) raise("platform.grant_exceeded", "grant exceeded", { kind: "budget", purpose: "credits", needed: String(needed), remaining: g.grant.purpose.maxCredits });
  useGrant(ctx.world, grant);
}

const shieldedChanged = (ctx: Ctx, walletId: string) => ctx.emit({ kind: "platform", network: ctx.world.launch.network.dirName, walletId, change: { domain: "shielded" } });

/** The engine's event once a Shielded transition was tried, whatever came of it, and once an earlier payment was
 * answered for: as the call answers. */
function shieldedMoved(ctx: Ctx, walletId: string) {
  const tell = () => shieldedChanged(ctx, walletId);
  if (ctx.whenAnswered) ctx.whenAnswered(tell);
  else tell();
}

function addRow(s: ShieldedWorld, row: Omit<ShieldedActivity, "id" | "createdAt" | "blockHeight">) {
  s.activity = [{ ...row, id: `sh-${s.activity.length + 1}`, createdAt: NOW, blockHeight: row.status === "confirmed" ? 1_200_200 : null }, ...s.activity];
}

/** Links the withdrawals added since `s` had `rows` rows to `purchase`, as the engine's dispatch hook does. */
function linkPurchase(s: ShieldedWorld, purchase: PurchaseIntent | null | undefined, rows: number) {
  const made = s.activity.slice(0, s.activity.length - rows).filter((a) => a.kind === "withdrawal");
  if (purchase) s.purchases = [...(s.purchases ?? []), ...made.map((a) => ({ ...purchase, activity: a.id, address: a.counterparty ?? "", at: Math.floor(Date.now() / 1000), brings: Number(BigInt(a.credits) / CREDITS_PER_DUFF) }))];
}

const grantFor = (credits: bigint) => ({ maxDuffs: 0, maxCredits: String(credits) });

/** How many of the main balance's coins a lock of `duffs` takes, largest first (the engine's
 * `asset_lock_count`): a lock takes at most `SHIELD_LOCK_INPUTS`. */
export const lockInputs = (w: FixtureWallet, duffs: number) => lockCoins(w.coins.filter(paysALock).map((u) => u.amount), duffs).inputs;

function shieldQuote(ctx: Ctx, walletId: string, duffs: number): ShieldQuote {
  const s = shieldedOf(ctx, walletId, "shield_quote");
  // As the engine answers while the account is not established: the generic Platform refusal (pasta's preview, 03-…png).
  if (!s.ready) raise("platform.unavailable", "the fixture account is not established yet");
  if (duffs < MIN_SHIELD_DUFFS) raise(SHIELDED_CODES.belowMinimum, "below the minimum", { kind: "number", value: MIN_SHIELD_DUFFS });
  // A lock that may already be applied (`consumption_unknown`) blocks no new shield; any other pending one does.
  const blocking = s.pendingShields.find((p) => !p.consumptionUnknown);
  if (blocking) raise(SHIELDED_CODES.shieldPending, "an earlier shield is pending", { kind: "txid", txid: blocking.txid });
  const feeDuffs = s.lockFeeDuffs ?? LOCK_FEE_DUFFS;
  const total = duffs + feeDuffs;
  // As the engine: the main balance must cover the lock and its fee bound, in at most 50 coins.
  const w = wallet(ctx.world, walletId);
  const available = w.coins.filter(paysALock).reduce((n, c) => n + c.amount, 0);
  if (total > available) {
    const held = fundingHeld(ctx.world, w);
    raise(SHIELDED_CODES.fundingInsufficient, "insufficient funds", { kind: "duffs", needed: total, available, ...held });
  }
  if (w.coins.some(refusesFunding)) raise(SHIELDED_CODES.coinsLocked, "coins locked");
  const inputs = lockInputs(w, duffs);
  if (inputs > SHIELD_LOCK_INPUTS) raise(SHIELDED_CODES.tooManyInputs, "too many inputs", { kind: "number", value: inputs });
  return { duffs, feeDuffs, totalDuffs: total, poolFeeCredits: String(POOL_FEE_CREDITS), credits: String(BigInt(duffs) * CREDITS_PER_DUFF - POOL_FEE_CREDITS), grant: { maxDuffs: total, maxCredits: "0" }, max: null };
}

/** A Core Max's plan (`core_max.rs`): one lock of every final coin of the funding accounts (BIP44, BIP32,
 * DashPay receiving: not a CoinJoin coin), the fee out of it. A locked or held coin stays (`heldDuffs`, without a small one
 * that dust protection locked), but a coin of 1,000 or 4,000 that is only held refuses Max. The CoinJoin coins stay (`leftDuffs`) unless mixed coins are
 * included (`includeMixed`), as do
 * the funding coins not final yet (`arrivingDuffs`). Refused as the engine refuses, each code under
 * `domain` (the shield's `shielded.*`, the fund's `credits.*`); below `floor` it names what Max would
 * move, what stays in CoinJoin, what is still arriving and whether that plan of the final and arriving
 * coins together, every arriving coin taken as final, would clear `floor` (`arrivingClears`). */
export function coreMaxPlan(world: Ctx["world"], walletId: string, domain: "shielded" | "credits", floor: number, includeMixed = false) {
  if (mixerBusy(world, walletId)) raise(`${domain}.mixing_active`, "stop mixing first");
  const w = wallet(world, walletId);
  const isFinal = (u: Utxo) => u.confirmations > 0 || u.instantLocked;
  const funding = w.coins.filter((u) => u.coinjoinRounds === null && u.excluded === null);
  const stays = new Set(funding.filter((u) => u.userLocked || u.reserved || u.masternodeHeld));
  if ([...stays].some((u) => isFinal(u) && u.reserved && !u.userLocked && (u.amount === 100_000_000_000 || u.amount === 400_000_000_000))) raise(`${domain}.coins_locked`, "coins locked");
  const blocks = funding.find((u) => isFinal(u) && !stays.has(u) && u.assetLockSpendable === false);
  if (blocks) raise(`${domain}.coins_locked`, "coins locked", { kind: "reason", reason: blocks.coinjoinDenominated ? "denomination" : "unavailable" });
  const said = [...stays].filter((u) => !u.dustLocked);
  const heldDuffs = said.reduce((n, u) => n + u.amount, 0);
  const heldReason = (["userLocked", "masternode", "reserved"] as const).find((reason) => said.some((u) => (u.masternodeHeld ? "masternode" : u.reserved ? "reserved" : "userLocked") === reason));
  const main = funding.filter((u) => !u.coinjoinDenominated && !stays.has(u) && u.amount > LOCK_INPUT_FEE);
  let coreFinal = main.filter(isFinal);
  if (world.maxHeldReason) raise(`${domain}.coins_locked`, "coins locked", { kind: "reason", reason: world.maxHeldReason });
  // With mixed coins included, the coins "Move mixed coins" takes plan beside the funding accounts' as their own leg
  // (`mixedDuffs`), no longer left: to Platform the sweep's (From's `coinjoinAccount`), to Shielded the drain's, refused
  // as `drainQuote` refuses them but for too many coins, which that move combines first. That leg goes as its own move:
  // to Shielded each leg bounds its own fee and the input cap is the core leg's; to Platform one lock follows the sweep,
  // of its outputs and the core coins, unless it brings nothing worth a lock. To Shielded a leg that can't pay for its
  // own move is left where the other can (`legs_that_pay`).
  const sweep = sweepToLock(includeMixed && domain === "credits" ? w.coins.filter((u) => isCoinJoinCoin(world, u) && u.confirmations > 0 && !u.userLocked) : []);
  const drain = () => {
    const coins = coinJoinMovable(w, world);
    if (coins.some((u) => u.userLocked && !u.reserved)) raise(`${domain}.coins_locked`, "coins locked", { kind: "reason", reason: "userLocked" });
    if (coins.some((u) => u.reserved)) raise(`${domain}.coins_locked`, "coins reserved", { kind: "reason", reason: "reserved" });
    const unconfirmed = coins.filter((u) => u.confirmations === 0).length;
    if (unconfirmed > 0) raise(`${domain}.coins_unconfirmed`, `${unconfirmed} mixed coins are not confirmed yet`, { kind: "number", value: unconfirmed });
    if (coins.length === 0 || mixedMoveBrings(coins, floor) !== null) return coins;
    // Too little to pay for its move: it stays, and the rest goes.
    if (coreFinal.length === 0) raise(`${domain}.below_minimum`, "below the minimum", { kind: "number", value: floor });
    return [];
  };
  const mixedFinal = includeMixed ? (domain === "shielded" ? drain() : sweep.coins) : [];
  const pays = coreFinal.reduce((n, u) => n + u.amount, 0) - drainFee(coreFinal.length) >= floor;
  if (domain === "shielded" && mixedFinal.length > 0 && !pays) coreFinal = [];
  const final = [...coreFinal, ...mixedFinal];
  const coinSet = final.map((u) => `${u.outpoint.txid}:${u.outpoint.vout}`).sort().join(",");
  const mixedDuffs = mixedFinal.reduce((n, u) => n + u.amount, 0) - sweep.stays;
  const capped = coreFinal.length + sweep.toLock.length;
  if (capped > SHIELD_LOCK_INPUTS) raise(`${domain}.too_many_inputs`, "too many inputs", { kind: "number", value: capped });
  const totalDuffs = final.reduce((n, u) => n + u.amount, 0) - sweep.stays;
  const feeOf = (core: number) => {
    if (domain === "credits") return mixedDuffs - sweep.toLock.reduce((a, b) => a + b, 0) + drainFee(core + sweep.toLock.length);
    return mixedFinal.length ? mixedDuffs - (mixedMoveBrings(mixedFinal, floor) ?? 0) + (core > 0 ? drainFee(core) : 0) : drainFee(core);
  };
  const feeDuffs = feeOf(coreFinal.length);
  const duffs = Math.max(0, totalDuffs - feeDuffs);
  const leftDuffs = w.coins.filter((u) => (!funding.includes(u) || (coreFinal.length === 0 && main.includes(u) && isFinal(u))) && !mixedFinal.includes(u) && u.spendable && !u.reserved).reduce((n, u) => n + u.amount, sweep.stays);
  const arriving = main.filter((u) => !isFinal(u));
  const arrivingDuffs = arriving.reduce((n, u) => n + u.amount, 0);
  if (duffs < floor) {
    const inputs = coreFinal.length + arriving.length;
    const arrivingBlock = inputs > SHIELD_LOCK_INPUTS ? "inputCap" : null;
    const arrivingClears = arriving.length > 0 && arrivingBlock === null && totalDuffs + arrivingDuffs - feeOf(inputs) >= floor;
    const otherArrivingDuffs = w.coins.filter((u) => !funding.includes(u) && u.confirmations === 0 && !u.instantLocked && u.excluded === null).reduce((n, u) => n + u.amount, 0);
    raise(`${domain}.below_minimum`, "below the minimum", { kind: "maxMinimum", min: floor, duffs, leftDuffs, arrivingDuffs, arrivingClears, arrivingBlock, heldDuffs, ...(heldReason && { heldReason }), otherArrivingDuffs });
  }
  // Each leg is its own lock: a shield of both pays the pool fee twice.
  const locks = mixedFinal.length > 0 && coreFinal.length > 0 ? 2 : 1;
  return { totalDuffs, feeDuffs, duffs, locks, max: { inputs: final.length, leftDuffs, arrivingDuffs, heldDuffs, ...(heldReason && { heldReason }), coinSet, mixedDuffs } };
}

/** A shield's quote of `amount`: an amount with the fee on top, or a Core Max. */
function shieldQuoteOf(ctx: Ctx, walletId: string, amount: FundAmount): ShieldQuote {
  if (amount.kind === "duffs") return shieldQuote(ctx, walletId, amount.duffs);
  const s = shieldedOf(ctx, walletId, "shield_quote");
  if (!s.ready) raise("platform.unavailable", "the fixture account is not established yet");
  const blocking = s.pendingShields.find((p) => !p.consumptionUnknown);
  if (blocking) raise(SHIELDED_CODES.shieldPending, "an earlier shield is pending", { kind: "txid", txid: blocking.txid });
  const p = coreMaxPlan(ctx.world, walletId, "shielded", SHIELD_LOCK_FLOOR, amount.kind === "allWithMixed");
  const poolFees = POOL_FEE_CREDITS * BigInt(p.locks);
  return { duffs: p.duffs, feeDuffs: p.feeDuffs, totalDuffs: p.totalDuffs, poolFeeCredits: String(poolFees), credits: String(BigInt(p.duffs) * CREDITS_PER_DUFF - poolFees), grant: { maxDuffs: p.totalDuffs, maxCredits: "0" }, max: p.max };
}

/** "Move mixed coins" to Shielded (`shield_drain.rs`): the drain's checks, then `plan_of` over every
 * coin of the CoinJoin account, which the lock takes all of. */
function drainQuote(ctx: Ctx, walletId: string, call: string): { quote: MixedShieldQuote; coins: Utxo[] } {
  const s = shieldedOf(ctx, walletId, call);
  if (!s.ready) raise("platform.unavailable", "the fixture account is not established yet");
  if (mixerBusy(ctx.world, walletId)) raise(SHIELDED_CODES.mixingActive, "stop mixing first");
  const blocking = s.pendingShields.find((p) => !p.consumptionUnknown);
  if (blocking) raise(SHIELDED_CODES.shieldPending, "an earlier shield is pending", { kind: "txid", txid: blocking.txid });
  const coins = coinJoinMovable(wallet(ctx.world, walletId));
  if (coins.some((u) => u.reserved)) raise(SHIELDED_CODES.coinsLocked, "coins locked");
  const unconfirmed = coins.filter((u) => u.confirmations === 0).length;
  if (unconfirmed > 0) raise(SHIELDED_CODES.coinsUnconfirmed, `${unconfirmed} mixed coins are not confirmed yet`, { kind: "number", value: unconfirmed });
  if (coins.length === 0) raise(SHIELDED_CODES.nothingToMove, "fixture: the CoinJoin account has nothing to drain");
  if (mixedMoveBrings(coins) === null) raise(SHIELDED_CODES.belowMinimum, "below the minimum", { kind: "number", value: SHIELD_LOCK_FLOOR });
  if (coins.length > SHIELD_LOCK_INPUTS) raise(SHIELDED_CODES.tooManyInputs, "too many inputs", { kind: "number", value: coins.length });
  const totalDuffs = coins.reduce((n, u) => n + u.amount, 0);
  const fullyMixedDuffs = coins.filter((u) => (u.coinjoinRounds ?? 0) >= ctx.world.coinjoin.settings.rounds).reduce((n, u) => n + u.amount, 0);
  const feeDuffs = drainFee(coins.length);
  const duffs = totalDuffs - feeDuffs;
  const credits = String(BigInt(duffs) * CREDITS_PER_DUFF - POOL_FEE_CREDITS);
  const quote = { inputs: coins.length, totalDuffs, feeDuffs, duffs, poolFeeCredits: String(POOL_FEE_CREDITS), credits, fullyMixedDuffs, notFullyMixedDuffs: totalDuffs - fullyMixedDuffs };
  return { quote, coins };
}

/** A spend's fee per Orchard action, and the fewest actions a bundle has (`MIN_ACTIONS`). */
export const ACTION_FEE_CREDITS = 10_000_000n;
const MIN_ACTIONS = 2;
const actionsFee = (notes: number) => ACTION_FEE_CREDITS * BigInt(Math.max(notes, MIN_ACTIONS));
/** Base shielded spend fee at the fixture's protocol version (v13): proof verification plus per-action
 * processing and storage (`compute_minimum_shielded_fee`). Two actions = 162,851,200 credits. */
export const protocolBaseFee = (notes: number): bigint =>
  PROOF_VERIFICATION_FEE_CREDITS + PROTOCOL_PER_ACTION_FEE_CREDITS * BigInt(Math.max(notes, MIN_ACTIONS));

/** The most notes one spend takes: a seventh action's proof puts the transition over Platform's
 * 20,480-byte limit (the engine's `shielded_bound::max_notes` at protocols 14 and 15). */
export const MAX_SPEND_NOTES = 6;

/** The fee of spending `amount` from `notes`, as rs-platform-wallet's `select_notes_with_fee` works it
 * out (note_selection.rs): largest notes first, from the fee of `MIN_ACTIONS`, re-selected with the
 * fee of the notes taken. A shortfall names `amount` plus the fee it had reached, not the fee of every
 * note. Throws `{ needed }`. */
export function noteSelectionFee(notes: readonly bigint[], amount: bigint, flat = 0n, baseFee: (n: number) => bigint = actionsFee): bigint {
  return noteSelection(notes, amount, flat, baseFee).fee;
}

/** `noteSelectionFee`'s selection: its fee and how many notes it takes. */
export function noteSelection(notes: readonly bigint[], amount: bigint, flat = 0n, baseFee: (n: number) => bigint = actionsFee): { fee: bigint; taken: number } {
  const sorted = [...notes].sort((a, b) => (a < b ? 1 : a > b ? -1 : 0));
  const all = sorted.reduce((n, v) => n + v, 0n);
  const select = (fee: bigint) => {
    const required = amount + fee;
    if (all < required) throw { needed: required };
    let sum = 0n;
    let taken = 0;
    for (const v of sorted) {
      sum += v;
      taken++;
      if (sum >= required) break;
    }
    return { sum, taken };
  };
  let estimate = baseFee(MIN_ACTIONS) + flat;
  for (let i = 0; i < 6; i++) {
    const { sum, taken } = select(estimate);
    const exact = baseFee(taken) + flat;
    if (sum >= amount + exact) return { fee: exact, taken };
    estimate = exact;
  }
  throw { needed: amount + estimate };
}

/** The most one spend moves from `notes`: the largest `MAX_SPEND_NOTES` or fewer, less their fee. */
export function mostInOneMove(notes: readonly bigint[], flat: bigint, baseFee: (n: number) => bigint = actionsFee): bigint {
  const sorted = [...notes].sort((a, b) => (a < b ? 1 : a > b ? -1 : 0)).slice(0, MAX_SPEND_NOTES);
  let sum = 0n;
  let most = 0n;
  sorted.forEach((v, i) => {
    sum += v;
    const left = sum - baseFee(i + 1) - flat;
    if (left > most) most = left;
  });
  return most;
}

/** The most transitions one move plans (the engine's `MAX_TRANSITIONS`). */
export const MAX_TRANSITIONS = 24;

/** The most on a lease's own key (the engine's `MAX_TRANSITIONS_OWN_KEY`). */
export const MAX_TRANSITIONS_OWN_KEY = 5;

/** The ceiling of a move's transitions for a payment authorised now (the engine's `ceiling`): a lease's own key
 * when the vault holds no full key now (locked, or mixing only) or a device unlock opened it. */
function ceilingOf(ctx: Ctx, s: ShieldedWorld): number {
  const lock = ctx.world.lock;
  const own = s.ownKey || lock.deviceUnlocked || !["unlocked", "unencrypted", "noKeys"].includes(lock.state);
  return own ? MAX_TRANSITIONS_OWN_KEY : MAX_TRANSITIONS;
}

const desc = (notes: readonly bigint[]) => [...notes].sort((a, b) => (a < b ? 1 : a > b ? -1 : 0));

/** The most one transition moves from `pool` with no change, and how many of its largest notes that takes. */
function mostOne(pool: readonly bigint[], flat: bigint): { most: bigint; taken: number } {
  let sum = 0n;
  let most = 0n;
  let taken = 0;
  desc(pool).slice(0, MAX_SPEND_NOTES).forEach((v, i) => {
    sum += v;
    const left = sum - protocolBaseFee(i + 1) - flat;
    if (left > most) {
      most = left;
      taken = i + 1;
    }
  });
  return { most, taken };
}

/** The most up to `transitions` transitions move from `notes` (the engine's `whole`), and whether that
 * takes every note. */
export function wholeMove(notes: readonly bigint[], flat: bigint, transitions = MAX_TRANSITIONS): { credits: bigint; every: boolean } {
  let pool = desc(notes);
  let credits = 0n;
  for (let i = 0; i < transitions; i++) {
    const { most, taken } = mostOne(pool, flat);
    if (most <= 0n) break;
    credits += most;
    pool = pool.slice(taken);
  }
  return { credits, every: pool.length === 0 };
}

/** The transitions that move `credits` from `notes` (the engine's `plan`), or `null`. */
export function movePlan(notes: readonly bigint[], credits: bigint, flat: bigint): { credits: bigint; fee: bigint; taken: bigint[] }[] | null {
  let pool = desc(notes);
  let left = credits;
  const steps: { credits: bigint; fee: bigint; taken: bigint[] }[] = [];
  while (left > 0n) {
    if (steps.length === MAX_TRANSITIONS) return null;
    const { most } = mostOne(pool, flat);
    const take = left < most ? left : most;
    if (take <= 0n) return null;
    let picked: { fee: bigint; taken: number };
    try {
      picked = noteSelection(pool, take, flat, protocolBaseFee);
    } catch {
      return null;
    }
    steps.push({ credits: take, fee: picked.fee, taken: pool.slice(0, picked.taken) });
    pool = pool.slice(picked.taken);
    left -= take;
  }
  return steps;
}

/** Account 0's notes: those set, and any credit added since as one more note. */
function notesOf(s: ShieldedWorld): bigint[] | null {
  if (!s.notes) return null;
  const notes = s.notes.map(BigInt);
  const extra = BigInt(s.balance) - notes.reduce((n, v) => n + v, 0n) - tipsOf(s).reduce((n, v) => n + v, 0n);
  return extra > 0n ? [...notes, extra] : notes;
}

function tipsOf(s: ShieldedWorld): bigint[] {
  return (s.tipNotes ?? []).map(BigInt);
}

/** The notes of each account a spend takes from, account 0's first (the engine's `spend_sources`). */
function sourcesOf(s: ShieldedWorld): bigint[][] | null {
  const notes = notesOf(s);
  return notes && [notes, tipsOf(s)];
}

/** The least one transition of a move to the Dash wallet moves: Platform's withdrawal minimum, as the
 * payout's (topup.ts `WITHDRAW_RULES.min`). A move to Platform's is a credit. */
const MOVE_CORE_MIN = 1_190_000n;

/** The most one transition of a move to the Dash wallet moves: Platform's limit for one withdrawal (the
 * engine's `withdrawal::Rules::max`, 500 DASH; topup.ts `WITHDRAW_RULES.max`). The fixture mirrors the
 * engine's rule, it does not share it. A literal, not an import of `WITHDRAW_RULES`: that import would close
 * an import cycle (this module, the pending and registration fixtures); shieldedMove.test.ts ties the two.
 * A move to Platform's has no such limit. */
export const MOVE_CORE_MAX = 50_000_000_000_000n;

/** No limit on one transition (a move to Platform's; every note's worth with no ceiling). */
const UNCAPPED = 1n << 120n;

/** A transition counts toward Max only at its minimum and a duff more, so Max in whole duffs plans
 * (the engine's `SLACK`). */
const SLACK = CREDITS_PER_DUFF - 1n;

/** The most one transition moves from `pool` with no change, at most `cap`, and how many of its largest
 * notes it spends (the engine's `most_in_one`). */
function mostUnder(pool: readonly bigint[], flat: bigint, cap: bigint): { most: bigint; taken: number } {
  let sum = 0n;
  let most = 0n;
  let taken = 0;
  for (const [i, v] of desc(pool).slice(0, MAX_SPEND_NOTES).entries()) {
    sum += v;
    const left = sum - protocolBaseFee(i + 1) - flat;
    if (left > cap) break;
    if (left > most) {
      most = left;
      taken = i + 1;
    }
  }
  return { most, taken };
}

type Run = { run: bigint[]; every: boolean; change: boolean };

/** What each transition moves from one account's notes, largest first, at most `cap` each (the engine's
 * `runs`), whether they take every note, and whether the last leaves change: a note that alone moves more
 * than `cap` is one transition of `cap`, and ends them. */
function runsOf(notes: readonly bigint[], flat: bigint, transitions: number, min: bigint, cap: bigint): Run {
  let pool = desc(notes);
  const run: bigint[] = [];
  while (run.length < transitions) {
    const { most, taken } = mostUnder(pool, flat, cap);
    if (taken === 0 && pool.length > 0 && mostUnder(pool.slice(0, 1), flat, UNCAPPED).most > cap) {
      run.push(cap);
      return { run, every: false, change: true };
    }
    if (most <= 0n || most < min + SLACK) break;
    run.push(most);
    pool = pool.slice(taken);
  }
  return { run, every: pool.length === 0, change: false };
}

/** How many of each account's transitions the `n` that move the most take, at most one of them leaving
 * change (the engine's `best`). */
function bestOf(runs: Run[], n: number): number[] {
  const all = runs.flatMap((r, a) => r.run.map((v, i) => ({ v, a, i })));
  all.sort((x, y) => (x.v > y.v ? -1 : x.v < y.v ? 1 : x.a - y.a || x.i - y.i));
  const counts = runs.map(() => 0);
  let taken = 0;
  let change = false;
  for (const { a, i } of all) {
    if (taken === n) break;
    const changes = runs[a].change && i === runs[a].run.length - 1;
    if (changes && change) continue;
    change ||= changes;
    taken++;
    counts[a]++;
  }
  return counts;
}

/** The accounts in the order a plan lays them out: account order, but the one whose counted transitions end
 * in change last (the engine's `order`). */
function orderOf(runs: Run[], counts: number[]): number[] {
  const all = counts.map((_, a) => a).filter((a) => counts[a] > 0);
  const last = all.filter((a) => runs[a].change && counts[a] === runs[a].run.length);
  return [...all.filter((a) => !last.includes(a)), ...last];
}

/** The most up to `transitions` transitions move from every account's notes, each one account's (the
 * engine's `whole`), and whether that takes every note. */
export function wholeAcross(sources: readonly (readonly bigint[])[], flat: bigint, transitions = MAX_TRANSITIONS, min = 1n, cap = UNCAPPED): { credits: bigint; every: boolean } {
  const runs = sources.map((notes) => runsOf(notes, flat, transitions, min, cap));
  const counts = bestOf(runs, transitions);
  let credits = 0n;
  let every = true;
  runs.forEach((r, a) => {
    credits += r.run.slice(0, counts[a]).reduce((n, v) => n + v, 0n);
    every &&= r.every && counts[a] === r.run.length;
  });
  return { credits, every };
}

type PlannedStep = { credits: bigint; fee: bigint; taken: bigint[]; source: number };

/** The transitions that move `credits` from every account's notes (the engine's `plan`), or `null`: one
 * transition of the first account that carries it, else the fewest, account 0's first, each but the last
 * spending its notes whole. One whose last transition would move less than `min` throws `{ under }`, the
 * most under it that moves, in whole duffs. */
export function movePlanAcross(sources: readonly (readonly bigint[])[], credits: bigint, flat: bigint, min = 1n, cap = UNCAPPED, ceiling = MAX_TRANSITIONS): PlannedStep[] | null {
  for (const [source, notes] of credits <= cap ? sources.entries() : []) {
    try {
      const pool = desc(notes);
      const picked = noteSelection(pool, credits, flat, protocolBaseFee);
      if (picked.taken <= MAX_SPEND_NOTES) return [{ credits, fee: picked.fee, taken: pool.slice(0, picked.taken), source }];
    } catch {
      // Not this account's in one transition.
    }
  }
  const runs = sources.map((notes) => runsOf(notes, flat, ceiling, min, cap));
  let under: bigint | null = null;
  for (let n = 2; n <= ceiling; n++) {
    const counts = bestOf(runs, n);
    let slots = counts.reduce((a, b) => a + b, 0);
    let left = credits;
    const steps: PlannedStep[] = [];
    let short = false;
    for (const source of orderOf(runs, counts)) {
      let pool = desc(sources[source]);
      for (let k = 0; k < counts[source] && left > 0n && !short && under === null; k++) {
        slots--;
        const full = mostUnder(pool, flat, cap).most;
        // A note that alone moves more than `cap`: only a last transition takes it, leaving change.
        const most = full === 0n ? cap : full;
        const take = left < most ? left : most;
        const rest = left - take;
        if (rest > 0n && rest < min && slots > 0) {
          const moved = credits - rest;
          under = moved - (moved % CREDITS_PER_DUFF);
          break;
        }
        let picked: { fee: bigint; taken: number };
        try {
          picked = noteSelection(pool, take, flat, protocolBaseFee);
        } catch {
          short = true;
          break;
        }
        const taken = pool.slice(0, picked.taken);
        const whole = taken.reduce((a, v) => a + v, 0n) === take + picked.fee;
        if (take < min || (take !== left && !whole)) {
          short = true;
          break;
        }
        steps.push({ credits: take, fee: picked.fee, taken, source });
        pool = pool.slice(picked.taken);
        left -= take;
      }
    }
    if (under !== null) break;
    if (!short && left === 0n) return steps;
  }
  if (under !== null) throw { under };
  return null;
}

function spendQuote(ctx: Ctx, walletId: string, credits: string, expected: boolean, call: string, flat = 0n): ShieldedSpendQuote {
  const s = shieldedOf(ctx, walletId, call);
  ready(s);
  const c = BigInt(credits);
  // As the engine: a note no pass has found can't be spent.
  const available = ledgerBalance(s);
  if (c <= 0n) raise(SHIELDED_CODES.belowMinimum, "below the minimum", { kind: "number", value: 1 });
  const short = (needed: bigint) => raise(SHIELDED_CODES.insufficientFunds, "insufficient funds", { kind: "credits", needed: String(needed), available });
  const notes = notesOf(s);
  let fee = protocolBaseFee(MIN_ACTIONS) + flat;
  if (notes) {
    let taken = 0;
    try {
      ({ fee, taken } = noteSelection(notes, c, flat, protocolBaseFee));
    } catch (e) {
      short((e as { needed: bigint }).needed);
    }
    if (taken > MAX_SPEND_NOTES) raise(SHIELDED_CODES.tooManyNotes, "too many notes for one transition", { kind: "spendNotes", notes: taken, max: MAX_SPEND_NOTES, most: String(mostInOneMove(notes, flat, protocolBaseFee)) });
  }
  const total = c + fee;
  if (total > BigInt(available)) short(total);
  return { credits, feeCredits: String(fee), totalCredits: String(total), expectedDuffs: expected ? Number(c / CREDITS_PER_DUFF) : null, grant: grantFor(total), transitions: 1 };
}

/** Holds back the notes a spend of `total` takes, largest first, as the engine reserves them while the
 * spend is unresolved: they leave the spendable balance, change and all. */
function reserve(s: ShieldedWorld, total: bigint) {
  const notes = notesOf(s);
  if (!notes) {
    s.balance = String(BigInt(s.balance) - total);
    return;
  }
  const left = [...notes].sort((a, b) => (a < b ? 1 : a > b ? -1 : 0));
  let held = 0n;
  while (held < total && left.length) held += left.shift()!;
  s.notes = left.map(String);
  s.balance = String(left.reduce((n, v) => n + v, 0n));
}

/** A spend's end: refused, `pending` (it went out and its result is not confirmed: the notes stay
 * reserved, the row stays `pending` and the wallet re-sends it itself), or done with the balance debited. */
function endSpend(
  ctx: Ctx,
  walletId: string,
  total: bigint,
  row: Omit<ShieldedActivity, "id" | "createdAt" | "blockHeight" | "status">,
  pendingReason: ShieldedPendingReason | null = null,
): { state: ShieldedSpendState; unresolved: UnresolvedSpend | null; pendingDispatch?: ShieldedSpendOutcome["pendingDispatch"]; pendingReason: ShieldedPendingReason | null } {
  const s = ctx.world.pending.shielded!;
  shieldedMoved(ctx, walletId);
  if (s.next === "refused") raise(SHIELDED_CODES.spendRefused, "the fixture refuses the spend");
  if (s.next === "unknown" || pendingReason !== null) {
    reserve(s, total);
    addRow(s, { ...row, status: "pending", pendingDispatch: "queued" });
    const unresolved = { activityId: s.activity[0].id, transition: `ab${String(s.activity.length).padStart(62, "0")}`, attempts: 1 };
    s.unresolved = [...s.unresolved, unresolved];
    if (pendingReason !== null) {
      const heldEntry = { activityId: unresolved.activityId, transition: unresolved.transition, credits: String(total) };
      s.held = [...(s.held ?? []), heldEntry];
      s.heldCredits = String(BigInt(s.heldCredits ?? "0") + total);
    }
    return { state: "pending", pendingDispatch: "queued", unresolved, pendingReason };
  }
  s.balance = String(BigInt(s.balance) - total);
  if (s.notes) s.notes = s.balance === "0" ? [] : [s.balance];
  addRow(s, { ...row, status: "confirmed" });
  return { state: "done", unresolved: null, pendingReason: null };
}

/** The quote of an unshield to the wallet's own Platform address `to` (its receive address when `null`):
 * the gates, then the own-address rule, then the spend's refusals. */
function toPlatformQuote(ctx: Ctx, walletId: string, credits: string, to: string | null, call: string): { quote: ShieldedSpendQuote; platform: PlatformWorld; address: string } {
  shieldedOf(ctx, walletId, call);
  const p = ctx.world.pending.platform;
  if (!p) return raise("platform.unavailable", "the fixture has no Platform addresses");
  const address = to?.trim() ?? p.receive.address;
  if (address !== p.receive.address && !p.addresses.some((a) => a.address === address)) raise(SHIELDED_CODES.invalidAddress, "not this wallet's Platform address", { kind: "reason", reason: "not this wallet's Platform address" });
  return { quote: spendQuote(ctx, walletId, credits, false, call, UNSHIELD_ADDRESS_FEE_CREDITS), platform: p, address };
}

/** Records an unshield to `address`, `topUp` the identity top-up it is made for, and credits it once done. Its row's id. */
function creditPlatform(world: World, walletId: string, p: PlatformWorld, address: string, credits: bigint, state: "done" | "pending" = "done", topUp?: TopUpIntent): string {
  const id = `unshield-${p.activity.length + 1}`;
  if (state === "done" && !arriveLater(world, walletId, id, "shielded", "platform", credits, address)) {
    const held = p.addresses.find((a) => a.address === address);
    if (held) held.credits = String(BigInt(held.credits) + credits);
    else p.addresses = [...p.addresses, { address, credits: String(credits) }];
  }
  p.activity = [
    { id, kind: "fromShielded", state, credits: String(credits), address, to: null, expectedDuffs: null, feeCredits: null, at: nextRowAt(p), mayLand: state === "pending", estimated: false, ...(topUp && { topUp }) },
    ...p.activity,
  ];
  return id;
}

/** `contact_pay_quote` from the Shielded balance (shielded_payout.rs): an unshield's refusals and fee. */
export function shieldedPayoutQuote(ctx: Ctx, walletId: string, credits: string): ContactPayQuoteInfo {
  refuseSpendsOff(ctx, walletId, "contact_pay_quote");
  const q = spendQuote(ctx, walletId, credits, true, "contact_pay_quote", WITHDRAWAL_DOCUMENT_FEE_CREDITS);
  return { source: "shielded", credits: q.credits, expectedDuffs: q.expectedDuffs ?? 0, feeCredits: q.feeCredits, grant: q.grant };
}

/** `contact_pay` from the Shielded balance under `grant`: an unshield to the contact's address, sent
 * or, while its result is unknown, pending with the notes held. */
export function shieldedPayout(ctx: Ctx, walletId: string, pair: { identity: string; contact: string }, credits: string, grant: string, contact: TxCounterparty, confirmUnrecorded: boolean): { reference: string; state: PayoutStateName } {
  refuseSpendsOff(ctx, walletId, "contact_pay");
  gateUnrecorded(ctx, walletId, "contact_pay", confirmUnrecorded);
  const q = spendQuote(ctx, walletId, credits, true, "contact_pay", WITHDRAWAL_DOCUMENT_FEE_CREDITS);
  const s = ctx.world.pending.shielded!;
  spendGrant(ctx, walletId, grant, BigInt(q.totalCredits), { kind: "contact", ...pair, credits, source: "shielded" });
  const end = endSpend(ctx, walletId, BigInt(q.totalCredits), { kind: "withdrawal", direction: "out", credits, feeCredits: q.feeCredits, counterparty: null, memo: null, contact });
  if (end.state === "done") refreshLater(ctx, walletId, s, BigInt(s.balance));
  return { reference: s.activity[0].id, state: end.state === "done" ? "sent" : "pending" };
}

/** Where this build cannot spend from Shielded, a spend is refused before anything is proved or sent. */
function refuseSpendsOff(ctx: Ctx, walletId: string, call: string) {
  if (!effectiveSpendsAvailable(ctx.world, shieldedOf(ctx, walletId, call, false))) raise("platform.unavailable", "this build cannot spend from Shielded");
}

/** While the wallet holds an unrecorded spend, a send or unshield needs the user's confirmation (DEC-1057). */
export function gateUnrecorded(ctx: Ctx, walletId: string, call: string, confirmed: boolean): void {
  const s = shieldedOf(ctx, walletId, call);
  if (s.unrecorded.length > 0 && confirmed !== true) raise(SHIELDED_CODES.unrecordedSpend, "a shielded payment from before the restart may still go through; confirm to send anyway");
}

/** `accepted`, with those of lost record once the user confirmed that they may still go through (`open_sends::confirmed`). */
export const withConfirmed = (w: World, accepted: string[], confirmed: boolean): string[] =>
  confirmed ? [...accepted, ...(w.pending.shielded?.unrecorded ?? []).map((u) => activityTxid(u.activityId))] : accepted;

function sendQuote(ctx: Ctx, walletId: string, to: string, credits: string): ShieldedSpendQuote {
  if (!/^t?dash1z/.test(to.trim())) {
    shieldedOf(ctx, walletId, "shielded_send_quote");
    raise(SHIELDED_CODES.invalidAddress, "not a shielded address", { kind: "reason", reason: "not a shielded address" });
  }
  return spendQuote(ctx, walletId, credits, false, "shielded_send_quote");
}

/** The step from the Dash wallet into Shielded that a payment to a Shielded address waits for (the engine's `or_earlier`). */
function earlierStep(world: World): { artifact: string; sending: boolean } | null {
  const sending = world.pending.shielded?.shieldWillBeSent;
  if (sending) return { artifact: { row: SHIELD_ROW_TXID, step: SHIELD_STEP, drainStep: DRAIN_STEP }[sending], sending: true };
  if (world.pending.shielded?.shieldUnknown) return { artifact: SHIELD_STEP, sending: false };
  return world.coinjoin.drainUnknown === "stuck" ? { artifact: DRAIN_STEP, sending: false } : null;
}

function paymentQuote(ctx: Ctx, walletId: string, to: string, amountDuffs: number, coins: OutPoint[] | null = null) {
  refuseSpendsOff(ctx, walletId, "shield_payment_quote");
  if (!/^t?dash1z/.test(to.trim())) raise(SHIELDED_CODES.invalidAddress, "not a shielded address");
  const duffs = amountDuffs + Number(POOL_FEE_CREDITS / CREDITS_PER_DUFF);
  const earlier = duffs < MIN_SHIELD_DUFFS ? null : earlierStep(ctx.world);
  if (earlier) raise(SHIELDED_CODES.earlierStep, "an earlier step into Shielded is not settled", { kind: "earlierStep", ...earlier });
  if (!coins) {
    const quote = shieldQuote(ctx, walletId, duffs);
    return { ...quote, paymentPlan: `${walletId}:${to}:${amountDuffs}:${quote.totalDuffs}` };
  }
  const [quote, chosen] = chosenShieldQuote(ctx, walletId, duffs, coins);
  return { ...quote, paymentPlan: `${walletId}:${to}:${amountDuffs}:${quote.totalDuffs}:coins:${chosen.join(",")}` };
}

/** Coin control (`coin_choice.rs`): a shield of `duffs` from `coins` alone. A chosen coin an asset lock
 * cannot spend refuses it; the lock takes the fewest of them that pay it; the others' holds don't count. */
function chosenShieldQuote(ctx: Ctx, walletId: string, duffs: number, coins: OutPoint[]): [ShieldQuote, string[]] {
  const s = shieldedOf(ctx, walletId, "shield_quote");
  if (!s.ready) raise("platform.unavailable", "the fixture account is not established yet");
  if (duffs < MIN_SHIELD_DUFFS) raise(SHIELDED_CODES.belowMinimum, "below the minimum", { kind: "number", value: MIN_SHIELD_DUFFS });
  const blocking = s.pendingShields.find((p) => !p.consumptionUnknown);
  if (blocking) raise(SHIELDED_CODES.shieldPending, "an earlier shield is pending", { kind: "txid", txid: blocking.txid });
  const chosen = [...new Set(coins.map((o) => `${o.txid}:${o.vout}`))].sort();
  const w = wallet(ctx.world, walletId);
  const held = chosen.map((key) => w.coins.find((c) => `${c.outpoint.txid}:${c.outpoint.vout}` === key && paysALock(c)));
  if (held.some((c) => !c)) raise(SHIELDED_CODES.coinsLocked, "a chosen coin cannot fund an asset lock");
  const { inputs, feeDuffs } = lockCoins(held.map((c) => c!.amount), duffs);
  const total = duffs + feeDuffs;
  const available = held.reduce((n, c) => n + c!.amount, 0);
  if (total > available) raise(SHIELDED_CODES.fundingInsufficient, "insufficient funds", { kind: "duffs", needed: total, available });
  if (inputs > SHIELD_LOCK_INPUTS) raise(SHIELDED_CODES.tooManyInputs, "too many inputs", { kind: "number", value: inputs });
  return [{ duffs, feeDuffs, totalDuffs: total, poolFeeCredits: String(POOL_FEE_CREDITS), credits: String(BigInt(duffs) * CREDITS_PER_DUFF - POOL_FEE_CREDITS), grant: { maxDuffs: total, maxCredits: "0" }, max: null }, chosen];
}

function shieldEnd(ctx: Ctx, walletId: string, txid: string, duffs: number, recipient?: string, user?: TxCounterparty): ShieldOutcome {
  const s = ctx.world.pending.shielded!;
  const credits = BigInt(duffs) * CREDITS_PER_DUFF - POOL_FEE_CREDITS;
  s.pendingShields = s.pendingShields.filter((pending) => pending.txid !== txid);
  if (s.shield !== "applied") {
    s.pendingShields.push({ txid, duffs, ...(recipient && { recipient, paymentPlan: `resume:${txid}:${recipient}:${duffs}`, ...(user && { recipientUser: user }) }), proved: s.shield !== "proofWaiting", consumptionUnknown: s.shield === "checking" });
  }
  if (s.shield === "proofWaiting") {
    if (s.proofAfterMs !== undefined) s.proofDue = { ...s.proofDue, [txid]: Date.now() + s.proofAfterMs };
    return { txid, state: { kind: "proofWaiting" } };
  }
  shieldedMoved(ctx, walletId);
  if (s.shield === "checking") {
    return { txid, state: { kind: "consumptionUnknown" } };
  }
  if (s.shield === "notApplied") {
    return { txid, state: { kind: "notApplied", error: "platform.unavailable" } };
  }
  if (!recipient) s.balance = String(BigInt(s.balance) + credits);
  addRow(s, { kind: recipient ? "sent" : "shieldFromCore", direction: recipient ? "out" : "selfTransfer", credits: String(credits), feeCredits: String(POOL_FEE_CREDITS), counterparty: recipient ?? null, memo: null, status: "confirmed", ...(recipient && { paidFromCore: true }), ...(recipient && user && { contact: user }) });
  return { txid, state: { kind: "applied", balance: s.balance } };
}

const paidThem = (p: PendingShield, to: string | null, payee: Pick<ShieldPayee, "identity"> | null) => !!p.recipientUnavailable || ((to !== null && p.recipient === to) || (!!payee && p.recipientUser?.identity === payee.identity));

/** Any look settles an answered payment whose note is there; unless the user said that it had, they are still to be told. */
function settleArrived(s: ShieldedWorld, to: string | null, payee: Pick<ShieldPayee, "identity"> | null, accepted: string[] = []) {
  const doubted = (p: PendingShield) => !!p.said || accepted.includes(p.txid) || !!p.used || !!s.warned?.includes(p.txid);
  const came = s.look === "arrived" || s.look === "meanwhile" ? s.pendingShields.find((p) => (p.said || accepted.includes(p.txid) || s.look === "meanwhile") && paidThem(p, to, payee)) : undefined;
  if (!came) return;
  s.look = undefined;
  s.pendingShields = s.pendingShields.filter((p) => p !== came);
  if (doubted(came) && !came.said?.arrived) s.untold = [...(s.untold ?? []), came];
}

/** `earlier_payments`: the open payments to the person at `to` that stand between them and a new one. */
function earlierOf(s: ShieldedWorld, to: string | null, payee: Pick<ShieldPayee, "identity"> | null): EarlierPayment[] {
  settleArrived(s, to, payee);
  const untold = (s.untold ?? []).filter((p) => paidThem(p, to, payee)).map((p): EarlierPayment => ({ txid: p.txid, duffs: delivers(s, p) ?? null, state: "arrived", from: "dash", unsure: false, abandoned: false }));
  const same = s.pendingShields.filter((p) => paidThem(p, to, payee));
  const open = same.flatMap((p): EarlierPayment[] => {
    if (p.said) return [];
    // The oldest is the first: one with a later payment to them waits for no Finish.
    const finishes = p.recipient === to && !p.paidSince && p === same[same.length - 1];
    if (p.recipientUnavailable) return [{ txid: p.txid, duffs: null, state: "warn", from: "dash", unsure: true, abandoned: false }];
    const open = payee ? (finishes ? "finish" : "warn") : p.consumptionUnknown ? "warn" : null;
    const state = s.earlier?.[p.txid] ?? (p.used ? "unconfirmed" : open);
    return state === null ? [] : [{ txid: p.txid, duffs: s.unlisted?.includes(p.txid) ? null : (delivers(s, p) ?? null), state, from: "dash", unsure: false, abandoned: false }];
  });
  return [...untold, ...open];
}

/** `p` once its recipient was paid `duffs` after it: its Finish needs an approval of that too. */
export function paidAgain(p: PendingShield, duffs: number, at = Math.floor(FIXTURE_NOW.getTime() / 1000)): PendingShield {
  const was = p.paidSince ?? { madeAt: at - 86_400, count: 0, last: null, unnamed: false };
  return { ...p, paymentPlan: `${p.paymentPlan}:after:${at}:${duffs}`, paidSince: { ...was, count: was.count + 1, last: { duffs, at } } };
}

/** The engine's check of a new payment before its grant is used (`earlier_payment.rs`). */
function admitEarlier(s: ShieldedWorld, to: string | null, payee: Pick<ShieldPayee, "identity"> | null, accepted: string[] = []) {
  settleArrived(s, to, payee, accepted);
  const untold = s.untold?.find((p) => paidThem(p, to, payee));
  if (untold) raise(SHIELDED_CODES.earlierArrived, "the earlier payment arrived", { kind: "txid", txid: untold.txid });
  // The one that asks most is named, as the engine does.
  const weight = (p: EarlierPayment) => ["unchecked", "unconfirmed"].indexOf(p.state) >>> 0;
  for (const p of earlierOf(s, to, payee).sort((a, b) => weight(a) - weight(b))) {
    if (p.state === "warn" && accepted.includes(p.txid)) continue;
    const code = p.state === "unconfirmed" ? SHIELDED_CODES.earlierUnconfirmed : p.state === "unchecked" ? SHIELDED_CODES.earlierUnchecked : SHIELDED_CODES.earlierOpen;
    raise(code, "an earlier payment to them", { kind: "txid", txid: p.txid });
  }
}

/** The same check of a payment to another address of theirs: `payee` as the draft, the contact's payment or the Platform
 * send names them. */
export function admitPayee(w: World, payee: KnownPayee | null | undefined, accepted: string[] | undefined, to: string[] = [], spends: string[] = []) {
  const s = w.pending.shielded;
  if (payee && s) admitEarlier(s, payee.shielded, payee, accepted ?? []);
  admitAbandoned(w, to, payee, accepted ?? [], spends);
}

/** `abandoned_payments`: those to one of `to`, or to `payee`, that a payment which spends `spends` can go through beside. */
export const abandonedOf = (w: World, to: string[], payee: Pick<KnownPayee, "identity"> & { dash?: string | null; shielded?: string | null } | null | undefined, spends: string[] = []): AbandonedPayment[] =>
  [
    ...(w.send.abandoned ?? [])
      .filter((p) => (to.includes(p.to) || (!!payee && (!!p.nobodys || p.identity === payee.identity || p.to === payee.dash))) && !(p.coin && spends.includes(p.coin)))
      .map((p) => {
        const nobodys = !!p.nobodys && !to.includes(p.to);
        return { txid: p.txid, duffs: nobodys ? null : p.duffs, to: to.includes(p.to) ? p.to : null, arrived: !!p.arrived, from: "dash" as const, unsure: nobodys, unread: false };
      }),
    ...openSendsOf(w, to, payee),
  ];

/** The payments from the Shielded balance that may still go through, to one of `to` or to `payee` by its row, or to nobody
 * that is known (`open_sends.rs`). */
function openSendsOf(w: World, to: string[], payee: { identity: string; dash?: string | null; shielded?: string | null } | null | undefined): AbandonedPayment[] {
  const s = w.pending.shielded;
  if (!s || (to.length === 0 && !payee)) return [];
  if (s.sendsUnread) {
    if (payee) raise(SHIELDED_CODES.earlierUnchecked, "the open payments could not be read", { kind: "txid", txid: "" });
    return [{ txid: UNREAD_PAYMENTS, duffs: null, to: null, arrived: false, from: "shielded", unsure: true, unread: true }];
  }
  const ids = [...new Set([...s.unresolved, ...s.unrecorded].map((o) => o.activityId))];
  return ids.flatMap((id): AbandonedPayment[] => {
    const row = s.activity.find((a) => a.id === id);
    if (row && row.kind !== "sent" && row.kind !== "withdrawal") return [];
    const at = row?.counterparty ?? null;
    const theirs = (!!payee && row?.contact?.identity === payee.identity) || (at !== null && (to.includes(at) || at === payee?.dash || at === payee?.shielded));
    if (!theirs && (at !== null || row?.contact)) return [];
    if (!theirs && row?.kind === "sent" && !payee) return [];
    return [{ txid: activityTxid(id), duffs: row && BigInt(row.credits) > 0n ? Number(BigInt(row.credits) / CREDITS_PER_DUFF) : null, to: at !== null && to.includes(at) ? at : null, arrived: false, from: "shielded", unsure: !theirs, unread: false }];
  });
}

function admitAbandoned(w: World, to: string[], payee: Parameters<typeof abandonedOf>[2], accepted: string[], spends: string[] = []) {
  for (const p of abandonedOf(w, to, payee, spends)) {
    if (p.arrived) raise(SHIELDED_CODES.earlierArrived, "the earlier payment arrived", { kind: "txid", txid: p.txid });
    if (!accepted.includes(p.txid)) raise(p.unread ? SHIELDED_CODES.earlierUnchecked : SHIELDED_CODES.earlierOpen, "an earlier payment to them", { kind: "txid", txid: p.txid });
  }
}

/** A payment of `duffs` to that person is recorded: the open ones from before it, not its own (`txid`), have one since. */
function paidLater(s: ShieldedWorld, to: string, payee: ShieldPayee | null, duffs: number, txid?: string) {
  s.pendingShields = s.pendingShields.map((p) => (p.txid !== txid && paidThem(p, to, payee) ? paidAgain(p, duffs) : p));
}

function shieldedTipAddress(ctx: Ctx, walletId: string): string {
  refuseSpendsOff(ctx, walletId, "dashpay_preview_tip_address");
  ready(shieldedOf(ctx, walletId, "dashpay_preview_tip_address"));
  return "tdash1z" + "q".repeat(76);
}
shieldedSeam.tipAddress = shieldedTipAddress;

const moveFlat = (to: ShieldedMoveTo) => (to === "core" ? WITHDRAWAL_DOCUMENT_FEE_CREDITS : UNSHIELD_ADDRESS_FEE_CREDITS);

/** A move's quote (the engine's `move_plan`): one transition's quote, unchanged, when one carries it;
 * else the plan's totals, with its steps. */
function moveQuote(ctx: Ctx, walletId: string, to: ShieldedMoveTo, credits: string, call: string): { quote: ShieldedSpendQuote; steps: PlannedStep[] | null } {
  const s = shieldedOf(ctx, walletId, call);
  ready(s);
  if (s.quoteRefusal) raise(s.quoteRefusal.code, "the fixture refuses this move", s.quoteRefusal.data ?? null);
  const flat = moveFlat(to);
  const single = () => ({ quote: to === "core" ? spendQuote(ctx, walletId, credits, true, call, flat) : toPlatformQuote(ctx, walletId, credits, null, call).quote, steps: null });
  const sources = sourcesOf(s);
  const c = BigInt(credits);
  if (!sources || c <= 0n) return single();
  const min = to === "core" ? MOVE_CORE_MIN : 1n;
  const cap = to === "core" ? MOVE_CORE_MAX : UNCAPPED;
  const ceiling = ceilingOf(ctx, s);
  const whole = wholeAcross(sources, flat, ceiling, min, cap);
  const free = sources.flat().reduce((n, v) => n + v, 0n);
  if (c > whole.credits) {
    // Above what the ceiling's transitions move: more transitions would move it, or it is a shortfall.
    const all = wholeAcross(sources, flat, Number.MAX_SAFE_INTEGER, min);
    const notes = sources.reduce((n, src) => n + src.length, 0);
    if (c <= all.credits) raise(SHIELDED_CODES.tooManyNotes, "more transitions than one move takes", { kind: "spendNotes", notes, max: ceiling * MAX_SPEND_NOTES, most: String(whole.credits) });
    raise(SHIELDED_CODES.insufficientFunds, "insufficient funds", { kind: "credits", needed: String(c + free - all.credits), available: String(free) });
  }
  let steps: PlannedStep[] | null;
  try {
    steps = movePlanAcross(sources, c, flat, min, cap, ceiling);
  } catch (e) {
    const under = (e as { under?: bigint }).under;
    if (under === undefined) throw e;
    steps = raise(SHIELDED_CODES.belowMinimum, "the move's last transition would be under the minimum", { kind: "creditRange", min: String(min), max: String(under) });
  }
  if (!steps || (steps.length <= 1 && steps[0]?.source !== 1)) return single();
  if (to === "platform") toPlatformQuote(ctx, walletId, String(steps[0].credits), null, call);
  const fee = steps.reduce((n, st) => n + st.fee, 0n);
  const total = c + fee;
  const expectedDuffs = to === "core" ? steps.reduce((n, st) => n + Number(st.credits / CREDITS_PER_DUFF), 0) : null;
  return { quote: { credits, feeCredits: String(fee), totalCredits: String(total), expectedDuffs, grant: grantFor(total), transitions: steps.length }, steps };
}

/** The command a move call is in the fixture's bookkeeping (calls, failures, holds, progress): a move of
 * one transition is the ordinary spend, as in the engine; `null` for a move of several. */
export function moveAlias(world: World, cmd: string, payload: unknown): string | null {
  if (cmd !== "shielded_move_quote" && cmd !== "shielded_move") return null;
  const { walletId, to, credits } = (payload ?? {}) as { walletId: string; to: ShieldedMoveTo; credits: string };
  const single = to === "core" ? (cmd === "shielded_move" ? "unshield_to_core" : "unshield_quote") : cmd === "shielded_move" ? "unshield_to_platform" : "unshield_to_platform_quote";
  try {
    return moveQuote({ world, emit: () => undefined, relaunch: () => undefined }, walletId, to, credits, cmd).steps ? null : single;
  } catch {
    return single;
  }
}

function moveView(s: ShieldedWorld, m: FixtureMove): ShieldedMoveView {
  const done = m.steps.filter((st) => st.done);
  // What of the notes of the transitions not done is still free, read from the notes.
  const free = (sourcesOf(s) ?? []).flat();
  const left = m.steps
    .filter((st) => !st.done)
    .flatMap((st) => st.taken)
    .reduce((n, v) => {
      const at = free.indexOf(BigInt(v));
      if (at < 0) return n;
      free.splice(at, 1);
      return n + BigInt(v);
    }, 0n);
  const sum = (xs: { credits: string; fee: string }[], fee: boolean) => xs.reduce((n, st) => n + BigInt(st.credits) + (fee ? BigInt(st.fee) : 0n), 0n);
  const state = m.unreadable ? "unreadable" : done.length === m.steps.length ? "done" : m.dismissed || m.blocked ? "stopped" : "unfinished";
  return {
    id: m.id,
    to: m.to,
    address: m.address,
    credits: String(sum(m.steps, false)),
    feeCredits: String(m.steps.reduce((n, st) => n + BigInt(st.fee), 0n)),
    movedCredits: String(sum(done, false)),
    leftCredits: String(left),
    remainingCredits: state === "unfinished" ? String(sum(m.steps.filter((st) => !st.done), true)) : "0",
    expectedDuffs: m.to === "core" ? m.steps.reduce((n, st) => n + Number(BigInt(st.credits) / CREDITS_PER_DUFF), 0) : null,
    transitions: m.steps.length,
    doneTransitions: done.length,
    state,
    createdAt: m.createdAt,
    steps: m.steps.map((st) => st.credits),
    activities: m.steps.flatMap((st) => (st.activity ? [st.activity] : [])),
    canFinish: state === "unfinished" && !m.pickTaken && !m.resolving,
    resolving: state === "unfinished" && !!m.resolving,
  };
}

/** Runs `m`'s transitions not done, in order, as the engine does: each its own row and its own arrival. */
function runMove(ctx: Ctx, walletId: string, s: ShieldedWorld, m: FixtureMove): string | null {
  for (const [i, st] of m.steps.entries()) {
    if (st.done) continue;
    if (s.moveStopsAt === i) {
      s.moveStopsAt = undefined;
      return "platform.lease_expired";
    }
    if (s.moveBlocksAt === i) {
      s.moveBlocksAt = undefined;
      m.blocked = true;
      return SHIELDED_CODES.coinsChanged;
    }
    const tip = st.source === 1;
    const free = (tip ? tipsOf(s) : notesOf(s)) ?? [];
    const left = [...free];
    for (const v of st.taken) {
      const at = left.indexOf(BigInt(v));
      if (at < 0) {
        m.blocked = true;
        return SHIELDED_CODES.coinsChanged;
      }
      left.splice(at, 1);
    }
    ctx.moveStage?.("shieldedProof");
    ctx.moveStage?.("platformSubmission");
    const credits = BigInt(st.credits);
    const total = credits + BigInt(st.fee);
    const change = st.taken.reduce((n, v) => n + BigInt(v), 0n) - total;
    const after = (change > 0n ? [...left, change] : left).map(String);
    if (tip) s.tipNotes = after;
    else s.notes = after;
    s.balance = String(BigInt(s.balance) - total);
    addRow(s, { kind: m.to === "core" ? "withdrawal" : "unshield", direction: m.to === "core" ? "selfTransfer" : "out", credits: st.credits, feeCredits: st.fee, counterparty: m.address, memo: null, status: "confirmed" });
    st.activity = s.activity[0].id;
    shieldedMoved(ctx, walletId);
    if (m.to === "core") {
      if (!arriveLater(ctx.world, walletId, s.activity[0].id, "shielded", "core", credits)) moveCoreBalance(ctx, walletId, Number(credits / CREDITS_PER_DUFF), "unconfirmed");
    } else {
      creditPlatform(ctx.world, walletId, ctx.world.pending.platform!, m.address, credits);
    }
    st.done = true;
  }
  refreshLater(ctx, walletId, s, 0n);
  return null;
}

function moveOutcome(s: ShieldedWorld, m: FixtureMove, stopped: string | null): ShieldedMoveOutcome {
  return { view: moveView(s, m), balance: ledgerBalance(s), stopped, unresolved: null, pendingReason: null, record: null };
}

function fixtureMove(ctx: Ctx, walletId: string, id: string, call: string): { s: ShieldedWorld; m: FixtureMove } {
  const s = shieldedOf(ctx, walletId, call);
  const m = (s.moves ?? []).find((x) => x.id === id);
  if (!m) return raise("invalid_argument", "no such shielded move", { kind: "reason", reason: "no such shielded move" });
  return { s, m };
}

export const SHIELDED_HANDLERS: Record<string, (args: never, ctx: Ctx) => unknown> = {
  shielded_move_quote: ({ walletId, to, credits }: { walletId: string; to: ShieldedMoveTo; credits: string }, ctx: Ctx) => {
    refuseSpendsOff(ctx, walletId, "shielded_move_quote");
    return moveQuote(ctx, walletId, to, credits, "shielded_move_quote").quote;
  },
  shielded_most: ({ walletId, kind }: { walletId: string; kind: ShieldedSpendKind }, ctx: Ctx): ShieldedMost => {
    refuseSpendsOff(ctx, walletId, "shielded_most");
    const s = shieldedOf(ctx, walletId, "shielded_most");
    ready(s);
    const flat = kind === "core" ? WITHDRAWAL_DOCUMENT_FEE_CREDITS : kind === "platform" ? UNSHIELD_ADDRESS_FEE_CREDITS : 0n;
    const sources = (unseenNow(s) > 0n ? null : sourcesOf(s)) ?? [[BigInt(ledgerBalance(s))]];
    const min = kind === "core" ? MOVE_CORE_MIN : 1n;
    const cap = kind === "core" ? MOVE_CORE_MAX : UNCAPPED;
    const one = wholeAcross(sources, flat, 1, min, cap);
    const whole = kind === "send" ? one : wholeAcross(sources, flat, ceilingOf(ctx, s), min, cap);
    // What later moves would move: every note's worth with no ceiling.
    const rest = kind === "send" ? 0n : wholeAcross(sources, flat, Number.MAX_SAFE_INTEGER, min, cap).credits - whole.credits;
    return { one: String(one.credits), oneEvery: one.every, whole: String(whole.credits), wholeEvery: whole.every, rest: String(rest), spendable: ledgerBalance(s) };
  },
  shielded_move: ({ walletId, to, credits, grant, confirmUnrecorded, progressId, purchase, purpose, reviewed }: { walletId: string; to: ShieldedMoveTo; credits: string; grant: string; confirmUnrecorded: boolean; progressId: number | null; purchase?: PurchaseIntent | null; purpose?: MovePurposeName | null; reviewed?: ReviewedMove | null }, ctx: Ctx): ShieldedMoveOutcome => {
    if (to === "core") refuseUnsynced(ctx.world, purchase ? "payment" : purpose);
    refuseSpendsOff(ctx, walletId, "shielded_move");
    const rows = ctx.world.pending.shielded!.activity.length;
    const { quote, steps } = moveQuote(ctx, walletId, to, credits, "shielded_move");
    if (!purchase && purpose === "own" && !reviewed) raise("invalid_argument", "an own move needs what its review showed");
    if (reviewed && (reviewed.totalCredits !== quote.totalCredits || reviewed.expectedDuffs !== quote.expectedDuffs || reviewed.transitions !== quote.transitions)) raise(SHIELDED_CODES.coinsChanged, "the fee, the payout or the number of steps changed since the quote");
    if (!steps) {
      const args = { walletId, credits, to: null, grant, confirmUnrecorded, progressId, purpose };
      const o = (to === "core" ? SHIELDED_HANDLERS.unshield_to_core : SHIELDED_HANDLERS.unshield_to_platform)(args as never, ctx) as ShieldedSpendOutcome & { record?: string | null };
      linkPurchase(ctx.world.pending.shielded!, purchase, rows);
      const done = o.state === "done";
      return {
        view: { id: null, to, address: o.to, credits, feeCredits: quote.feeCredits, movedCredits: done ? credits : "0", leftCredits: "0", remainingCredits: "0", expectedDuffs: quote.expectedDuffs, transitions: 1, doneTransitions: done ? 1 : 0, state: done ? "done" : "pending", createdAt: NOW, steps: [credits], activities: [], canFinish: false, resolving: false },
        balance: o.balance,
        stopped: null,
        ...(o.pendingDispatch ? { pendingDispatch: o.pendingDispatch } : {}),
        unresolved: o.unresolved,
        pendingReason: o.pendingReason,
        record: o.record ?? null,
      };
    }
    gateUnrecorded(ctx, walletId, "shielded_move", confirmUnrecorded);
    spendGrant(ctx, walletId, grant, BigInt(quote.totalCredits));
    const s = ctx.world.pending.shielded!;
    const address = to === "core" ? HANDLERS.current_receive_address!({ walletId }, ctx).address : ctx.world.pending.platform!.receive.address;
    const m: FixtureMove = { id: `move${(s.moves?.length ?? 0) + 1}`, to, address, createdAt: NOW, steps: steps.map((st) => ({ credits: String(st.credits), fee: String(st.fee), taken: st.taken.map(String), done: false, ...(st.source ? { source: st.source } : {}) })), dismissed: false };
    s.moves = [...(s.moves ?? []), m];
    m.purchase = purchase;
    const stopped = runMove(ctx, walletId, s, m);
    linkPurchase(s, purchase, rows);
    return moveOutcome(s, m, stopped);
  },
  purchase_moves: ({ walletId, provider, order }: { walletId: string; provider: string; order: string }, ctx: Ctx): PurchaseMove[] => {
    const s = shieldedOf(ctx, walletId, "purchase_moves");
    if (s.purchasesUnread) {
      s.purchasesUnread--;
      raise("storage", "the wallet's records could not be read");
    }
    return (s.purchases ?? [])
      .filter((p) => p.provider === provider && p.order === order && s.activity.some((a) => a.id === p.activity && a.status !== "failed"))
      .map((p) => ({ id: p.activity, address: p.address, at: p.at, duffs: p.duffs, brings: p.brings, arriving: !p.arrived, maybePaid: p.maybePaid ?? false }));
  },
  stop_purchase_moves: ({ walletId, provider, order }: { walletId: string; provider: string; order: string }, ctx: Ctx): null => {
    const s = shieldedOf(ctx, walletId, "stop_purchase_moves");
    for (const m of s.moves ?? []) if (m.purchase?.provider === provider && m.purchase.order === order) m.dismissed = true;
    return null;
  },
  shielded_move_finish: ({ walletId, id, grant }: { walletId: string; id: string; grant: string }, ctx: Ctx): ShieldedMoveOutcome => {
    refuseSpendsOff(ctx, walletId, "shielded_move_finish");
    const { s, m } = fixtureMove(ctx, walletId, id, "shielded_move_finish");
    const view = moveView(s, m);
    if (view.state !== "unfinished") return moveOutcome(s, m, null);
    spendGrant(ctx, walletId, grant, BigInt(view.remainingCredits));
    const rows = s.activity.length;
    const stopped = runMove(ctx, walletId, s, m);
    linkPurchase(s, m.purchase, rows);
    return moveOutcome(s, m, stopped);
  },
  shielded_move_dismiss: ({ walletId, id }: { walletId: string; id: string }, ctx: Ctx): ShieldedMoveView => {
    const { s, m } = fixtureMove(ctx, walletId, id, "shielded_move_dismiss");
    m.dismissed = true;
    return moveView(s, m);
  },
  shielded_moves: ({ walletId }: { walletId: string }, ctx: Ctx): ShieldedMoveView[] => {
    const s = shieldedOf(ctx, walletId, "shielded_moves", false);
    return (s.moves ?? []).map((m) => moveView(s, m));
  },
  shielded_status: ({ walletId }: { walletId: string }, ctx: Ctx) => status(ctx.world, shieldedOf(ctx, walletId, "shielded_status", false)),
  shielded_receive_check: () => null,
  // The engine's reads with no read of the note store (shielded_pool.rs `sync_info`).
  shielded_sync_info: ({ walletId }: { walletId: string }, ctx: Ctx): ShieldedSyncInfo => {
    const s = shieldedOf(ctx, walletId, "shielded_sync_info", false);
    if (s.syncInfoFails) raise("storage", "the fixture's sync read failed");
    const st = status(ctx.world, s);
    return { active: st.active, account: st.account, established: st.ready, used: s.used === undefined ? false : s.used, ...(s.lookedBefore !== null && { lookedBefore: s.lookedBefore ?? false }), syncing: st.syncing, scan: st.scan, lastPassFailed: st.lastPassFailed, spendsAvailable: st.spendsAvailable };
  },
  shielded_receive_address: ({ walletId }: { walletId: string }, ctx: Ctx): ShieldedAddress => {
    // No address while this build cannot spend from Shielded: the engine refuses it first.
    refuseSpendsOff(ctx, walletId, "shielded_receive_address");
    const s = shieldedOf(ctx, walletId, "shielded_receive_address");
    // The viewing key's address: it reads once bound, before the first scan ends.
    if ((s.account ?? "bound") !== "bound") raise(SHIELDED_CODES.notSynced, "the fixture account's viewing key is not bound");
    return { address: s.address, account: 0 };
  },
  // The receive address's refusals, then the address at index 1 and the notes the key would show.
  shielded_fundraising: ({ walletId }: { walletId: string }, ctx: Ctx): ShieldedFundraising => {
    (SHIELDED_HANDLERS.shielded_receive_address as (a: { walletId: string }, c: Ctx) => ShieldedAddress)({ walletId }, ctx);
    const s = ctx.world.pending.shielded!;
    const receivedNotes = s.ready ? (s.receivedNotes ?? s.activity.filter((r) => r.status !== "failed").length) : null;
    return { address: FUNDRAISING_ADDRESS, account: 0, diversifierIndex: 1, receivedNotes };
  },
  reveal_shielded_viewing_key: ({ walletId, grant }: { walletId: string; grant: string }, ctx: Ctx): ShieldedViewingKey => {
    if (!checkGrant(ctx.world, grant, walletId, ["revealSecret"])) raise("platform.grant_invalid", "grant invalid");
    useGrant(ctx.world, grant);
    return { key: FUNDRAISING_KEY };
  },
  shielded_new_address: ({ walletId }: { walletId: string }, ctx: Ctx): ShieldedAddress => {
    refuseSpendsOff(ctx, walletId, "shielded_new_address");
    const s = shieldedOf(ctx, walletId, "shielded_new_address");
    if ((s.account ?? "bound") !== "bound") raise(SHIELDED_CODES.notSynced, "the fixture account's viewing key is not bound");
    return { address: newShieldedAddress(s), account: 0 };
  },
  // A new move into the pool is the engine's `keyset_closed` refusal where this build cannot spend from it; `resume_shield` is not.
  shield_quote: ({ walletId, amount }: { walletId: string; amount: FundAmount }, ctx: Ctx) => {
    refuseSpendsOff(ctx, walletId, "shield_quote");
    return shieldQuoteOf(ctx, walletId, amount);
  },
  shield_payment_quote: ({ walletId, to, amountDuffs, coins }: { walletId: string; to: string; amountDuffs: number; coins: OutPoint[] | null }, ctx: Ctx) => paymentQuote(ctx, walletId, to, amountDuffs, coins),
  earlier_payments: ({ walletId, to, payee }: { walletId: string; to: string | null; payee: ShieldPayee | null }, ctx: Ctx) => {
    // Its own records say so where nobody was paid, whatever Shielded can do now.
    const records = ctx.world.pending.shielded;
    const sends = abandonedOf(ctx.world, [], payee || to ? { ...payee, identity: payee?.identity ?? "", shielded: to } : null).map(({ txid, duffs, arrived, from, unsure }): EarlierPayment => ({ txid, duffs, state: arrived ? "arrived" : "warn", from, unsure, abandoned: true }));
    if (records && ![...records.pendingShields, ...(records.untold ?? [])].some((p) => paidThem(p, to, payee))) return sends;
    const s = shieldedOf(ctx, walletId, "earlier_payments");
    const open = s.pendingShields.length;
    const found = earlierOf(s, to, payee);
    // One that the look found arrived.
    if (s.pendingShields.length !== open) ctx.emit({ kind: "platform", network: ctx.world.launch.network.dirName, walletId, change: { domain: "shielded" } });
    return [...found, ...sends];
  },
  abandoned_payments: ({ to, payee }: { walletId: string; to: string[]; payee: KnownPayee | null }, ctx: Ctx): AbandonedPayment[] => abandonedOf(ctx.world, to, payee),
  check_payee: ({ walletId, payee, acceptEarlier }: { walletId: string; payee: KnownPayee; acceptEarlier: string[] }, ctx: Ctx): void => {
    ctx.world.wallets.find((w) => w.summary.walletId === walletId) ?? raise("wallet.not_found", "no such wallet");
    admitPayee(ctx.world, payee, acceptEarlier);
  },
  earlier_warned: ({ walletId, to, payee, txids }: { walletId: string; to: string | null; payee: ShieldPayee | null; txids: string[] }, ctx: Ctx): void => {
    const s = shieldedOf(ctx, walletId, "earlier_warned");
    const open = s.pendingShields.filter((p) => txids.includes(p.txid) && !p.said && paidThem(p, to, payee)).map((p) => p.txid);
    s.warned = [...new Set([...(s.warned ?? []), ...open])];
  },
  answer_earlier_payment: ({ walletId, txid, arrived }: { walletId: string; txid: string; arrived: boolean }, ctx: Ctx): PaymentArrival => {
    const abandoned = ctx.world.send.abandoned ?? [];
    if (arrived && abandoned.some((p) => p.txid === txid && p.arrived)) {
      ctx.world.send.abandoned = abandoned.filter((p) => p.txid !== txid);
      return "shown";
    }
    const s = shieldedOf(ctx, walletId, "answer_earlier_payment");
    if (s.untold?.some((x) => x.txid === txid)) {
      if (arrived) s.untold = s.untold.filter((x) => x.txid !== txid);
      shieldedMoved(ctx, walletId);
      return "shown";
    }
    const p = s.pendingShields.find((x) => x.txid === txid);
    if (!p?.recipient && !p?.recipientUnavailable) return raise("invalid_argument", "no payment of the wallet has that txid");
    if (!p.used && (arrived || !p.recipientUnavailable)) return raise(SHIELDED_CODES.earlierOpen, "it may still go through", { kind: "txid", txid });
    const look = s.look;
    s.look = undefined;
    if (look === "unchecked") return raise(SHIELDED_CODES.earlierUnchecked, "no proved answer", { kind: "txid", txid });
    shieldedMoved(ctx, walletId);
    if (look === "arrived") {
      s.pendingShields = s.pendingShields.filter((x) => x !== p);
      if (!arrived) s.untold = [...(s.untold ?? []), { ...p, said: { arrived, at: Math.floor(FIXTURE_NOW.getTime() / 1000) } }];
      return "shown";
    }
    s.pendingShields = s.pendingShields.map((x) => (x === p ? { ...x, said: { arrived, at: Math.floor(FIXTURE_NOW.getTime() / 1000) } } : x));
    return "said";
  },
  shield_payment: ({ walletId, to, amountDuffs, grant, coins, payee, acceptEarlier }: { walletId: string; to: string; amountDuffs: number; grant: string; coins: OutPoint[] | null; payee: ShieldPayee | null; acceptEarlier?: string[] }, ctx: Ctx) => {
    const quote = paymentQuote(ctx, walletId, to, amountDuffs, coins);
    // The engine keeps the username beside the lock; a malformed one is refused before anything is signed.
    if (payee && (!/^[1-9A-HJ-NP-Za-km-z]{42,44}$/.test(payee.identity) || (payee.username !== null && !/^[a-zA-Z0-9][a-zA-Z0-9-]{1,61}[a-zA-Z0-9]$/.test(payee.username)))) return raise("invalid_argument", "payee is not a valid identity and username");
    admitEarlier(ctx.world.pending.shielded!, to, payee, acceptEarlier);
    admitAbandoned(ctx.world, [], payee, acceptEarlier ?? []);
    if (ctx.world.pending.shielded!.unresolved.length > 0 && ctx.world.pending.shielded!.pendingShields.some((p) => p.said && paidThem(p, to, payee))) return raise(SHIELDED_CODES.spendPending, "an earlier Shielded payment may still go through");
    const issued = checkGrant(ctx.world, grant, walletId, ["shieldPayment"]);
    if (issued?.grant.purpose.kind !== "shieldPayment" || issued.grant.purpose.maxDuffs !== quote.totalDuffs || issued.grant.purpose.plan !== quote.paymentPlan) return raise("platform.grant_invalid", "grant invalid");
    useGrant(ctx.world, grant);
    const pool = ctx.world.pending.shielded!;
    const outcome = shieldEnd(ctx, walletId, `payment${pool.activity.length + 1}`, quote.duffs, to, payee ? { identity: payee.identity, username: payee.username, displayName: null, avatarUrl: null } : undefined);
    paidLater(pool, to, payee, amountDuffs, outcome.txid);
    return outcome;
  },
  shield_from_core: ({ walletId, amount, grant }: { walletId: string; amount: FundAmount; grant: string }, ctx: Ctx): ShieldOutcome => {
    refuseSpendsOff(ctx, walletId, "shield_from_core");
    const q = shieldQuoteOf(ctx, walletId, amount);
    if (q.max && (amount.kind !== "quotedAll" || amount.coinSet !== q.max.coinSet)) raise(SHIELDED_CODES.coinsChanged, "the coins changed since the quote");
    const duffs = q.duffs;
    const s = ctx.world.pending.shielded!;
    const g = checkGrant(ctx.world, grant, walletId, ["platformOp"]);
    if (g?.grant.purpose.kind !== "platformOp") return raise("platform.grant_invalid", "grant invalid");
    if (g.grant.purpose.maxDuffs < q.totalDuffs) raise("platform.grant_exceeded", "grant exceeded", { kind: "budget", purpose: "duffs", needed: String(q.totalDuffs), remaining: String(g.grant.purpose.maxDuffs) });
    if (q.max && g.grant.purpose.maxDuffs !== q.totalDuffs) raise(SHIELDED_CODES.coinsChanged, "the coins changed since the quote");
    useGrant(ctx.world, grant);
    // The engine's funding gate: a shield's asset lock waits while Core sync is not caught up.
    if (ctx.world.sync.running && !ctx.world.sync.caughtUp) raise(SHIELDED_CODES.notSynced, "Core sync is not caught up", { kind: "reason", reason: "core" });
    if (s.shieldWillBeSent) {
      const artifact = s.shieldWillBeSent === "row" ? SHIELD_ROW_TXID : s.shieldWillBeSent === "drainStep" ? DRAIN_STEP : SHIELD_STEP;
      raise("platform.will_be_sent", "earlier transfer is still being sent", { kind: "artifact", artifact });
    }
    ctx.moveStage?.("coreAssetLock");
    if (s.next === "refused") raise("platform.unavailable", "the fixture refuses the shield");
    const outcome = shieldEnd(ctx, walletId, `lock${(s.activity.length + 1).toString(16).padStart(8, "0")}`, duffs);
    // A broadcast lock has spent its Dash coins, proved or not, as the engine debits them.
    moveCoreBalance(ctx, walletId, -q.totalDuffs);
    if (outcome.state.kind !== "proofWaiting") ctx.moveStage?.("shieldedProof");
    if (outcome.state.kind === "applied" || outcome.state.kind === "consumptionUnknown") ctx.moveStage?.("platformSubmission");
    if (outcome.state.kind !== "applied") return outcome;
    refreshLater(ctx, walletId, s, BigInt(duffs) * CREDITS_PER_DUFF - POOL_FEE_CREDITS);
    return { ...outcome, state: { kind: "applied", balance: ledgerBalance(s) } };
  },
  resume_shield: ({ walletId, txid, grant }: { walletId: string; txid: string; grant: string }, ctx: Ctx): ShieldOutcome => {
    const s = shieldedOf(ctx, walletId, "resume_shield");
    const pending = s.pendingShields.find((p) => p.txid === txid);
    if (!pending) return raise("invalid_argument", "not a pending shield", { kind: "reason", reason: "not a pending shield" });
    const purpose = checkGrant(ctx.world, grant, walletId, [pending.recipient ? "shieldPayment" : "platformOp"])?.grant.purpose;
    if (pending.recipient && s.finish) {
      const finish = s.finish;
      s.finish = undefined;
      if (finish === "unread") return raise(SHIELDED_CODES.paidSinceUnread, "what was paid since could not be read", { kind: "txid", txid });
      if (finish === "arrived") {
        s.pendingShields = s.pendingShields.filter((p) => p !== pending);
        if (pending.used || pending.said) s.untold = [...(s.untold ?? []), pending];
      }
      else s.pendingShields = s.pendingShields.map((p) => (p === pending ? { ...p, used: true } : p));
      return { txid, usedBefore: true, state: finish === "arrived" ? { kind: "applied", balance: s.balance } : { kind: "consumptionUnknown" } };
    }
    if (pending.paidSince && purpose?.kind === "shieldPayment" && purpose.plan !== pending.paymentPlan) return raise(SHIELDED_CODES.paidSince, "paid again since the review", { kind: "finishReview", txid, delivers: delivers(s, pending) ?? null, paidSince: pending.paidSince, paymentPlan: pending.paymentPlan! });
    if (pending.recipientUnavailable || (pending.recipient ? purpose?.kind !== "shieldPayment" || purpose.plan !== pending.paymentPlan || purpose.maxDuffs !== 1 : purpose?.kind !== "platformOp" || purpose.maxDuffs < 1)) return raise("platform.grant_invalid", "grant invalid");
    useGrant(ctx.world, grant);
    s.shield = s.resumeNotApplied ? "notApplied" : (s.resumeStays ?? "applied");
    return shieldEnd(ctx, walletId, txid, pending.duffs, pending.recipient, pending.recipientUser);
  },
  shield_mixed_quote: ({ walletId }: { walletId: string }, ctx: Ctx): MixedShieldQuote => {
    refuseSpendsOff(ctx, walletId, "shield_mixed_quote");
    return drainQuote(ctx, walletId, "shield_mixed_quote").quote;
  },
  // The lock spends every coin of the CoinJoin account under a `spend` grant of their sum.
  shield_mixed_coins: ({ walletId, grant }: { walletId: string; grant: string }, ctx: Ctx): ShieldOutcome => {
    refuseSpendsOff(ctx, walletId, "shield_mixed_coins");
    const { quote, coins } = drainQuote(ctx, walletId, "shield_mixed_coins");
    const unknown = () => raise("platform.broadcast_unknown", "funding outcome unknown", { kind: "artifact", artifact: DRAIN_STEP });
    if (ctx.world.coinjoin.drainUnknown === "stuck") unknown();
    if (ctx.world.pending.shielded?.shieldWillBeSent) {
      const mode = ctx.world.pending.shielded.shieldWillBeSent;
      const artifact = mode === "row" ? SHIELD_ROW_TXID : mode === "step" ? SHIELD_STEP : DRAIN_STEP;
      raise("platform.will_be_sent", "earlier transfer is still being sent", { kind: "artifact", artifact });
    }
    const g = checkGrant(ctx.world, grant, walletId, ["spend"]);
    if (g?.grant.purpose.kind !== "spend") return raise("platform.grant_invalid", "grant invalid");
    if (g.grant.purpose.maxDuffs < quote.totalDuffs) raise("platform.grant_exceeded", "grant exceeded", { kind: "budget", purpose: "funding", needed: String(quote.totalDuffs), remaining: String(g.grant.purpose.maxDuffs) });
    useGrant(ctx.world, grant);
    if (ctx.world.coinjoin.drainChanged) {
      ctx.world.coinjoin.drainChanged = false;
      raise(SHIELDED_CODES.coinsChanged, "the mixed coins changed since the move was planned: review it again");
    }
    if (ctx.world.coinjoin.drainUnknown === "next") {
      ctx.world.coinjoin.drainUnknown = "stuck";
      unknown();
    }
    const w = wallet(ctx.world, walletId);
    const spent = new Set(coins);
    w.coins = w.coins.filter((u) => !spent.has(u));
    const b = w.summary.balances;
    if (b) w.summary = { ...w.summary, balances: { ...b, confirmed: b.confirmed - quote.totalDuffs, total: b.total - quote.totalDuffs, coinjoin: Math.max(0, b.coinjoin - quote.totalDuffs) } };
    const network = ctx.world.launch.network.dirName;
    ctx.emit({ kind: "coinJoin", network, walletId });
    ctx.emit({ kind: "balances", network, walletId, balances: w.summary.balances });
    const s = ctx.world.pending.shielded!;
    return shieldEnd(ctx, walletId, `drain${(s.activity.length + 1).toString(16).padStart(8, "0")}`, quote.duffs);
  },
  shielded_send_quote: ({ walletId, to, credits }: { walletId: string; to: string; credits: string }, ctx: Ctx) => {
    refuseSpendsOff(ctx, walletId, "shielded_send_quote");
    return sendQuote(ctx, walletId, to, credits);
  },
  shielded_send: ({ walletId, to, credits, memo, grant, confirmUnrecorded, tip, acceptEarlier }: { tip: ShieldPayee | null; walletId: string; to: string; credits: string; memo: string | null; grant: string; confirmUnrecorded: boolean; acceptEarlier?: string[] }, ctx: Ctx): ShieldedSpendOutcome => {
    refuseSpendsOff(ctx, walletId, "shielded_send");
    gateUnrecorded(ctx, walletId, "shielded_send", confirmUnrecorded);
    if (tip && ctx.world.pending.shielded?.unresolved.length) raise(SHIELDED_CODES.tipPending, "earlier payment pending");
    if (memo !== null && new TextEncoder().encode(memo).length > 32) raise("invalid_argument", "memo too long", { kind: "reason", reason: "memo over 32 bytes" });
    const q = sendQuote(ctx, walletId, to, credits);
    const s = ctx.world.pending.shielded!;
    admitEarlier(s, to, tip, acceptEarlier);
    admitAbandoned(ctx.world, [], tip, withConfirmed(ctx.world, acceptEarlier ?? [], confirmUnrecorded));
    spendGrant(ctx, walletId, grant, BigInt(q.totalCredits), { kind: "shielded", to, credits });
    ctx.moveStage?.("shieldedProof");
    ctx.moveStage?.("platformSubmission");
    const end = endSpend(ctx, walletId, BigInt(q.totalCredits), { kind: "sent", direction: "out", credits, feeCredits: q.feeCredits, counterparty: to, memo, ...(tip && { contact: { ...tip, displayName: null, avatarUrl: null } }) });
    paidLater(s, to, tip, creditsToDuffs(credits));
    return { credits, balance: s.balance, to, ...end };
  },
  unshield_quote: ({ walletId, credits }: { walletId: string; credits: string; to: string | null }, ctx: Ctx) => {
    refuseSpendsOff(ctx, walletId, "unshield_quote");
    return spendQuote(ctx, walletId, credits, true, "unshield_quote", WITHDRAWAL_DOCUMENT_FEE_CREDITS);
  },
  unshield_to_core: ({ walletId, credits, to: payTo, grant, confirmUnrecorded, purpose }: { walletId: string; credits: string; to: string | null; grant: string; confirmUnrecorded: boolean; purpose?: MovePurposeName | null }, ctx: Ctx): ShieldedSpendOutcome => {
    refuseUnsynced(ctx.world, purpose);
    refuseSpendsOff(ctx, walletId, "unshield_to_core");
    gateUnrecorded(ctx, walletId, "unshield_to_core", confirmUnrecorded);
    const q = spendQuote(ctx, walletId, credits, true, "unshield_to_core", WITHDRAWAL_DOCUMENT_FEE_CREDITS);
    const s = ctx.world.pending.shielded!;
    if (s.poolTooSmall && !s.poolTooSmallHeld) {
      ctx.moveStage?.("shieldedProof");
      ctx.moveStage?.("platformSubmission");
      raise(SHIELDED_CODES.poolTooSmall, "pool below the spend floor", { kind: "poolNotes", notes: 120, required: 250 });
    }
    // Only a payment to somebody else names its address.
    const own = payTo === HANDLERS.current_receive_address!({ walletId }, ctx).address;
    const asked = ctx.world.grants.find((g) => g.grant.id === grant)?.grant.purpose;
    const named = asked?.kind === "platformOp" && asked.to !== undefined;
    spendGrant(ctx, walletId, grant, BigInt(q.totalCredits), payTo === null || (own && !named) ? undefined : { kind: "core", to: payTo, credits });
    const to = payTo ?? HANDLERS.current_receive_address!({ walletId }, ctx).address;
    ctx.moveStage?.("shieldedProof");
    ctx.moveStage?.("platformSubmission");
    const reason: ShieldedPendingReason | null = s.poolTooSmallHeld ? { kind: "poolTooSmall", notes: 120, required: 250 } : null;
    const end = endSpend(ctx, walletId, BigInt(q.totalCredits), { kind: "withdrawal", direction: payTo === null ? "selfTransfer" : "out", credits, feeCredits: q.feeCredits, counterparty: to, memo: null }, reason);
    if (end.state === "done") refreshLater(ctx, walletId, s, BigInt(s.balance));
    // A move to the wallet's own Dash address arrives there, pending until it confirms.
    if (end.state === "done" && payTo === null && !arriveLater(ctx.world, walletId, s.activity[0].id, "shielded", "core", BigInt(credits))) moveCoreBalance(ctx, walletId, Number(BigInt(credits) / CREDITS_PER_DUFF), "unconfirmed");
    return { credits, balance: ledgerBalance(s), to, ...end };
  },
  unshield_to_platform_quote: ({ walletId, credits, to }: { walletId: string; credits: string; to: string | null }, ctx: Ctx) => {
    refuseSpendsOff(ctx, walletId, "unshield_to_platform_quote");
    return toPlatformQuote(ctx, walletId, credits, to, "unshield_to_platform_quote").quote;
  },
  unshield_to_platform: ({ walletId, credits, to, grant, confirmUnrecorded, topUp }: { walletId: string; credits: string; to: string | null; grant: string; confirmUnrecorded: boolean; topUp?: TopUpIntent | null }, ctx: Ctx): UnshieldToPlatformOutcome => {
    refuseSpendsOff(ctx, walletId, "unshield_to_platform");
    gateUnrecorded(ctx, walletId, "unshield_to_platform", confirmUnrecorded);
    const { quote: q, platform: p, address } = toPlatformQuote(ctx, walletId, credits, to, "unshield_to_platform");
    const s = ctx.world.pending.shielded!;
    // As the engine: the grant is redeemed before Platform's pool floor refuses, so a floor refusal uses it up.
    spendGrant(ctx, walletId, grant, BigInt(q.totalCredits));
    ctx.moveStage?.("shieldedProof");
    ctx.moveStage?.("platformSubmission");
    if (s.poolTooSmall && !s.poolTooSmallHeld) raise(SHIELDED_CODES.poolTooSmall, "pool below the spend floor", { kind: "poolNotes", notes: 120, required: 250 });
    const reason: ShieldedPendingReason | null = s.poolTooSmallHeld ? { kind: "poolTooSmall", notes: 120, required: 250 } : null;
    const end = endSpend(ctx, walletId, BigInt(q.totalCredits), { kind: "unshield", direction: "out", credits, feeCredits: q.feeCredits, counterparty: address, memo: null }, reason);
    const record = creditPlatform(ctx.world, walletId, p, address, BigInt(credits), end.state, topUp ?? undefined);
    if (end.state === "done") refreshLater(ctx, walletId, s, BigInt(s.balance));
    return { credits, balance: ledgerBalance(s), to: address, record, ...end };
  },
  shielded_history: ({ walletId, offset, limit }: { walletId: string; offset: number; limit: number }, ctx: Ctx) => {
    const s = shieldedOf(ctx, walletId, "shielded_history");
    if (limit > 500) raise("invalid_argument", "limit over 500", { kind: "reason", reason: "limit over 500" });
    const rows = s.activity.slice(offset, offset + limit);
    const state = ctx.world.lock.state;
    if (state === "unlocked" || state === "unencrypted") return rows;
    return rows.map(withoutPrivateDetails);
  },
};
