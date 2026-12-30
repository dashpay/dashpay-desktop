import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { t } from "../i18n";
import type { Balances, CoinJoinStatus } from "../api/generated/types";
import type { ListArrival } from "../components/emptyStates";
import { exact, masked } from "./amount";
import {
  bandLayout,
  breakdownRows,
  coreDetails,
  corePools,
  coreSubtitle,
  HERO_FIRST_READ_QUIET_MS,
  HERO_NEW_BLOCK_HOLD_MS,
  heroDigits,
  phoneDigits,
  heroQuietEnds,
  HERO_SYNC,
  heroSync,
  heroSyncLine,
  syncMark,
  corePending,
  homeBalance,
  newHeroWatch,
  NO_PEERS_MS,
  networkProofSince,
  noPeersSince,
  platformBusy,
  POOL_ROWS,
  poolsAwaitingFigure,
  poolsUnread,
  rowFigures,
  rowsWithFigures,
  shieldedDetails,
  watchHero,
  type HeroReading,
  type HeroSync,
  type HeroWatch,
  type Pool,
  type PoolReading,
} from "./homeBalance";

const COIN = 100_000_000;
const core: Balances = { confirmed: 3 * COIN, unconfirmed: COIN, restoreHeld: 0, immature: 0, locked: 0, total: 4 * COIN, coinjoin: 2 * COIN, withheld: 0, catchingUp: false, heldUnfinished: 0, heldUnvalued: 0, heldAwaiting: false };
const fmt = (duffs: number) => (duffs / COIN).toFixed(2);

