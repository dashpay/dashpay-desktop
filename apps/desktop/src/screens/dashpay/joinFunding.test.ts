import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { clearMocks } from "@tauri-apps/api/mocks";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { PendingShield, Utxo } from "../../api/generated/types";
import { QUERY_DEFAULTS } from "../../api/queryDefaults";
import { BackendContext, keys } from "../../api/queries";
import { IpcBackend } from "../../api/tauri";
import { device } from "../../app/device";
import { DEFAULT_PREFS, ui } from "../../app/ui";
import { resetWizards, wizardFor } from "../../dashpay/wizard";
import { installFixture } from "../../fixture";
import { fundFor } from "../../platform/fund";
import { shieldArrivals, shieldSending } from "../../shielded/arrivals";
import { resetShielded, shieldedFor } from "../../shielded/flow";
import { LATE_MS, NEEDS_USER_RECHECK_MS, pendingFinisherFor, resetPendingFinishers } from "../../transfer/pendingFinish";
import { FIXTURE_WALLET_ID as walletId } from "../../fixture/scenarios";
import { appError } from "../../onboarding/testWorld";
import { JoinDashPayPage } from "./JoinDashPay";

// The Join page and the payment step over the fixture's engine and the app's own query settings: what
// a wallet short of a username's price is told, as each balance is held, unread, refused or failed.

vi.mock("react", async (original) => {
  const react = await original<typeof import("react")>();
  const useSyncExternalStore: typeof react.useSyncExternalStore = (subscribe, get) => react.useSyncExternalStore(subscribe, get, get);
  return { ...react, default: { ...react, useSyncExternalStore }, useSyncExternalStore };
});

/** What each button drawn last does when it is pressed, by its test id. */
const press = vi.hoisted(() => new Map<string, () => void>());
vi.mock("../../components/basics", async (original) => {
  const basics = await original<typeof import("../../components/basics")>();
  const DashButton: typeof basics.DashButton = (props) => {
    press.set((props as { "data-testid"?: string })["data-testid"] ?? "", () => props.onClick?.({} as never));
    return basics.DashButton(props);
  };
  return { ...basics, DashButton };
});

/** A phone draws the phone layout. */
vi.mock("../../app/layout", async (original) => {
  const { device } = await import("../../app/device");
  return { ...(await original<typeof import("../../app/layout")>()), useCompact: () => device.info.mobile };
});

const HELD = { held: [{ activityId: "h", transition: "1".repeat(64), credits: "30000000000" }], heldCredits: "30000000000" };
const NO_SHIELDED = { balance: "0", notes: undefined, activity: [] };
const SCANNING = { ...NO_SHIELDED, ready: false, scanning: true };

const coin = (amount: number, over: Partial<Utxo> = {}): Utxo => ({
  outpoint: { txid: "7a".repeat(32), vout: 0 }, address: "yXbH3JxbVWgEzq6aZDyEbNQx5PtUfZvvXZ", amount, confirmations: 6, blockHeight: 1, timestamp: 1, instantLocked: true, chainLocked: true,
  userLocked: false, reserved: false, label: null, isChange: false, isCoinbase: false, coinjoinDenominated: false, coinjoinRounds: null, coinjoinAccount: false, spendable: true, assetLockSpendable: true, excluded: null,
  pendingUnproven: false, dustLocked: false, masternodeHeld: false, receivedUnconfirmed: false, ...over,
});
const LOCKED = { userLocked: true, spendable: false, assetLockSpendable: false } as const;
const UNSEEN = { confirmations: 0, blockHeight: null, instantLocked: false, chainLocked: false, spendable: false, assetLockSpendable: false } as const;

function start(scenario: "empty" | "empty-activity" | "dashpay-no-username", shielded: Record<string, unknown> = {}, opened: "open" | "again" = "open", network?: "mainnet") {
  vi.stubGlobal("window", globalThis);
  const fixture = installFixture({ scenario, network });
  const { world } = fixture;
  Object.assign(world.pending.shielded!, shielded);
  const backend = new IpcBackend("fixture");
  // A static render draws a page just opened: `open` keeps a failed read as a page already open does.
  const client = new QueryClient({ defaultOptions: { ...QUERY_DEFAULTS, queries: { ...QUERY_DEFAULTS.queries, retryOnMount: opened === "again" } } });
  const page = () =>
    renderToStaticMarkup(createElement(QueryClientProvider, { client }, createElement(BackendContext.Provider, { value: backend }, createElement(JoinDashPayPage, { walletId, network: world.launch.network }))));
  const queries = () => client.getQueryCache().getAll();
  const asked = (q: ReturnType<typeof queries>[number]) => (q.options as { enabled?: unknown }).enabled !== false;
  /** Every read the page asks for, until it asks for no more; `held`: but the reads of that kind. */
  const settled = async (held?: string) => {
    for (;;) {
      for (const q of queries()) if (!asked(q)) client.getQueryCache().remove(q);
      const html = page();
      const due = queries().filter((q) => asked(q) && q.state.dataUpdateCount + q.state.errorUpdateCount === 0 && q.queryKey[1] !== held);
      if (due.length === 0) return html;
      await Promise.all(due.map((q) => q.fetch().catch(() => undefined)));
    }
  };
  const quotes = () => queries().filter((q) => q.queryKey[0] === "dashpay" && q.queryKey[1] === "quote");
  const dash = (coins: Utxo[], confirmed: number, unconfirmed = 0) => {
    const w = world.wallets[0];
    w.coins = coins;
    w.summary = { ...w.summary, balances: { ...w.summary.balances!, confirmed, unconfirmed, total: confirmed + unconfirmed } };
  };
  const finisher = pendingFinisherFor(walletId, { shielded: shieldedFor(backend, walletId), platform: fundFor(backend, walletId) });
  /** The app's own reading of the moves into Shielded still open (`PendingTransfersDriver`). */
  const shields = (...open: Partial<PendingShield>[]) => {
    world.pending.shielded!.pendingShields = open.map((s, i) => ({ txid: `${i}`.repeat(64), duffs: 5_000_000, proved: true, consumptionUnknown: false, ...s }));
    finisher.update({ shields: world.pending.shielded!.pendingShields, funds: null, shieldReady: false });
  };
  const reread = async (part: string) => {
    await new Promise((r) => setTimeout(r, 5));
    await Promise.all(queries().filter((q) => q.queryKey[0] === "dashpay" && JSON.stringify(q.queryKey).includes(part)).map((q) => q.fetch().catch(() => undefined)));
  };
  const step = (identityOnly = false) => wizardFor(backend, walletId).begin({ kind: "core", identityOnly }, "source");
  return { world, backend, client, page, settled, quotes, dash, step, finisher, shields, reread };
}

const has = (html: string, id: string) => html.includes(`data-testid="${id}"`);
const tag = (html: string, id: string) => html.match(new RegExp(`<[^>]*data-testid="${id}"[^>]*>`))?.[0] ?? "";
const off = (html: string, id: string) => / (aria-)?disabled(=|>| )/.test(tag(html, id));
const kind = (html: string) => tag(html, "registration-pay-with").match(/data-kind="([^"]+)"/)?.[1];

