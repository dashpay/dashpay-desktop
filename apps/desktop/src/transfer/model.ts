// Transfer (POLISH 25): one sheet for the moves between the wallet's own balances. It is a view over
// the routes' own per-wallet flows (shielded/flow.ts, platform/fund.ts, platform/move.ts): each route
// keeps its command, quote, grant, confirm step, progress, outcome and recovery. This model holds
// what the sheet adds: the From and To picks, the fee line read while typing, and Max.

import { isAppError, type Backend } from "../api/backend";
import type { CoreMax, FundAmount, PlatformFundQuote, PlatformShieldQuote, ShieldedSpendQuote, ShieldQuote, Utxo, WithdrawAmount } from "../api/generated/types";
import { CREDITS_PER_DUFF, creditsToDuffs, maxHeldText, SHIELDED_CODES } from "../api/pending";
import { arrivingDuffs } from "../format/spendable";
import { RESCAN_HOLD_TEXT } from "../app/rescanHold";
import { messageTable, t } from "../i18n";
import { Model } from "../onboarding/model";
import { moveMixedFor, returnToCoreFor, type MoveMixedApi, type MoveMixedFlow, type ReturnToCoreApi, type ReturnToCoreFlow } from "../coinjoin/move";
import { mixAmountFor, type MixAmountApi, type MixAmountFlow } from "../coinjoin/mixAmount";
import { fundFor, type PlatformFundApi, type PlatformFundFlow } from "../platform/fund";
import { MAINNET_OFF_COPY } from "../platform/mainnetOff";
import { MOVE_COPY, moveFor, type MoveBlock, type PlatformMoveApi, type PlatformMoveFlow } from "../platform/move";
import { platformShieldFor, type PlatformShieldApi, type PlatformShieldFlow } from "../platform/shield";
import { SHIELDED_COPY, shieldedFor, type ShieldedApi, type ShieldedFlow, type ShieldedKind } from "../shielded/flow";
import { SHIELDED_SPENDS_COPY } from "../shielded/spends";
import { SHIELDED_SYNC_COPY, type ShieldedWait } from "../shielded/syncing";
import { reviewFigures, type ReviewQuote } from "./review";

export type Pool = "core" | "mixing" | "mixed" | "shielded" | "platform";

/** The routes with a desktop command. */
export type RouteId = "coreToShielded" | "coreToPlatform" | "coreToMixing" | "shieldedToCore" | "shieldedToPlatform" | "platformToCore" | "platformToShielded";

export const ROUTES: Record<RouteId, { from: Pool; to: Pool }> = {
  coreToMixing: { from: "core", to: "mixing" },
  coreToShielded: { from: "core", to: "shielded" },
  coreToPlatform: { from: "core", to: "platform" },
  shieldedToCore: { from: "shielded", to: "core" },
  shieldedToPlatform: { from: "shielded", to: "platform" },
  platformToCore: { from: "platform", to: "core" },
  platformToShielded: { from: "platform", to: "shielded" },
};

/** The routes the engine keeps off on mainnet (`platform.feature_off`), each by its flag: none in this
 * version. Platform → Dash wallet is on there; a build that keeps the Platform addresses' paths off
 * still exits a held move (`platformToCoreOff`). Platform → Shielded is gated by Platform's protocol
 * version only. */
export const OFF_ON_MAINNET: ReadonlySet<RouteId> = new Set<RouteId>();

/** The route from `from` to `to`; `"unsupported"` where no desktop command moves it or the route is
 * off on this network; `null` for the same pool. */
export function routeOf(from: Pool, to: Pool, mainnet = false): RouteId | "unsupported" | null {
  if (from === to) return null;
  const id = (Object.keys(ROUTES) as RouteId[]).find((r) => ROUTES[r].from === from && ROUTES[r].to === to);
  return id && !(mainnet && OFF_ON_MAINNET.has(id)) ? id : "unsupported";
}

/** Why the ends make no route: no command for it. While this build cannot spend from Shielded, every
 * detour into or out of it waits too, so the line is that reason. */
export function unsupportedText(from: Pool, to: Pool, spendsOff = false): string {
  if (spendsOff && to === "shielded") return SHIELDED_SPENDS_COPY.shieldIn;
  if (spendsOff && from === "shielded") return SHIELDED_SPENDS_COPY.unavailable;
  return TRANSFER_COPY.unsupported;
}

/** Platform → Dash wallet where this version keeps it off (mainnet): the line in place of its form;
 * `null` where the route is on, a held move's exit is what it offers, or a record Platform has not
 * answered holds the move (its waiting line says so). */
export function platformToCoreOff(pools: Pools): string | null {
  const off = pools.platform?.mainnet;
  return off && !off.held && pools.platform?.block !== "pending" ? off.text : null;
}

/** The picker's Platform row says it can't be reached from this end on this network: every route
 * while the addresses' own flag holds them off (a held move still exits), else, as a destination,
 * only when the route from the chosen start `from` is off there (`routeOf`). */
export function platformChip(pools: Pools, end: "from" | "to", from: Pool, mainnet = false): boolean {
  const off = pools.platform?.mainnet;
  if (off) return end === "to" || !off.held;
  return end === "to" && routeOf(from, "platform") !== routeOf(from, "platform", mainnet);
}

export const TRANSFER_COPY = {
  get title() {
    return t("transfer.title");
  },
  get shortcut() {
    return t("transfer.shortcut");
  },
  get from() {
    return t("transfer.from");
  },
  get to() {
    return t("transfer.to");
  },
  pick: {
    get from() {
      return t("transfer.pick.from");
    },
    get to() {
      return t("transfer.pick.to");
    },
  },
  get swap() {
    return t("transfer.swap");
  },
  pools: messageTable("transfer.pools", ["core", "mixing", "mixed", "shielded", "platform"]) satisfies Record<Pool, string>,
  /** After a pool card's title, it names the button that opens Transfer from that pool. */
  get unknownBalance() {
    return t("transfer.unknownBalance");
  },
  get max() {
    return t("transfer.max");
  },
  get wholeBalance() {
    return t("transfer.wholeBalance");
  },
  /** Platform → Dash wallet's form; its confirmation names the address (MOVE_COPY.message). */
  get platformToCoreIntro() {
    return t("transfer.platformToCoreIntro");
  },
  fee: (fee: string, receive: string) => t("transfer.fee", { fee, receive }),
  feeAtMost: (fee: string, receive: string) => t("transfer.feeAtMost", { fee, receive }),
  /** A phone's line: the fee already says how close it is ("< $0.01", "about 0.0011 DASH"). */
  feePhone: (fee: string) => t("transfer.feePhone", { fee }),
  feePhoneAtMost: (fee: string) => t("transfer.feePhoneAtMost", { fee }),
  get quoting() {
    return t("transfer.quoting");
  },
  get feeOnNextStep() {
    return t("transfer.feeOnNextStep");
  },
  get invalidAmount() {
    return t("transfer.invalidAmount");
  },
  why: {
    get amount() {
      return t("transfer.why.amount");
    },
    get max() {
      return t("transfer.why.max");
    },
  },
  get continue() {
    return t("transfer.continue");
  },
  get cancel() {
    return t("common.cancel");
  },
  get unsupported() {
    return t("transfer.unsupported");
  },
  none: {
    get absent() {
      return t("transfer.none.absent");
    },
    get inactive() {
      return t("transfer.none.inactive");
    },
  },
  get platformEmpty() {
    return t("transfer.platformEmpty");
  },
  get platformInactive() {
    return t("transfer.platformInactive");
  },
  get loading() {
    return t("transfer.loading");
  },
  running: (what: string) => t("transfer.running", { what }),
  get show() {
    return t("transfer.show");
  },
  routeNames: {
    get coreToMixing() {
      return t("transfer.routeNames.coreToMixing");
    },
    get coreToShielded() {
      return SHIELDED_COPY.titles.add;
    },
    get coreToPlatform() {
      return t("transfer.routeNames.coreToPlatform");
    },
    get shieldedToCore() {
      return t("transfer.routeNames.shieldedToCore");
    },
    get shieldedToPlatform() {
      return t("transfer.routeNames.shieldedToPlatform");
    },
    get platformToCore() {
      return t("transfer.routeNames.platformToCore");
    },
    get platformToShielded() {
      return t("transfer.routeNames.platformToShielded");
    },
    get send() {
      return t("pay.shielded.title");
    },
  },
};