describe("Home's balance", () => {
  it("includes Core unconfirmed in the hero total and Core amount while keeping withheld and restoreHeld out and spendable pools confirmed-only", () => {
    const withPending = { ...core, coinjoin: 0, withheld: COIN / 2 };
    const b = homeBalance(withPending, 5 * COIN, COIN / 2);
    expect(b.pools.core).toBe(4 * COIN);
    expect(b.total).toBe(9.5 * COIN);
    expect(corePools(withPending).core).toBe(3 * COIN);
    expect(coreSubtitle(withPending, fmt, "Dash")).toBe("1.00 pending · 0.50 held");
    expect(coreDetails(withPending, fmt)).toBe(
      "Included in your balance while it confirms · Not included until it's confirmed",
    );

    const withRestoreHold = { ...core, coinjoin: 0, unconfirmed: 2 * COIN, restoreHeld: 1.5 * COIN };
    const r = homeBalance(withRestoreHold, 0, 0);
    expect(r.pools.core).toBe(3.5 * COIN);
    expect(r.total).toBe(3.5 * COIN);
    expect(corePools(withRestoreHold).core).toBe(3 * COIN);
    expect(coreSubtitle(withRestoreHold, fmt, "Dash")).toBe("0.50 pending · 1.50 held");

    const onlyRestoreHold = { ...core, coinjoin: 0, unconfirmed: COIN, restoreHeld: COIN };
    const ro = homeBalance(onlyRestoreHold, 0, 0);
    expect(ro.pools.core).toBe(3 * COIN);
    expect(ro.total).toBe(3 * COIN);
    expect(coreSubtitle(onlyRestoreHold, fmt, "Dash")).toBe("1.00 held");
  });

  it("moves the CoinJoin pool out of Core without changing the hero total, as Mixing until a status says what is fully mixed", () => {
    const b = homeBalance(core, 5 * COIN, COIN / 2);
    expect(b.total).toBe(9.5 * COIN);
    expect(b.pools).toEqual({ core: 2 * COIN, mixing: 2 * COIN, mixed: "absent", shielded: 5 * COIN, platform: COIN / 2 });
  });

  it("keeps money on its way between balances in the total, and in no balance row", () => {
    const b = homeBalance(core, 5 * COIN, COIN / 2, undefined, undefined, COIN / 5);
    expect(b.total).toBe(970_000_000);
    expect(b.pools).toEqual(homeBalance(core, 5 * COIN, COIN / 2).pools);
    expect(homeBalance(core, 5 * COIN, COIN / 2, undefined, undefined, -COIN).total).toBe(9.5 * COIN);
  });

  it("shows a partially mixed amount as Mixing, never as Core or Mixed, and all Mixed once fully mixed", () => {
    const status = (mixedBalance: number, mixingBalance: number, state: string) =>
      ({ state, balances: { mixedBalance, mixingBalance, poolBalance: mixedBalance + mixingBalance, used: true } }) as never;
    const wallet = { ...core, confirmed: 5 * COIN, unconfirmed: 0, coinjoin: 0 };
    const partial = homeBalance(wallet, 0, 0, status(COIN, 2 * COIN, "mixing"));
    expect(partial.pools).toEqual({ core: 2 * COIN, mixing: 2 * COIN, mixed: COIN, shielded: 0, platform: 0 });
    expect(partial.total).toBe(5 * COIN);
    const done = homeBalance(wallet, 0, 0, status(3 * COIN, 0, "idle"));
    expect(done.pools).toEqual({ core: 2 * COIN, mixing: "absent", mixed: 3 * COIN, shielded: 0, platform: 0 });
    expect(done.total).toBe(5 * COIN);
  });

  it("on a phone shows one Mixing row while the mixer runs and none once it stops: that money is part of Dash", () => {
    const status = (state: string) => ({ state, balances: { mixedBalance: COIN, mixingBalance: 2 * COIN, poolBalance: 3 * COIN, used: true } }) as never;
    const wallet = { ...core, confirmed: 5 * COIN, unconfirmed: 0, coinjoin: 0 };
    const running = homeBalance(wallet, 0, 0, status("mixing"), undefined, 0, true);
    expect(running.pools).toEqual({ core: 2 * COIN, mixing: 3 * COIN, mixed: "absent", shielded: 0, platform: 0 });
    expect(breakdownRows(running.pools).map((r) => r.pool)).toEqual(["core", "mixing"]);
    for (const stopped of [homeBalance(wallet, 0, 0, status("idle"), undefined, 0, true), homeBalance({ ...wallet, coinjoin: 2 * COIN }, 0, 0, undefined, undefined, 0, true)]) {
      expect(stopped.pools).toMatchObject({ core: 5 * COIN, mixing: "absent", mixed: "absent" });
      expect(stopped.total).toBe(5 * COIN);
      // Dash alone, its other balances at zero: no breakdown at all (main's rule; a phone shows Dash alone).
      expect(breakdownRows(stopped.pools).map((r) => r.pool)).toEqual([]);
    }
  });

  it("defers a historical split during catch-up, not for a quiet new block or a stopped sync", () => {
    const status = { state: "idle", stopReason: null, balances: { mixedBalance: COIN, mixingBalance: COIN } } as CoinJoinStatus;
    const scan: HeroSync = { arrival: "syncing", running: true, readFailed: false, atTip: false, quiet: false };
    const combined = { core: 4 * COIN, mixing: "absent", mixed: "absent" };
    expect(homeBalance({ ...core, catchingUp: true }, 0, 0, status).pools).toMatchObject(combined);
    expect(homeBalance(core, 0, 0, undefined, scan).pools).toMatchObject(combined);
    expect(homeBalance(core, 0, 0, status, { ...scan, arrival: "starting", quiet: true }).pools).toMatchObject(combined);
    const settled = homeBalance(core, 0, 0, status);
    expect(homeBalance(core, 0, 0, status, { ...scan, quiet: true })).toEqual(settled);
    expect(homeBalance(core, 0, 0, status, { ...scan, arrival: "stopped", running: false })).toEqual(settled);
  });

  it("keeps a live or explicitly stopped mixer's tiles through a temporary zero without holding stale amounts", () => {
    const wallet = { ...core, catchingUp: true };
    for (const mixer of [{ state: "mixing" }, { state: "idle", stopReason: "userRequested" }]) {
      const status = { ...mixer, balances: { mixedBalance: 0, mixingBalance: 0 } } as CoinJoinStatus;
      const home = homeBalance(wallet, 0, 0, status);
      expect(home.pools).toMatchObject({ core: 4 * COIN, mixing: "loading", mixed: "loading" });
      expect(home.total).toBe(4 * COIN);
    }
  });

  it("returns the earmarked part to Core when mixing stops, without marking it Mixed", () => {
    const status = (mixedBalance: number, mixingBalance: number, state: string) =>
      ({ state, balances: { mixedBalance, mixingBalance, poolBalance: mixedBalance + COIN / 2, used: true } }) as never;
    const wallet = { ...core, confirmed: 5 * COIN, unconfirmed: 0, coinjoin: 0 };
    // Running: 2 earmarked (1.5 plain plus 0.5 in denominations). Stopped: only the denominations stay Mixing.
    expect(homeBalance(wallet, 0, 0, status(COIN, 2 * COIN, "mixing")).pools).toMatchObject({ core: 2 * COIN, mixing: 2 * COIN, mixed: COIN });
    expect(homeBalance(wallet, 0, 0, status(COIN, COIN / 2, "idle")).pools).toMatchObject({ core: 3.5 * COIN, mixing: COIN / 2, mixed: COIN });
  });

  it("never lets Mixed plus Mixing pass the confirmed balance", () => {
    const status = ({ state: "mixing", balances: { mixedBalance: 4 * COIN, mixingBalance: 4 * COIN, poolBalance: 4 * COIN, used: true } }) as never;
    const b = homeBalance({ ...core, confirmed: 5 * COIN, unconfirmed: 0, coinjoin: 0 }, 0, 0, status);
    expect(b.pools).toMatchObject({ core: 0, mixing: COIN, mixed: 4 * COIN });
    expect(b.total).toBe(5 * COIN);
  });

  it("counts only known pools in the hero, and keeps why the others have no number", () => {
    for (const [shielded, platform] of [["loading", "failed"], ["absent", "loading"], ["failed", "absent"]] as const) {
      const b = homeBalance(core, shielded, platform);
      expect(b.total).toBe(4 * COIN);
      expect(b.pools).toEqual({ core: 2 * COIN, mixing: 2 * COIN, mixed: "absent", shielded, platform });
    }
    expect(homeBalance(core, 0, 0).pools).toMatchObject({ shielded: 0, platform: 0 });
    expect(homeBalance(core, 5 * COIN, "failed").total).toBe(9 * COIN);
  });

  it("keeps immature and locked funds out of the hero and the Core row", () => {
    const b = homeBalance({ confirmed: COIN, unconfirmed: 0, restoreHeld: 0, immature: 2 * COIN, locked: 3 * COIN, total: 6 * COIN, coinjoin: 0, withheld: 0, catchingUp: false, heldUnfinished: 0, heldUnvalued: 0, heldAwaiting: false }, 0, 0);
    expect(b.total).toBe(COIN);
    expect(b.pools.core).toBe(COIN);
  });

  it("names what is pending, immature and locked under the Core row", () => {
    expect(coreSubtitle(core, fmt, "Dash")).toBe("1.00 pending");
    expect(coreDetails(core, fmt)).toBe("Included in your balance while it confirms");
    const held = { ...core, unconfirmed: 0, immature: 2 * COIN, locked: 10 * COIN };
    expect(coreSubtitle(held, fmt, "Dash")).toBe("2.00 immature · 10.00 locked");
    expect(coreSubtitle({ ...held, immature: 0, locked: 0 }, fmt, "Dash")).toBe("Dash");
    expect(coreDetails(held, fmt)).toBe("2.00 immature · 10.00 locked");
  });

  it("names under the Shielded row what payments that may still go through hold, and how many", () => {
    expect(shieldedDetails({ count: 1, credits: "30000000000", duffs: 3 * COIN / 10 }, fmt)).toBe("0.30 held for a payment");
    expect(shieldedDetails({ count: 2, credits: "60000000000", duffs: 6 * COIN / 10 }, fmt)).toBe("0.60 held for 2 payments");
    expect(shieldedDetails(null, fmt)).toBe("");
  });

  it("names Shielded's pending credits on the Shielded row without changing its spendable amount", () => {
    const b = homeBalance(core, 0, COIN / 2);
    expect(shieldedDetails(null, fmt, "50000000000")).toBe("Pending history (in + out): 0.50");
    expect(shieldedDetails({ count: 1, credits: "30000000999", duffs: 3 * COIN / 10 }, fmt, "50000000000")).toBe("Pending history (in + out): 0.50 · 0.30 held for a payment");
    expect(shieldedDetails(null, fmt, "1")).toBe("Pending history (in + out): 0.00");
    expect(shieldedDetails(null, fmt, "1001")).toBe("Pending history (in + out): 0.00");
    expect(b.pools.shielded).toBe(0);
    expect(POOL_ROWS.find((row) => row.pool === "platform")?.subtitle).toBe("Platform addresses");
  });

  it("orders Core, Mixing, Mixed, Shielded and Platform", () => {
    expect(POOL_ROWS.map((r) => r.pool)).toEqual(["core", "mixing", "mixed", "shielded", "platform"]);
  });
});

