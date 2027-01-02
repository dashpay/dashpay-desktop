// dw-fixture-module: never in a production build (vite.config.ts, noFixtureModules).
// The fixture's CoinJoin (U-06): the network's options with dw-coinjoin's ranges, and a mixer per
// wallet that starts, stops and halts under the engine's rules (dw-engine coinjoin.rs
// `start_mixing`, `stop_mixing`, `halt_mixing`, `status_from_view`). Mixing itself does not run:
// a scenario or a test sets the mixer's status and progress, and `emit`s `coinJoin` as the
// engine's refresher would.

import type { AppError } from "../api/generated/commands";
import type { CoinJoinLimits, CoinJoinProgress, CoinJoinSession, CoinJoinSettings, CoinJoinState, CoinJoinStatus, CoinJoinStatusCode, CoinJoinStopReason, GrantPurposeSpec, MixedCoinsChunk, MixedCoinsConsolidationPlan, MixedCoinsResend, MixedCoinsSweepResult, ThemeName, Utxo } from "../api/generated/types";
import type { Ctx, Handlers } from "./handlers";
import type { FixtureGrant, FixtureWallet, World } from "./scenarios";
import { drainFee, LOCK_INPUT_FEE } from "./wallet";

const DUFFS_PER_DASH = 100_000_000;

/** dw-coinjoin's constants (`denoms.rs`, `settings.rs`), as `coinjoin_limits` answers. */
export const COINJOIN_LIMITS: CoinJoinLimits = {
  denominations: [1_000_010_000, 100_001_000, 10_000_100, 1_000_010, 100_001],
  minMixingBalance: 162_601,
  collateralAmount: 10_000,
  maxCollateralAmount: 40_000,
  minRounds: 2,
  maxRounds: 16,
  minSessions: 1,
  maxSessions: 10,
  minAmountDash: 2,
  maxAmountDash: 21_000_000,
  minDenoms: 10,
  maxDenoms: 100_000,
  defaults: { enabled: false, multiSession: false, maxSessions: 4, rounds: 4, targetAmountDash: 1000, denomsGoal: 50, denomsHardCap: 300 },
};

/** One wallet's mixer: what the engine keeps in memory (`Mixer`) and its last computed progress. */
export interface FixtureMixer {
  state: CoinJoinState;
  stopReason: CoinJoinStopReason | null;
  status: CoinJoinStatusCode;
  progress: CoinJoinProgress;
  sessions: CoinJoinSession[];
  queueSize: number;
}

export interface CoinJoinWorld {
  settings: CoinJoinSettings;
  /** By wallet id; a wallet not here has never mixed. */
  mixers: Record<string, FixtureMixer>;
  /** A scenario's failing "Move mixed coins" broadcast: chunk `at` (from 0) is rejected or of
   * unknown outcome, and the move stops there; unset, every chunk is sent. */
  sweepFailure?: { kind: "rejected" | "unknown"; at: number };
  /** Each wallet's last plan's quote: its id and its chunks' coins (`coinjoin.plan_changed` for another). */
  sweepQuote?: Record<string, { id: string; coins: string }>;
  /** The next move to Shielded meets coins outside its plan as it builds the lock: it redeems its
   * grant (nothing charged against it) and is refused `shielded.coins_changed`, with nothing tracked or sent. */
  drainChanged?: boolean;
  /** A move to Shielded whose lock signed and got no verdict: `next` redeems the next move's grant and
   * refuses it `platform.broadcast_unknown`, then `stuck` refuses every later one the same before its
   * grant (the step reads possibly sent) until Tools ▸ Repair sends its coins back. */
  drainUnknown?: "next" | "stuck";
  /** The recorded chunks of unknown outcome, by wallet id: their display txids. */
  sweepUnknown?: Record<string, string[]>;
  /** Restored BIP44 denominations (`txid:vout`): counted as denominated, not on the CoinJoin account. */
  restoredOutpoints?: string[];
  /** CoinJoin-account outpoints (`txid:vout`) held by a coordinator hand-off (`Legacy` / `FinalInputs` / `Collateral`). */
  heldOutpoints?: string[];
  /** Wallets whose move of mixed coins is running: Start is refused `coinjoin.move_running`, as the engine's is. */
  sweeping?: string[];
}

/** The step of the fixture's drain left possibly sent. */
export const DRAIN_STEP = "shield/0/funding";

/** Repair's self-spend fee for `inputs` coins: the engine's size estimate at 100 duffs per byte. */
export const selfSpendFee = (inputs: number) => 100 * (10 + 148 * inputs + 34);

const NO_PROGRESS: CoinJoinProgress = { overallPercent: 0, denominatedPercent: 0, partiallyMixedPercent: 0, mixedPercent: 0, averageRounds: 0 };

export const newCoinJoinWorld = (): CoinJoinWorld => ({ settings: { ...COINJOIN_LIMITS.defaults }, mixers: {} });

/** A phone's CoinJoin is off until its user turns it on. A world whose wallet already mixes or
 * holds mixed coins has had it turned on; `coinjoin=on|off` decides outright. */
export function applyPhoneCoinJoin(world: World, forced?: "on" | "off") {
  const used = Object.keys(world.coinjoin.mixers).length > 0 || world.wallets.some((w) => w.coins.some((c) => c.coinjoinDenominated));
  world.coinjoin.settings = { ...world.coinjoin.settings, enabled: forced ? forced === "on" : used };
}

const idleMixer = (): FixtureMixer => ({ state: "idle", stopReason: null, status: { kind: "idle" }, progress: NO_PROGRESS, sessions: [], queueSize: 0 });

const fail = (code: AppError["code"], message: string, data: AppError["data"] = null): AppError => ({ code, message, data });

/** The engine's answer to a sweep to Shielded: the move to Shielded is `shield_mixed_coins`. */
const notShielded = () => fail("platform.not_implemented", "not implemented: move_mixed_coins.shielded", { kind: "call", call: "move_mixed_coins.shielded" });

function unavailableOf(settings: CoinJoinSettings, w: FixtureWallet): CoinJoinStatus["unavailable"] {
  if (w.summary.watchOnly) return { kind: "watchOnly" };
  if (!settings.enabled) return { kind: "disabled" };
  const total = w.summary.balances?.confirmed ?? 0;
  if (total < COINJOIN_LIMITS.minMixingBalance) return { kind: "insufficientFunds", minDuffs: COINJOIN_LIMITS.minMixingBalance };
  return null;
}