/** What the sheet knows of the balances, from the reads the Home cards use. */
export interface Pools {
  /** Dash wallet funds eligible for asset locks; `null` until known. */
  core: number | null;
  /** The coin list could not be read: it is asked for again, and `core` stays unknown meanwhile. */
  coreFailed?: boolean;
  /** The duffs of coins that enable Core Max, including arriving coins locked in Coin Selection.
   * `null` while loading and `undefined` when the coin list can't be read and the balance decides. */
  coreCoins?: number | null;
  coreCoinRows?: readonly Utxo[];
  coreBalance?: number;
  corePending?: number;
  /** The Core figure Mix an amount is bounded by: `null` until every read it rests on is in. */
  mixCore?: number | null;
  mixed?: { duffs: number; movable: number; held: number; mixing: boolean };
  /** The Mixing balance (not fully mixed yet): a destination only, never a source. */
  mixing?: { duffs: number };
  /** True only when CoinJoin settings are enabled and the phone has asked for it. False means the setting
   * was read as off or the phone never asked. Undefined means the setting is not known yet. */
  toMixing?: boolean;
  /** `null`: this dw-app has no Shielded commands; `undefined`: still being read. `duffs` is `null`
   * while it is no reading. `spendsOff`: this build cannot spend from it (shielded/spends.ts). `updating`: it is being
   * read again, and `duffs` is the last figure read, as Home shows it: to look at, never a bound (transfer/lastKnown.ts).
   * `behind`: it was read, and a sync that is still to finish may change it. `failed`: its last read failed, and is made
   * again. */
  shielded: { active: boolean; syncing: boolean; wait?: ShieldedWait | null; duffs: number | null; spendsOff?: boolean; updating?: boolean; behind?: boolean; failed?: boolean } | null | undefined;
  /** What a move from Shielded to each end can take, in duffs, when it can't take every note (the
   * ceiling of transitions, or notes worth less than their fee); `null`: all of it; `undefined` or unset: not read. */
  shieldedMost?: { core: number | null | undefined; platform: number | null | undefined };
  /** What later moves would take after one move's most, in duffs, to each end; `null`: nothing, or not read. */
  shieldedRest?: { core: number | null; platform: number | null };
  /** `null`: this dw-app has no Platform addresses; `undefined`: still being read. `duffs`: what a
   * move of everything would take. `behind`: it was read, and reading it again failed and is made again. */
  platform: { duffs: number | null; dust: boolean; dustText: string; block: MoveBlock | null; waitingText: string; mainnet?: MainnetOff; updating?: boolean; behind?: boolean; failed?: boolean } | null | undefined;
  /** The wallet's Core sync is running and not caught up: a shield's funding waits for it. */
  coreSyncing?: boolean;
  /** Every coin is held until a rescan (app/rescanHold.ts): the Dash wallet offers nothing until then. */
  rescanHold?: boolean;
  /** What of Home's Dash figure `core` leaves out, in Home's own amounts, said under the From figure
   * (payments/coreGap.ts). */
  coreGapText?: string | null;
  /** On a phone, what is in CoinJoin ("2.22 in CoinJoin", payments/coinJoinMoney), said apart from `coreGapText`
   * beside the action that frees it. */
  coreGapCoinJoin?: string | null;
}

export function coreUnavailable(pools: Pools, amount: (duffs: number) => string): string | null {
  if (pools.rescanHold) return RESCAN_HOLD_TEXT.text;
  if (pools.core !== 0 || !pools.coreCoinRows) return null;
  // One that dust protection keeps out is ignored: it is no locked Dash.
  const coins = pools.coreCoinRows.filter((c) => !c.dustLocked);
  // What arrives can move soon.
  if (arrivingDuffs(coins) > 0) return t("transfer.confirmingCore");
  const held = coins.filter((c) => (c.reserved || c.userLocked || c.masternodeHeld) && c.excluded === null && !c.coinjoinAccount && !c.coinjoinDenominated);
  if (held.length > 0) {
    const heldDuffs = held.reduce((n, c) => n + c.amount, 0);
    // Only what the person locked, and nothing else holds, can be unlocked.
    const unlocks = held.some((c) => c.userLocked && !c.reserved && !c.masternodeHeld);
    return maxHeldText({ heldDuffs, heldReason: unlocks ? "userLocked" : undefined }, amount);
  }
  if (pools.mixed?.duffs || pools.mixed?.movable || pools.mixed?.mixing || coins.some((c) => c.coinjoinDenominated)) return t("transfer.mixedCore");
  if (coins.some((c) => c.pendingUnproven || c.excluded !== null)) return t("transfer.heldCore");
  if (coins.some((c) => c.confirmations === 0 && !c.instantLocked)) return t("transfer.confirmingCore");
  return t(coins.length ? "transfer.noCoreAvailable" : "transfer.noCoreBalance");
}

/** Set where this version keeps the Platform addresses' funds paths off (mainnet). `held`: payments or
 * moves made earlier still hold them, so Move stays offered as their exit and `text` says so above it;
 * otherwise `text` is the line in place of Move. `credits`: what the addresses hold. */
export interface MainnetOff {
  held: boolean;
  text: string;
  credits: string;
  mainnet?: boolean;
}

/** The mainnet state from the addresses' credits and how many records hold them (`heldExitOps`). */
export function mainnetOff(credits: string, held: number, fmt: (duffs: number) => string, mainnet = true): MainnetOff {
  if (held > 0) return { held: true, text: MAINNET_OFF_COPY.heldExit(held), credits, ...(mainnet ? {} : { mainnet: false }) };
  const duffs = creditsToDuffs(credits);
  if (!mainnet) {
    return {
      held: false,
      text: duffs > 0 ? t("transfer.platform.settingsHeld", { amount: fmt(duffs) }) : t("settings.experimental.disabledInSettings"),
      credits,
      mainnet: false,
    };
  }
  return { held: false, text: duffs > 0 ? MAINNET_OFF_COPY.held(fmt(duffs)) : MAINNET_OFF_COPY.moveAndSend, credits };
}

/** Beside a held exit, what the addresses outside the hold keep: `exit`, the credits the exit's quote
 * takes (the hold's inputs). `null` when that is nothing. */
export function heldExitRest(off: MainnetOff, exit: string, fmt: (duffs: number) => string): string | null {
  const rest = creditsToDuffs(String(BigInt(off.credits) - BigInt(exit)));
  if (rest <= 0) return null;
  return off.mainnet === false ? t("transfer.platform.settingsHeldExitRest", { rest: fmt(rest) }) : MAINNET_OFF_COPY.heldExitRest(fmt(rest));
}

/** Whether `pool` is offered as a source: it holds something, or something the sheet explains
 * (Platform dust or a held move, Dash coins not movable yet, a rescan hold). An empty pool is not. */