const TXID = "0".repeat(64);
const waits = (html: string) => has(html, "join-create") && !off(html, "join-create") && !has(html, "join-shortfall");

beforeEach(() => {
  resetWizards();
  resetPendingFinishers();
  resetShielded();
  ui.set({ route: "joinDashPay", invitation: null, discreet: false });
});
afterEach(() => {
  clearMocks();
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

describe("A: Shielded funds held or not scanned yet are waited for, never passed over for a public payment", () => {
  for (const [name, shielded, says] of [
    ["held by an earlier payment", { ...NO_SHIELDED, ...HELD }, "held by an earlier payment"],
    ["not scanned yet", SCANNING, "still syncing"],
  ] as const)
    it(name, async () => {
      const app = start("empty", shielded);
      app.step();
      const html = await app.settled();
      expect(kind(html)).toBe("tip");
      expect(html).toContain(says);
      expect(has(html, "privacy-advanced")).toBe(true);
      expect(has(html, "pay-with-platform")).toBe(false);
      expect(has(html, "privacy-shield-first")).toBe(false);
    });

  it("Platform as the one balance that can pay says the payment is public, for a username and an identity", async () => {
    for (const identityOnly of [false, true]) {
      resetWizards();
      const app = start("empty", NO_SHIELDED);
      wizardFor(app.backend, walletId).begin({ kind: "core", identityOnly }, "source");
      const html = await app.settled();
      expect(has(html, "pay-with-platform")).toBe(true);
      expect(html).toContain("This payment will be public");
      clearMocks();
    }
  });
});

describe("B: with Platform empty too, held or unscanned Shielded funds ask for no Dash", () => {
  for (const [name, shielded] of [["held", { ...NO_SHIELDED, ...HELD }], ["not scanned yet", SCANNING]] as const)
    it(name, async () => {
      const app = start("empty-activity", shielded);
      const html = await app.settled();
      expect(has(html, "join-create")).toBe(true);
      expect(off(html, "join-create")).toBe(false);
      expect(has(html, "join-shortfall")).toBe(false);
      expect(has(html, "join-shielded-readiness")).toBe(true);
      app.step();
      const step = await app.settled();
      expect(kind(step)).toBe("tip");
      expect(has(step, "registration-receive")).toBe(false);
    });

  it("a hold too small to help still asks", async () => {
    const html = await start("empty-activity", { ...NO_SHIELDED, held: [{ ...HELD.held[0], credits: "1000000" }], heldCredits: "1000000" }).settled();
    expect(has(html, "join-receive")).toBe(true);
  });
});

describe("C: Dash the wallet has but this cannot spend is named, on the page and the step", () => {
  for (const [name, coins, says] of [
    ["locked", [coin(5_000_000, LOCKED)], "0.05 tDASH locked"],
    ["reserved", [coin(5_000_000, { reserved: true, spendable: false, assetLockSpendable: false })], "0.05 tDASH reserved"],
  ] as const)
    it(name, async () => {
      const app = start("empty-activity");
      app.dash([...coins], 5_000_000);
      const html = await app.settled();
      expect(html).toContain(`Your Dash can’t be used for this yet: ${says}.`);
      expect(has(html, "join-receive")).toBe(false);
      expect(off(html, "join-create")).toBe(true);
      app.step();
      const step = await app.settled();
      expect(step).toContain(`Your Dash can’t be used for this yet: ${says}.`);
      expect(has(step, "registration-receive")).toBe(false);
    });

  const line = (html: string) => html.match(/data-testid="join-shortfall">([^<]*)</)?.[1]?.replaceAll("&#x27;", "'");
  const mixed = (amount: number, over: Partial<Utxo> = {}) =>
    coin(amount, { coinjoinAccount: true, coinjoinDenominated: true, coinjoinRounds: 4, assetLockSpendable: false, ...over });

  it("offers the same move on Join and the payment step when the sweep covers the price", async () => {
    const app = start("empty-activity");
    app.dash([mixed(10_000_100)], 10_000_100);
    const text = "Only unmixed Dash can pay for a username. Move mixed Dash back to your Dash wallet first.";
    const html = await app.settled();
    expect(line(html)).toBe(text);
    expect(has(html, "join-move")).toBe(true);
    app.step();
    const step = await app.settled();
    expect(step).toContain(`data-testid="registration-no-funds">${text}<`);
    expect(has(step, "registration-move")).toBe(true);
  });

  it.each([1, 4])("explains a restored ordinary denomination after %i rounds without offering a CoinJoin sweep", async (rounds) => {
    const app = start("empty-activity");
    const restored = mixed(10_000_100, { coinjoinAccount: false, coinjoinRounds: rounds });
    app.world.coinjoin.restoredOutpoints = [`${restored.outpoint.txid}:0`];
    app.dash([restored], restored.amount);
    const html = await app.settled();
    expect(line(html)).toBe("Only unmixed Dash can pay for a username. Add about 0.031 tDASH that isn't mixed.");
    expect(has(html, "join-receive")).toBe(true);
  });

  it.each(["pending", "locked", "reserved"])("does not wait for a %s denomination on an ordinary address that cannot fund registration", async (state) => {
    const app = start("empty-activity");
    const hold = state === "pending" ? UNSEEN : state === "locked" ? LOCKED : { reserved: true, spendable: false };
    const restored = mixed(10_000_100, { coinjoinAccount: false, ...hold });
    const key = `${restored.outpoint.txid}:0`;
    app.world.coinjoin.restoredOutpoints = [key];
    if (restored.reserved) app.world.coinjoin.heldOutpoints = [key];
    app.dash([restored], state === "pending" ? 0 : restored.amount, state === "pending" ? restored.amount : 0);
    const html = await app.settled();
    expect(line(html)).toBe("Only unmixed Dash can pay for a username. Add about 0.031 tDASH that isn't mixed.");
    expect(has(html, "join-receive")).toBe(true);
  });

  it.each([
    [2_056_000, "join-receive"],
    [2_075_289, "join-receive"],
    [2_075_290, "join-move"],
  ])("checks the sweep fee and the new funding input at %i unmixed duffs", async (plain, action) => {
    const app = start("empty-activity");
    app.dash([mixed(1_000_010), coin(plain, { outpoint: { txid: "81".repeat(32), vout: 0 } })], plain + 1_000_010);
    const html = await app.settled();
    expect(line(html)).toContain("Only unmixed Dash can pay for a username.");
    expect(has(html, action)).toBe(true);
  });

  it.each(["mixing", "plan failed", "unconfirmed", "unconfirmed change"] as const)("waits for mixed Dash when %s, even with balances hidden", async (state) => {
    const app = start("empty-activity");
    const pending = state.startsWith("unconfirmed");
    const coin = state === "unconfirmed change"
      ? mixed(10_000_000, { ...UNSEEN, coinjoinDenominated: false, coinjoinRounds: 0, isChange: true })
      : mixed(10_000_100, pending ? UNSEEN : {});
    app.dash([coin], pending ? 0 : coin.amount, pending ? coin.amount : 0);
    if (state === "mixing") {
      app.world.coinjoin.settings.enabled = true;
      app.world.coinjoin.mixers[walletId] = {
        state: "mixing", status: { kind: "idle" }, stopReason: null, sessions: [], queueSize: 0,
        progress: { overallPercent: 50, denominatedPercent: 100, partiallyMixedPercent: 50, mixedPercent: 50, averageRounds: 2 },
      };
    }
    const plan = vi.spyOn(app.backend, "mixedCoinsSweepPlan");
    if (state === "plan failed") plan.mockRejectedValue(appError("internal"));
    const reason = pending ? "pending" : "in CoinJoin";
    const text = "Only unmixed Dash can pay for a username. Your Dash can’t be used for this yet: ";
    const html = await app.settled();
    expect(line(html)).toBe(text + "0.10 tDASH " + reason + ".");
    expect(off(html, "join-create")).toBe(true);
    expect(plan).toHaveBeenCalledTimes(state === "plan failed" ? 1 : 0);
    ui.set({ discreet: true });
    expect(line(await app.settled())).toBe(text + "#.## " + reason + ".");
    app.step();
    const step = await app.settled();
    expect(step).toContain(`data-testid="registration-no-funds">${text}#.## ${reason}.<`);
    expect(off(step, "registration-next")).toBe(true);
  });

  it("asks for the shortfall when a tiny lock and all the mixed Dash would still fall short", async () => {
    const app = start("empty-activity");
    app.dash([mixed(1_000_010), coin(1_000, { ...LOCKED, outpoint: { txid: "81".repeat(32), vout: 0 } })], 1_001_010);
    const html = await app.settled();
    expect(line(html)).toBe("Only unmixed Dash can pay for a username. Add about 0.031 tDASH that isn't mixed.");
    expect(has(html, "join-receive")).toBe(true);
  });

  it("waits for an incoming payment that covers the price together with a move", async () => {
    const app = start("empty-activity");
    const arriving = coin(2_100_000, { ...UNSEEN, outpoint: { txid: "81".repeat(32), vout: 0 } });
    app.dash([mixed(1_000_010), arriving], 1_000_010, arriving.amount);
    const html = await app.settled();
    expect(line(html)).toContain("0.021 tDASH pending.");
    expect(off(html, "join-create")).toBe(true);
  });

  it.each(["locked", "reserved"])("a %s mixed coin waits instead of offering a move", async (reason) => {
    const app = start("empty-activity");
    const held = mixed(10_000_100, reason === "locked" ? LOCKED : { reserved: true, spendable: false });
    if (held.reserved) app.world.coinjoin.heldOutpoints = [`${held.outpoint.txid}:0`];
    app.dash([held], held.amount);
    const html = await app.settled();
    expect(line(html)).toContain("Your Dash can’t be used for this yet:");
    expect(line(html)).toContain("Only unmixed Dash can pay for a username.");
    expect(off(html, "join-create")).toBe(true);
  });

  it.each([
    [5_000_000, "locked"],
    [1_000, "locked"],
    [5_000_000, "reserved"],
  ] as const)("waits for a plain %i-duff %s coin even with enough movable Dash", async (amount, reason) => {
    const app = start("empty-activity");
    const held = coin(amount, { outpoint: { txid: "81".repeat(32), vout: 0 }, userLocked: reason === "locked", reserved: reason === "reserved", assetLockSpendable: false, spendable: false });
    app.dash([mixed(10_000_100), held], 10_000_100 + amount);
    const html = await app.settled();
    expect(line(html)?.replace(/[\u2066-\u2069]/g, "")).toContain(`${amount === 1_000 ? "&lt;0.0001" : "0.05"} tDASH ${reason}.`);
    expect(off(html, "join-create")).toBe(true);
    expect(has(html, "join-move")).toBe(false);
    app.step();
    expect(await app.settled()).toContain(`data-testid="registration-no-funds">${line(html)}<`);
  });

  it.each([true, false])("counts movable CoinJoin change, with a locked denomination %s", async (locked) => {
    const app = start("empty-activity");
    const change = coin(10_000_000, { coinjoinAccount: true, coinjoinRounds: 0, assetLockSpendable: false, outpoint: { txid: "81".repeat(32), vout: 0 } });
    app.dash(locked ? [change, mixed(1_000_010, LOCKED)] : [change], locked ? 11_000_010 : 10_000_000);
    const html = await app.settled();
    expect(line(html)).toContain("Move mixed Dash back to your Dash wallet first.");
    expect(has(html, "join-move")).toBe(true);
  });

  it("keeps the move button and its explanation while checking the plan again", async () => {
    const app = start("empty-activity");
    app.dash([mixed(10_000_100)], 10_000_100);
    const before = await app.settled();
    const plan = app.client.getQueryCache().getAll().find((q) => q.queryKey.includes("registrationMove"))!;
    const again = plan.fetch();
    expect(plan.state.fetchStatus).toBe("fetching");
    const during = app.page();
    await again;
    expect(line(during)).toBe(line(before));
    expect(has(during, "join-move")).toBe(true);
  });

  it("a move that would pay out a denomination pays a duff less, which funds the asset lock", async () => {
    const app = start("empty-activity");
    const change = coin(10_000_100 + 34_000 - 1_000_010, { coinjoinAccount: true, coinjoinRounds: 0, outpoint: { txid: "81".repeat(32), vout: 0 } });
    app.dash([mixed(1_000_010), change], 10_034_100);
    const html = await app.settled();
    expect(has(html, "join-move")).toBe(true);
    expect(line(html)).toContain("Move mixed Dash back to your Dash wallet first.");
  });

  // Of 59,100 duffs 39,900 arrive, and a lock pays 14,900 to take them.
  it.each([
    ["three coins too small to return", 25_000, [14_800, 14_800, 14_800], {}, false],
    ["all that arrives", 25_000, [59_100], {}, true],
    ["a duff more than arrives", 25_001, [59_100], {}, false],
    ["a locked coin", 25_000, [59_100], LOCKED, true],
    ["a locked coin too small to return", 25_000, [30_000], LOCKED, false],
  ])("waits for Dash in CoinJoin only where enough of it can return: %s", async (_, short, amounts, held, returns) => {
    const app = start("empty-activity");
    const inCoinJoin = amounts.map((amount, vout) => coin(amount, { coinjoinAccount: true, coinjoinRounds: 0, assetLockSpendable: false, outpoint: { txid: "82".repeat(32), vout }, ...held }));
    // The move itself can't be planned.
    app.dash([coin(3_041_200 - short, { outpoint: { txid: "81".repeat(32), vout: 0 } }), ...inCoinJoin], 3_065_600);
    vi.spyOn(app.backend, "mixedCoinsSweepPlan").mockRejectedValue(appError("internal"));
    const html = await app.settled();
    expect(has(html, "join-receive")).toBe(!returns);
    expect(line(html)).toContain(returns ? "can’t be used for this yet:" : "Add about");
  });

  it("a hidden shortfall says the full price, while a visible one says only what to add", async () => {
    const app = start("empty-activity");
    app.dash([mixed(1_000_010), coin(1_500_000, { outpoint: { txid: "81".repeat(32), vout: 0 } })], 2_500_010);
    expect(line(await app.settled())).toBe("Only unmixed Dash can pay for a username. Add about 0.016 tDASH that isn't mixed.");
    ui.set({ discreet: true });
    expect(line(await app.settled())).toBe("Only unmixed Dash can pay for a username. You need about 0.031 tDASH that isn't mixed.");
  });

  it("the payment step for an identity explains the same move without naming a username", async () => {
    const app = start("empty-activity");
    app.dash([mixed(10_000_100)], 10_000_100);
    app.step(true);
    const step = await app.settled();
    expect(step).toContain('data-testid="registration-no-funds">Only unmixed Dash can pay for an identity. Move mixed Dash back to your Dash wallet first.<');
  });

  it("a coin mixing holds, once on a phone: too little stays too little", async () => {
    const { mobile } = device.info;
    device.info.mobile = true;
    try {
      const app = start("empty-activity");
      const held = coin(1_600_000, { coinjoinRounds: 0, reserved: true, spendable: false, assetLockSpendable: false });
      app.dash([held], 1_600_000);
      app.world.coinjoin.heldOutpoints = [`${held.outpoint.txid}:${held.outpoint.vout}`];
      const html = await app.settled();
      expect(html).toContain("to create a username.");
      expect(has(html, "join-receive")).toBe(true);
    } finally {
      device.info.mobile = mobile;
    }
  });

  it("too little even so: what to add", async () => {
    const app = start("empty-activity");
    app.dash([coin(500_000, LOCKED)], 500_000);
    expect(await app.settled()).toContain("Add about 0.031 tDASH to create a username.");
  });
});

describe("D: only Dash a registration can spend once it confirms is arriving", () => {
  const ARRIVING = '<span data-testid="join-shortfall">Your Dash is arriving.';

  it("the wallet's own change coming back is", async () => {
    const app = start("empty-activity");
    app.dash([coin(5_000_000, { ...UNSEEN, isChange: true })], 5_000_000);
    expect(await app.settled()).toContain(ARRIVING);
  });

  it("an unconfirmed CoinJoin coin is not", async () => {
    const app = start("empty-activity");
    app.dash([coin(10_000_100, { ...UNSEEN, coinjoinDenominated: true })], 0, 10_000_100);
    const html = await app.settled();
    expect(html).not.toMatch(/data-testid="join-shortfall"[^>]*>Your Dash is arriving/);
  });
});

describe("E: reading a refused quote again changes nothing on screen", () => {
  it("the page and the step", async () => {
    const app = start("empty-activity");
    const before = await app.settled();
    expect(has(before, "join-receive")).toBe(true);
    let answer = () => {};
    const out = new Promise<void>((r) => (answer = r));
    const quote = app.backend.registrationQuote.bind(app.backend);
    app.backend.registrationQuote = async (...args) => (await out, quote(...args));
    const again = app.quotes().map((q) => q.fetch().catch(() => undefined));
    expect(app.quotes().filter((q) => q.state.fetchStatus === "fetching").length).toBeGreaterThanOrEqual(3);
    expect(app.page()).toBe(before);
    app.step();
    const step = app.page();
    expect(kind(step)).toBe("short");
    expect(has(step, "registration-receive")).toBe(true);
    answer();
    await Promise.all(again);
    expect(app.page()).toBe(step);
  });

  it("the page opened again", async () => {
    const app = start("empty-activity", {}, "again");
    const before = await app.settled();
    app.backend.registrationQuote = () => new Promise(() => {});
    expect(has(before, "join-receive")).toBe(true);
    expect(app.page()).toBe(before);
  });

  it("a refused Shielded quote", async () => {
    const app = start("empty-activity", { spendsAvailable: false });
    const before = await app.settled();
    app.backend.registrationQuote = () => new Promise(() => {});
    for (const q of app.quotes()) void q.fetch();
    expect(app.page()).toBe(before);
  });
});

describe("F: a Platform read that failed says nothing about the balance", () => {
  const failPlatform = (app: ReturnType<typeof start>) => {
    const quote = app.backend.registrationQuote.bind(app.backend);
    app.backend.registrationQuote = async (id, request) => {
      if (request.funding.kind === "platformAddresses") throw appError("platform.unavailable");
      return quote(id, request);
    };
  };

  it("with none before it, no Dash is asked for, and the step says Platform did not answer", async () => {
    const app = start("empty-activity");
    failPlatform(app);
    const html = await app.settled();
    expect(has(html, "join-create")).toBe(true);
    expect(has(html, "join-shortfall")).toBe(false);
    app.step();
    const step = await app.settled();
    expect(has(step, "registration-receive")).toBe(false);
    expect(step).toContain("Dash Platform did not answer. Try again.");
  });

  it("with an answer before it, that one stands", async () => {
    for (const [scenario, shown] of [["empty", "join-create"], ["empty-activity", "join-receive"]] as const) {
      const app = start(scenario, NO_SHIELDED);
      const before = await app.settled();
      expect(has(before, shown)).toBe(true);
      failPlatform(app);
      await Promise.all(app.quotes().map((q) => q.fetch().catch(() => undefined)));
      expect(app.page()).toBe(before);
      clearMocks();
    }
  });
});

describe("a Shielded read that failed says nothing about the balance", () => {
  const failShielded = (app: ReturnType<typeof start>) => {
    const quote = app.backend.registrationQuote.bind(app.backend);
    app.backend.registrationQuote = async (id, request) => {
      if (request.funding.kind === "shielded") throw appError("platform.unavailable");
      return quote(id, request);
    };
    return () => (app.backend.registrationQuote = quote);
  };

  for (const network of [undefined, "mainnet"] as const)
    it(`with none before it, no Dash is asked for, and the step says it was not read${network ? ", on mainnet" : ""}`, async () => {
      const app = start("empty-activity", {}, "open", network);
      failShielded(app);
      const html = await app.settled();
      expect(has(html, "join-create")).toBe(true);
      expect(off(html, "join-create")).toBe(false);
      for (const id of ["join-receive", "join-shortfall", "join-shielded-readiness"]) expect(has(html, id)).toBe(false);
      app.step();
      const step = await app.settled();
      expect(kind(step)).toBe("sources");
      expect(has(step, "pay-with-shielded")).toBe(true);
      expect(has(step, "registration-receive")).toBe(false);
      expect(off(step, "registration-next")).toBe(true);
      expect(step).toContain("Dash Platform did not answer. Try again.");
    });

  it("with an answer before it, that one stands", async () => {
    const app = start("empty-activity");
    const before = await app.settled();
    expect(has(before, "join-receive")).toBe(true);
    failShielded(app);
    await Promise.all(app.quotes().map((q) => q.fetch().catch(() => undefined)));
    expect(app.page()).toBe(before);
  });
});

describe("Platform can't be read until the Dash network has synced far enough to check its answers", () => {
  const unchecked = (app: ReturnType<typeof start>) => {
    const { status } = app.world.dashpay;
    const quote = app.backend.registrationQuote.bind(app.backend);
    app.world.dashpay.status = { kind: "noIdentity", reason: "waitingForSync" };
    app.backend.registrationQuote = (w, r) => (r.funding.kind === "platformAddresses" ? Promise.reject(appError("platform.context_unavailable")) : quote(w, r));
    return async () => {
      app.world.dashpay.status = status;
      await app.client.getQueryCache().find({ queryKey: keys.dashpayStatus(walletId) })!.fetch();
    };
  };

  it("the page of an identity without a username waits for its registrations, and speaks of no sync", async () => {
    const app = start("dashpay-no-username", NO_SHIELDED);
    const html = await app.settled("registrations");
    expect(off(html, "join-create")).toBe(true);
    expect(has(html, "join-waiting")).toBe(false);
    expect(has(await app.settled(), "join-create")).toBe(false);
  });

  it("the page waits for the sync, and that refusal never counts as too little", async () => {
    const app = start("empty-activity", NO_SHIELDED);
    const synced = unchecked(app);
    const html = await app.settled();
    expect(has(html, "join-waiting")).toBe(true);
    expect(has(html, "join-shortfall")).toBe(false);
    expect(has(html, "join-receive")).toBe(false);
    expect(off(html, "join-identity-only")).toBe(true);
    await synced();
    expect(waits(await app.settled())).toBe(true);
  });

  it("nor in the step, where nothing can be picked meanwhile", async () => {
    const app = start("empty-activity", NO_SHIELDED);
    unchecked(app);
    app.step();
    const html = await app.settled();
    expect(kind(html)).toBe("sources");
    expect(has(html, "registration-receive")).toBe(false);
    expect(off(html, "registration-next")).toBe(true);
  });

  it("a wallet not looked through yet says it waits for the network, and offers no username", async () => {
    const app = start("empty-activity", NO_SHIELDED);
    app.world.dashpay.status = { kind: "startupIncomplete", startup: "waitingForNetwork" };
    app.world.sync = { ...app.world.sync, caughtUp: false, activePhase: "masternodes", phases: app.world.sync.phases.map((p) => (p.phase === "masternodes" ? { ...p, done: false } : p)) };
    const html = await app.settled();
    expect(html).toContain("Waiting for the Dash network");
    expect(has(html, "join-create") || has(html, "join-receive")).toBe(false);
    expect(app.quotes().filter((q) => q.state.dataUpdateCount + q.state.errorUpdateCount > 0)).toEqual([]);
  });
});

describe.each([true, false])("on mainnet, where Platform cannot pay, with Shielded on: %s, the payment step of a wallet still syncing", (shieldedRegistration) => {
  beforeEach(() => ui.set({ prefs: { ...DEFAULT_PREFS, experimentalOverrides: { mainnet: { shieldedRegistration } } } }));
  afterEach(() => ui.set({ prefs: DEFAULT_PREFS }));

  const after = {
    "no Dash": { coins: [], username: "Add about 0.031 DASH to create a username.", identity: "You need at least 0.031 DASH to create this identity.", button: "registration-receive" },
    "Dash arriving": { coins: [coin(3_100_000, UNSEEN)], username: "Your Dash is arriving.", identity: "0.031 DASH is still confirming.", button: "registration-next" },
    enough: { coins: [coin(3_100_000)], username: null, identity: null, button: null },
  } as const;

  for (const phone of [false, true])
    for (const identityOnly of [false, true])
      for (const [name, { coins, button, ...line }] of Object.entries(after))
        it(`${name}, ${identityOnly ? "an identity alone" : "a username"}, on a ${phone ? "phone" : "window"}`, async () => {
          const { mobile } = device.info;
          device.info.mobile = phone;
          try {
            const app = start("empty-activity", {}, "open", "mainnet");
            const { status } = app.world.dashpay;
            app.world.dashpay.status = { kind: "noIdentity", reason: "waitingForSync" };
            const wizard = wizardFor(app.backend, walletId);
            if (identityOnly) app.step(true);
            else {
              wizard.begin({ kind: "core" }, "name", true);
              wizard.setLabel("alice");
              wizard.next();
            }
            const waiting = await app.settled();
            expect(kind(waiting)).toBe("short");
            expect(waiting).toContain(`data-testid="registration-no-funds">${identityOnly ? "Wait for sync to finish before creating your identity." : "You can create a username once the wallet has synced."}`);
            expect(has(waiting, "registration-receive")).toBe(false);
            expect(tag(waiting, "registration-next")).toContain('aria-disabled="true"');
            press.get("registration-next")!();
            expect([wizard.step, ui.get().route]).toEqual(["source", "joinDashPay"]);

            app.world.dashpay.status = status;
            app.dash([...coins], 0);
            app.client.clear();
            const synced = await app.settled();
            const says = identityOnly ? line.identity : line.username;
            if (button === null) {
              // A phone that asks for no name first pays from the Dash wallet by itself; else the step says to shield first.
              expect(kind(synced)).toBe(phone && identityOnly ? "auto" : shieldedRegistration ? "tip" : "sources");
              expect(has(synced, "registration-receive")).toBe(false);
              return;
            }
            expect(synced).toContain(`data-testid="registration-no-funds">${says}`);
            expect(has(synced, button)).toBe(true);
            expect(off(synced, button)).toBe(button === "registration-next");
          } finally {
            device.info.mobile = mobile;
          }
        });
});

describe("G: the button waits for the reads that decide what it is", () => {
  it("and may be pressed only then", async () => {
    const app = start("empty-activity");
    const quote = app.backend.registrationQuote.bind(app.backend);
    app.backend.registrationQuote = () => new Promise(() => {});
    await Promise.race([app.settled(), new Promise((r) => setTimeout(r, 300))]);
    const waiting = app.page();
    expect(has(waiting, "join-create")).toBe(true);
    expect(off(waiting, "join-create")).toBe(true);
    expect(has(waiting, "join-shortfall")).toBe(false);
    app.backend.registrationQuote = quote;
    app.client.clear();
    const html = await app.settled();
    expect(off(html, "join-receive")).toBe(false);
  });
});

describe("Dash on its way into Shielded counts as Shielded that waits", () => {

  it("while the move is open: the page keeps Create username, and the step says what it waits for", async () => {
    const app = start("empty-activity");
    app.shields({});
    expect(waits(await app.settled())).toBe(true);
    app.step();
    const step = await app.settled();
    expect(kind(step)).toBe("tip");
    expect(step).toContain("Your Dash is on its way to Shielded. You can pay with it a few hours after it arrives.");
    for (const id of ["registration-receive", "privacy-shield-first", "privacy-without"]) expect(has(step, id)).toBe(false);
  });

  it("also at the user's Finish, before its proof; never a payment to someone else or one too small", async () => {
    for (const [open, wait] of [[{ proved: false }, true], [{ recipient: "tdash1z", paymentPlan: "p" }, false], [{ duffs: 1_000_000 }, false]] as const) {
      resetPendingFinishers();
      const app = start("empty-activity");
      app.shields(open);
      expect(waits(await app.settled()), JSON.stringify(open)).toBe(wait);
      clearMocks();
    }
  });

  it("once it landed, until a pass has looked for its notes and the quote was read after it", async () => {
    const app = start("empty-activity");
    app.shields({});
    await app.settled();
    await app.finisher.byUser("shielded", TXID, async () => ({ kind: "ran", outcome: { txid: TXID, state: { kind: "applied", balance: "0" } } }));
    app.shields();
    expect(waits(app.page())).toBe(true);
    app.world.pending.shielded!.scanning = true;
    await app.reread("shielded");
    expect(waits(app.page())).toBe(true);
    app.world.pending.shielded!.scanning = false;
    await app.reread("\"status\"");
    expect(waits(app.page())).toBe(true);
    // The notes are there: it can pay. Without them the wallet is short after all.
    app.world.pending.shielded!.balance = "4990000000";
    await app.reread('"quote"');
    expect(waits(app.page())).toBe(true);
    app.world.pending.shielded!.balance = "0";
    await app.reread('"quote"');
    expect(has(app.page(), "join-receive")).toBe(true);
  });

  it("not once it failed, may already have landed, or is late", async () => {
    const failed = start("empty-activity");
    failed.shields({});
    expect(waits(await failed.settled())).toBe(true);
    await failed.finisher.byUser("shielded", TXID, async () => ({ kind: "refused", error: appError("platform.unavailable"), ran: true }));
    expect(has(failed.page(), "join-receive")).toBe(true);
    clearMocks();
    resetPendingFinishers();
    const checking = start("empty-activity");
    checking.shields({ consumptionUnknown: true });
    expect(has(await checking.settled(), "join-receive")).toBe(true);
    clearMocks();
    resetPendingFinishers();
    vi.useFakeTimers({ toFake: ["Date"] });
    const late = start("empty-activity");
    late.shields({});
    expect(waits(await late.settled())).toBe(true);
    vi.setSystemTime(Date.now() + LATE_MS);
    expect(has(late.page(), "join-receive")).toBe(true);
  });
});

describe("a move into Shielded that waits for the user's Finish", () => {
  const SAYS = "Finish your move to Shielded. You can pay with it a few hours later.";
  /** Opens with one such move of `duffs`: the vault asks for the passphrase, so the wallet can't finish it by itself. */
  const asks = async (duffs?: number) => {
    const app = start("empty-activity");
    app.world.lock = { ...app.world.lock, encrypted: true, state: "unlocked" };
    app.world.paymentAuth = true;
    app.shields(duffs === undefined ? {} : { duffs });
    app.finisher.update({ shields: app.world.pending.shielded!.pendingShields, funds: null, shieldReady: true });
    await vi.waitFor(() => expect(app.finisher.transfers[0].state).toBe("needsUser"));
    return app;
  };

  it("says so on the page, whose button opens the Shielded balance on Home, where its Finish is", async () => {
    const app = await asks();
    const html = await app.settled();
    expect(html).toContain(SAYS);
    expect(html).not.toContain("on its way to Shielded");
    for (const id of ["join-create", "join-receive"]) expect(has(html, id)).toBe(false);
    press.get("join-finish")!();
    expect(ui.get()).toMatchObject({ route: "home", poolSheet: "shielded" });
  });

  it("and in the payment step, which nothing else would pay", async () => {
    const app = await asks();
    app.step();
    const html = await app.settled();
    expect(tag(html, "privacy-tip")).toContain('data-kind="finish"');
    expect(html).toContain(SAYS);
    expect(has(html, "privacy-shield-first")).toBe(false);
    press.get("privacy-finish")!();
    expect(ui.get()).toMatchObject({ route: "home", poolSheet: "shielded" });
    expect(wizardFor(app.backend, walletId).step).toBeNull();
  });

  it("still once it is late: no Dash is asked for, and Home's own line has its Finish", async () => {
    vi.useFakeTimers({ toFake: ["Date"] });
    const app = await asks();
    await app.settled();
    vi.setSystemTime(Date.now() + LATE_MS);
    const html = app.page();
    expect(html).toContain(SAYS);
    expect(has(html, "join-receive")).toBe(false);
    press.get("join-finish")!();
    expect(ui.get()).toMatchObject({ route: "home", poolSheet: null });
  });

  it("also a late one this session sent that covers the price by less than the fee a lock is guessed to lose", async () => {
    vi.useFakeTimers({ toFake: ["Date"] });
    const app = start("empty-activity");
    app.world.lock = { ...app.world.lock, encrypted: true, state: "unlocked" };
    app.world.paymentAuth = true;
    shieldSending(walletId, 3_000_000)({ txid: TXID, state: { kind: "proofWaiting" } } as never);
    app.shields({ duffs: 3_210_000 });
    app.finisher.update({ shields: app.world.pending.shielded!.pendingShields, funds: null, shieldReady: true });
    await vi.waitFor(() => expect(app.finisher.transfers[0].state).toBe("needsUser"));
    await app.settled();
    vi.setSystemTime(Date.now() + LATE_MS);
    const html = app.page();
    expect(has(html, "join-finish")).toBe(true);
    expect(has(html, "join-receive")).toBe(false);
  });

  it("also while the wallet looks again whether the passphrase is still asked for, and when a status read fails", async () => {
    vi.useFakeTimers({ toFake: ["Date"] });
    const app = await asks();
    await app.settled();
    let answer = () => {};
    app.backend.lockStatus = () => new Promise((resolve) => (answer = () => resolve(app.world.lock)));
    vi.setSystemTime(Date.now() + NEEDS_USER_RECHECK_MS);
    app.finisher.update({ shields: app.world.pending.shielded!.pendingShields, funds: null, shieldReady: true });
    expect(has(app.page(), "join-finish")).toBe(true);
    answer();
    await vi.waitFor(() => expect(shieldArrivals(walletId).moves.some((m) => m.state === "running")).toBe(false));
    for (const more of [0, LATE_MS]) {
      vi.setSystemTime(Date.now() + more);
      app.finisher.update({ shields: null, funds: null, shieldReady: false });
      expect(has(app.page(), "join-finish"), `${more}`).toBe(true);
    }
  });

  for (const late of [false, true])
    for (const [name, landed, open, says] of [
      ["enough by itself: that is waited for, not the Finish", 3_190_000, 2_000_000, "unknown"],
      ["enough only together: the Finish", 1_990_000, 2_000_000, "finish"],
      ["the one to finish enough by itself: the Finish", 100_000, 5_000_000, "finish"],
      ["too little together: Dash to add", 100_000, 1_000_000, "add"],
    ] as const)
      it(`beside an earlier move that landed${late ? ", late" : ""}, ${name}`, async () => {
        vi.useFakeTimers({ toFake: ["Date"] });
        const app = await asks(open);
        await app.settled();
        if (late) vi.setSystemTime(Date.now() + LATE_MS);
        shieldSending(walletId, landed)({ txid: "e".repeat(64), state: { kind: "applied", balance: "0" } });
        const html = app.page();
        expect(["join-create", "join-finish", "join-receive"].filter((id) => has(html, id))).toEqual([{ unknown: "join-create", finish: "join-finish", add: "join-receive" }[says]]);
        app.step();
        const step = await app.settled();
        expect(has(step, "privacy-finish")).toBe(says === "finish");
        expect(step.includes("on its way to Shielded")).toBe(says === "unknown");
      });

  it("never where finishing it would still be too little, nor beside a Dash wallet that pays", async () => {
    const small = await asks(1_000_000);
    expect(has(await small.settled(), "join-receive")).toBe(true);
    clearMocks();
    resetPendingFinishers();
    const enough = await asks();
    enough.dash([coin(5_000_000)], 5_000_000);
    const html = await enough.settled();
    expect(html).not.toContain('data-testid="join-shortfall"');
    expect(has(html, "join-create")).toBe(true);
  });
});

describe("a move into Shielded that landed counts until it is found, and never again", () => {
  /** Sends a move that gives `duffs`, as the sheet does, and lands it; then its pass ends, and only the
   * status is read: `balance` is what Shielded then holds. Returns the page while the pass ran. */
  const landed = async (app: ReturnType<typeof start>, duffs: number, balance = `${duffs}000`, read = '"status"') => {
    const s = app.world.pending.shielded!;
    await app.settled();
    shieldSending(walletId, duffs)({ txid: TXID, state: { kind: "applied", balance: "0" } });
    Object.assign(s, { balance: `${duffs}000`, unseenCredits: `${duffs}000`, refreshUntil: Date.now() + 3_600_000 });
    await app.reread('"shielded"');
    const during = app.page();
    Object.assign(s, { balance, refreshUntil: undefined });
    await app.reread(`"shielded",${read}`);
    return during;
  };
  const statusAgain = async (app: ReturnType<typeof start>) => {
    await app.reread('"shielded","status"');
    await app.reread('"shielded","syncInfo"');
    return app.page();
  };

  for (const [name, duffs, balance, waitsWhile] of [
    ["too small by its fee", 2_990_000, undefined, false],
    ["part of the price", 1_990_000, undefined, false],
    ["enough, and spent since", 4_990_000, "0", true],
  ] as const)
    it(name, async () => {
      const app = start("empty-activity");
      const during = await landed(app, duffs, balance);
      expect(waits(during)).toBe(waitsWhile);
      await app.reread('"quote"');
      expect(has(app.page(), "join-receive")).toBe(true);
      expect(has(await statusAgain(app), "join-receive")).toBe(true);
      app.step();
      const step = await app.settled();
      expect(step).not.toContain("on its way to Shielded");
      expect(kind(step)).toBe("short");
    });

  it("the balance read again before the quote is not added to what it already holds", async () => {
    const app = start("empty-activity");
    await landed(app, 1_990_000);
    expect(has(app.page(), "join-receive")).toBe(true);
  });

  it("nor missed: it waits for the quote", async () => {
    const app = start("empty-activity");
    await landed(app, 4_990_000);
    expect(waits(app.page())).toBe(true);
    await app.reread('"quote"');
    expect(waits(app.page())).toBe(true);
  });

  it("a quote asked for before the pass ended does not end the wait, though it answers after", async () => {
    const app = start("empty-activity");
    await app.settled();
    let answer = () => {};
    const out = new Promise<void>((r) => (answer = r));
    const quote = app.backend.registrationQuote.bind(app.backend);
    await landed(app, 4_990_000);
    app.backend.registrationQuote = async (...args) => {
      const early = await quote(...args);
      await out;
      return early;
    };
    shieldSending(walletId, 4_990_000)({ txid: TXID, state: { kind: "applied", balance: "0" } });
    Object.assign(app.world.pending.shielded!, { unseenCredits: "4990000000", refreshUntil: Date.now() + 3_600_000 });
    await app.reread('"shielded","status"');
    const early = app.quotes().filter((q) => JSON.stringify(q.queryKey).includes('"shielded"')).map((q) => q.fetch());
    app.world.pending.shielded!.refreshUntil = undefined;
    await app.reread('"shielded","syncInfo"');
    answer();
    await Promise.all(early);
    expect(waits(app.page())).toBe(true);
  });

  it("a finish whose lock leaves the list before it returns", async () => {
    const app = start("empty-activity");
    app.shields({});
    await app.settled();
    await app.finisher.byUser("shielded", TXID, async () => {
      app.shields();
      await app.reread('"shielded","status"');
      expect(waits(app.page())).toBe(true);
      return { kind: "ran", outcome: { txid: TXID, state: { kind: "applied", balance: "0" } } };
    });
    expect(waits(app.page())).toBe(true);
  });

  it("a status read that fails says nothing of the moves it cannot list", async () => {
    const app = start("empty-activity");
    app.shields({});
    expect(waits(await app.settled())).toBe(true);
    app.backend.shieldedStatus = () => Promise.reject(appError("internal"));
    await app.reread('"shielded","status"');
    expect(app.client.getQueryState(keys.shieldedStatus(walletId))?.status).toBe("error");
    app.finisher.update({ shields: null, funds: null, shieldReady: false });
    expect(waits(app.page())).toBe(true);
  });

  it("an identity alone goes by its own quote, not the username's", async () => {
    const app = start("empty-activity");
    // An identity that costs less than the username: 0.01.
    const quote = app.backend.registrationQuote.bind(app.backend);
    app.backend.registrationQuote = async (id, request) => {
      const q = await quote(id, request);
      if (request.label !== "" || q.readiness === null) return q;
      const { balance, refreshUntil } = app.world.pending.shielded!;
      const covers = refreshUntil === undefined && BigInt(balance) >= 1_000_000_000n;
      return { ...q, readiness: { ...q.readiness, denomination: "1000000000", checks: q.readiness.checks.map((c) => (c.check === "balance" ? { ...c, ready: covers } : c)) } };
    };
    await landed(app, 1_990_000);
    const identityOnAfter = async (own: boolean) => {
      await new Promise((r) => setTimeout(r, 5));
      await Promise.all(app.quotes().filter((q) => JSON.stringify(q.queryKey).includes("identityOnly") === own).map((q) => q.fetch().catch(() => undefined)));
      const html = app.page();
      expect(has(html, "join-receive")).toBe(true);
      return !off(html, "join-identity-only");
    };
    // The balance has it. The username's quote is newer than that and still short; the identity's is older.
    expect(await identityOnAfter(false)).toBe(true);
    expect(await identityOnAfter(true)).toBe(true);
    app.world.pending.shielded!.balance = "0";
    await app.reread('"shielded","status"');
    expect(await identityOnAfter(true)).toBe(false);
  });
});

describe("a Platform balance held by another move", () => {
  it("says nothing of its amount: no Dash is asked for, and the step says what it waits for", async () => {
    const app = start("empty-activity");
    const quote = app.backend.registrationQuote.bind(app.backend);
    app.backend.registrationQuote = async (id, request) => {
      if (request.funding.kind === "platformAddresses") throw appError("credits.move_pending", { kind: "artifact", artifact: "m1" });
      return quote(id, request);
    };
    const html = await app.settled();
    expect(has(html, "join-create")).toBe(true);
    expect(has(html, "join-shortfall")).toBe(false);
    app.step();
    const step = await app.settled();
    expect(step).toContain("Another Platform transfer is still being confirmed.");
    expect(has(step, "registration-receive")).toBe(false);
  });
});

describe("the wording around what is arriving and held", () => {
  it("Dash arriving that is not enough is not asked for again", async () => {
    const app = start("empty-activity");
    app.dash([coin(1_000_000, UNSEEN)], 0, 1_000_000);
    expect(await app.settled()).toContain("Add about 0.021 tDASH more to create a username.");
  });

  it("the page holds its button, and says nothing, until the coins say whether Dash is to be added", async () => {
    for (const [coins, says, receives, unconfirmed] of [
      [[], "Add about 0.031 tDASH to create a username.", true, 0],
      [[coin(3_100_000, UNSEEN)], "Your Dash is arriving.", false, 3_100_000],
      [[coin(5_000_000, LOCKED)], "Your Dash can’t be used for this yet: 0.05 tDASH locked", false, 0],
    ] as const) {
      const app = start("empty-activity");
      const total = coins.reduce((n, c) => n + c.amount, 0);
      app.dash([...coins], total - unconfirmed, unconfirmed);
      const utxos = app.backend.utxos.bind(app.backend);
      app.backend.utxos = () => new Promise(() => {});
      await Promise.race([app.settled(), new Promise((r) => setTimeout(r, 300))]);
      const waiting = app.page();
      expect(app.client.getQueryCache().getAll().some((q) => q.state.fetchStatus === "fetching"), "the coins are being read").toBe(true);
      expect(has(waiting, "join-receive")).toBe(false);
      expect(off(waiting, "join-create")).toBe(true);
      expect(has(waiting, "join-shortfall")).toBe(false);
      app.backend.utxos = utxos;
      app.client.clear();
      const read = await app.settled();
      expect(read).toContain(`<span data-testid="join-shortfall">${says}`);
      expect(has(read, "join-receive")).toBe(receives);
      expect(off(read, "join-create")).toBe(!receives);
      clearMocks();
    }
  });

  it("the step asks for Dash only when it is missing: with enough on its way, Continue waits", async () => {
    for (const [identityOnly, says] of [[false, "Your Dash is arriving. You can create a username once it confirms."], [true, "0.031 tDASH is still confirming. Try again in a few minutes."]] as const) {
      const app = start("empty-activity");
      app.dash([coin(3_100_000, UNSEEN)], 0, 3_100_000);
      app.step(identityOnly);
      const step = await app.settled();
      expect(kind(step)).toBe("short");
      expect(step).toContain(says);
      expect(has(step, "registration-receive")).toBe(false);
      expect(off(step, "registration-next")).toBe(true);
      clearMocks();
    }
  });

  it("the waiting button does nothing when it is pressed, on the page and in the step", async () => {
    for (const coins of [[coin(3_100_000, UNSEEN)], [coin(5_000_000, LOCKED)]]) {
      const app = start("empty-activity");
      const total = coins.reduce((n, c) => n + c.amount, 0);
      const arrives = coins[0].confirmations === 0;
      app.dash(coins, arrives ? 0 : total, arrives ? total : 0);
      const wizard = wizardFor(app.backend, walletId);
      expect(off(await app.settled(), "join-create")).toBe(true);
      press.get("join-create")!();
      expect(wizard.step).toBeNull();
      expect(ui.get().route).toBe("joinDashPay");
      app.step();
      expect(off(await app.settled(), "registration-next")).toBe(true);
      press.get("registration-next")!();
      expect(wizard.step).toBe("source");
      expect(ui.get().route).toBe("joinDashPay");
      wizard.close();
      clearMocks();
    }
  });

  it("on a phone the line gives its amounts their unit, as a window's does", async () => {
    const { mobile } = device.info;
    device.info.mobile = true;
    try {
      const app = start("empty-activity");
      app.dash([coin(5_000_000, LOCKED)], 5_000_000);
      const says = "Your Dash can’t be used for this yet: 0.05 tDASH locked.";
      expect(await app.settled()).toContain(says);
      app.step();
      expect(await app.settled()).toContain(says);
    } finally {
      device.info.mobile = mobile;
    }
  });

  it("the step holds Receive Dash until the coins say whether it is the way", async () => {
    const app = start("empty-activity");
    const utxos = app.backend.utxos.bind(app.backend);
    app.backend.utxos = () => new Promise(() => {});
    app.step();
    await Promise.race([app.settled(), new Promise((r) => setTimeout(r, 300))]);
    expect(kind(app.page())).toBe("short");
    expect(off(app.page(), "registration-receive")).toBe(true);
    app.backend.utxos = utxos;
    app.client.clear();
    expect(off(await app.settled(), "registration-receive")).toBe(false);
  });

  it("the line's room holds what names the Dash that can't be used, before there is any", async () => {
    expect(await start("empty-activity").settled()).toMatch(/join-shortfall-room">Your Dash can’t be used for this yet: 0.031 tDASH locked\./);
  });
});

describe("with balances hidden, no state of a wallet short of Dash gives an amount it holds", () => {
  const states: [string, Utxo[], says: string][] = [
    ["short", [], "You need about 0.031 tDASH to create a username."],
    ["some", [coin(1_234_567)], "You need about 0.031 tDASH to create a username."],
    ["some, more arriving", [coin(734_511), coin(512_377, UNSEEN)], "You need about 0.031 tDASH to create a username."],
    ["arriving", [coin(3_712_345, UNSEEN)], "Your Dash is arriving."],
    ["held", [coin(5_432_198, LOCKED)], "Your Dash can’t be used for this yet: MASK locked."],
  ];
  /** Every amount in the page's text and attributes, but the price. */
  const figures = (html: string) => (html.replace(/ (d|viewBox|points|transform|style|width|height|class|id|x\d?|y\d?|r|cx|cy|stroke-width|src|href)="[^"]*"/g, "").match(/\d+[.,]\d+/g) ?? []).filter((n) => n !== "0.031");

  for (const phone of [false, true])
    for (const [name, coins, says] of states)
      it(`${name}, on a ${phone ? "phone" : "window"}`, async () => {
        const { mobile } = device.info;
        device.info.mobile = phone;
        const mask = phone ? "••••" : "#.##";
        try {
          for (const discreet of [true, false]) {
            const seen: string[] = [];
            ui.set({ discreet });
            const app = start("empty-activity");
            const sum = (of: Utxo[]) => of.reduce((n, c) => n + c.amount, 0);
            const unseen = coins.filter((c) => c.confirmations === 0);
            app.dash([...coins], sum(coins) - sum(unseen), sum(unseen));
            const page = await app.settled();
            if (discreet) expect(page).toContain(`<span data-testid="join-shortfall">${says.replace("MASK", mask)}`);
            expect(page.includes("join-readiness card-l1"), "the window layout").toBe(!phone);
            seen.push(page);
            for (const identityOnly of [false, true]) {
              app.step(identityOnly);
              const step = await app.settled();
              expect(kind(step)).toBe("short");
              seen.push(step);
              wizardFor(app.backend, walletId).close();
            }
            if (discreet && name === "arriving") expect(seen[2]).toContain(`data-testid="registration-no-funds">${mask} is still confirming.`);
            if (discreet) for (const html of seen) expect(figures(html)).toEqual([]);
            else expect(seen.flatMap(figures).length > 0, "a shown amount is found").toBe(coins.length > 0);
            clearMocks();
          }
        } finally {
          device.info.mobile = mobile;
        }
      });
});

describe("an identity without a username, by its own price", () => {
  it("is offered while Platform covers it, and not a username", async () => {
    const app = start("empty-activity");
    const nothing = await app.settled();
    expect(off(nothing, "join-identity-only")).toBe(true);
    clearMocks();
    const some = start("empty-activity");
    some.world.pending.platform!.addresses[0].credits = "1000000000";
    const html = await some.settled();
    expect(has(html, "join-receive")).toBe(true);
    expect(off(html, "join-identity-only")).toBe(false);
  });
});