describe("Home's breakdown rows", () => {
  const empty: Balances = { ...core, confirmed: 0, unconfirmed: 0, total: 0, coinjoin: 0 };
  const rows = (shielded: PoolReading, platform: PoolReading, busy = {}, c: Balances = { ...core, coinjoin: 0 }, discreet = false, phone = false) => breakdownRows(homeBalance(c, shielded, platform).pools, busy, discreet, phone).map((row) => row.pool);

  it("shows only the pools that hold funds", () => {
    expect(rows(5 * COIN, COIN / 2)).toEqual(["core", "shielded", "platform"]);
    expect(rows(0, COIN / 2)).toEqual(["core", "platform"]);
    expect(rows(1, 0)).toEqual(["core", "shielded"]);
    expect(rows("absent", COIN / 2)).toEqual(["core", "platform"]);
    expect(rows(0, COIN, {}, empty)).toEqual(["platform"]);
  });

  it("has no strip for an empty wallet or for Core alone with nothing pending", () => {
    expect(rows(0, 0, {}, empty)).toEqual([]);
    expect(rows(0, 0)).toEqual([]);
    expect(rows("absent", "absent")).toEqual([]);
    expect(rows(0, 0, { core: true })).toEqual(["core"]);
    const used = { state: "idle", balances: { mixedBalance: 0, mixingBalance: 0, used: true } } as unknown as Parameters<typeof homeBalance>[3];
    expect(breakdownRows(homeBalance(empty, 0, 0, used).pools).map((row) => row.pool)).toEqual([]);
  });

  it("keeps an empty pool that has something pending or held", () => {
    expect(rows(0, 0, { core: true, shielded: true, platform: true }, empty)).toEqual(["core", "shielded", "platform"]);
    expect(rows(0, 0, { platform: true })).toEqual(["core", "platform"]);
  });

  it("keeps the row of a pool still being read or whose read failed", () => {
    expect(rows("loading", 0)).toEqual(["core", "shielded"]);
    expect(rows(0, "failed")).toEqual(["core", "platform"]);
    expect(rows("loading", "failed")).toEqual(["core", "shielded", "platform"]);
    expect(rows("absent", "loading")).toEqual(["core", "platform"]);
  });

  it("shows every pool the wallet has in a window's discreet mode, empty or not", () => {
    expect(rows(0, 0, {}, empty, true)).toEqual(["core", "shielded", "platform"]);
    expect(rows("absent", 0, {}, empty, true)).toEqual(["core", "platform"]);
    expect(rows("absent", "absent", {}, empty, true)).toEqual(["core"]);
  });

  it("shows a phone's hidden balances in exactly the rows it shows them in", () => {
    const cases: [PoolReading, PoolReading, Partial<Record<"core" | "shielded" | "platform", boolean>>, Balances][] = [
      [5 * COIN, COIN / 2, {}, { ...core, coinjoin: 0 }],
      [0, COIN / 2, {}, { ...core, coinjoin: 0 }],
      [0, 0, {}, empty],
      [0, 0, {}, { ...core, coinjoin: 0 }],
      [0, 0, { core: true }, { ...core, coinjoin: 0 }],
      [0, 0, { platform: true }, { ...core, coinjoin: 0 }],
      ["loading", "failed", {}, { ...core, coinjoin: 0 }],
      ["absent", "absent", {}, empty],
    ];
    for (const [shielded, platform, busy, c] of cases) expect(rows(shielded, platform, busy, c, true, true)).toEqual(rows(shielded, platform, busy, c, false, true));
    expect(rows(0, 0, {}, empty, true, true)).toEqual([]);
  });

  it("counts a Platform move pending in or out, or a failed activity read, as busy", () => {
    expect(platformBusy(undefined, null)).toBe(false);
    expect(platformBusy([], null)).toBe(false);
    expect(platformBusy([], "failed")).toBe(true);
    expect(platformBusy([], "checking")).toBe(false);
    expect(platformBusy([], "pending")).toBe(true);
    expect(platformBusy([{ state: "pending", kind: "incoming" } as never], null)).toBe(true);
  });
});