export function offeredAsSource(pool: Pool, pools: Pools): boolean {
  switch (pool) {
    case "core":
      return (pools.coreBalance ?? pools.core) !== 0 || !!pools.rescanHold;
    case "mixed":
      return !!pools.mixed && (pools.mixed.duffs > 0 || pools.mixed.movable > 0);
    case "shielded":
      return pools.shielded?.updating === true || pools.shielded?.duffs !== 0;
    case "platform": {
      const p = pools.platform;
      return !p || p.duffs !== 0 || p.dust || p.block !== null || !!p.mainnet?.held;
    }
    case "mixing":
      return false;
  }
}

/** List the available pools, excluding the source from To. Mixing is a destination of the Dash wallet only. */
export function listedPools(pools: Pools, end: "from" | "to" = "from", from: Pool = "core", compact = false, toMixing = true): Pool[] {
  // A phone lists Mixed while it has something to move (or is the choice): never as "Mixed 0.00", nor as coins held
  // after mixing that it cannot move (those are in CoinJoin, said with their action under From). A window, always.
  const mixed = !!pools.mixed && (!compact || pools.mixed.movable > 0 || from === "mixed");
  const available: Pool[] = ["core", ...(end === "from" && mixed ? (["mixed"] as const) : []), ...(end === "to" && from === "core" && toMixing ? (["mixing"] as const) : []), ...(pools.shielded ? (["shielded"] as const) : []), ...(pools.platform ? (["platform"] as const) : [])];
  return end === "to" ? available.filter((pool) => pool !== from) : available;
}

/** The route the shortcut opens: Shielded → Dash wallet when funds exist only in Shielded, else
 * Dash wallet → Shielded, or → Platform when Shielded is not active or this build cannot spend
 * from it (then to Shielded, held, only when Platform is not there). `null`: neither is there, and
 * `noRouteText` says why; `undefined`: not known until the pools are read. */
export function defaultRoute(pools: Pools): RouteId | null | undefined {
  if (pools.shielded?.active && !pools.shielded.spendsOff) {
    if (!pools.shielded.syncing && (pools.shielded.duffs ?? 0) > 0) {
      if (pools.core === null) {
        // The coin list is unread. Home's Dash figure says as well that there is some, and nothing says that there is none.
        const holds = (pools.coreBalance ?? 0) > 0 || (pools.mixed?.duffs ?? 0) > 0 || (pools.mixed?.movable ?? 0) > 0;
        return holds || pools.coreFailed ? "coreToShielded" : undefined;
      }
      const coreEmpty = pools.core === 0 && (pools.coreBalance === undefined || pools.coreBalance === 0);
      const mixedEmpty = !pools.mixed || (pools.mixed.duffs === 0 && pools.mixed.movable === 0);
      if (coreEmpty && mixedEmpty) {
        if (pools.platform === undefined) return undefined;
        if (pools.platform === null || pools.platform.duffs === 0) return "shieldedToCore";
      }
    }
    return "coreToShielded";
  }
  if (pools.shielded === undefined) return undefined;
  if (pools.platform) return "coreToPlatform";
  if (pools.platform === undefined) return undefined;
  return pools.shielded?.active ? "coreToShielded" : null;
}

export function noRouteText(pools: Pools): string {
  return pools.shielded ? TRANSFER_COPY.none.inactive : TRANSFER_COPY.none.absent;
}

/** The other end after a pick made both ends `pool`: the Dash wallet, or from it the default pool. */
export function defaultEnd(pool: Pool, pools: Pools): Pool {
  if (pool !== "core") return "core";
  return (pools.shielded?.active && !pools.shielded.spendsOff) || !pools.platform ? "shielded" : "platform";
}

/** Whether the ends can swap: the reverse is a route with a command. */
export const canSwap = (from: Pool, to: Pool, mainnet = false): boolean => {
  const r = routeOf(to, from, mainnet);
  return r !== null && r !== "unsupported";
};

/** The routes the Shielded flow runs. */
export type ShieldedRouteId = "coreToShielded" | "shieldedToCore" | "shieldedToPlatform";

const SHIELDED_KIND: Record<ShieldedRouteId, ShieldedKind> = { coreToShielded: "add", shieldedToCore: "out", shieldedToPlatform: "toPlatform" };

export const isShieldedRoute = (route: RouteId): route is ShieldedRouteId => route in SHIELDED_KIND;

/** The route a Shielded flow kind belongs to (a lock's Finish belongs to the add); `"send"` for a
 * payment to another Shielded address. */
export const shieldedRoute = (kind: ShieldedKind): ShieldedRouteId | "send" => (kind === "send" ? "send" : kind === "out" ? "shieldedToCore" : kind === "toPlatform" ? "shieldedToPlatform" : "coreToShielded");

export interface Flows {
  shielded: ShieldedFlow;
  fund: PlatformFundFlow;
  move: PlatformMoveFlow;
  /** Platform → Shielded, one Shield transition from the Platform addresses. */
  platformShield: PlatformShieldFlow;
  /** Dash wallet → Mixing: the mix-an-amount form, cleared when the sheet closes or leaves it. */
  mix: MixAmountFlow;
  mixed?: MoveMixedFlow;
  returnToCore?: ReturnToCoreFlow;
}

/** The route's flow is running or holds a result not seen yet: the sheet opens at its step. */
export function routeActive(route: RouteId, flows: Omit<Flows, "mix">): boolean {
  switch (route) {
    case "coreToShielded":
    case "shieldedToCore":
    case "shieldedToPlatform": {
      const f = flows.shielded;
      return (f.running || f.unseen) && shieldedRoute(f.kind) === route;
    }
    case "coreToPlatform":
      return flows.fund.running || flows.fund.unseen;
    case "coreToMixing":
      return false;
    case "platformToCore":
      return flows.move.running || flows.move.unseen;
    case "platformToShielded":
      return flows.platformShield.running || flows.platformShield.unseen;
  }
}

/** Why `route` can't start now (the reason the Home card's button gave), or `null`. A route that is
 * running or has an unseen result is never held back: the sheet shows its step. */
export function routeWhy(route: RouteId, pools: Pools, flows: Omit<Flows, "mix">): string | null {
  if (routeActive(route, flows)) return null;
  switch (route) {
    case "coreToShielded":
    case "shieldedToCore":
    case "shieldedToPlatform": {
      const s = pools.shielded;
      if (s === undefined) return TRANSFER_COPY.loading;
      if (!s?.active) return SHIELDED_COPY.card.inactive;
      if (s.spendsOff) return route === "coreToShielded" ? SHIELDED_SPENDS_COPY.shieldIn : SHIELDED_SPENDS_COPY.unavailable;
      if (s.syncing) return SHIELDED_SYNC_COPY.wait(s.wait ?? "syncing");
      if (route === "coreToShielded" && pools.coreSyncing) return SHIELDED_SYNC_COPY.syncing;
      const f = flows.shielded;
      // The flow is shared: another of its moves is running, or its result waits to be seen.
      if (f.running) return SHIELDED_COPY.card.why.busy;
      if (f.unseen) return SHIELDED_COPY.unseen;
      if (route !== "coreToShielded" && !s.duffs) return SHIELDED_COPY.card.why.empty;
      return null;
    }
    case "coreToMixing":
      // The form reads the CoinJoin status itself and says plainly what the mixer cannot take.
      return null;
    case "coreToPlatform":
      return pools.platform ? null : pools.platform === undefined ? TRANSFER_COPY.loading : TRANSFER_COPY.platformInactive;
    case "platformToCore": {
      const p = pools.platform;
      if (p === undefined) return TRANSFER_COPY.loading;
      if (!p) return TRANSFER_COPY.platformInactive;
      if (flows.move.pending || p.block === "pending") return p.waitingText;
      if (p.block === "checking") return MOVE_COPY.check.loading;
      if (p.block === "failed") return MOVE_COPY.check.failed;
      if (!p.duffs) return p.dust ? p.dustText : TRANSFER_COPY.platformEmpty;
      return null;
    }
    case "platformToShielded": {
      const p = pools.platform;
      if (p === undefined) return TRANSFER_COPY.loading;
      if (!p) return TRANSFER_COPY.platformInactive;
      if (flows.move.pending || flows.platformShield.pending || p.block === "pending") return p.waitingText;
      if (p.block === "checking") return MOVE_COPY.check.loading;
      if (p.block === "failed") return MOVE_COPY.check.failed;
      if (!p.duffs) return p.dust ? p.dustText : TRANSFER_COPY.platformEmpty;
      const s = pools.shielded;
      if (s === undefined) return TRANSFER_COPY.loading;
      if (!s?.active) return SHIELDED_COPY.card.inactive;
      if (s.spendsOff) return SHIELDED_SPENDS_COPY.shieldIn;
      if (s.syncing) return SHIELDED_SYNC_COPY.wait(s.wait ?? "syncing");
      return null;
    }
  }
}