/** `status_from_view` over the fixture wallet: its confirmed balance is what mixing can use; the
 * denominated and mixed parts are the mixer's percentages of it whatever the target (a lowered
 * target leaves them above the amount, as the engine's do). */
export function coinjoinStatusOf(world: World, w: FixtureWallet): CoinJoinStatus {
  const { settings } = world.coinjoin;
  const m = world.coinjoin.mixers[w.summary.walletId] ?? idleMixer();
  const total = w.summary.balances?.confirmed ?? 0;
  const target = settings.targetAmountDash * DUFFS_PER_DASH;
  const amount = Math.min(total, target);
  const restored = w.coins.filter((u) => u.coinjoinDenominated && isRestoredBip44(world, u));
  const restoredDenom = restored.reduce((n, u) => n + u.amount, 0);
  const restoredMixed = restored.filter((u) => (u.coinjoinRounds ?? 0) >= settings.rounds && u.confirmations > 0).reduce((n, u) => n + u.amount, 0);
  const dip9Denom = Math.floor((total * m.progress.denominatedPercent) / 100);
  const dip9Mixed = Math.floor((total * m.progress.mixedPercent) / 100);
  const fullyMixed = dip9Mixed + restoredMixed;
  // As the engine's: held denominations not fully mixed count as unfinished too.
  const heldUnfinished = w.coins.filter((u) => isHeldCoinJoinCoin(world, u) && u.coinjoinDenominated && (u.coinjoinRounds ?? 0) < settings.rounds && u.confirmations > 0).reduce((n, u) => n + u.amount, 0);
  const mixableUnfinished = Math.max(0, dip9Denom - dip9Mixed) + heldUnfinished;
  const poolCoins = w.coins.filter((u) => (u.coinjoinRounds !== null || u.coinjoinDenominated) && (u.confirmations > 0 || u.instantLocked) && !u.userLocked && !u.excluded);
  const poolBalance = poolCoins.reduce((sum, u) => sum + u.amount, 0);
  const mixedBalance = poolCoins.filter((u) => (u.coinjoinRounds ?? -1) >= settings.rounds).reduce((sum, u) => sum + u.amount, 0);
  const poolRest = poolBalance - mixedBalance;
  const plainMixable = Math.max(0, total - poolBalance);
  const earmark = Math.min(plainMixable, Math.max(0, target - fullyMixed - mixableUnfinished));
  const mixingBalance = m.state !== "idle" ? poolRest + earmark : poolRest;
  const confirmed = w.coins.filter((u) => u.confirmations > 0);
  const free = (least?: number) => confirmed.filter((u) => isCoinJoinCoin(world, u, least) && !u.userLocked);
  const held = (least?: number) => confirmed.filter((u) => isHeldCoinJoinCoin(world, u, least));
  /** Nothing where too little would arrive. */
  const movedSum = (coins: Utxo[]) => coinsSum(sweepChunks(coins, "wallet").flatMap((c) => c.coins));
  return {
    walletId: w.summary.walletId,
    state: m.state,
    stopReason: m.state === "idle" ? m.stopReason : null,
    unavailable: unavailableOf(settings, w),
    balances: {
      anonymizable: Math.max(0, total - fullyMixed),
      denominated: dip9Denom + restoredDenom,
      normalizedAnonymized: fullyMixed,
      fullyMixed,
      poolBalance,
      mixedBalance,
      mixingBalance,
      used: w.coins.some((u) => u.coinjoinRounds !== null || u.coinjoinDenominated) || m.stopReason !== null,
      mixableUnfinished,
      coinjoinAccount: coinsSum(free(SHOWN_MIN_COIN)),
      coinjoinMovable: movedSum(free()),
      heldFromMixing: coinsSum(held(SHOWN_MIN_COIN)),
      heldReturnable: movedSum(held()),
      coinjoinArrives: sweepChunks(coinJoinAccount(w, world).filter((u) => !u.dustLocked && u.excluded === null && u.amount > SWEEP_MIN_COIN), "wallet").reduce((n, c) => n + Math.max(0, c.chunk.amount - LOCK_INPUT_FEE), 0),
      plainMixable,
    },
    progress: m.progress,
    amountAndRounds: { amount: amount === 0 ? target : amount, rounds: settings.rounds, insufficientInputs: total > 0 && total < target },
    submittedDenominations: m.sessions.flatMap((s) => (s.denomination === null ? [] : [s.denomination])),
    sessions: m.sessions,
    status: m.status,
    queueSize: m.queueSize,
    keysLeft: null,
  };
}

const changed = ({ world, emit }: Ctx, walletId: string) => emit({ kind: "coinJoin", network: world.launch.network.dirName, walletId });

/** `halt_mixing`: every mixing wallet stops and records why. */
export function haltAll(ctx: Ctx, reason: CoinJoinStopReason) {
  for (const [walletId, m] of Object.entries(ctx.world.coinjoin.mixers)) {
    if (m.state === "idle") continue;
    Object.assign(m, { state: "idle", stopReason: reason, status: { kind: "idle" }, sessions: [] });
    changed(ctx, walletId);
  }
}

/** dw-coinjoin `CoinJoinSettings::validate`, in its order and with its names; the goal's maximum
 * is the hard cap. */
const RANGES: [keyof CoinJoinSettings, string, number, (s: CoinJoinSettings) => number][] = [
  ["maxSessions", "max_sessions", COINJOIN_LIMITS.minSessions, () => COINJOIN_LIMITS.maxSessions],
  ["rounds", "rounds", COINJOIN_LIMITS.minRounds, () => COINJOIN_LIMITS.maxRounds],
  ["targetAmountDash", "target_amount_dash", COINJOIN_LIMITS.minAmountDash, () => COINJOIN_LIMITS.maxAmountDash],
  ["denomsHardCap", "denoms_hard_cap", COINJOIN_LIMITS.minDenoms, () => COINJOIN_LIMITS.maxDenoms],
  ["denomsGoal", "denoms_goal", COINJOIN_LIMITS.minDenoms, (s) => s.denomsHardCap],
];

