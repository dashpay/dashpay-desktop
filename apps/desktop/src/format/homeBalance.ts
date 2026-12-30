// Home totals confirmed and pending (unconfirmed) Core, spendable Shielded and movable Platform
// funds. The breakdown shows a pool while it holds funds, has something pending or held, or is
// loading or failed; an empty pool drops out. Pending Core funds stay out of spendable balances in
// `corePools`.

import type { PlatformActivity, Balances, CoinJoinStatus, SyncStatus } from "../api/generated/types";
import { CREDITS_PER_DUFF } from "../api/pending";
import type { ShieldedHold } from "../api/queries";
import type { ListArrival } from "../components/emptyStates";
import { messageTable, t } from "../i18n";
import { trimDecimals } from "./amount";
import { pendingCoreDuffs } from "./spendable";
import { hasPendingMove, isPendingPlatformCredit, type MoveBlock } from "../platform/move";

export type Pool = "core" | "mixing" | "mixed" | "shielded" | "platform";

/**
 * What Home knows of a Shielded or Platform balance: its duffs, or why there is no number.
 * `absent`: dw-app has no command for it or the network does not take it; `loading`: being read,
 * or not ready yet (a shielded account not scanned); `failed`: the read failed with none before it.
 */
export type PoolReading = number | "absent" | "loading" | "failed";

export interface HomeBalance {
  /** The hero: Core plus the pools whose balance is known, in duffs. */
  total: number;
  pools: { core: number; mixing: PoolReading; mixed: PoolReading; shielded: PoolReading; platform: PoolReading };
}

export const known = (r: PoolReading): r is number => typeof r === "number";

export const HERO_SYNC = messageTable("home.sync", ["syncing", "checking", "stopped", "notStarted", "unreadable", "unknownSyncing", "unknownNotSynced", "offline"] as const);

/** How long, from this wallet's Home mounting, its first scan-height read may be out before the
 * hero says the balance may change. */
export const HERO_FIRST_READ_QUIET_MS = 2_000;
/** How long, from a new block announced to a wallet that was at the tip, its scan may trail by up to
 * `HERO_NEW_BLOCK_BLOCKS` with the hero saying nothing. */
export const HERO_NEW_BLOCK_HOLD_MS = 30_000;
export const HERO_NEW_BLOCK_BLOCKS = 2;

/** One reading of this wallet's sync, as the hero needs it. */
export interface HeroReading {
  walletId: string;
  /** This wallet's catch-up, as its history reads it. */
  arrival: ListArrival;
  running: boolean;
  /** The status bar's caught-up reading. */
  networkCaughtUp: boolean;
  /** The engine's raw tip; 0 is unknown. */
  tip: number | null;
  /** This wallet's filter checkpoint; `undefined` until read. */
  scanHeight: number | null | undefined;
  /** No scan-height read has answered yet. */
  scanPending: boolean;
  /** The last sync-status or scan-height read failed, whatever is still cached. */
  readFailed: boolean;
  /** The device is offline, or SPV has had no peer for a while. */
  offline?: boolean;
  /** The start reads through the stored blocks. */
  checking?: boolean;
}

/** How long Home's total waits, per wallet and run, for its first reading of what is on its way between
 * balances (`incoming_transfers`): never drawn without it then jumping, nor held while it is slow. */
export const HERO_SETTLE_MS = 1_000;

/** How long Home's total keeps its place for the Dash balance's first read, from Home's mount: past it, a
 * read still out says the balance is unavailable; an answer then shows it. */
export const HERO_FIRST_READ_MS = 5_000;

/** How long SPV may run with no peer before the hero says there is no connection. */
export const NO_PEERS_MS = 15_000;

export interface NetworkEvidence {
  running: boolean;
  connectedPeers: number;
  tipHeight: number | null;
}

/** Whether sync has observed a peer connection or a newer header since an offline reading. */
export function networkProofSince(previous: NetworkEvidence, current: NetworkEvidence): boolean {
  return current.running && (current.connectedPeers > previous.connectedPeers
    || (previous.tipHeight !== null && current.tipHeight !== null && current.tipHeight > previous.tipHeight));
}