/** Whether what holds `route` back ends by itself, with a read or the sync: the amount can be typed meanwhile, and only
 * Continue waits. */
export function routeWaits(route: RouteId, pools: Pools): boolean {
  const s = pools.shielded;
  const shielded = s === undefined || (!!s?.active && !s.spendsOff && s.syncing && (s.wait ?? "syncing") === "syncing");
  const platform = pools.platform === undefined || pools.platform?.block === "checking";
  switch (route) {
    case "coreToShielded":
      return shielded || (!!s?.active && !s.spendsOff && !s.syncing && pools.coreSyncing === true);
    case "shieldedToCore":
    case "shieldedToPlatform":
      return shielded;
    case "coreToPlatform":
    case "platformToCore":
      return platform;
    case "platformToShielded":
      return platform || (!!pools.platform && shielded);
    case "coreToMixing":
      return false;
  }
}

/** A quote's answer or refusal. */
export type Settled<Q> = { ok: true; quote: Q } | { ok: false; error: unknown };

const settle = <Q>(p: Promise<Q>): Promise<Settled<Q>> =>
  p.then(
    (quote) => ({ ok: true as const, quote }),
    (error: unknown) => ({ ok: false as const, error }),
  );

/** `whole`: the refusal of a quote of the whole source (a Core Max). */
export type LineState<Q> = { kind: "idle" } | { kind: "quoting" } | { kind: "quoted"; amount: number; quote: Q } | { kind: "refused"; amount: number; error: unknown; whole?: boolean; max?: boolean };

export interface Timers {
  set(f: () => void, ms: number): unknown;
  clear(t: unknown): void;
}

const WINDOW_TIMERS: Timers = { set: (f, ms) => setTimeout(f, ms), clear: (t) => clearTimeout(t as ReturnType<typeof setTimeout>) };

/** How long the amount stays the same before the fee line reads its quote. */
export const QUOTE_DEBOUNCE_MS = 400;

/** Routes whose quote is read only on Continue (and Max), never while typing: `platform_fund_quote`
 * may derive a receive address under the wallet-manager write lock (platform_fund.rs:319). */
export const QUOTE_ON_CONTINUE: ReadonlySet<RouteId> = new Set<RouteId>(["coreToPlatform"]);

/** The fee line of one route: the route's own quote of the amount typed, read once the amount has
 * stayed the same for `QUOTE_DEBOUNCE_MS`, one quote at a time. A newer amount wins: an older answer is
 * dropped, and the newest amount is read once the call out has answered. */
export class QuoteLine<Q> extends Model {
  state: LineState<Q> = { kind: "idle" };
  /** Max is working. */
  maxing = false;
  private target: number | null = null;
  private due = false;
  private inflight: Promise<unknown> | null = null;
  private timer: unknown = null;
  /** What the quote also depends on (the source balance): a change re-reads the same amount. */
  private basis: unknown = undefined;
  /** Max's answer is dropped once the amount changes under it. */
  private maxGen = 0;

  constructor(
    private readonly fetch: (duffs: number) => Promise<Q>,
    private readonly timers: Timers = WINDOW_TIMERS,
    private readonly delayMs = QUOTE_DEBOUNCE_MS,
  ) {
    super();
  }

  /** The amount to quote, in duffs; `null`: nothing to quote (no amount, or the route can't run).
   * `basis` is what else the quote depends on: when it changes, the same amount is read again, so a
   * refusal never outlives the balance it was given for. */
  set(amount: number | null, basis?: unknown) {
    // Nothing to quote still clears what Max left (its refusal names no amount typed).
    if (amount === this.target && basis === this.basis && !this.maxing && (amount !== null || this.state.kind === "idle")) return;
    this.basis = basis;
    this.maxGen++;
    this.maxing = false;
    this.target = amount;
    this.due = false;
    this.timers.clear(this.timer);
    this.timer = null;
    if (amount === null) this.state = { kind: "idle" };
    else {
      this.state = { kind: "quoting" };
      this.schedule(this.delayMs);
    }
    this.changed();
  }

  /** Quotes the same amount again: its refusal was of a balance that was not read yet. */
  again() {
    if (this.maxing || this.target === null || this.state.kind !== "refused") return;
    this.timers.clear(this.timer);
    this.state = { kind: "quoting" };
    this.schedule(0);
    this.changed();
  }

  clearWholeRefusal() {
    if (this.state.kind !== "refused" || !this.state.whole) return;
    this.state = { kind: "idle" };
    this.changed();
  }

  quotedAt(amount: number | null, basis: unknown): boolean {
    return this.state.kind === "quoted" && this.state.amount === amount && this.basis === basis;
  }

  private schedule(delay: number) {
    this.timer = this.timers.set(() => {
      this.timer = null;
      this.due = true;
      this.pump();
    }, delay);
  }

  private pump() {
    if (this.inflight || !this.due || this.target === null) return;
    const amount = this.target;
    const gen = this.maxGen;
    this.due = false;
    this.inflight = this.run(amount).then((r) => {
      this.inflight = null;
      if (gen === this.maxGen) {
        this.state = r.ok ? { kind: "quoted", amount, quote: r.quote } : { kind: "refused", amount, error: r.error };
        if (!r.ok && isAppError(r.error) && r.error.code === "platform.will_be_sent") this.schedule(15_000);
        this.changed();
      }
      this.pump();
    });
  }

  private run(duffs: number): Promise<Settled<Q>> {
    return settle(this.fetch(duffs));
  }

  /** Max (one quote of `probe`, then one of what `derive` makes of its answer, and while a refusal
   * derives a smaller amount, one of that, up to `quotes` in all): the amount the last quote took, or
   * `null` when a quote refused (the line shows that refusal) or the amount changed meanwhile. `derive`
   * returns `probe` itself when the first quote already took it. */
  async max(probe: number, derive: (answer: Settled<Q>, amount: number) => number | null, quotes = 2): Promise<number | null> {
    return this.maxing ? null : this.maxRun(probe, async (live) => {
      const first = await this.exclusive(() => this.run(probe));
      if (!live()) return null;
      const derived = derive(first, probe);
      if (derived === null) {
        this.state = first.ok ? { kind: "quoted", amount: probe, quote: first.quote } : { kind: "refused", amount: probe, error: first.error, max: true };
        return null;
      }
      // A probe that took the whole balance is already a quote of that amount (Confirm quotes again).
      let amount = derived;
      let last = amount === probe && first.ok ? first : await this.exclusive(() => this.run(amount));
      for (let n = 2; !last.ok; n++) {
        if (!live()) return null;
        const next = n < quotes ? derive(last, amount) : null;
        if (next === null || next >= amount) {
          this.state = { kind: "refused", amount, error: last.error, max: true };
          return null;
        }
        amount = next;
        last = await this.exclusive(() => this.run(amount));
      }
      if (!live()) return null;
      this.target = amount;
      this.state = { kind: "quoted", amount, quote: last.quote };
      return amount;
    });
  }