// "Move mixed coins" (dw-engine coinjoin.rs `sweep_coins`, dw-coinjoin recovery.rs): the fixture's
// CoinJoin-account coins are its coins with mixing rounds; a chunk takes at most 500 of them above
// 14,800 duffs, largest first, and pays 100 duffs a byte (`FEE_PER_KB`).
const SWEEP_MIN_COIN = 14_800;
/** What the CoinJoin account's figures count, also a coin that costs as much to move as it brings. */
const SHOWN_MIN_COIN = 1_000;
const SWEEP_MAX_INPUTS = 500;
const sweepFee = (inputs: number) => 100 * (8 + (inputs < 253 ? 1 : 3) + inputs * 148 + 1 + 34);

/** A plan's chunks' coins, in order, as one key. */
const chunkCoins = (chunks: { coins: Utxo[] }[]) => chunks.map((c) => c.coins.map((u) => `${u.outpoint.txid}:${u.outpoint.vout}`).join(",")).join("|");

/** A fresh display txid (64 hex digits) from the world's issue counter. */
function sweepTxid(w: World): string {
  w.issued += 1;
  return ("5eed" + w.issued.toString(16).padStart(4, "0")).repeat(8);
}

export const isRestoredBip44 = (world: World, u: Utxo) => !!world.coinjoin.restoredOutpoints?.includes(`${u.outpoint.txid}:${u.outpoint.vout}`);

export const isHeldHandoff = (world: World, u: Utxo) => !!world.coinjoin.heldOutpoints?.includes(`${u.outpoint.txid}:${u.outpoint.vout}`);

export const isCoinJoinCoin = (world: World, u: Utxo, least = SWEEP_MIN_COIN) => u.coinjoinRounds !== null && !isRestoredBip44(world, u) && u.amount > least && !u.reserved;

const isHeldCoinJoinCoin = (world: World, u: Utxo, least = SWEEP_MIN_COIN) =>
  !isRestoredBip44(world, u) && isHeldHandoff(world, u) && !u.userLocked && u.amount > least;

/** The CoinJoin account's coins (its addresses' coins): the fixture's coins with mixing rounds. */
export const coinJoinAccount = (w: FixtureWallet, world?: World) =>
  w.coins.filter((u) => u.coinjoinRounds !== null && (!world || !isRestoredBip44(world, u)));

/** The account's coins that a move to Shielded takes: one that dust protection locked, or that costs as much as it
 * brings, stays without a word. */
export const coinJoinMovable = (w: FixtureWallet, world?: World) => coinJoinAccount(w, world).filter((u) => !u.dustLocked && u.amount > LOCK_INPUT_FEE);

/** The wallet mixes or winds a session down (`coinjoin.mixing_active`, `shielded.mixing_active`). */
export const mixerBusy = (world: World, walletId: string) => (world.coinjoin.mixers[walletId]?.state ?? "idle") !== "idle";

/** The most coins one shield lock spends (`MAX_LOCK_INPUTS`): a consolidation pays for itself only above it. */
export const SHIELD_LOCK_INPUTS = 50;

/** The least a lock for Shielded has to bring: one that leaves a credit after the pool's fee (`drain_floor`). */
export const SHIELD_LOCK_FLOOR = 10_001;

/** Where a sweep's chunks go: a fresh wallet address ("Move mixed coins"), the CoinJoin account itself
 * (the consolidation round before a move to Shielded), or Return to Core for held coins. */
type SweepTarget = "wallet" | "coinjoin" | "return";

/** What a sweep of `coins` to the Dash wallet comes to (core_max.rs `sweep`): the coins it moves, its outputs a lock
 * takes, and what its others leave in the Dash wallet. Nothing where a lock would take none. */
export function sweepToLock(coins: Utxo[]): { coins: Utxo[]; toLock: number[]; stays: number } {
  const chunks = sweepChunks(coins, "wallet");
  const amounts = chunks.map((c) => c.chunk.amount);
  const toLock = amounts.filter((amount) => amount > LOCK_INPUT_FEE);
  if (toLock.length === 0) return { coins: [], toLock, stays: 0 };
  return { coins: chunks.flatMap((c) => c.coins), toLock, stays: amounts.reduce((a, b) => a + b, 0) - toLock.reduce((a, b) => a + b, 0) };
}

function sweepChunks(coins: Utxo[], target: SweepTarget): { coins: Utxo[]; chunk: MixedCoinsChunk }[] {
  const order = [...coins].sort((a, b) => b.amount - a.amount);
  const out: { coins: Utxo[]; chunk: MixedCoinsChunk }[] = [];
  // As even as they can be where they stay in CoinJoin (`plan_consolidation`).
  const even = (left: number) => Math.ceil(left / Math.ceil(left / SWEEP_MAX_INPUTS));
  for (let i = 0, n = 0; i < order.length; i += n) {
    n = target === "coinjoin" ? even(order.length - i) : SWEEP_MAX_INPUTS;
    const part = order.slice(i, i + n);
    const total = part.reduce((n, u) => n + u.amount, 0);
    let fee = sweepFee(part.length);
    if (total > fee + SWEEP_MIN_COIN) {
      let amount = total - fee;
      if (target !== "coinjoin" && COINJOIN_LIMITS.denominations.includes(amount)) {
        amount -= 1;
        fee += 1;
      }
      out.push({ coins: part, chunk: { inputs: part.length, amount, fee } });
    }
  }
  return out;
}

const coinsSum = (coins: Utxo[]) => coins.reduce((n, u) => n + u.amount, 0);

/** What a move of `coins` to Shielded brings (core_max.rs `mixed_move_brings`), `null` under `floor`: more than one lock
 * takes are combined first, and what costs the lock as much as it brings stays. */
export function mixedMoveBrings(coins: Utxo[], floor = SHIELD_LOCK_FLOOR): number | null {
  const taken = coins.filter((u) => u.amount > LOCK_INPUT_FEE);
  if (taken.length > SHIELD_LOCK_INPUTS) {
    const round = sweepChunks(taken, "coinjoin");
    return round.length === 0 ? null : mixedMoveBrings(round.map((c) => ({ ...c.coins[0], amount: c.chunk.amount })), floor);
  }
  const brings = coinsSum(taken) - drainFee(taken.length);
  return brings >= floor ? brings : null;
}

