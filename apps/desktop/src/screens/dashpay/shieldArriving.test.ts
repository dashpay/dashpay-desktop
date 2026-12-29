import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Backend } from "../../api/backend";
import type { ShieldOutcome } from "../../api/generated/types";
import { BackendContext, usePoolBalances, useShieldedStatus } from "../../api/queries";
import { QUERY_DEFAULTS } from "../../api/queryDefaults";
import { useShieldedReadiness } from "../../dashpay/queries";
import { shieldedFunds, type Funds } from "../../dashpay/status";
import { fundFor } from "../../platform/fund";
import { ARRIVING_MS, forgetShieldMoves, shieldSending } from "../../shielded/arrivals";
import { shieldedFor } from "../../shielded/flow";
import { pendingFinisherFor, resetPendingFinishers } from "../../transfer/pendingFinish";
import { useShieldArriving } from "../../transfer/shieldArriving";

// React Query polls only where there is a window when it loads.
vi.hoisted(() => void ((globalThis as { window?: unknown }).window = { HTMLIFrameElement: class {}, addEventListener() {}, removeEventListener() {} }));

// The Join page's own reading of the Shielded balance, mounted and polling, in every order the engine's
// answers have been seen to come: "no" asks for Dash, "unknown" waits, "yes" pays.

const PRICE = 3_000_000;
const PART = 1_990_000;
const ENOUGH = 3_190_000;
const LOCK = "a".repeat(64);
const applied = (txid = LOCK): ShieldOutcome => ({ txid, state: { kind: "applied", balance: "0" } });

/** Runs on from test to test: a read older than the last one is dropped. */
let clock = 1_000_000;
let root: Root;
let client: QueryClient;
let engine: { balance: number; syncing: boolean; lastPassFailed: boolean; ready: boolean; shields: { txid: string; duffs: number; proved: boolean; consumptionUnknown: boolean }[]; fails: boolean };
let backend: Backend;
/** Each answer the page gave, in order. */
let said: Funds[];
let held: { status: (() => void)[]; quote: (() => void)[] } | null;

function Page() {
  const pools = usePoolBalances("w");
  const readiness = useShieldedReadiness("w");
  const { arriving } = useShieldArriving("w");
  const funds = shieldedFunds(readiness, pools.shieldedHold, typeof pools.shielded === "number" ? pools.shielded : null, arriving);
  if (funds !== "unread" && said.at(-1) !== funds) said.push(funds);
  return null;
}
/** What reads the status whatever screen shows (`PendingTransfersDriver`). */
const Driver = () => (useShieldedStatus("w"), null);
const draw = (page: boolean) =>
  act(async () => root.render(createElement(QueryClientProvider, { client }, createElement(BackendContext.Provider, { value: backend }, createElement(Driver), page ? createElement(Page) : null))));
const wait = (ms: number) => act(async () => vi.advanceTimersByTimeAsync(ms));
/** The engine's event for a changed Shielded balance: everything read of it is asked for again. */
const event = async () => {
  await wait(3);
  await act(async () => void client.invalidateQueries({ queryKey: ["dashpay"] }));
  await wait(3);
};
const later = <T,>(kind: "status" | "quote", value: T): Promise<T> => (held ? new Promise((r) => held![kind].push(() => r(value))) : Promise.resolve(value));
const answer = (kind: "status" | "quote") => act(async () => held![kind].splice(0).forEach((f) => f()));