/** When a run with no peers began, backdated by the engine's own time without progress; `null` while
 * there are peers or SPV is stopped. */
export function noPeersSince(sync: Pick<SyncStatus, "running" | "connectedPeers" | "secondsSinceProgress"> | null | undefined, prev: number | null, now: number): number | null {
  if (!sync?.running || sync.connectedPeers > 0) return null;
  return Math.min(prev ?? now, now - (sync.secondsSinceProgress ?? 0) * 1000);
}

/** What the hero remembers between readings of one wallet. */
export interface HeroWatch {
  walletId: string;
  mountedAt: number;
  /** The wallet was last seen scanned to this tip. */
  settled: { tip: number; height: number } | null;
  /** A new block after `settled`: the scan may trail it for a while. */
  hold: { since: number; tip: number; height: number } | null;
}

export interface HeroSync {
  arrival: ListArrival;
  running: boolean;
  readFailed: boolean;
  /** Scanned to a known tip, by this wallet's own checkpoint. */
  atTip: boolean;
  /** The first read or a new block: say nothing yet. */
  quiet: boolean;
  offline?: boolean;
  checking?: boolean;
}

const knownTip = (tip: number | null): number | null => (tip !== null && tip > 0 ? tip : null);

const atTip = (r: HeroReading): boolean => {
  const tip = knownTip(r.tip);
  return r.arrival === "settled" && !r.readFailed && !r.scanPending && tip !== null && r.scanHeight === tip;
};

export const newHeroWatch = (walletId: string, now: number = Date.now()): HeroWatch => ({ walletId, mountedAt: now, settled: null, hold: null });

/** A settled wallet may see a new target before the header tip advances. With no gap, hold only
 * while the status bar still considers the network caught up. */
export function watchHero(prev: HeroWatch, r: HeroReading, now: number = Date.now()): HeroWatch {
  if (prev.walletId !== r.walletId) return watchHero(newHeroWatch(r.walletId, now), r, now);
  const tip = knownTip(r.tip);
  const height = r.scanHeight ?? null;
  if (atTip(r)) return { ...prev, settled: { tip: tip!, height: height! }, hold: null };
  const ended = { ...prev, settled: null, hold: null };
  if (!r.running || r.readFailed || r.scanPending || tip === null || height === null || height > tip) return ended;
  if (tip - height > HERO_NEW_BLOCK_BLOCKS || (tip === height && !r.networkCaughtUp)) return ended;
  const hold = prev.hold;
  if (hold) {
    if (tip < hold.tip || height < hold.height || now - hold.since >= HERO_NEW_BLOCK_HOLD_MS) return ended;
    return { ...prev, hold: { ...hold, tip, height } };
  }
  if (prev.settled && tip >= prev.settled.tip && height >= prev.settled.height) return { ...prev, hold: { since: now, tip, height } };
  return ended;
}

/** Whether the hero says nothing yet: the first scan-height read for `HERO_FIRST_READ_QUIET_MS`
 * while sync runs and the network reads caught up, or a held new block. */
export function heroQuiet(w: HeroWatch, r: HeroReading, now: number = Date.now()): boolean {
  if (r.readFailed || !r.running) return false;
  if (r.scanPending) return r.networkCaughtUp && now - w.mountedAt < HERO_FIRST_READ_QUIET_MS;
  const tip = knownTip(r.tip);
  const height = r.scanHeight ?? null;
  if (!w.hold || tip === null || height === null) return false;
  const gap = tip - height;
  return gap >= 0 && gap <= HERO_NEW_BLOCK_BLOCKS && now - w.hold.since < HERO_NEW_BLOCK_HOLD_MS;
}

/** When the quiet of `w` runs out (ms), for a timer to read again; `null` if nothing is waiting. */
export function heroQuietEnds(w: HeroWatch, r: HeroReading): number | null {
  if (r.scanPending) return w.mountedAt + HERO_FIRST_READ_QUIET_MS;
  return w.hold ? w.hold.since + HERO_NEW_BLOCK_HOLD_MS : null;
}