interface CoinJoinDeps {
  wallet: (w: World, walletId: string) => FixtureWallet;
  grant: (w: World, id: string, walletId: string, kinds: GrantPurposeSpec["kind"][]) => FixtureGrant | null;
  useGrant: (w: World, id: string) => void;
}

/** `sweep_plan`'s refusals, then the wallet's CoinJoin-account coins in chunks. */
function sweepPlanOf(world: World, w: FixtureWallet, target: SweepTarget) {
  if (w.summary.watchOnly) throw fail("coinjoin.watch_only", "fixture: this wallet is watch-only");
  if (mixerBusy(world, w.summary.walletId)) throw fail("coinjoin.mixing_active", "stop mixing first");
  // Confirmed coins only (`sweep_coins`); the rest wait for a confirmation.
  const account = w.coins.filter((u) => (target === "return" ? isHeldCoinJoinCoin(world, u) : isCoinJoinCoin(world, u) && (target !== "coinjoin" || u.amount > LOCK_INPUT_FEE)));
  const coins = account.filter((u) => u.confirmations > 0);
  const unconfirmed = account.length - coins.length;
  let chunks = sweepChunks(coins, target);
  // A consolidation pays for itself only when the drain needs it: more coins than one shield lock
  // takes, and fewer coins after it, and when what is left pays for its own move.
  const taken = chunks.reduce((n, c) => n + c.coins.length, 0);
  if (target === "coinjoin" && (taken <= SHIELD_LOCK_INPUTS || chunks.length >= taken || mixedMoveBrings(coins) === null)) chunks = [];
  if (chunks.length === 0) throw fail("coinjoin.nothing_to_move", "fixture: the CoinJoin account has nothing to sweep");
  const swept = chunks.flatMap((c) => c.coins);
  const fullyMixed = swept.filter((u) => (u.coinjoinRounds ?? 0) >= world.coinjoin.settings.rounds).reduce((n, u) => n + u.amount, 0);
  const total = swept.reduce((n, u) => n + u.amount, 0);
  const coinsAfter = coinJoinAccount(w, world).length - swept.length + chunks.length;
  return { chunks, total, fullyMixed, unconfirmed, coinsAfter };
}

/** A fresh plan's quote, replacing the wallet's last one for `target`. */
function issueQuote(world: World, walletId: string, target: SweepTarget, chunks: { coins: Utxo[] }[]): string {
  const quoteId = `quote-${(world.issued += 1)}`;
  (world.coinjoin.sweepQuote ??= {})[`${walletId}:${target}`] = { id: quoteId, coins: chunkCoins(chunks) };
  return quoteId;
}

/** The engine compares under the fence: the confirmed plan's coins, used once. */
function redeemQuote(world: World, walletId: string, target: SweepTarget, quoteId: string, chunks: { coins: Utxo[] }[]) {
  const key = `${walletId}:${target}`;
  const quoted = world.coinjoin.sweepQuote?.[key];
  if (quoted?.id !== quoteId) throw fail("coinjoin.plan_changed", "the coins to move changed since the plan");
  delete world.coinjoin.sweepQuote?.[key];
  if (quoted.coins !== chunkCoins(chunks)) throw fail("coinjoin.plan_changed", "the coins to move changed since the plan");
}