describe("the hero's digits", () => {
  it("keeps two decimals at full size and the rest smaller, without rounding", () => {
    expect(heroDigits(exact(3_204_698_287, false))).toEqual({ major: "32.04", minor: "698287" });
    expect(heroDigits(exact(125_000_000, false))).toEqual({ major: "1.25", minor: "" });
    // Significant digits only past the second decimal: one size whole, never a large "−0.00".
    expect(heroDigits("-0.00100226")).toEqual({ major: "-0.00100226", minor: "" });
    expect(heroDigits("−0.00100226")).toEqual({ major: "−0.00100226", minor: "" });
    expect(heroDigits("0.0004")).toEqual({ major: "0.0004", minor: "" });
    expect(heroDigits("0.05123")).toEqual({ major: "0.05", minor: "123" });
  });

  it("a phone's details leave off trailing zeros before the split: −0.001 as the list has it", () => {
    expect(phoneDigits("-0.00100000")).toEqual({ major: "-0.001", minor: "" });
    expect(phoneDigits("0.00000000")).toEqual({ major: "0.00", minor: "" });
    expect(phoneDigits("1.25000000")).toEqual({ major: "1.25", minor: "" });
    expect(phoneDigits("32.04698287")).toEqual({ major: "32.04", minor: "698287" });
    expect(phoneDigits("-0.00000226")).toEqual({ major: "-0.00000226", minor: "" });
    expect(heroDigits(exact(100_000_001, false))).toEqual({ major: "1.00", minor: "000001" });
    expect(heroDigits(exact(0, false))).toEqual({ major: "0.00", minor: "" });
  });

  it("joins back into the exact amount in every unit, and leaves discreet and duffs alone", () => {
    for (const unit of ["DASH", "mDASH", "uDASH", "duffs"] as const) {
      const text = exact(123_456_789_012, false, unit);
      const { major, minor } = heroDigits(text);
      expect(major + minor).toBe(text);
    }
    expect(heroDigits(exact(123_456_789_012, false, "duffs")).minor).toBe("");
    expect(heroDigits(masked())).toEqual({ major: masked(), minor: "" });
  });
});