  /** Max as one quote of the whole source (`whole`, the engine's Core Max, the fee out of it): the
   * amount it moves (`amountOf`), or `null` when it refused (the line shows that refusal) or the amount
   * changed meanwhile. */
  async maxWhole(probe: number, whole: () => Promise<Q>, amountOf: (quote: Q) => number): Promise<number | null> {
    return this.maxing ? null : this.maxRun(probe, async (live) => {
      const got = await this.exclusive(() => settle(whole()));
      if (!live()) return null;
      if (!got.ok) {
        this.state = { kind: "refused", amount: probe, error: got.error, whole: true };
        return null;
      }
      const amount = amountOf(got.quote);
      this.target = amount;
      this.state = { kind: "quoted", amount, quote: got.quote };
      return amount;
    });
  }

  /** Runs one Max: the quotes after any out, its answer dropped once the amount changes under it. */
  private async maxRun(probe: number, body: (live: () => boolean) => Promise<number | null>): Promise<number | null> {
    this.basis = probe;
    const gen = ++this.maxGen;
    this.timers.clear(this.timer);
    this.timer = null;
    this.due = false;
    this.target = null;
    this.maxing = true;
    this.changed();
    const live = () => gen === this.maxGen;
    try {
      while (this.inflight) await this.inflight;
      if (!live()) return null;
      return await body(live);
    } finally {
      if (live()) {
        this.maxing = false;
        this.changed();
      }
    }
  }

  /** One quote while nothing else is out. */
  private async exclusive(quote: () => Promise<Settled<Q>>): Promise<Settled<Q>> {
    const p = quote();
    this.inflight = p;
    try {
      return await p;
    } finally {
      if (this.inflight === p) this.inflight = null;
      // An amount typed while Max was out is read now.
      this.pump();
    }
  }

  dispose() {
    this.timers.clear(this.timer);
    this.timer = null;
    this.maxGen++;
    this.target = null;
  }
}

/** Max of a spend from Shielded: the amount less the quoted fee, from `insufficient_funds`'s
 * figures, or the most one move carries when the notes are more than one transition takes
 * (`too_many_notes`); in whole duffs. The engine's refusal names the fee of the notes it had selected when it
 * stopped (at first the two-action minimum), so a refusal of the amount this derives can name a
 * larger fee: derive again from it (`SHIELDED_MAX_QUOTES`). */
export function shieldedSpendMax(first: Settled<ShieldedSpendQuote>, probe: number): number | null {
  const probeCredits = BigInt(probe) * CREDITS_PER_DUFF;
  let most: bigint;
  if (first.ok) most = probeCredits - BigInt(first.quote.feeCredits);
  else {
    const e = first.error;
    if (!isAppError(e)) return null;
    if (e.code === SHIELDED_CODES.tooManyNotes && e.data?.kind === "spendNotes") most = BigInt(e.data.most);
    else if (e.code === SHIELDED_CODES.insufficientFunds && e.data?.kind === "credits") most = BigInt(e.data.available) - (BigInt(e.data.needed) - probeCredits);
    else return null;
  }
  const duffs = most / CREDITS_PER_DUFF;
  return duffs > 0n ? Number(duffs) : null;
}

/** Quotes a Shielded Max may take: the fee a refusal names only grows, up to that of every note. */
export const SHIELDED_MAX_QUOTES = 4;

export const MAX_DERIVE = {
  shieldedToCore: shieldedSpendMax,
  shieldedToPlatform: shieldedSpendMax,
} as const;

/** What a move from Shielded to `to` can take, in duffs, when it can't take every note: the line under
 * the amount ("Up to 14.80 DASH per move"). `null` when it takes all of it. */
export function shieldedLimit(pools: Pick<Pools, "shieldedMost">, to: Pool): number | null {
  return (to === "core" || to === "platform" ? pools.shieldedMost?.[to] : null) ?? null;
}

/** What the limit's line says once the amount holds what one move takes: what later moves would take (`null`:
 * the line keeps saying the limit). */
export function shieldedRest(pools: Pick<Pools, "shieldedMost" | "shieldedRest">, to: Pool, maxOn: boolean): number | null {
  if (!maxOn || shieldedLimit(pools, to) === null) return null;
  return (to === "core" || to === "platform" ? pools.shieldedRest?.[to] : null) ?? null;
}

/** The routes whose form holds the line for Shielded's limit: those from Shielded and their swaps, so a
 * swap moves nothing. */
export const HOLDS_LIMIT: ReadonlySet<RouteId> = new Set<RouteId>(["shieldedToCore", "shieldedToPlatform", "coreToShielded", "platformToShielded"]);

/** The routes funded from the Dash wallet: their Max is the engine's Core Max (`{kind: "all"}`), one
 * lock of every coin there but the locked and held ones, with the fee out of it, so no change stays behind. */
export type CoreRouteId = "coreToShielded" | "coreToPlatform";

export const isCoreRoute = (route: RouteId): route is CoreRouteId => route === "coreToShielded" || route === "coreToPlatform";

/** What a Core Max leaves in the Dash wallet, with its amount: the coins still arriving, and the
 * locked and held ones. A Max that includes mixed coins names that leg too: it moves in its own step, first. */
export function coreMaxNotes(max: CoreMax | null | undefined, fmt: (d: number) => string): string[] {
  const notes: string[] = [];
  if (max && max.arrivingDuffs > 0) notes.push(t("transfer.maxArriving", { arriving: fmt(max.arrivingDuffs) }));
  if (max && max.heldDuffs > 0) notes.push(maxHeldText(max, fmt));
  if (max && max.mixedDuffs > 0) notes.push(t("transfer.maxMixed", { amount: fmt(max.mixedDuffs) }));
  return notes;
}

/** The pools as a core route reads them with mixed coins included: From, Max and the amount's bound
 * all take the Dash wallet's coins and the whole movable CoinJoin account together, and what is in
 * CoinJoin is no longer said apart. Off, or with nothing movable, the pools as they are. */
export function withMixedPools(pools: Pools, on: boolean): Pools {
  const movable = pools.mixed?.movable ?? 0;
  if (!on || movable === 0 || pools.core === null) return pools;
  return {
    ...pools,
    core: pools.core + movable,
    coreCoins: pools.coreCoins == null ? pools.coreCoins : pools.coreCoins + movable,
    coreGapCoinJoin: null,
  };
}

/** The routes whose form is an amount with Max and a fee line. */
export type AmountRouteId = Exclude<RouteId, "platformToCore" | "coreToMixing">;

/** What the fee line says for a quote of the amount (`null`: nothing yet; a refusal says its own): every
 * fee, and what arrives, so what leaves less the fees is what arrives (`reviewFigures`). `phone` says
 * the fee as a phone does (`phoneFee`, which says how close it is) and what arrives with `fmt`; a
 * window says both with `fmt`. */