export function coinjoinHandlers({ wallet, grant, useGrant }: CoinJoinDeps): Handlers {
  /** Runs the plan `quoteId` confirmed to `target` under a `spend` grant of its total: each chunk sent
   * becomes one coin, outside the CoinJoin account for a move, inside it for a consolidation;
   * `sweepFailure` stops at its chunk as a rejected or unknown broadcast. */
  const sweep = (ctx: Ctx, walletId: string, target: SweepTarget, quoteId: string, grantId: string): MixedCoinsSweepResult => {
    const { world } = ctx;
    const w = wallet(world, walletId);
    const { chunks, total } = sweepPlanOf(world, w, target);
    redeemQuote(world, walletId, target, quoteId, chunks);
    const g = grant(world, grantId, walletId, ["spend"]);
    if (g?.grant.purpose.kind !== "spend" || g.grant.purpose.maxDuffs < total) throw fail("coinjoin.grant_invalid", "grant invalid");
    useGrant(world, grantId);
    const txidList: string[] = [];
    let moved = 0;
    let fee = 0;
    let failureCode: string | null = null;
    let unknownTxid: string | null = null;
    for (const [i, c] of chunks.entries()) {
      const txid = sweepTxid(world);
      const failure = world.coinjoin.sweepFailure;
      if (failure && i >= failure.at) {
        failureCode = failure.kind === "rejected" ? "coinjoin.broadcast_rejected" : "coinjoin.broadcast_unknown";
        if (failure.kind === "unknown") {
          unknownTxid = txid;
          (world.coinjoin.sweepUnknown ??= {})[walletId] = [...(world.coinjoin.sweepUnknown[walletId] ?? []), txid];
          for (const u of c.coins) u.reserved = true;
        }
        break;
      }
      const spent = new Set(c.coins);
      w.coins = w.coins.filter((u) => !spent.has(u));
      if (target === "return" && world.coinjoin.heldOutpoints) {
        const spentKeys = new Set(c.coins.map((u) => `${u.outpoint.txid}:${u.outpoint.vout}`));
        world.coinjoin.heldOutpoints = world.coinjoin.heldOutpoints.filter((k) => !spentKeys.has(k));
      }
      // A consolidated output stays in the CoinJoin account (rounds 0: not a denomination).
      const inAccount = target === "coinjoin";
      w.coins.push({ ...c.coins[0], outpoint: { txid, vout: 0 }, amount: c.chunk.amount, confirmations: 0, coinjoinAccount: inAccount, coinjoinDenominated: false, coinjoinRounds: inAccount ? 0 : null, label: null, reserved: false });
      const b = w.summary.balances;
      if (b) {
        const value = c.chunk.amount + c.chunk.fee;
        const coinjoin = Math.max(0, b.coinjoin - (inAccount ? c.chunk.fee : value));
        w.summary = { ...w.summary, balances: { ...b, confirmed: b.confirmed - value, unconfirmed: b.unconfirmed + c.chunk.amount, total: b.total - c.chunk.fee, coinjoin } };
      }
      txidList.push(txid);
      moved += c.chunk.amount + c.chunk.fee;
      fee += c.chunk.fee;
    }
    changed(ctx, walletId);
    ctx.emit({ kind: "balances", network: world.launch.network.dirName, walletId, balances: w.summary.balances });
    return { txids: txidList, moved, received: moved - fee, fee, remaining: total - moved, failureCode, unknownTxid };
  };

  return {
    mixed_coins_sweep_plan: ({ walletId, destination }, { world }) => {
      if (destination !== "wallet") throw notShielded();
      const { chunks, total, fullyMixed, unconfirmed } = sweepPlanOf(world, wallet(world, walletId), "wallet");
      const quoteId = issueQuote(world, walletId, "wallet", chunks);
      return { destination, total, chunks: chunks.map((c) => c.chunk), fullyMixed, notFullyMixed: total - fullyMixed, unconfirmed, quoteId };
    },
    mixed_coins_consolidation_plan: ({ walletId }, { world }): MixedCoinsConsolidationPlan => {
      const { chunks, total, fullyMixed, unconfirmed, coinsAfter } = sweepPlanOf(world, wallet(world, walletId), "coinjoin");
      const quoteId = issueQuote(world, walletId, "coinjoin", chunks);
      return { total, chunks: chunks.map((c) => c.chunk), fullyMixed, notFullyMixed: total - fullyMixed, coinsAfter, unconfirmed, quoteId };
    },
    // Each chunk pays one fresh address of the CoinJoin account: one unconfirmed coin of the account.
    consolidate_mixed_coins: ({ walletId, quoteId, grantId }, ctx): MixedCoinsSweepResult => sweep(ctx, walletId, "coinjoin", quoteId, grantId),
    move_mixed_coins: ({ walletId, destination, quoteId, grantId }, ctx): MixedCoinsSweepResult => {
      if (destination !== "wallet") throw notShielded();
      return sweep(ctx, walletId, "wallet", quoteId, grantId);
    },
    return_from_mixing_plan: ({ walletId }, { world }) => {
      const { chunks, total, fullyMixed, unconfirmed } = sweepPlanOf(world, wallet(world, walletId), "return");
      const quoteId = issueQuote(world, walletId, "return", chunks);
      return { destination: "wallet", total, chunks: chunks.map((c) => c.chunk), fullyMixed, notFullyMixed: total - fullyMixed, unconfirmed, quoteId };
    },
    return_from_mixing: ({ walletId, quoteId, grantId }, ctx): MixedCoinsSweepResult => sweep(ctx, walletId, "return", quoteId, grantId),
    // The engine sends a recorded chunk's bytes again; the fixture's network never answers.
    resend_mixed_coins: ({ walletId, txid }, { world }): MixedCoinsResend[] => {
      wallet(world, walletId);
      const recorded = world.coinjoin.sweepUnknown?.[walletId] ?? [];
      if (txid !== null && !recorded.includes(txid)) return [{ txid, state: "resolved" }];
      return recorded.filter((t) => txid === null || t === txid).map((t) => ({ txid: t, state: "unknown" }));
    },
    coinjoin_limits: (_, { world }) => (world.phone ? { ...COINJOIN_LIMITS, defaults: { ...COINJOIN_LIMITS.defaults, enabled: false } } : COINJOIN_LIMITS),
    coinjoin_settings: (_, { world }) => world.coinjoin.settings,
    // The engine's `invalid_argument` carries `SettingOutOfRange`'s text, naming the field.
    set_coinjoin_settings: ({ settings }, ctx) => {
      for (const [field, name, min, maxOf] of RANGES) {
        const v = settings[field] as number;
        const max = maxOf(settings);
        if (!Number.isInteger(v) || v < min || v > max) throw fail("invalid_argument", `${name} = ${v} is outside ${min}..=${max}`);
      }
      ctx.world.coinjoin.settings = { ...settings };
      if (!settings.enabled) haltAll(ctx, "disabled");
      for (const w of ctx.world.wallets) changed(ctx, w.summary.walletId);
      return null;
    },
    // The engine decides under the lock its starts take: another wallet's mixing keeps the shared target.
    set_mixing_target: ({ walletId, targetAmountDash }, ctx) => {
      wallet(ctx.world, walletId);
      const { settings, mixers } = ctx.world.coinjoin;
      if (targetAmountDash === settings.targetAmountDash) return null;
      const { minAmountDash: min, maxAmountDash: max } = COINJOIN_LIMITS;
      if (!Number.isInteger(targetAmountDash) || targetAmountDash < min || targetAmountDash > max) throw fail("invalid_argument", `target_amount_dash = ${targetAmountDash} is outside ${min}..=${max}`);
      if (Object.entries(mixers).some(([id, m]) => id !== walletId && m.state !== "idle")) throw fail("coinjoin.mixing_active", "stop mixing first");
      ctx.world.coinjoin.settings = { ...settings, targetAmountDash };
      for (const w of ctx.world.wallets) changed(ctx, w.summary.walletId);
      return null;
    },
    coinjoin_status: ({ walletId }, { world }) => coinjoinStatusOf(world, wallet(world, walletId)),
    start_mixing: ({ walletId }, ctx) => {
      const { world } = ctx;
      const w = wallet(world, walletId);
      if (!world.coinjoin.settings.enabled) throw fail("coinjoin.disabled", "coinjoin is disabled");
      if (w.summary.watchOnly) throw fail("coinjoin.watch_only", "fixture: this wallet is watch-only");
      if (world.lock.state === "locked" || world.lock.state === "noVault") throw fail("coinjoin.vault_locked", "vault locked");
      const m = (world.coinjoin.mixers[walletId] ??= idleMixer());
      if (m.state === "mixing") return null;
      if (world.coinjoin.sweeping?.includes(walletId)) throw fail("coinjoin.move_running", "a move of mixed coins is running");
      if ((w.summary.balances?.confirmed ?? 0) < COINJOIN_LIMITS.minMixingBalance)
        throw fail("coinjoin.insufficient_funds", "balance below the mixing minimum", { kind: "limit", duffs: COINJOIN_LIMITS.minMixingBalance });
      Object.assign(m, { state: "mixing", stopReason: null, status: { kind: "idle" } });
      changed(ctx, walletId);
      return null;
    },
    stop_mixing: ({ walletId }, ctx) => {
      wallet(ctx.world, walletId);
      const m = ctx.world.coinjoin.mixers[walletId];
      if (m && m.state !== "idle") {
        Object.assign(m, { state: "idle", stopReason: "userRequested", status: { kind: "idle" }, sessions: [] });
        changed(ctx, walletId);
      }
      return null;
    },
  };
}