describe("the line above Home's balance", () => {
  const line = (b: Balances | null, arrival: ListArrival, running: boolean, more: Partial<HeroSync> = {}) =>
    heroSyncLine(b, { arrival, running, readFailed: false, atTip: arrival === "settled", quiet: false, ...more });
  const zero = { ...core, confirmed: 0, unconfirmed: 0, total: 0, coinjoin: 0 };
  const catchingUp = { ...core, catchingUp: true };

  it("says there is no connection, not syncing, when the device is offline or SPV has had no peer for a while", () => {
    for (const b of [core, null, catchingUp]) expect(line(b, "syncing", true, { offline: true })).toBe(HERO_SYNC.offline);
    expect(line(core, "settled", true, { offline: true, quiet: true })).toBe(HERO_SYNC.offline);
    const now = 1_000_000;
    expect(noPeersSince({ running: true, connectedPeers: 3, secondsSinceProgress: 99 }, now - 1, now)).toBeNull();
    expect(noPeersSince({ running: false, connectedPeers: 0, secondsSinceProgress: 99 }, null, now)).toBeNull();
    expect(noPeersSince({ running: true, connectedPeers: 0, secondsSinceProgress: null }, null, now)).toBe(now);
    expect(noPeersSince({ running: true, connectedPeers: 0, secondsSinceProgress: null }, now - 5_000, now)).toBe(now - 5_000);
    expect(noPeersSince({ running: true, connectedPeers: 0, secondsSinceProgress: 90 }, null, now)! + NO_PEERS_MS).toBeLessThan(now);
  });

  it("recognizes a peer or a newer header as proof after the system went offline", () => {
    const before = { running: true, connectedPeers: 3, tipHeight: 2_000 };
    expect(networkProofSince(before, before)).toBe(false);
    expect(networkProofSince(before, { running: true, connectedPeers: 2, tipHeight: 2_000 })).toBe(false);
    expect(networkProofSince(before, { running: true, connectedPeers: 3, tipHeight: 2_001 })).toBe(true);
    expect(networkProofSince({ running: true, connectedPeers: 0, tipHeight: 2_000 }, { running: true, connectedPeers: 1, tipHeight: 2_000 })).toBe(true);
    expect(networkProofSince({ running: true, connectedPeers: 0, tipHeight: null }, { running: true, connectedPeers: 0, tipHeight: 2_000 })).toBe(false);
    expect(networkProofSince(before, { running: false, connectedPeers: 4, tipHeight: 2_001 })).toBe(false);
  });

  it("says the stored blocks are checked while the start reads through them, not that the sync stopped", () => {
    for (const b of [core, null]) for (const arrival of ["starting", "stopped"] as const) expect(line(b, arrival, false, { checking: true })).toBe(HERO_SYNC.checking);
    expect(line(core, "stopped", false, { checking: true, offline: true })).toBe(HERO_SYNC.offline);
    expect(line(core, "stopped", false)).toBe(HERO_SYNC.stopped);
  });

  it("is empty only when this wallet is scanned to the tip", () => {
    expect(line(core, "settled", true)).toBe("");
    expect(line(zero, "settled", false)).toBe("");
    expect(line(null, "settled", true)).toBe("");
  });

  it("says the balance may change while this wallet syncs, the network at the tip or not", () => {
    for (const b of [core, zero, catchingUp]) expect(line(b, "syncing", true)).toBe(HERO_SYNC.syncing);
    expect(HERO_SYNC.syncing).toBe("Syncing, balance may change");
    expect(line(core, "starting", true)).toBe(HERO_SYNC.syncing);
  });

  it("says syncing stopped when the wallet is behind and sync is not running", () => {
    for (const b of [core, zero]) {
      expect(line(b, "stopped", false)).toBe("Sync stopped");
      expect(line(b, "syncing", false)).toBe(HERO_SYNC.stopped);
    }
  });

  it("never calls a birth-block balance final, even if the scan reads settled", () => {
    expect(line(catchingUp, "settled", true)).toBe(HERO_SYNC.syncing);
    expect(line(catchingUp, "settled", false)).toBe(HERO_SYNC.stopped);
  });

  it("names the starting and unreadable cases without claiming a sync", () => {
    expect(line(core, "starting", false)).toBe("Not synced yet");
    expect(line(core, "unreadable", true)).toBe("Can't check sync");
  });

  it("keeps an unknown balance's caption, and does not say Syncing when sync is not running", () => {
    expect(line(null, "syncing", true)).toBe("Syncing balance");
    expect(line(null, "stopped", false)).toBe("Not synced yet");
    expect(line(null, "starting", false)).toBe("Not synced yet");
  });

  it("needs this wallet's own checkpoint at the tip, not only a settled reading", () => {
    expect(line(core, "settled", true, { atTip: false })).toBe(HERO_SYNC.syncing);
    expect(line(core, "settled", false, { atTip: false })).toBe(HERO_SYNC.stopped);
  });

  it("says it could not check after a failed read, over a settled reading and the quiet", () => {
    expect(line(core, "settled", true, { readFailed: true })).toBe(HERO_SYNC.unreadable);
    expect(line(core, "settled", true, { readFailed: true, quiet: true })).toBe(HERO_SYNC.unreadable);
    expect(line(zero, "settled", false, { readFailed: true })).toBe(HERO_SYNC.unreadable);
    expect(line(null, "settled", true, { readFailed: true })).toBe("Syncing balance");
  });

  describe("over time", () => {
    const TIP = 1000;
    const at = (more: Partial<HeroReading> = {}): HeroReading => ({
      walletId: "w1",
      arrival: "settled",
      running: true,
      networkCaughtUp: true,
      tip: TIP,
      scanHeight: TIP,
      scanPending: false,
      readFailed: false,
      ...more,
    });
    const behind = (tip: number, scanHeight: number, more: Partial<HeroReading> = {}) => at({ arrival: "syncing", networkCaughtUp: false, tip, scanHeight, ...more });
    const pending = (more: Partial<HeroReading> = {}) => at({ arrival: "starting", scanHeight: undefined, scanPending: true, ...more });

    let watch: HeroWatch | null;
    const shown = (r: HeroReading, b: Balances | null = core) => {
      const now = Date.now();
      watch = watchHero(watch ?? newHeroWatch(r.walletId, now), r, now);
      return heroSyncLine(b, heroSync(watch, r, now));
    };
    const wait = (ms: number) => vi.advanceTimersByTime(ms);

    beforeEach(() => {
      vi.useFakeTimers();
      vi.setSystemTime(new Date("2026-11-20T12:00:00Z"));
      watch = null;
    });
    afterEach(() => vi.useRealTimers());

    describe("the first scan-height read", () => {
      it("is empty for 2 s from mount while the read is out, then says the balance may change, then empty at the tip", () => {
        expect(HERO_FIRST_READ_QUIET_MS).toBe(2_000);
        expect(shown(pending())).toBe("");
        wait(1_900);
        expect(shown(pending())).toBe("");
        wait(200);
        expect(shown(pending())).toBe(HERO_SYNC.syncing);
        expect(shown(at())).toBe("");
      });

      it("keeps an unknown balance's caption empty for the same 2 s", () => {
        expect(shown(pending(), null)).toBe("");
        wait(2_100);
        expect(shown(pending(), null)).toBe("Syncing balance");
        expect(shown(at(), null)).toBe("");
      });

      it("times the 2 s from mount, for a timer to read again", () => {
        const w = newHeroWatch("w1");
        expect(heroQuietEnds(w, pending())).toBe(Date.now() + HERO_FIRST_READ_QUIET_MS);
        expect(heroQuietEnds(w, at())).toBeNull();
      });

      it("keeps the caveat from mount while the balance is catching up, the network is not caught up, or sync is not running", () => {
        expect(shown(pending(), catchingUp)).toBe(HERO_SYNC.syncing);
        expect(shown(pending({ networkCaughtUp: false, arrival: "syncing" }))).toBe(HERO_SYNC.syncing);
        expect(shown(pending({ running: false }))).toBe(HERO_SYNC.notStarted);
      });

      it("says it could not check once the read has failed", () => {
        expect(shown(pending({ scanPending: false, arrival: "unreadable", readFailed: true }))).toBe(HERO_SYNC.unreadable);
      });
    });

    describe("a failed read", () => {
      it("after a read at the tip, a rejected refetch says it could not check while the old value stays cached", () => {
        expect(shown(at())).toBe("");
        expect(shown(at({ readFailed: true }))).toBe(HERO_SYNC.unreadable);
        expect(shown(at())).toBe("");
      });

      it("wins over the first-read quiet and over a held new block", () => {
        expect(shown(pending({ readFailed: true }))).toBe(HERO_SYNC.unreadable);
        expect(shown(at())).toBe("");
        expect(shown(behind(TIP + 1, TIP))).toBe("");
        expect(shown(behind(TIP + 1, TIP, { readFailed: true }))).toBe(HERO_SYNC.unreadable);
        expect(shown(behind(TIP + 1, TIP))).toBe(HERO_SYNC.syncing);
      });
    });

    describe("a new block", () => {
      it("holds from a target-only announcement through header advance without restarting the timer", () => {
        const announced = at({ arrival: "syncing" });
        expect(shown(announced)).toBe(HERO_SYNC.syncing);
        expect(shown(at())).toBe("");
        expect(shown(announced)).toBe("");
        wait(HERO_NEW_BLOCK_HOLD_MS - 1);
        expect(shown(behind(TIP + 1, TIP))).toBe("");
        wait(1);
        expect(shown(behind(TIP + 1, TIP))).toBe(HERO_SYNC.syncing);
      });

      it("ends an announcement hold when the network falls behind or the checkpoint rewinds", () => {
        const announced = at({ arrival: "syncing" });
        shown(at());
        expect(shown(announced)).toBe("");
        expect(shown(behind(TIP, TIP))).toBe(HERO_SYNC.syncing);
        shown(at());
        expect(shown(announced)).toBe("");
        expect(shown(behind(TIP + 1, TIP + 1, { networkCaughtUp: true }))).toBe("");
        expect(shown(behind(TIP + 1, TIP, { networkCaughtUp: true }))).toBe(HERO_SYNC.syncing);
      });

      it("holds the line empty through one new block on a wallet seen at the tip", () => {
        expect(shown(at())).toBe("");
        expect(shown(behind(TIP + 1, TIP))).toBe("");
        wait(5_000);
        expect(shown(behind(TIP + 1, TIP))).toBe("");
        expect(shown(at({ tip: TIP + 1, scanHeight: TIP + 1 }))).toBe("");
        expect(shown(behind(TIP + 2, TIP + 1))).toBe("");
      });

      it("shows the caveat 30 s after the tip moved on a wallet stuck 2 behind", () => {
        expect(HERO_NEW_BLOCK_HOLD_MS).toBe(30_000);
        expect(shown(at())).toBe("");
        expect(shown(behind(TIP + 1, TIP))).toBe("");
        expect(heroQuietEnds(watch!, behind(TIP + 1, TIP))).toBe(Date.now() + HERO_NEW_BLOCK_HOLD_MS);
        wait(10_000);
        expect(shown(behind(TIP + 2, TIP))).toBe("");
        wait(19_900);
        expect(shown(behind(TIP + 2, TIP))).toBe("");
        wait(200);
        expect(shown(behind(TIP + 2, TIP))).toBe(HERO_SYNC.syncing);
        expect(shown(behind(TIP + 2, TIP + 1))).toBe(HERO_SYNC.syncing);
      });

      it("shows the caveat at once for a wallet first seen 2 behind and never seen at the tip", () => {
        expect(shown(behind(TIP, TIP - 2))).toBe(HERO_SYNC.syncing);
        expect(shown(behind(TIP, TIP - 1))).toBe(HERO_SYNC.syncing);
        expect(shown(at())).toBe("");
      });

      it("keeps the caveat more than 2 blocks behind, and once sync stops", () => {
        shown(at());
        expect(shown(behind(TIP + 3, TIP))).toBe(HERO_SYNC.syncing);
        shown(at({ tip: TIP + 3, scanHeight: TIP + 3 }));
        expect(shown(behind(TIP + 4, TIP + 3, { running: false }))).toBe(HERO_SYNC.stopped);
      });

      it("ends at once when the scan rewinds above birth, or resets", () => {
        shown(at());
        expect(shown(behind(TIP + 1, TIP))).toBe("");
        expect(shown(behind(TIP + 1, TIP - 500))).toBe(HERO_SYNC.syncing);
        expect(shown(behind(TIP + 1, TIP))).toBe(HERO_SYNC.syncing);
        shown(at({ tip: TIP + 1, scanHeight: TIP + 1 }));
        wait(HERO_FIRST_READ_QUIET_MS);
        expect(shown(behind(TIP + 2, TIP + 1))).toBe("");
        expect(shown(pending({ tip: TIP + 2 }))).toBe(HERO_SYNC.syncing);
      });

      it("treats a checkpoint above the tip as not at the tip, and ends a hold on it", () => {
        expect(shown(at({ scanHeight: TIP + 5 }))).toBe(HERO_SYNC.syncing);
        shown(at());
        expect(shown(behind(TIP + 1, TIP))).toBe("");
        expect(shown(behind(TIP + 1, TIP + 3))).toBe(HERO_SYNC.syncing);
      });

      it("ends at once when the tip goes down", () => {
        shown(at());
        expect(shown(behind(TIP + 2, TIP))).toBe("");
        expect(shown(behind(TIP + 1, TIP))).toBe(HERO_SYNC.syncing);
      });

      it("shows the caveat for an unknown tip while raw sync says caught up", () => {
        expect(shown(at({ tip: null }))).toBe(HERO_SYNC.syncing);
        expect(shown(at({ tip: 0, scanHeight: 0 }))).toBe(HERO_SYNC.syncing);
        shown(at());
        expect(shown(behind(TIP + 1, TIP))).toBe("");
        expect(shown(at({ tip: null }))).toBe(HERO_SYNC.syncing);
        expect(shown(behind(TIP + 1, TIP))).toBe(HERO_SYNC.syncing);
      });

      it("starts over on another wallet", () => {
        shown(at());
        expect(shown(behind(TIP + 1, TIP, { walletId: "w2" }))).toBe(HERO_SYNC.syncing);
        expect(watch!.walletId).toBe("w2");
      });

      it("never hides a balance still catching up to its birth block", () => {
        shown(at());
        expect(shown(behind(TIP + 1, TIP), catchingUp)).toBe(HERO_SYNC.syncing);
      });
    });
  });
});