export function heroSync(w: HeroWatch, r: HeroReading, now: number = Date.now()): HeroSync {
  return { arrival: r.arrival, running: r.running, readFailed: r.readFailed, atTip: atTip(r), quiet: heroQuiet(w, r, now), offline: !!r.offline, checking: !!r.checking };
}

/** What a screen reader hears after a figure that is not final: the hero line's words where it names
 * something other than a sync running, else "syncing"; a row whose own sync is the reason says "syncing". */
export function syncMark(line: string, ownSync = false): string {
  return ownSync || !line || line === HERO_SYNC.syncing || line === HERO_SYNC.unknownSyncing ? t("home.hero.syncingMark") : line;
}

/** The line above the hero amount, from this wallet's own catch-up: empty once the wallet is
 * scanned to a known tip, or while it is quiet; otherwise the balance may still move either way.
 * A failed read says so before anything else. */
export function heroSyncLine(balances: Balances | null, s: HeroSync): string {
  if (s.offline) return HERO_SYNC.offline;
  if (s.checking) return HERO_SYNC.checking;
  if (balances === null) {
    if (!s.readFailed && (s.quiet || s.arrival === "settled")) return "";
    return s.running ? HERO_SYNC.unknownSyncing : HERO_SYNC.unknownNotSynced;
  }
  if (s.readFailed || s.arrival === "unreadable") return HERO_SYNC.unreadable;
  if (!balances.catchingUp && (s.quiet || (s.arrival === "settled" && s.atTip))) return "";
  if (s.running) return HERO_SYNC.syncing;
  return s.arrival === "starting" ? HERO_SYNC.notStarted : HERO_SYNC.stopped;
}

/**
 * The Core-chain split: Mixed is the pool's fully mixed denominations
 * only, Mixing is the rest of the pool plus, while the mixer runs,
 * the plain funds earmarked for it, and Core is what is left. A
 * Mixing amount is never in Core and never in Mixed; the three sum
 * to the confirmed balance (Core capped at what a plain spend can
 * take, where that is known). Without a status nothing is known to be
 * fully mixed: the CoinJoin accounts' balance shows as Mixing.
 * `spendablePending`: the unconfirmed Dash `plainSpendable` may count (the wallet's own, with
 * "Spend unconfirmed funds" on): Pay's Dash wallet then offers up to it on top of the confirmed.
 */
export function corePools(balance: Balances, status?: CoinJoinStatus, plainSpendable?: number, spendablePending = 0) {
  const mixed = status ? Math.min(balance.confirmed, Math.max(0, status.balances.mixedBalance)) : 0;
  const mixing = Math.min(Math.max(0, status ? status.balances.mixingBalance : balance.coinjoin), balance.confirmed - mixed);
  const used = !!status && (mixed > 0 || mixing > 0 || status.balances.used || status.state !== "idle");
  const core = Math.max(0, Math.min(balance.confirmed + spendablePending - mixed - mixing, plainSpendable ?? balance.confirmed));
  return { core, mixing: mixing > 0 ? mixing : ("absent" as const), mixed: used ? mixed : ("absent" as const) };
}

/** A phone's split: while the mixer runs, one Mixing row holds what CoinJoin has; otherwise none,
 * and that money is part of Dash. */
function foldedPools(split: ReturnType<typeof corePools>, status?: CoinJoinStatus): ReturnType<typeof corePools> {
  const cj = (split.mixing === "absent" ? 0 : split.mixing) + (split.mixed === "absent" ? 0 : split.mixed);
  if (status && status.state !== "idle") return { core: split.core, mixing: cj, mixed: "absent" };
  return { core: split.core + cj, mixing: "absent", mixed: "absent" };
}

/** Pending/held Core funds kept out of Home's balance (unproven withheld + restore-held). */
export function homeCoreExcludedPending(core: Balances): number {
  const restoreHeld = Math.min(Math.max(0, core.unconfirmed), Math.max(0, core.restoreHeld));
  return Math.max(0, core.withheld) + restoreHeld;
}