// Scenarios (U-06 S-rows). The first wallet of `funded` with its mixer set; `funded` itself is
// S14 (never started) and `empty` S12.

const PROGRESS_42: CoinJoinProgress = { overallPercent: 42.7, denominatedPercent: 100, partiallyMixedPercent: 61.5, mixedPercent: 30.2, averageRounds: 1.8 };
const PROGRESS_100: CoinJoinProgress = { overallPercent: 100, denominatedPercent: 100, partiallyMixedPercent: 100, mixedPercent: 100, averageRounds: 4 };
const SESSION: CoinJoinSession = {
  proTxHash: "6a0f3b4cbd5e0e1f2a8b9c7d6e5f40312a1b0c9d8e7f6a5b4c3d2e1f0a9b8c7d",
  service: "34.211.10.5:19999",
  denomination: 100_001_000,
  state: "queue",
  entries: 0,
  lastMessage: null,
};

export function withCoinJoin(w: World): World {
  w.coinjoin.settings.enabled = true;
  return w;
}

function mixing(w: World, m: Partial<FixtureMixer>): World {
  w.coinjoin.mixers[w.wallets[0].summary.walletId] = { ...idleMixer(), state: "mixing", ...m };
  return withCoinJoin(w);
}

type Base = (theme: ThemeName | null) => World;

/** `n` coins on the first wallet's CoinJoin account, counted in its balances: denominations of
 * 0.1 DASH, every third one short of the network's rounds (not fully mixed). With `split`, the
 * coins are mixed out of the wallet's first coin, so its totals stay as they are. */
function withMixedCoins(w: World, n: number, split = false): World {
  const main = w.wallets[0];
  const rounds = w.coinjoin.settings.rounds;
  const coins = Array.from({ length: n }, (_, i): Utxo => ({
    ...main.coins[0],
    outpoint: { txid: (0xc0 + (i % 0x30)).toString(16).repeat(32), vout: 100 + i },
    amount: 10_000_100,
    label: null,
    reserved: false,
    coinjoinDenominated: true,
    coinjoinRounds: i % 3 === 2 ? rounds - 1 : rounds,
  }));
  const sum = coins.reduce((s, u) => s + u.amount, 0);
  const added = split ? 0 : sum;
  main.coins = [...(split ? [{ ...main.coins[0], amount: main.coins[0].amount - sum }, ...main.coins.slice(1)] : main.coins), ...coins];
  const b = main.summary.balances!;
  main.summary = { ...main.summary, balances: { ...b, confirmed: b.confirmed + added, total: b.total + added, coinjoin: b.coinjoin + sum } };
  return w;
}

/** Mixing stopped with held CoinJoin coins (legacy or hand-off) and zero free CoinJoin coins. */
function withHeldCoins(w: World): World {
  const main = w.wallets[0];
  const rounds = w.coinjoin.settings.rounds;
  const held: Utxo[] = [
    {
      ...main.coins[0],
      outpoint: { txid: "d1".repeat(32), vout: 0 },
      amount: 10_000_100,
      label: null,
      reserved: true,
      coinjoinDenominated: true,
      coinjoinRounds: rounds,
    },
    {
      ...main.coins[0],
      outpoint: { txid: "d2".repeat(32), vout: 0 },
      amount: 10_000_100,
      label: null,
      reserved: true,
      coinjoinDenominated: true,
      coinjoinRounds: rounds - 1,
    },
    {
      ...main.coins[0],
      outpoint: { txid: "d3".repeat(32), vout: 0 },
      amount: 40_000,
      label: null,
      reserved: true,
      coinjoinDenominated: false,
      coinjoinRounds: null,
    },
  ];
  const sum = held.reduce((s, u) => s + u.amount, 0);
  main.coins = [...main.coins, ...held];
  w.coinjoin.heldOutpoints = held.map((u) => `${u.outpoint.txid}:${u.outpoint.vout}`);
  const b = main.summary.balances!;
  main.summary = { ...main.summary, balances: { ...b, confirmed: b.confirmed + sum, total: b.total + sum } };
  return w;
}

/** Mixing stopped with three mixed coins, and Shielded's account not established for `account`. */
function withShieldedAccount(w: World, account: "locked" | "mixingOnly" | "watchOnly"): World {
  const m = withMixedCoins(mixing(w, { state: "idle", stopReason: "userRequested", progress: PROGRESS_42 }), 3);
  m.pending.shielded!.ready = false;
  m.pending.shielded!.balance = "0";
  m.pending.shielded!.account = account;
  return m;
}