describe("corePending with money arriving from another balance", () => {
  it("says it apart from what is pending in the Dash balance", () => {
    const b = { confirmed: 0, unconfirmed: 20_000_000, restoreHeld: 0, immature: 0, locked: 0, total: 20_000_000, coinjoin: 0, withheld: 0, catchingUp: false, heldUnfinished: 0, heldUnvalued: 0, heldAwaiting: false };
    const fmt = (d: number) => (d / 1e8).toFixed(2);
    expect(corePending(b, fmt, 50_000_000)).toBe(`0.20 pending${t("home.core.separator")}0.50 arriving`);
    expect(corePending({ ...b, unconfirmed: 0, total: 0 }, fmt, 50_000_000)).toBe("0.50 arriving");
    expect(corePending({ ...b, unconfirmed: 0, total: 0 }, fmt, 0)).toBe("");
  });
});

describe("Home's rows hold the whole total", () => {
  // The iOS judge's Home: Dash 7.8711, Shielded 1.1373392, and 0.0116 on its way to Shielded that the
  // total kept and no row showed.
  const pools = { core: 787_110_000, mixing: "absent", mixed: "absent", shielded: 113_733_920, platform: 0 } as const;
  const home = { total: 787_110_000 + 113_733_920 + 1_160_000, pools };

  it("puts what is on its way to a balance in that balance's row", () => {
    expect(rowFigures(home, ["core", "shielded"], { shielded: 1_160_000 })).toEqual({ figures: { core: 787_110_000, shielded: 114_893_920 }, moving: 0, movingTo: null });
  });

  it("counts what is on its way to a balance not read yet in Dash's row, as moving", () => {
    const unread = { total: 787_110_000 + 1_160_000, pools: { ...pools, shielded: "loading" as const } };
    expect(rowFigures(unread, ["core", "shielded"], { shielded: 1_160_000 })).toEqual({ figures: { core: 788_270_000 }, moving: 1_160_000, movingTo: "core" });
    expect(rowFigures({ ...unread, pools: { ...unread.pools, core: 0 }, total: 1_160_000 + 5 }, ["platform", "shielded"], { platform: 5 })).toEqual({ figures: { platform: 1_160_005 }, moving: 1_160_000, movingTo: "platform" });
  });
});