export function feeText(route: AmountRouteId, state: LineState<unknown>, fmt: (d: number) => string, phone?: (d: number) => string, receiveFmt: (d: number) => string = fmt): string | null {
  if (state.kind === "idle" || state.kind === "refused") return null;
  if (state.kind === "quoting") return TRANSFER_COPY.quoting;
  const duffs = (c: bigint) => Number(c / CREDITS_PER_DUFF);
  const f = reviewFigures({ route, quote: state.quote } as ReviewQuote);
  return route === "platformToShielded"
    ? phone ? TRANSFER_COPY.feePhoneAtMost(phone(duffs(f.fees))) : TRANSFER_COPY.feeAtMost(fmt(duffs(f.fees)), receiveFmt(duffs(f.received)))
    : phone ? TRANSFER_COPY.feePhone(phone(duffs(f.fees))) : TRANSFER_COPY.fee(fmt(duffs(f.fees)), receiveFmt(duffs(f.received)));
}

export type TransferApi = ShieldedApi & PlatformFundApi & PlatformMoveApi & PlatformShieldApi & MixAmountApi & MoveMixedApi & ReturnToCoreApi & Pick<Backend, "shieldQuote" | "shieldedMoveQuote" | "platformFundQuote">;

export interface Lines {
  coreToShielded: QuoteLine<ShieldQuote>;
  coreToPlatform: QuoteLine<PlatformFundQuote>;
  shieldedToCore: QuoteLine<ShieldedSpendQuote>;
  shieldedToPlatform: QuoteLine<ShieldedSpendQuote>;
  platformToShielded: QuoteLine<PlatformShieldQuote>;
}

/** The routes whose Max is one quote of the whole source, the fee out of it. */
export type WholeRouteId = CoreRouteId | "platformToShielded";

const isWholeRoute = (route: RouteId): route is WholeRouteId => isCoreRoute(route) || route === "platformToShielded";

/** Where the sheet is. The routes' flows keep their own steps; this keeps the picks. */
export class TransferModel extends Model {
  /** The sheet was opened by the user (the shortcut, a card, a Show line). */
  open = false;
  from: Pool = "core";
  to: Pool = "shielded";
  picking: "from" | "to" | null = null;
  /** The end of the last pick, counted (`n`): the sheet returns focus there after each one. */
  picked: { end: "from" | "to"; n: number } | null = null;
  /** Platform → Dash wallet has no form of its own: Continue shows its confirmation. */
  reviewed = false;
  /** Opened by the shortcut before the pools were read: the default route is picked once they are. */
  awaitingDefault = false;
  /** The wallet is on mainnet: the routes in `OFF_ON_MAINNET` are not offered. */
  mainnet = false;
  /** Mixed (CoinJoin) coins count in a transfer from the Dash wallet: off unless the user turns it
   * on, as Send keeps them apart until they are picked, and off again each time the sheet opens. */
  includeMixed = false;
  /** The route whose flow the sheet opened. */
  private begun: RouteId | null = null;
  private mixingView: object | null = null;
  /** The text Max last filled on each route, while Max holds there. */
  readonly maxText: Partial<Record<AmountRouteId, string>> = {};
  /** The text Max last filled on each route until the user edits the amount. Discreet mode keeps this
   * balance-derived figure masked even if a later balance read turns Max off. */
  readonly maskText: Partial<Record<AmountRouteId, string>> = {};
  readonly lines: Lines;

  constructor(
    readonly flows: Flows,
    api: Pick<Backend, "shieldQuote" | "shieldedMoveQuote" | "platformFundQuote" | "platformShieldQuote">,
    walletId: string,
    timers: Timers = WINDOW_TIMERS,
  ) {
    super();
    this.lines = {
      coreToShielded: new QuoteLine((d) => api.shieldQuote(walletId, this.amountOf("coreToShielded", d)), timers),
      coreToPlatform: new QuoteLine((d) => api.platformFundQuote(walletId, this.amountOf("coreToPlatform", d)), timers),
      shieldedToCore: new QuoteLine((d) => api.shieldedMoveQuote(walletId, "core", String(BigInt(d) * CREDITS_PER_DUFF)), timers),
      shieldedToPlatform: new QuoteLine((d) => api.shieldedMoveQuote(walletId, "platform", String(BigInt(d) * CREDITS_PER_DUFF)), timers),
      platformToShielded: new QuoteLine((d) => api.platformShieldQuote(walletId, this.platformAmount(d)), timers),
    };
    this.wholeQuote = {
      coreToShielded: () => api.shieldQuote(walletId, this.wholeAmount()),
      coreToPlatform: () => api.platformFundQuote(walletId, this.wholeAmount()),
      platformToShielded: () => api.platformShieldQuote(walletId, { kind: "all" }),
    };
    for (const f of [flows.shielded, flows.fund, flows.move, flows.platformShield]) f.subscribe(() => this.onFlow());
  }

  private readonly wholeQuote: Record<WholeRouteId, () => Promise<ShieldQuote | PlatformFundQuote | PlatformShieldQuote>>;
  /** What each Max filled, in duffs, the source balance it read and what else bounds that figure (`bound`: from the
   * Dash wallet the coins it takes, from Shielded the most one move takes; `null` while it is not read).
   * `mixedDuffs`: the CoinJoin coins in it. */
  private readonly maxAt: Partial<Record<AmountRouteId, { duffs: number; basis: number; bound: string | null; mixedDuffs: number }>> = {};

  /** The field of `route` still holds the amount its Max filled: Continue sends a whole-source Max. */
  isMax(route: WholeRouteId): boolean {
    const filled = this.maxText[route];
    return filled !== undefined && filled === this.flowOf(route).text;
  }

  /** The CoinJoin coins in the Max that `route` holds, as its quote said: they move first, in a step of their own.
   * None where the account holds only coins too small for the move. */
  mixedInMax(route: CoreRouteId): number {
    return this.isMax(route) ? (this.maxAt[route]?.mixedDuffs ?? 0) : 0;
  }

  /** Max holds on `route`: the field holds `text`, what Max filled, for the same source balance (`basis`) and `bound`.
   * While it holds Continue sends the whole source (`isMax`); once what Max would fill changes, `typed` forgets it.
   * A bound not read (`null`), at Max or now, is no change: only one read value giving way to another is. */
  holdsMax(route: AmountRouteId, text: string, basis: number | null, bound: string | null = null): boolean {
    const at = this.maxAt[route];
    return at !== undefined && this.maxText[route] === text && at.basis === basis && (at.bound === null || bound === null || at.bound === bound);
  }

  /** A Core Max's amount: every funding coin, and the CoinJoin account's too while mixed coins are included. */
  private wholeAmount(): FundAmount {
    return this.includeMixed ? { kind: "allWithMixed" } : { kind: "all" };
  }

  /** The amount typed on `route`: what Max filled stays a Core Max until it is edited. */
  private amountOf(route: CoreRouteId, duffs: number): FundAmount {
    return this.isMax(route) ? this.wholeAmount() : { kind: "duffs", duffs };
  }

  /** Include mixed coins in transfers from the Dash wallet, or keep them apart: what Max filled was
   * read without them (or with them), so it is an amount of its own now. */
  setIncludeMixed(on: boolean) {
    if (on === this.includeMixed) return;
    this.includeMixed = on;
    // A Max still being read was read under the other setting: its answer must not fill the field.
    for (const route of ["coreToShielded", "coreToPlatform"] as const) if (this.lines[route].maxing) this.lines[route].set(null);
    this.forgetMax("coreToShielded");
    this.forgetMax("coreToPlatform");
    this.changed();
  }