export function coinjoinScenarios(base: Base) {
  return {
    /** S7: 42 %, one session waiting in a masternode's queue. Mixed coins are on the CoinJoin
     * account, so the page offers "Move mixed coins", as a real wallet's does. */
    "coinjoin-mixing": (t: ThemeName | null) => withMixedCoins(mixing(base(t), { status: { kind: "waitingInQueue" }, progress: PROGRESS_42, sessions: [SESSION], queueSize: 3 }), 3, true),
    /** Auto lock while mixing (dw-engine `auto_lock_vault`): the lock screen, mixing goes on. */
    "coinjoin-locked-mixing": (t: ThemeName | null) => {
      const w = withMixedCoins(mixing(base(t), { status: { kind: "waitingInQueue" }, progress: PROGRESS_42, sessions: [SESSION], queueSize: 3 }), 3, true);
      w.lock = { ...w.lock, state: "locked", mixingContinues: true };
      return w;
    },
    /** Home's history-gap notice while a wallet mixes: its reset is refused until mixing stops. */
    "history-gap-mixing": (t: ThemeName | null) => {
      const w = mixing(base(t), { status: { kind: "waitingInQueue" }, progress: PROGRESS_42, sessions: [SESSION], queueSize: 3 });
      for (const x of w.wallets) x.summary.birthHeight = 1_000_000;
      w.tools.historyGap = { startHeight: 1_100_000, walletIds: w.wallets.map((x) => x.summary.walletId) };
      return w;
    },
    /** S5: running, but no masternode list yet. */
    "coinjoin-paused": (t: ThemeName | null) => withMixedCoins(mixing(base(t), { status: { kind: "noMasternodes" }, progress: PROGRESS_42 }), 3, true),
    /** S6: running and fully mixed: it waits for new coins. */
    "coinjoin-finished": (t: ThemeName | null) => mixing(base(t), { status: { kind: "notEnoughFunds" }, progress: PROGRESS_100 }),
    /** S3: Stop was pressed; the sessions are being reset. */
    "coinjoin-stopping": (t: ThemeName | null) => mixing(base(t), { state: "stopping", status: { kind: "mixingInProgress" }, progress: PROGRESS_42 }),
    /** S10: the vault locked while mixing (auto lock); unlocked again since. */
    "coinjoin-locked": (t: ThemeName | null) => withMixedCoins(mixing(base(t), { state: "idle", stopReason: "vaultLocked", progress: PROGRESS_42 }), 3, true),
    /** S11: the network session closed under the mixer. */
    "coinjoin-error": (t: ThemeName | null) => mixing(base(t), { state: "idle", stopReason: "sessionClosed", progress: PROGRESS_42 }),
    /** S14 with progress: the app quit mid-mix and opened again. */
    "coinjoin-restarted": (t: ThemeName | null) => withMixedCoins(mixing(base(t), { state: "idle", stopReason: null, progress: PROGRESS_42 }), 3),
    /** S8: CoinJoin features turned off in Settings. */
    "coinjoin-disabled": base,
    /** S9: a watch-only wallet cannot mix. */
    "coinjoin-watch-only": (t: ThemeName | null) => {
      const w = withCoinJoin(base(t));
      w.wallets[0].summary = { ...w.wallets[0].summary, watchOnly: true };
      return w;
    },
    /** Mixing with the vault unlocked for mixing only: sending stays locked. */
    "coinjoin-mixing-only": (t: ThemeName | null) => {
      const w = mixing(base(t), { status: { kind: "signing" }, progress: PROGRESS_42, sessions: [{ ...SESSION, state: "signing", entries: 3 }], queueSize: 2 });
      w.lock = { ...w.lock, state: "unlockedMixingOnly" };
      return w;
    },
    /** "Move mixed coins": mixing stopped, with fully and partly mixed coins to move. */
    "coinjoin-move": (t: ThemeName | null) => withMixedCoins(mixing(base(t), { state: "idle", stopReason: "userRequested", progress: PROGRESS_42 }), 3),
    /** "Move mixed coins" into Shielded refused by an unresumed/restored lock row (txid artifact). */
    "coinjoin-move-shield-will-be-sent": (t: ThemeName | null) => {
      const w = withMixedCoins(mixing(base(t), { state: "idle", stopReason: "userRequested", progress: PROGRESS_42 }), 3);
      w.pending.shielded!.shieldWillBeSent = "row";
      return w;
    },
    /** "Move mixed coins" into Shielded refused by this install's recorded funding step (`shield/0/funding`). */
    "coinjoin-move-shield-will-be-sent-step": (t: ThemeName | null) => {
      const w = withMixedCoins(mixing(base(t), { state: "idle", stopReason: "userRequested", progress: PROGRESS_42 }), 3);
      w.pending.shielded!.shieldWillBeSent = "drainStep";
      return w;
    },
    /** "Move mixed coins" while mixing runs: the sheet offers Stop Mixing. */
    "coinjoin-move-mixing": (t: ThemeName | null) => withMixedCoins(mixing(base(t), { status: { kind: "waitingInQueue" }, progress: PROGRESS_42 }), 3),
    /** 600 coins in two chunks; the second is rejected: a partial move. */
    "coinjoin-move-partial": (t: ThemeName | null) => {
      const w = withMixedCoins(mixing(base(t), { state: "idle", stopReason: "userRequested", progress: PROGRESS_42 }), 600);
      w.coinjoin.sweepFailure = { kind: "rejected", at: 1 };
      return w;
    },
    /** 60 coins: more than one move to Shielded takes, so they are combined first. */
    "coinjoin-move-many": (t: ThemeName | null) => withMixedCoins(mixing(base(t), { state: "idle", stopReason: "userRequested", progress: PROGRESS_42 }), 60),
    /** "Move mixed coins" on a network without Shielded: the card offers the wallet only. */
    "coinjoin-move-no-shielded": (t: ThemeName | null) => {
      const w = withMixedCoins(mixing(base(t), { state: "idle", stopReason: "userRequested", progress: PROGRESS_42 }), 3);
      w.pending.shielded = null;
      return w;
    },
    /** "Move mixed coins" where this build cannot spend from Shielded: the move to Shielded says what it means. */
    "coinjoin-move-spends-off": (t: ThemeName | null) => {
      const w = withMixedCoins(mixing(base(t), { state: "idle", stopReason: "userRequested", progress: PROGRESS_42 }), 3);
      w.pending.shielded!.spendsAvailable = false;
      return w;
    },
    /** Tools ▸ Repair where this build cannot spend from Shielded: a possibly sent move of mixed coins
     * Repair sends back, and a shield it can never settle. Neither line points to moving into Shielded again. */
    "repair-shield-spends-off": (t: ThemeName | null) => {
      const w = withMixedCoins(mixing(base(t), { state: "idle", stopReason: "userRequested", progress: PROGRESS_42 }), 3);
      w.pending.shielded!.spendsAvailable = false;
      w.pending.shielded!.shieldUnknown = "blocked";
      w.coinjoin.drainUnknown = "stuck";
      return w;
    },
    /** "Move mixed coins" while Shielded's account waits for an unlock (the vault reads unlocked, as
     * in shielded-locked): the card's Move to Shielded waits and offers Unlock. */
    "coinjoin-move-shielded-locked": (t: ThemeName | null) => withShieldedAccount(base(t), "locked"),
    /** The same with the wallet unlocked for mixing only: Unlock fully. */
    "coinjoin-move-shielded-mixing-only": (t: ThemeName | null) => {
      const w = withShieldedAccount(base(t), "mixingOnly");
      w.lock = { ...w.lock, state: "unlockedMixingOnly" };
      return w;
    },
    /** The same in a watch-only wallet: no unlock helps. */
    "coinjoin-move-shielded-watch-only": (t: ThemeName | null) => withShieldedAccount(base(t), "watchOnly"),
    /** The only chunk's broadcast outcome is unknown. */
    "coinjoin-move-unknown": (t: ThemeName | null) => {
      const w = withMixedCoins(mixing(base(t), { state: "idle", stopReason: "userRequested", progress: PROGRESS_42 }), 3);
      w.coinjoin.sweepFailure = { kind: "unknown", at: 0 };
      return w;
    },
    /** "Return to Core": mixing stopped, ONLY held CoinJoin coins (coinjoinAccount === 0, heldFromMixing > 0). */
    "coinjoin-held": (t: ThemeName | null) => withHeldCoins(mixing(base(t), { state: "idle", stopReason: "userRequested", progress: PROGRESS_42 })),
    /** "Return to Core" while mixing runs: the sheet offers Stop Mixing first. */
    "coinjoin-held-mixing": (t: ThemeName | null) => withHeldCoins(mixing(base(t), { status: { kind: "waitingInQueue" }, progress: PROGRESS_42 })),
    /** "Return to Core" whose broadcast outcome is unknown: offers Try again (resend). */
    "coinjoin-held-unknown": (t: ThemeName | null) => {
      const w = withHeldCoins(mixing(base(t), { state: "idle", stopReason: "userRequested", progress: PROGRESS_42 }));
      w.coinjoin.sweepFailure = { kind: "unknown", at: 0 };
      return w;
    },
    /** Home's Mixing tile after the user's own Stop: Resume mixing, with the saved settings. */
    "coinjoin-resume": (t: ThemeName | null) => withMixedCoins(mixing(base(t), { state: "idle", stopReason: "userRequested", progress: PROGRESS_42 }), 3),
    /** The same while the wallet is still syncing: Resume mixing says the mixer waits for the sync. */
    "coinjoin-resume-syncing": (t: ThemeName | null) => {
      const w = withMixedCoins(mixing(base(t), { state: "idle", stopReason: "userRequested", progress: PROGRESS_42 }), 3);
      const main = w.wallets[0];
      main.summary = { ...main.summary, balances: { ...main.summary.balances!, catchingUp: true } };
      return w;
    },
    /** The same with CoinJoin turned off in Settings: Open Settings in place of Resume mixing. */
    "coinjoin-resume-disabled": (t: ThemeName | null) => {
      const w = withMixedCoins(mixing(base(t), { state: "idle", stopReason: "userRequested", progress: PROGRESS_42 }), 3);
      w.coinjoin.settings = { ...w.coinjoin.settings, enabled: false };
      return w;
    },
    /** Stopped with a partly mixed coin and less than the mixing minimum in the wallet: Not enough to mix. */
    "coinjoin-resume-too-little": (t: ThemeName | null) => {
      const w = mixing(base(t), { state: "idle", stopReason: "userRequested", progress: PROGRESS_42 });
      const main = w.wallets[0];
      const coin: Utxo = { ...main.coins[0], outpoint: { txid: "c7".repeat(32), vout: 0 }, amount: 100_001, label: null, reserved: false, coinjoinDenominated: true, coinjoinRounds: w.coinjoin.settings.rounds - 1 };
      main.coins = [coin];
      const b = main.summary.balances!;
      main.summary = { ...main.summary, balances: { ...b, confirmed: coin.amount, unconfirmed: 0, coinjoin: coin.amount, total: coin.amount + b.immature + b.locked } };
      return w;
    },
    /** Stopped with only coins an earlier round still holds: Return to Core on the CoinJoin page first. */
    "coinjoin-resume-held": (t: ThemeName | null) => {
      const w = mixing(base(t), { state: "idle", stopReason: "userRequested", progress: NO_PROGRESS });
      const main = w.wallets[0];
      const rounds = w.coinjoin.settings.rounds;
      const held: Utxo[] = [rounds, rounds - 1].map((r, i) => ({ ...main.coins[0], outpoint: { txid: `d${i + 4}`.repeat(32), vout: 0 }, amount: 10_000_100, label: null, reserved: true, coinjoinDenominated: true, coinjoinRounds: r }));
      const sum = held.reduce((n, u) => n + u.amount, 0);
      main.coins = held;
      w.coinjoin.heldOutpoints = held.map((u) => `${u.outpoint.txid}:${u.outpoint.vout}`);
      const b = main.summary.balances!;
      main.summary = { ...main.summary, balances: { ...b, confirmed: sum, unconfirmed: 0, coinjoin: sum, total: sum + b.immature + b.locked } };
      return w;
    },
    /** Mixing, the masternode's last message "No errors detected.": no line under the state. */
    "coinjoin-pool-ok": (t: ThemeName | null) => withMixedCoins(mixing(base(t), { status: { kind: "masternode", message: "noError" }, progress: PROGRESS_42 }), 3, true),
    /** Mixing, a session that ended unfinished ("Session not complete!"): a plain-words line. */
    "coinjoin-pool-problem": (t: ThemeName | null) => withMixedCoins(mixing(base(t), { status: { kind: "masternode", message: "session" }, progress: PROGRESS_42 }), 3, true),
    /** Mixing with coins denominated and partly mixed, none fully: dash-qt's completion is 14 %, the card 0 %. */
    "coinjoin-partly-mixed": (t: ThemeName | null) =>
      mixing(base(t), { status: { kind: "mixingInProgress" }, progress: { overallPercent: 14.3, denominatedPercent: 100, partiallyMixedPercent: 25, mixedPercent: 0, averageRounds: 1 } }),
    /** S13 with a custom level: 6 rounds set in Settings, mixing done and stopped. */
    "coinjoin-custom": (t: ThemeName | null) => {
      const w = mixing(base(t), { state: "idle", stopReason: "userRequested", progress: PROGRESS_100 });
      w.coinjoin.settings = { ...w.coinjoin.settings, rounds: 6 };
      return w;
    },
  };
}