beforeEach(() => {
  vi.useFakeTimers({ now: (clock += 86_400_000) });
  const noop = () => {};
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  root = createRoot({ nodeType: 1, tagName: "DIV", textContent: "", ownerDocument: { addEventListener: noop, removeEventListener: noop }, addEventListener: noop, removeEventListener: noop } as unknown as Element);
  client = new QueryClient({ defaultOptions: QUERY_DEFAULTS });
  engine = { balance: 0, syncing: false, lastPassFailed: false, ready: true, shields: [], fails: false };
  said = [];
  held = null;
  const sync = () => ({ active: true, spendsAvailable: true, account: "bound", syncing: engine.syncing, lastPassFailed: engine.lastPassFailed });
  backend = {
    listWallets: async () => [],
    platformAddresses: async () => null,
    shieldedSyncInfo: async () => ({ ...sync(), established: true, scan: null }),
    shieldedStatus: () => {
      const now = { ...sync(), ready: engine.ready, balance: `${engine.balance}000`, pending: "0", pendingShields: engine.shields, held: "0", heldSpends: [] };
      return engine.fails ? Promise.reject(new Error("no answer")) : later("status", now);
    },
    registrationQuote: () => later("quote", { readiness: { denomination: `${PRICE}000`, checks: [{ check: "balance", ready: engine.balance >= PRICE }, { check: "synced", ready: true }], readyAt: null, poolNotes: null, poolRequired: 0, change: null } }),
  } as unknown as Backend;
});
afterEach(async () => {
  await act(async () => root.unmount());
  client.clear();
  forgetShieldMoves();
  resetPendingFinishers();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

/** The page open on a wallet with `balance` in Shielded. */
const open = async (balance = 0) => {
  engine.balance = balance;
  await draw(true);
  await wait(3);
};
/** A move of `gain` lands, as the sheet sends it: the engine refreshes, and says so. */
const land = async (gain: number, txid = LOCK) => {
  const ended = shieldSending("w", gain);
  await wait(3);
  engine.syncing = true;
  await act(async () => ended(applied(txid)));
  await event();
};
/** The scan found `gain`; the rest of its pass still runs. */
const found = async (gain: number) => {
  engine.balance += gain;
  await event();
};
const passEnds = async () => {
  engine.syncing = false;
  await wait(6_000);
};

it("the sync is polled while a pass runs, as the app polls it", async () => {
  await open();
  engine.syncing = true;
  await event();
  const reads = vi.spyOn(backend, "shieldedSyncInfo");
  await wait(16_000);
  expect(reads).toHaveBeenCalledTimes(3);
  await passEnds();
  await wait(20_000);
  expect(reads).toHaveBeenCalledTimes(4);
});

describe("too little: Dash is asked for, whatever comes first", () => {
  it("the new balance while the pass still runs, which then ends with no event", async () => {
    await open();
    await land(PART);
    await found(PART);
    await wait(15_000);
    await passEnds();
    expect(said).toEqual(["no"]);
  });

  it("the same for a lock the wallet finishes: the lock leaves the list before the call returns", async () => {
    engine.shields = [{ txid: LOCK, duffs: 2_000_000, proved: true, consumptionUnknown: false }];
    await open();
    const finisher = pendingFinisherFor("w", { shielded: shieldedFor(backend as never, "w"), platform: fundFor(backend as never, "w") });
    finisher.update({ shields: engine.shields, funds: [], shieldReady: false });
    await act(async () =>
      finisher.byUser("shielded", LOCK, async () => {
        engine.shields = [];
        engine.syncing = true;
        await client.invalidateQueries({ queryKey: ["dashpay"] });
        return { kind: "ran", outcome: applied() };
      }),
    );
    await wait(3);
    await found(PART);
    await passEnds();
    expect(said).toEqual(["no"]);
  });

  it("two moves in a row", async () => {
    await open();
    await land(1_190_000, "a");
    await found(1_190_000);
    await land(1_190_000, "b");
    await wait(10_000);
    await found(1_190_000);
    await passEnds();
    expect(said).toEqual(["no"]);
  });

  it("the balance before the quote, and the quote before the balance", async () => {
    for (const [first, second] of [["status", "quote"], ["quote", "status"]] as const) {
      await open();
      await land(PART);
      held = { status: [], quote: [] };
      await found(PART);
      await answer(first);
      await wait(6_000);
      await answer(second);
      held = null;
      await passEnds();
      expect(said, first).toEqual(["no"]);
      await draw(false);
      forgetShieldMoves();
      client.clear();
      said = [];
      engine.balance = 0;
    }
  });

  it("the pass over before the new balance is read", async () => {
    await open();
    await land(PART);
    held = { status: [], quote: [] };
    await found(PART);
    await passEnds();
    await answer("status");
    await answer("quote");
    await wait(6_000);
    expect(said).toEqual(["no"]);
  });

  it("a payment from Shielded meanwhile, read before the move is found or together with it", async () => {
    for (const apart of [true, false]) {
      await open(1_500_000);
      await land(PART);
      expect(said, "0.015 and 0.0199 on its way are enough").toEqual(["no", "unknown"]);
      engine.balance -= 1_400_000;
      if (apart) await event();
      await found(PART);
      await passEnds();
      await wait(10);
      expect(said.at(-1), String(apart)).toBe("no");
      const upTo = said.length;
      await wait(ARRIVING_MS / 2);
      expect(said.length).toBe(upTo);
      await draw(false);
      forgetShieldMoves();
      client.clear();
      said = [];
    }
  });

  it("Dash someone else sends to the Shielded address meanwhile", async () => {
    await open();
    await land(PART);
    await found(900_000);
    await found(PART);
    await passEnds();
    expect(said).toEqual(["no"]);
  });

  it("later reads of the status or the sync alone, and a balance spent since", async () => {
    await open();
    await land(ENOUGH);
    await found(ENOUGH);
    await passEnds();
    expect(said).toEqual(["no", "unknown", "yes"]);
    engine.balance = 0;
    await event();
    expect(said.at(-1)).toBe("no");
    const upTo = said.length;
    for (const queryKey of [["dashpay", "shielded", "status"], ["dashpay", "shielded", "syncInfo"]]) {
      await act(async () => void client.invalidateQueries({ queryKey }));
      await wait(6_000);
    }
    expect(said.length).toBe(upTo);
  });

  it("a page opened only after the balance arrived", async () => {
    await draw(false);
    await wait(3);
    await land(PART);
    await found(PART);
    await draw(true);
    await wait(3);
    await passEnds();
    expect(said).toEqual(["no"]);
  });

  it("a first balance read only once the move is in it", async () => {
    engine.ready = false;
    await open();
    await land(PART);
    engine.ready = true;
    await found(PART);
    await passEnds();
    expect(said.at(-1)).toBe("no");
    expect(said).not.toContain("yes");
  });
});

describe("enough: never asks for Dash once the move is on its way, and then pays", () => {
  const order = async (find: () => Promise<void>) => {
    await open();
    await land(ENOUGH);
    await find();
    await passEnds();
    expect(said).toEqual(["no", "unknown", "yes"]);
  };

  it("the new balance while the pass still runs", () => order(() => found(ENOUGH)));

  it("the pass over before the new balance is read", () =>
    order(async () => {
      held = { status: [], quote: [] };
      await found(ENOUGH);
      await passEnds();
      await answer("status");
      await wait(6_000);
      await answer("quote");
      held = null;
      await event();
    }));

  it("the quote before the balance", () =>
    order(async () => {
      held = { status: [], quote: [] };
      await found(ENOUGH);
      await answer("quote");
      await wait(6_000);
      await answer("status");
      held = null;
    }));

  it("a pass that failed, then one that found it", () =>
    order(async () => {
      engine.lastPassFailed = true;
      engine.syncing = false;
      await wait(12_000);
      engine.lastPassFailed = false;
      await found(ENOUGH);
    }));

  it("the call that returns only after its pass", async () => {
    await open();
    const ended = shieldSending("w", ENOUGH);
    await wait(3);
    engine.syncing = true;
    await found(ENOUGH);
    await act(async () => ended(applied()));
    await event();
    await passEnds();
    expect(said).toEqual(["no", "unknown", "yes"]);
  });

  it("a status read that fails says nothing of the moves it cannot list", async () => {
    engine.shields = [{ txid: LOCK, duffs: 5_000_000, proved: false, consumptionUnknown: false }];
    await open();
    engine.fails = true;
    await event();
    expect(said).toEqual(["unknown"]);
  });

  it("is drawn again when the 20 minutes end by time alone, with nothing polled", async () => {
    await open();
    const reads = vi.spyOn(backend, "shieldedSyncInfo");
    // A call that never returns.
    await act(async () => void shieldSending("w", ENOUGH));
    await wait(ARRIVING_MS - 60_000);
    expect(said).toEqual(["no", "unknown"]);
    expect(reads).not.toHaveBeenCalled();
    await wait(61_000);
    expect(said).toEqual(["no", "unknown", "no"]);
  });
});