function homeCorePools(core: Balances, status?: CoinJoinStatus, hero?: HeroSync, fold = false): Pick<HomeBalance["pools"], "core" | "mixing" | "mixed"> {
  const pools = () => (fold ? foldedPools(corePools(core, status), status) : corePools(core, status));
  const scanning = core.catchingUp || (hero?.running && !hero.atTip && (!hero.quiet || hero.arrival === "starting"));
  if (!scanning) return pools();
  if (!status || (status.state === "idle" && !status.stopReason)) return { core: core.confirmed, mixing: "absent", mixed: "absent" };
  const split = pools();
  const partial = (amount: number | "absent") => amount === "absent" || amount === 0 ? "loading" : amount;
  // Folded (a phone), the mixed coins are part of Mixing or of Dash: there is no Mixed row to load.
  return { core: split.core, mixing: partial(split.mixing), mixed: fold ? split.mixed : partial(split.mixed) };
}

/** Home's balances and their total. `inFlight`: duffs on their way from one balance to another that neither
 * holds now (its source dropped, its destination shows it as pending), so the total keeps them. */
export function homeBalance(core: Balances, shielded: PoolReading, platform: PoolReading, status?: CoinJoinStatus, hero?: HeroSync, inFlight = 0, fold = false): HomeBalance {
  const split = homeCorePools(core, status, hero, fold);
  const pools = { ...split, core: split.core + pendingCoreDuffs(core), shielded, platform };
  return { total: pools.core + [pools.mixing, pools.mixed, shielded, platform].filter(known).reduce((sum, amount) => sum + amount, 0) + Math.max(0, inFlight), pools };
}

/** Home's rows' figures: each shown balance read with what is on its way to it (`extra`, which its
 * caption names), so the rows hold the whole total. What of the total no row holds (on its way to a
 * balance not read yet) is `moving`, counted in Dash's row, or the first row with a figure. */
export function rowFigures(home: HomeBalance, shown: readonly Pool[], extra: Partial<Record<Pool, number>>): { figures: Partial<Record<Pool, number>>; moving: number; movingTo: Pool | null } {
  const figures: Partial<Record<Pool, number>> = {};
  for (const pool of shown) {
    const reading = home.pools[pool];
    if (known(reading)) figures[pool] = reading + (extra[pool] ?? 0);
  }
  const held = Object.values(figures).reduce((a, b) => a + b, 0);
  const moving = home.total - held;
  const movingTo = moving !== 0 ? (figures.core !== undefined ? "core" : (shown.find((p) => figures[p] !== undefined) ?? null)) : null;
  if (movingTo) figures[movingTo] = figures[movingTo]! + moving;
  return { figures, moving: movingTo ? moving : 0, movingTo };
}

/** `arriving`: duffs on their way to the Dash wallet from another balance (`incoming_transfers`). */
export function corePending(core: Balances, fmt: (duffs: number) => string, arriving = 0): string {
  const included = pendingCoreDuffs(core);
  const excluded = homeCoreExcludedPending(core);
  const parts: string[] = [];
  if (included > 0) parts.push(t("home.core.pending", { amount: fmt(included) }));
  // On its way from Platform or Shielded: not in the Dash balance yet, so not said as pending in it.
  if (arriving > 0) parts.push(t("home.core.arriving", { amount: fmt(arriving) }));
  if (excluded > 0) parts.push(t("home.core.pendingExcluded", { amount: fmt(excluded) }));
  return parts.join(t("home.core.separator"));
}

/** Details for Core's non-spendable buckets. */
export function coreSubtitle(core: Balances, fmt: (duffs: number) => string, fallback: string, arriving = 0): string {
  const parts = [corePending(core, fmt, arriving)].filter(Boolean);
  if (core.immature > 0) parts.push(t("home.core.immature", { amount: fmt(core.immature) }));
  if (core.locked > 0) parts.push(t("home.core.locked", { amount: fmt(core.locked) }));
  return parts.length > 0 ? parts.join(t("home.core.separator")) : fallback;
}