  /** Platform → Shielded's amount of `duffs`: Max's figure stays Max (`all`) until it is edited. */
  platformAmount(duffs: number): WithdrawAmount {
    return this.isMax("platformToShielded") ? { kind: "all" } : { kind: "credits", credits: String(BigInt(duffs) * CREDITS_PER_DUFF) };
  }

  /** The user edited the amount on `route`: it is no longer Max's. */
  edited(route: AmountRouteId) {
    this.forgetMax(route);
    delete this.maskText[route];
  }

  /** What Max would fill on `route` changed: keep the selected balance masked until the user edits it. */
  private forgetMax(route: AmountRouteId) {
    delete this.maxText[route];
    delete this.maxAt[route];
  }

  /** The route whose flow the sheet opened (its form edits that flow's amount). */
  get begunRoute(): RouteId | null {
    return this.begun;
  }

  /** The route the ends make: a route, `"unsupported"` (no command, or off on this network) or `null`.
   * An add to Platform that runs or holds a result not seen yet stays reachable where adding is off. */
  get route(): RouteId | "unsupported" | null {
    const route = routeOf(this.from, this.to, this.mainnet);
    const fund = this.flows.fund;
    return route === "unsupported" && this.from === "core" && this.to === "platform" && (fund.running || fund.unseen) ? "coreToPlatform" : route;
  }

  /** The wallet's network: on mainnet a route that is off there is unsupported, and its flow closes. */
  setMainnet(mainnet: boolean) {
    if (mainnet === this.mainnet) return;
    this.mainnet = mainnet;
    if (this.open) this.select(this.from, this.to);
    else this.changed();
  }

  /** Whether the sheet shows: opened here, or a route's flow opened itself (a Finish on a card). */
  get shown(): boolean {
    return this.open || this.flowRoute() !== null;
  }

  /** The route of the flow that is open now, if a transfer route's. */
  flowRoute(): RouteId | null {
    const { shielded, fund, move, platformShield } = this.flows;
    const s = shieldedRoute(shielded.kind);
    if (shielded.open && s !== "send") return s;
    if (fund.open) return "coreToPlatform";
    if (move.open) return "platformToCore";
    if (platformShield.open) return "platformToShielded";
    return null;
  }

  /** The flow of `route`, open at its step; `null` while the sheet shows the form. */
  stepFlow(): RouteId | null {
    const r = this.flowRoute();
    if (r === null) return null;
    switch (r) {
      case "coreToShielded":
      case "shieldedToCore":
      case "shieldedToPlatform":
        return this.flows.shielded.step === "form" && this.flows.shielded.kind !== "resume" ? null : r;
      case "coreToPlatform":
        return this.flows.fund.step === "form" ? null : r;
      case "platformToCore":
        return this.flows.move.step === "confirm" && !this.reviewed ? null : r;
      case "platformToShielded":
        return this.flows.platformShield.step === "form" ? null : r;
      case "coreToMixing":
        return null;
    }
  }

  private runningRoute(): RouteId | null {
    const { shielded, fund, move, platformShield } = this.flows;
    const shieldedMove = shieldedRoute(shielded.kind);
    if (shielded.running && shieldedMove !== "send") return shieldedMove;
    if (fund.running) return "coreToPlatform";
    if (move.running) return "platformToCore";
    if (platformShield.running) return "platformToShielded";
    if (this.flows.mix.busy) return "coreToMixing";
    return null;
  }

  /** Opens the sheet at `route` (`null`: where it was, or nowhere when nothing can be moved;
   * `undefined`: the default route is not known yet, `settleDefault` picks it). */
  start(route: RouteId | null | undefined) {
    this.flows.shielded.stopLooking();
    if (this.flows.mixed?.running) {
      this.flows.mixed.begin();
      return;
    }
    if (this.flows.returnToCore?.running) {
      this.flows.returnToCore.begin();
      return;
    }
    route = this.runningRoute() ?? (this.flows.mix.problem !== null ? "coreToMixing" : route);
    this.open = true;
    this.picking = null;
    this.includeMixed = false;
    this.awaitingDefault = route === undefined;
    if (route) this.select(ROUTES[route].from, ROUTES[route].to);
    else this.changed();
  }

  /** Opens the sheet on a pair of pools, for a move that has no route of its own (Mixed to Shielded). */
  startAt(from: Pool, to: Pool) {
    this.flows.shielded.stopLooking();
    this.open = true;
    this.picking = null;
    this.awaitingDefault = false;
    this.select(from, to);
  }

  /** The pools were read: a sheet waiting for its default route opens on it. */
  settleDefault(route: RouteId | null | undefined) {
    if (!this.awaitingDefault || route === undefined) return;
    this.start(route);
  }

  togglePicker(end: "from" | "to") {
    this.setPicking(this.picking === end ? null : end);
  }

  setPicking(end: "from" | "to" | null) {
    if (this.picking === end) return;
    this.picking = end;
    this.changed();
  }

  /** A pick: if it makes both ends the same pool, the other end moves to its default. */
  pick(end: "from" | "to", pool: Pool, pools: Pools) {
    this.picking = null;
    this.picked = { end, n: (this.picked?.n ?? 0) + 1 };
    if (end === "from") this.select(pool, this.to === pool || (this.to === "mixing" && pool !== "core") ? defaultEnd(pool, pools) : this.to);
    else this.select(this.from === pool ? defaultEnd(pool, pools) : this.from, pool);
  }

  swap() {
    if (canSwap(this.from, this.to, this.mainnet)) this.select(this.to, this.from);
  }

  /** Platform → Dash wallet: Continue shows the move's own confirmation. */
  review() {
    this.flows.move.notice = null;
    this.reviewed = true;
    this.changed();
  }

  closeAfterMixing() {
    const view = this.mixingView;
    return () => {
      if (view !== null && this.mixingView === view) this.close();
    };
  }

  /** Hides the sheet; a running call goes on, and its result waits on its card. */
  close() {
    this.open = false;
    this.picking = null;
    this.includeMixed = false;
    this.awaitingDefault = false;
    this.reviewed = false;
    const r = this.begun ?? this.flowRoute();
    if (r === "coreToMixing") {
      this.mixingView = null;
      if (!this.flows.mix.busy) this.flows.mix.reset();
    } else if (r) {
      this.flowOf(r).close();
    }
    this.begun = null;
    this.changed();
  }

  /** Leaves a remembered Mixing destination after CoinJoin is disabled. An open sheet keeps a usable
   * form, while a closed sheet only forgets the destination and never opens itself. */
  leaveMixing(pools: Pools) {
    if (this.to !== "mixing" || this.flows.mix.busy) return;
    const fallback = defaultRoute(pools);
    if (fallback === undefined && this.open) {
      if (!this.awaitingDefault) {
        this.awaitingDefault = true;
        this.changed();
      }
      return;
    }
    if (this.open && fallback !== null && fallback !== undefined) {
      this.select(ROUTES[fallback].from, ROUTES[fallback].to);
      return;
    }
    if (this.open) this.close();
    const route = fallback ?? "coreToShielded";
    this.from = ROUTES[route].from;
    this.to = ROUTES[route].to;
    this.picking = null;
    this.includeMixed = false;
    this.awaitingDefault = false;
    this.reviewed = false;
    this.begun = null;
    this.mixingView = null;
    this.flows.mix.reset();
    this.changed();
  }

  /** Hides the sheet from an error fallback without cancelling, resetting, or duplicating any route flow. */
  hideAfterError() {
    this.open = false;
    this.picking = null;
    this.awaitingDefault = false;
    this.reviewed = false;
    this.begun = null;
    this.mixingView = null;
    const { shielded, fund, move, platformShield } = this.flows;
    if (shielded.open && shieldedRoute(shielded.kind) !== "send") shielded.hide();
    if (fund.open) fund.hide();
    if (move.open) move.hide();
    if (platformShield.open) platformShield.hide();
    this.changed();
  }