describe("a phone's balance rows while balances are still read", () => {
  const pools = (shielded: PoolReading, platform: PoolReading) => ({ core: 0, mixing: "absent" as const, mixed: "absent" as const, shielded, platform });
  const rows = POOL_ROWS.filter(({ pool }) => pool === "core" || pool === "shielded" || pool === "platform");

  it("shows no row for a balance with no figure: not read, nothing kept, or a read that failed", () => {
    expect(rowsWithFigures(rows, pools("loading", "failed")).map((r) => r.pool)).toEqual(["core"]);
    expect(rowsWithFigures(rows, pools(125_000_000, "loading")).map((r) => r.pool)).toEqual(["core", "shielded"]);
    // A kept figure from an earlier session is a figure: its row shows at once.
    expect(rowsWithFigures(rows, pools(0, 40_000_000)).map((r) => r.pool)).toEqual(["core", "shielded", "platform"]);
  });

  it("names the balances still awaiting a figure", () => {
    expect(poolsAwaitingFigure(pools("loading", "failed"))).toEqual(["shielded"]);
    expect(poolsUnread(pools("loading", "failed"))).toEqual(["platform"]);
    expect(poolsAwaitingFigure(pools(1, "loading"))).toEqual(["platform"]);
    expect(poolsAwaitingFigure({ ...pools(1, 2), mixing: "loading" })).toEqual(["mixing"]);
  });

  it("leaves a Shielded account that cannot be read out of the balances awaited", () => {
    expect(poolsAwaitingFigure(pools("loading", 40_000_000), false)).toEqual([]);
    expect(poolsAwaitingFigure(pools("loading", "loading"), false)).toEqual(["platform"]);
    expect(poolsAwaitingFigure(pools("loading", "loading"), true)).toEqual(["shielded", "platform"]);
  });

  it("gives each balance its own slot in the usual order: one awaiting its first figure is room in its place, and its row appears there", () => {
    const held = new Set<Pool>(["shielded", "platform"]);
    const room = (pool: Pool) => ({ pool, kind: "room" });
    const row = (pool: Pool) => ({ pool, kind: "row" });
    // A fresh start: only Dash has a figure; Shielded and Platform are room in their own slots.
    expect(bandLayout(["core"], held, pools("loading", "loading"), true, 0)).toEqual({ strip: [row("core"), room("shielded"), room("platform")], room: 0, slots: 3 });
    // Platform reads first: its row appears in its own slot, under Shielded's room.
    expect(bandLayout(["core", "platform"], held, pools("loading", 40_000_000), false, 3)).toEqual({ strip: [row("core"), room("shielded"), row("platform")], room: 0, slots: 3 });
    // Shielded reads next: its row takes its own room; Platform stays where it was.
    expect(bandLayout(["core", "shielded", "platform"], held, pools(125_000_000, 40_000_000), false, 3)).toEqual({ strip: [row("core"), row("shielded"), row("platform")], room: 0, slots: 3 });
    // A read that failed keeps its slot, as a row with no figure.
    expect(bandLayout(["core", "shielded"], held, pools(125_000_000, "failed"), false, 3).strip[2]).toEqual({ pool: "platform", kind: "failed" });
  });

  it("a held balance that reads zero is a zero row, wherever it sits, and one balance's slots stay rows", () => {
    const held = new Set<Pool>(["shielded", "platform"]);
    expect(bandLayout(["core", "platform"], held, pools(0, 40_000_000), false, 3).strip).toEqual([
      { pool: "core", kind: "row" },
      { pool: "shielded", kind: "zero" },
      { pool: "platform", kind: "row" },
    ]);
    expect(bandLayout(["core", "shielded"], held, pools(125_000_000, 0), false, 3).strip.at(-1)).toEqual({ pool: "platform", kind: "zero" });
    // One balance with a held view: Dash at zero and Platform at zero are drawn as zero rows; the band keeps its rows.
    expect(bandLayout(["shielded"], held, { ...pools(125_000_000, 0), core: 0 }, true, 3)).toEqual({
      strip: [{ pool: "core", kind: "zero" }, { pool: "shielded", kind: "row" }, { pool: "platform", kind: "zero" }],
      room: 0,
      slots: 3,
    });
  });

  it("a balance the rows leave out keeps its own figure: a positive Dash balance is never drawn as zero", () => {
    const held = new Set<Pool>(["shielded", "platform"]);
    // Dash alone with nothing pending has no row of its own, but its slot shows what it holds.
    const dashAlone = { ...pools(0, 0), core: 3_039_000_000 };
    expect(bandLayout([], held, dashAlone, true, 0).strip).toEqual([
      { pool: "core", kind: "figure" },
      { pool: "shielded", kind: "zero" },
      { pool: "platform", kind: "zero" },
    ]);
    // Only a reading of exactly zero is a zero row.
    expect(bandLayout([], held, { ...dashAlone, core: 0 }, true, 0).strip[0]).toEqual({ pool: "core", kind: "zero" });
  });

  it("with nothing held, the strip is its rows, and one balance draws none and keeps no room", () => {
    expect(bandLayout(["core", "shielded"], new Set(), pools(125_000_000, 0), false, 0)).toEqual({
      strip: [{ pool: "core", kind: "row" }, { pool: "shielded", kind: "row" }],
      room: 0,
      slots: 2,
    });
    expect(bandLayout(["shielded"], new Set(), pools(125_000_000, 0), true, 0)).toEqual({ strip: [], room: 0, slots: 0 });
  });
});

describe("the hidden mark after a figure that is not final", () => {
  it("says the hero line's words when the line names something other than a sync running", () => {
    expect(syncMark(HERO_SYNC.offline)).toBe("No connection");
    expect(syncMark(HERO_SYNC.stopped)).toBe("Sync stopped");
    expect(syncMark(HERO_SYNC.unreadable)).toBe("Can't check sync");
    expect(syncMark(HERO_SYNC.notStarted)).toBe("Not synced yet");
  });

  it("says syncing while the wallet syncs, and where a row's own sync is the reason", () => {
    expect(syncMark(HERO_SYNC.syncing)).toBe("syncing");
    expect(syncMark(HERO_SYNC.unknownSyncing)).toBe("syncing");
    expect(syncMark("")).toBe("syncing");
    expect(syncMark(HERO_SYNC.stopped, true)).toBe("syncing");
    expect(syncMark(HERO_SYNC.offline, true)).toBe("syncing");
  });
});