/** Details for Core's pending and non-spendable buckets. */
export function coreDetails(core: Balances, fmt: (duffs: number) => string): string {
  const parts: string[] = [];
  if (pendingCoreDuffs(core) > 0) parts.push(t("home.core.pendingDetail"));
  if (homeCoreExcludedPending(core) > 0) parts.push(t("home.core.pendingExcludedDetail"));
  if (core.immature > 0) parts.push(t("home.core.immature", { amount: fmt(core.immature) }));
  if (core.locked > 0) parts.push(t("home.core.locked", { amount: fmt(core.locked) }));
  return parts.join(t("home.core.separator"));
}

/** Use the display unit when it can represent the credits exactly. */
function exactCredits(value: string, fmt: (duffs: number) => string): string {
  const credits = BigInt(value);
  const duffs = Number(credits / CREDITS_PER_DUFF);
  return fmt(duffs);
}

export function shieldedDetails(hold: ShieldedHold | null, fmt: (duffs: number) => string, pendingCredits = "0"): string {
  const parts: string[] = [];
  if (BigInt(pendingCredits) > 0n) parts.push(t("home.shielded.pending", { amount: exactCredits(pendingCredits, fmt) }));
  if (hold) parts.push(t("home.shielded.held", { amount: exactCredits(hold.credits, fmt), count: hold.count }));
  return parts.join(t("home.core.separator"));
}

/** A Platform move in or out is still pending, or the activity read failed so one cannot be ruled out. */
export function platformBusy(activity: readonly PlatformActivity[] | null | undefined, block: MoveBlock | null): boolean {
  return block === "failed" || block === "pending" || hasPendingMove(activity) || !!activity?.some(isPendingPlatformCredit);
}

export function platformSubtitle(activity: readonly PlatformActivity[] | null | undefined, block: MoveBlock | null): string {
  if (block === "failed") return t("home.platform.unverified");
  const outgoing = block === "pending" || hasPendingMove(activity);
  const incoming = activity?.some(isPendingPlatformCredit);
  if (outgoing && incoming) return t("home.platform.bothPending");
  if (outgoing) return block === "pending" ? t("home.platform.outgoing") : t("home.platform.held");
  if (incoming) return t("home.platform.incoming");
  if (!activity || block) return t("home.platform.unverified");
  return "";
}

const poolRow = (pool: Pool) => ({
  pool,
  get title() {
    return t(`home.pools.${pool}.title`);
  },
  get subtitle() {
    return t(`home.pools.${pool}.subtitle`);
  },
});

export const POOL_ROWS: readonly { pool: Pool; readonly title: string; readonly subtitle: string }[] = [poolRow("core"), poolRow("mixing"), poolRow("mixed"), poolRow("shielded"), poolRow("platform")];

/** A phone shows no row for a balance with no figure to show: not read yet with nothing kept from an
 * earlier session, or a read that failed. Its row appears when its figure does. */
export function rowsWithFigures<T extends { pool: Pool }>(rows: readonly T[], pools: HomeBalance["pools"]): T[] {
  return rows.filter(({ pool }) => known(pools[pool]));
}

/** The balances under the total still being read for the first time: they may get a row soon. A
 * read that failed gets none until it is read again; the total says it is not final meanwhile. A
 * Shielded account that cannot be read (watch-only, or until a full unlock) awaits nothing. */
export function poolsAwaitingFigure(pools: HomeBalance["pools"], shieldedReadable = true): Pool[] {
  return POOL_ROWS.map(({ pool }) => pool).filter((pool) => pool !== "core" && pools[pool] === "loading" && (pool !== "shielded" || shieldedReadable));
}

/** A balance under the total whose read failed with no figure to show. */
export function poolsUnread(pools: HomeBalance["pools"]): Pool[] {
  return POOL_ROWS.map(({ pool }) => pool).filter((pool) => pool !== "core" && pools[pool] === "failed");
}