  private select(from: Pool, to: Pool) {
    this.awaitingDefault = false;
    const before = this.begun;
    this.begun = null;
    this.from = from;
    this.to = to;
    this.reviewed = false;
    const route = this.route;
    if (before && before === route) this.begun = before;
    else {
      if (before === "coreToMixing") {
        this.mixingView = null;
        if (!this.flows.mix.busy) this.flows.mix.reset();
      } else if (before) this.flowOf(before).close();
      if (route && route !== "unsupported") this.beginRoute(route);
    }
    this.changed();
  }

  /** Opens the route's flow at a fresh form or at its running or unseen step. The Shielded flow is
   * shared: while another of its moves runs or waits to be seen, it is left alone (the route says why). */
  private beginRoute(route: RouteId) {
    const s = this.flows.shielded;
    switch (route) {
      case "coreToShielded":
      case "shieldedToCore":
      case "shieldedToPlatform":
        if ((s.running || s.unseen) && shieldedRoute(s.kind) !== route) return;
        this.begun = route;
        s.begin(route === "coreToShielded" ? (s.running || s.unseen ? s.kind : "add") : SHIELDED_KIND[route]);
        return;
      case "coreToMixing":
        // No flow of its own: the form runs the mix-an-amount move itself.
        this.begun = route;
        this.mixingView = {};
        return;
      case "coreToPlatform":
        this.begun = route;
        this.flows.fund.begin();
        return;
      case "platformToCore":
        if (this.flows.move.pending) return;
        this.begun = route;
        this.flows.move.begin();
        return;
      case "platformToShielded":
        if (this.flows.platformShield.pending) return;
        this.begun = route;
        this.flows.platformShield.begin();
        return;
    }
  }

  /** The flow `route` runs (the Shielded routes share one). */
  flowOf(route: ShieldedRouteId): ShieldedFlow;
  flowOf(route: "coreToPlatform"): PlatformFundFlow;
  flowOf(route: "platformToCore"): PlatformMoveFlow;
  flowOf(route: "platformToShielded"): PlatformShieldFlow;
  flowOf(route: AmountRouteId): ShieldedFlow | PlatformFundFlow | PlatformShieldFlow;
  flowOf(route: RouteId): ShieldedFlow | PlatformFundFlow | PlatformMoveFlow | PlatformShieldFlow;
  flowOf(route: RouteId): ShieldedFlow | PlatformFundFlow | PlatformMoveFlow | PlatformShieldFlow {
    if (route === "platformToShielded") return this.flows.platformShield;
    return isShieldedRoute(route) ? this.flows.shielded : route === "coreToPlatform" ? this.flows.fund : this.flows.move;
  }

  /** The fee line of `route`. */
  lineOf(route: AmountRouteId): QuoteLine<unknown> {
    return this.lines[route] as QuoteLine<unknown>;
  }

  /** A route's flow closed itself (its Close): the sheet closes with it. A flow that opened itself
   * (a card's Finish) is shown at its route. */
  private onFlow() {
    const open = this.flowRoute();
    // The Platform balance moves as a whole and has no form of its own: sent back, its review goes.
    if (this.reviewed && this.flows.move.notice === "changed") this.reviewed = false;
    if (this.begun && open !== this.begun && !this.flowIsOpen(this.begun)) {
      this.begun = null;
      if (this.open) {
        this.open = false;
        this.picking = null;
        this.reviewed = false;
      }
    }
    if (open && !this.begun) {
      this.begun = open;
      this.from = ROUTES[open].from;
      this.to = ROUTES[open].to;
      this.picking = null;
    }
    this.changed();
  }

  private flowIsOpen(route: RouteId): boolean {
    if (route === "coreToMixing") return true;
    const f = this.flowOf(route);
    return f.open && (f !== this.flows.shielded || shieldedRoute(this.flows.shielded.kind) === route);
  }

  /** The amount typed on `route` (`null`: none, or the route can't run), with the source pool's
   * balance (`basis`): the fee line quotes it, except on a route quoted only on Continue, where
   * typing only clears what Max left. */
  typed(route: AmountRouteId, amount: number | null, basis?: number | null, bound: string | null = null) {
    const line = this.lineOf(route);
    // Max is the field's figure only for what it read, from any source: another amount, balance or bound makes the
    // figure an amount of its own, and Continue sends that figure, never the whole new balance.
    const at = this.maxAt[route];
    if (at && amount !== null && (amount !== at.duffs || basis !== at.basis)) this.forgetMax(route);
    else this.bounded(route, bound);
    if (QUOTE_ON_CONTINUE.has(route) && line.quotedAt(amount, basis)) return;
    line.set(QUOTE_ON_CONTINUE.has(route) ? null : amount, basis);
  }

  /** What bounds Max's figure on `route` beside its balance is now `bound` (`null`: not read). One read value giving
   * way to another forgets Max; a bound read only after Max is the one its figure already met, so it is taken. It
   * never touches the quote line: a Max still being quoted keeps its answer. */
  bounded(route: AmountRouteId, bound: string | null) {
    const at = this.maxAt[route];
    if (!at || bound === null) return;
    if (at.bound === null) at.bound = bound;
    else if (at.bound !== bound) this.forgetMax(route);
  }

  /** Max on `route`: `probe` is the pool's whole balance in duffs. The field is filled (`fill`, the
   * amount in duffs) only from the last quote that took it; `text` is how the field shows that amount. */
  async max(route: AmountRouteId, probe: number, fill: (duffs: number) => void, text?: (duffs: number) => string, bound: string | null = null): Promise<void> {
    const line = this.lineOf(route);
    let mixedDuffs = 0;
    const got = isWholeRoute(route)
      ? await line.maxWhole(probe, this.wholeQuote[route], (q) => {
          if (route === "platformToShielded") return Number(BigInt((q as PlatformShieldQuote).credits) / CREDITS_PER_DUFF);
          const core = q as ShieldQuote | PlatformFundQuote;
          mixedDuffs = core.max?.mixedDuffs ?? 0;
          return core.duffs;
        })
      : await line.max(probe, MAX_DERIVE[route] as (answer: Settled<unknown>, amount: number) => number | null, SHIELDED_MAX_QUOTES);
    if (got === null) return;
    if (text) {
      this.maxText[route] = this.maskText[route] = text(got);
      this.changed();
    }
    this.maxAt[route] = { duffs: got, basis: probe, bound, mixedDuffs };
    fill(got);
  }
}

const models = new Map<string, TransferModel>();

/** The wallet's transfer sheet, over its routes' flows; kept while the app runs. */
export function transferFor(api: TransferApi, walletId: string): TransferModel {
  let m = models.get(walletId);
  if (!m) {
    m = new TransferModel({
      shielded: shieldedFor(api, walletId),
      fund: fundFor(api, walletId),
      move: moveFor(api, walletId),
      platformShield: platformShieldFor(api, walletId),
      mix: mixAmountFor(api, walletId, "transfer"),
      mixed: moveMixedFor(api, walletId),
      returnToCore: returnToCoreFor(api, walletId),
    }, api, walletId);
    models.set(walletId, m);
  }
  return m;
}

/** Tests: forget every model (a fresh app). */
export function resetTransfers() {
  for (const m of models.values()) for (const l of Object.values(m.lines)) (l as QuoteLine<unknown>).dispose();
  models.clear();
}