/** What a slot of Home's band shows: a balance's row; a zero row for a held balance that read zero
 * (drawn only, never counted as a balance); the figure of a balance the rows leave out (Dash alone,
 * with nothing pending), drawn only, its amount already in the total; a row with "—" while its first
 * read has failed. A balance whose first read is still out has no row: its slot is empty room. */
export type BandSlotKind = "row" | "zero" | "figure" | "failed" | "room";

/** A phone's band under the total. While Home is on screen, a balance that has awaited a figure or
 * shown a row (`held`) keeps a slot, and so does Dash. Each balance has its own slot, in the usual
 * `POOL_ROWS` order, and never changes slot: one still awaiting its first figure is empty room in its
 * place, never a label without a figure, and its row appears there. Every slot is a row of one size,
 * so the band never gives height back while Home is shown (`kept`: slots it held already; any it no
 * longer fills are room at its foot). With nothing held the strip is its rows, and one balance
 * (`single`) draws none. */
export function bandLayout(rowPools: readonly Pool[], held: ReadonlySet<Pool>, pools: HomeBalance["pools"], single: boolean, kept: number): { strip: { pool: Pool; kind: BandSlotKind }[]; room: number; slots: number } {
  const rows = new Set(rowPools);
  if (held.size === 0) {
    if (single) return { strip: [], room: 0, slots: 0 };
    return { strip: rowPools.map((pool) => ({ pool, kind: "row" as const })), room: 0, slots: rowPools.length };
  }
  const kind = (pool: Pool): BandSlotKind | null => {
    if (rows.has(pool)) return "row";
    const reading = pools[pool];
    if (known(reading)) return reading === 0 ? "zero" : "figure";
    if (reading === "loading") return "room";
    if (reading === "failed") return "failed";
    return null;
  };
  const strip = POOL_ROWS.flatMap(({ pool }) => {
    const k = rows.has(pool) || held.has(pool) || pool === "core" ? kind(pool) : null;
    return k ? [{ pool, kind: k }] : [];
  });
  const total = Math.max(strip.length, kept);
  return { strip, room: total - strip.length, slots: total };
}

/** The pools Home's breakdown shows (UX-SPEC C5): none the wallet lacks, none at zero unless `busy`
 * says it has something pending or held, and no strip for Core alone with nothing to say. A window's
 * discreet mode shows every pool the wallet has; a phone's shows the same rows as its balances shown,
 * so hiding them changes figures only, never a row. */
export function breakdownRows(pools: HomeBalance["pools"], busy: Partial<Record<Pool, boolean>> = {}, discreet = false, phone = false) {
  const rows = POOL_ROWS.filter(({ pool }) => pools[pool] !== "absent");
  if (discreet && !phone) return rows;
  const shown = rows.filter(({ pool }) => pools[pool] !== 0 || !!busy[pool]);
  return shown.length === 1 && shown[0].pool === "core" && !busy.core ? [] : shown;
}

/**
 * The hero amount as the mobile wallets draw it: the whole part and the first two decimals at full
 * size, the remaining decimals smaller. Nothing is rounded; the text is split, not changed. An amount
 * whose significant digits come later (under 0.01: "−0.00100226") is one size whole: its large part
 * would read as zero. The rule for every amount drawn this way (Home's balance, a transaction's details).
 */
export function heroDigits(text: string, major = 2): { major: string; minor: string } {
  const dot = text.indexOf(".");
  if (dot < 0) return { major: text, minor: "" };
  const head = text.slice(0, dot + 1 + major);
  if (!/[1-9]/.test(head)) return { major: text, minor: "" };
  return { major: head, minor: text.slice(dot + 1 + major) };
}

/** A phone's exact amount in a transaction's details: trailing zeros left off (to two decimals), then split as
 * `heroDigits` does, so −0.00100000 reads "−0.001" as the list has it. */
export const phoneDigits = (text: string): { major: string; minor: string } => heroDigits(trimDecimals(text, 2));
