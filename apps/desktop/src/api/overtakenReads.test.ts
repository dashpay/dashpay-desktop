// The first read of a wallet's balance and of its open payments while they change under it: Home and Send show what is new.

import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Backend } from "./backend";
import type { AppEvent } from "./generated/commands";
import type { Balances, EarlierPayment, SendRouteView, ShieldedStatus } from "./generated/types";
import { bridgeEvents } from "./events";
import { closeWalletGate, guardWhileLocked, resetWalletGate } from "./lockGate";
import { BackendContext, handOverEstimate, keys, OVERTAKEN_RETRY_MS, sendRoutesNow, useBalance, useEarlierPayments, useSendRoutes, useShieldedStatus } from "./queries";
import { onMoveSettledNotify } from "../platform/move";
import { endShieldedRefresh, shieldedSettled } from "../shielded/flow";
import { QUERY_DEFAULTS } from "./queryDefaults";

vi.mock("../shielded/flow", async (original) => ({ ...(await original<typeof import("../shielded/flow")>()), endShieldedRefresh: vi.fn() }));

const network = "regtest";
const platform = (walletId: string): AppEvent => ({ kind: "platform", network, walletId, change: { domain: "shielded" } });
const history = (walletId: string): AppEvent => ({ kind: "historyChanged", network, walletId, txids: [] });
const balances = (walletId: string): AppEvent => ({ kind: "balances", network, walletId, balances: null });
const status = (n: number) => ({ active: true, unresolvedSpends: [], heldSpends: [], unrecordedSpends: [], pendingShields: Array.from({ length: n }, (_, i) => ({ txid: `t${i}` })) }) as unknown as ShieldedStatus;
const routes = (n: number) => Array.from({ length: n }, (_, i) => ({ id: `r${i}`, state: { kind: "done" } })) as unknown as SendRouteView[];

/** `use`: the number the page shows. `change`: the event a change sends. `others`: events that say nothing of this read. */
const READS = [
  { name: "balance", key: keys.balance, answer: (n: number) => ({ total: n }) as Balances, use: (w: string) => useBalance(w).data?.total, change: balances, others: [balances("w2"), history("w1"), platform("w1")] },
  { name: "shieldedStatus", key: keys.shieldedStatus, answer: status, use: (w: string) => useShieldedStatus(w).data?.pendingShields.length, change: platform, others: [balances("w1"), history("w1")] },
  { name: "sendRoutes", key: keys.sendRoutes, answer: routes, use: (w: string) => useSendRoutes(w).data?.length, change: history, others: [balances("w1"), history("w2")] },
];

interface Read {
  walletId: string;
  land: () => void;
  fail: () => void;
}

let root: Root;
let client: QueryClient;
let backend: Backend;
let send: (event: AppEvent) => void;
let stop: () => void;
let engine: Record<string, number>;
let reads: Read[];
let of: (typeof READS)[number];
let shown: number | null | undefined;
let payTo: string | null;
let looks: string[];
let readRoutes: ReturnType<typeof useSendRoutes>["refetch"];

function Probe({ walletId }: { walletId: string }) {
  shown = of.use(walletId);
  return null;
}
/** Send's sheet, which reads the two-step payments again as Send is pressed. */
function Sheet({ walletId }: { walletId: string }) {
  readRoutes = useSendRoutes(walletId).refetch;
  return null;
}
/** Send's look for earlier payments to who it pays. */
function Look({ walletId }: { walletId: string }) {
  useEarlierPayments(walletId, payTo, null);
  return null;
}

const settle = () => act(async () => new Promise((r) => setTimeout(r, 15)));
const show = async (walletId: string | null) => {
  await act(async () =>
    root.render(createElement(QueryClientProvider, { client }, createElement(BackendContext.Provider, { value: backend }, walletId && createElement(Probe, { walletId }), walletId && payTo && createElement(Look, { walletId })))),
  );
  await settle();
};
const changed = async (walletId: string, now: number, event = of.change(walletId)) => {
  engine[walletId] = now;
  await act(async () => send(event));
  await settle();
};
const land = async (i: number) => {
  await act(async () => reads[i].land());
  await settle();
};

beforeEach(async () => {
  const noop = () => {};
  vi.stubGlobal("window", globalThis);
  vi.stubGlobal("HTMLIFrameElement", class {});
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  resetWalletGate();
  engine = { w1: 0, w2: 7 };
  reads = [];
  shown = undefined;
  payTo = null;
  looks = [];
  const read = (name: string, answer: (n: number) => unknown) => (walletId: string) => {
    if (name !== of.name) return Promise.resolve(answer(engine[walletId]));
    const now = answer(engine[walletId]);
    return new Promise((resolve, reject) => reads.push({ walletId, land: () => resolve(now), fail: () => reject(new Error("unreadable")) }));
  };
  client = new QueryClient({ defaultOptions: QUERY_DEFAULTS });
  backend = guardWhileLocked({
    onEvent: async (handler: (event: AppEvent) => void) => {
      send = handler;
      return () => undefined;
    },
    ...Object.fromEntries(READS.map(({ name, answer }) => [name, read(name, answer)])),
    earlierPayments: async (walletId: string, to: string) => {
      looks.push(`${walletId} ${to} ${engine[walletId]}`);
      return [] as EarlierPayment[];
    },
  } as unknown as Backend);
  stop = await bridgeEvents(backend, client, "regtest");
  const doc = { addEventListener: noop, removeEventListener: noop };
  root = createRoot({ nodeType: 1, tagName: "DIV", textContent: "", ownerDocument: doc, addEventListener: noop, removeEventListener: noop } as unknown as Element);
});
afterEach(async () => {
  vi.useRealTimers();
  await act(async () => root.unmount());
  stop();
  client.clear();
  resetWalletGate();
  // A query's last answer is told in a timer, also after the page is gone, and React then reads `window`.
  await new Promise((done) => setTimeout(done));
  vi.unstubAllGlobals();
});

describe.each(READS)("$name, when it changes during its first read", (its) => {
  beforeEach(() => {
    of = its;
  });

  it("is read once more after that read lands, however many changes came", async () => {
    await show("w1");
    for (const total of [50, 100, 150]) await changed("w1", total);
    expect(reads).toHaveLength(1);
    await land(0);
    expect(reads).toHaveLength(2);
    await land(1);
    expect(shown).toBe(150);
    expect(reads).toHaveLength(2);
  });

  it("is read again when it changes during that second read too", async () => {
    await show("w1");
    await changed("w1", 50);
    await land(0);
    await changed("w1", 150);
    await land(2);
    await land(1);
    expect(shown).toBe(150);
    expect(reads).toHaveLength(3);
  });

  it("is not read a third time when it changes again just after the first read landed", async () => {
    await show("w1");
    await changed("w1", 50);
    await act(async () => {
      reads[0].land();
      while (client.getQueryData(its.key("w1")) === undefined) await Promise.resolve();
      engine.w1 = 150;
      send(its.change("w1"));
    });
    await settle();
    expect(reads).toHaveLength(2);
    await land(1);
    expect(shown).toBe(150);
  });

  it("is read once more by a page with a backend of its own, as Swap's preview has", async () => {
    backend = new Proxy(backend, {});
    await show("w1");
    await changed("w1", 150);
    await land(0);
    await land(1);
    expect(shown).toBe(150);
    expect(reads).toHaveLength(2);
  });

  it.each([true, false])("is read again when it changes during that second read and nothing shows it (it lands before the return: %s)", async (landsFirst) => {
    await show("w1");
    await changed("w1", 50);
    await land(0);
    await show(null);
    await changed("w1", 150);
    if (landsFirst) await land(1);
    await show("w1");
    if (!landsFirst) await land(1);
    await land(2);
    expect(shown).toBe(150);
    expect(reads).toHaveLength(3);
  });

  it("is not read again with no change, for a sync event, or for a change of something else", async () => {
    await show("w1");
    await act(async () => send({ kind: "sync", network, status: { running: true, phases: [], caughtUp: false, connectedPeers: 1 } } as unknown as AppEvent));
    for (const event of its.others) await act(async () => send(event));
    await land(0);
    expect(shown).toBe(0);
    expect(reads).toHaveLength(1);
  });

  it("is read once more after a session opens, which makes every read stale", async () => {
    await show("w1");
    engine.w1 = 150;
    await act(async () => send({ kind: "sessionOpened", network }));
    await land(0);
    await land(1);
    expect(shown).toBe(150);
    expect(reads).toHaveLength(2);
  });

  it("shows the first answer, not a wait, while the second read runs", async () => {
    await show("w1");
    await changed("w1", 50);
    await land(0);
    expect(reads).toHaveLength(2);
    expect(shown).toBe(0);
    expect(client.getQueryState(its.key("w1"))).toMatchObject({ status: "success", fetchStatus: "fetching" });
  });

  it("fails as ever when a later read fails", async () => {
    await show("w1");
    await changed("w1", 50);
    await land(0);
    await land(1);
    await changed("w1", 100);
    await act(async () => reads[2].fail());
    await settle();
    expect(shown).toBe(50);
    expect(client.getQueryState(its.key("w1"))?.status).toBe("error");
  });

  it("fails as ever when a later read fails after one it had replaced landed", async () => {
    await show("w1");
    await land(0);
    await changed("w1", 50);
    await changed("w1", 100);
    await act(async () => reads[2].fail());
    await land(1);
    await changed("w1", 150);
    await act(async () => reads[3].fail());
    await settle();
    expect(shown).toBe(0);
    expect(client.getQueryState(its.key("w1"))?.status).toBe("error");
  });

  it("stays failed when the first read fails", async () => {
    await show("w1");
    await changed("w1", 150);
    await act(async () => reads[0].fail());
    await settle();
    expect(client.getQueryState(its.key("w1"))?.status).toBe("error");
    expect(reads).toHaveLength(1);
  });

  it("is not read for a wallet that locked meanwhile", async () => {
    await show("w1");
    await changed("w1", 150);
    await act(async () => closeWalletGate(client, undefined, true));
    await show(null);
    await land(0);
    expect(reads).toHaveLength(1);
    expect(client.getQueryData(its.key("w1"))).toBeUndefined();
  });

  it("is read when its wallet is shown again, after a switch to another", async () => {
    await show("w1");
    await changed("w1", 150);
    await show("w2");
    await land(0);
    expect(reads.map((r) => r.walletId)).toEqual(["w1", "w2"]);
    await land(1);
    expect(shown).toBe(7);
    await show("w1");
    expect(reads.map((r) => r.walletId)).toEqual(["w1", "w2", "w1"]);
    await land(2);
    expect(shown).toBe(150);
  });
});

describe("a payment that opened during the first read", () => {
  const unlocked: AppEvent = { kind: "vaultLockState", network, state: "unlocked" } as AppEvent;
  it.each([
    ["shieldedStatus", "a Platform or Shielded change", platform("w1")],
    ["shieldedStatus", "DashPay news", { kind: "dashPayNews", network, walletId: "w1" } as unknown as AppEvent],
    ["shieldedStatus", "an unlock", unlocked],
    ["sendRoutes", "a change of the history", history("w1")],
    ["sendRoutes", "a Platform or Shielded change", platform("w1")],
    ["sendRoutes", "an unlock", unlocked],
  ])("shows in %s after %s", async (name, _, event) => {
    of = READS.find((r) => r.name === name)!;
    await show("w1");
    await changed("w1", 1, event);
    await land(0);
    await land(1);
    expect(shown).toBe(1);
    expect(reads).toHaveLength(2);
  });

  it.each([
    ["shieldedStatus", "a Platform move", () => onMoveSettledNotify()],
    ["sendRoutes", "a Platform move", () => onMoveSettledNotify()],
    ["shieldedStatus", "a Shielded move", () => shieldedSettled()],
  ])("shows in %s after %s of this window that ended", async (name, _, settled) => {
    of = READS.find((r) => r.name === name)!;
    await show("w1");
    engine.w1 = 1;
    await act(async () => settled());
    await land(0);
    await land(1);
    expect(shown).toBe(1);
    expect(reads).toHaveLength(2);
  });

  it("has Send look for earlier payments again, once for all that came", async () => {
    of = READS[1];
    payTo = "yTo";
    await show("w1");
    // The first look waits for no status.
    expect(looks).toHaveLength(1);
    for (const open of [1, 2, 3]) await changed("w1", open);
    await land(0);
    expect(looks).toHaveLength(1);
    await land(1);
    expect(looks).toHaveLength(2);
    expect(reads).toHaveLength(2);
  });
});

it("sendRoutes says at once that the second read failed: Send must know what is open", async () => {
  of = READS[2];
  await show("w1");
  await changed("w1", 1);
  await land(0);
  await act(async () => reads[1].fail());
  await settle();
  expect(shown).toBe(0);
  expect(client.getQueryState(keys.sendRoutes("w1"))?.status).toBe("error");
});

it.each([READS[0], READS[2]])("a first read of $name lands before another that is answered after it", async (its) => {
  of = its;
  await show("w1");
  const landed: unknown[] = [];
  const stopWatching = client.getQueryCache().subscribe((e) => void (e.type === "updated" && e.action.type === "success" && landed.push(e.query.queryKey)));
  let answer = () => {};
  void client.fetchQuery({ queryKey: ["other"], queryFn: () => new Promise((r) => (answer = () => r(1))) });
  await act(async () => (reads[0].land(), answer()));
  await settle();
  stopWatching();
  expect(landed).toEqual([its.key("w1"), ["other"]]);
});

describe("a second read that fails, for who must know", () => {
  const firstOvertaken = async () => {
    await show("w1");
    await changed("w1", 1);
    await land(0);
    expect(reads).toHaveLength(2);
  };

  it.each([true, false])("a payment that starts then goes by the two-step payments read as Send is pressed alone (it answers: %s)", async (answers) => {
    of = READS[2];
    await firstOvertaken();
    await act(async () => root.render(createElement(QueryClientProvider, { client }, createElement(BackendContext.Provider, { value: backend }, createElement(Sheet, { walletId: "w1" })))));
    const before = sendRoutesNow(client, "w1", readRoutes);
    expect(reads).toHaveLength(3);
    await act(async () => (answers ? reads[2].land() : reads[2].fail()));
    await settle();
    expect(await before).toEqual(answers ? routes(1) : null);
    const later = sendRoutesNow(client, "w1", readRoutes);
    await act(async () => reads[3].land());
    await settle();
    expect(await later).toEqual(routes(1));
  });

  it.each([true, false])("Send reads the list once more before it starts, when a change overtook the first read (it answers: %s)", async (answers) => {
    of = READS[2];
    await act(async () => root.render(createElement(QueryClientProvider, { client }, createElement(BackendContext.Provider, { value: backend }, createElement(Sheet, { walletId: "w1" })))));
    const before = sendRoutesNow(client, "w1", readRoutes);
    await changed("w1", 1);
    expect(reads).toHaveLength(1);
    await land(0);
    expect(reads).toHaveLength(2);
    await act(async () => (answers ? reads[1].land() : reads[1].fail()));
    await settle();
    expect(await before).toEqual(answers ? routes(1) : null);
    expect(reads).toHaveLength(2);
  });

  it("Send reads the list only once before it starts, when nothing changed", async () => {
    of = READS[2];
    await act(async () => root.render(createElement(QueryClientProvider, { client }, createElement(BackendContext.Provider, { value: backend }, createElement(Sheet, { walletId: "w1" })))));
    const before = sendRoutesNow(client, "w1", readRoutes);
    await land(0);
    expect(await before).toEqual(routes(0));
    expect(reads).toHaveLength(1);
  });

  it("Send starts without a list when the read before it fails, though an older list is there", async () => {
    of = READS[2];
    await show("w1");
    await land(0);
    await act(async () => root.render(createElement(QueryClientProvider, { client }, createElement(BackendContext.Provider, { value: backend }, createElement(Sheet, { walletId: "w1" })))));
    const before = sendRoutesNow(client, "w1", readRoutes);
    await act(async () => reads[1].fail());
    await settle();
    expect(await before).toBeNull();
    expect(reads).toHaveLength(2);
  });

  it("Send starts without a list when a change overtook the second read too", async () => {
    of = READS[2];
    await act(async () => root.render(createElement(QueryClientProvider, { client }, createElement(BackendContext.Provider, { value: backend }, createElement(Sheet, { walletId: "w1" })))));
    const before = sendRoutesNow(client, "w1", readRoutes);
    await changed("w1", 1);
    await land(0);
    expect(reads).toHaveLength(2);
    // Nothing shows the list any more, so the change does not begin its read anew.
    await show(null);
    await changed("w1", 2);
    await land(1);
    expect(await before).toBeNull();
    expect(reads).toHaveLength(2);
  });

  it("the Shielded balance shown after a move is kept while the first read was overtaken", async () => {
    of = READS[1];
    await show("w1");
    vi.mocked(endShieldedRefresh).mockClear();
    const stop = handOverEstimate(client, "w1", 5);
    await changed("w1", 1);
    await land(0);
    stop();
    expect(endShieldedRefresh).not.toHaveBeenCalled();
  });

  it.each([true, false])("the Shielded balance shown after a move is kept until the status is read (it answers: %s)", async (answers) => {
    of = READS[1];
    await firstOvertaken();
    vi.mocked(endShieldedRefresh).mockClear();
    const stop = handOverEstimate(client, "w1", 5);
    await act(async () => (answers ? reads[1].land() : reads[1].fail()));
    await settle();
    stop();
    expect(vi.mocked(endShieldedRefresh).mock.calls).toEqual(answers ? [["w1", 5]] : []);
    // A later read that is answered ends it, also after one that failed.
    vi.mocked(endShieldedRefresh).mockClear();
    const stopLater = handOverEstimate(client, "w1", 6);
    await act(async () => reads[2].land());
    await settle();
    stopLater();
    expect(vi.mocked(endShieldedRefresh).mock.calls).toEqual([["w1", 6]]);
  });

  it("is a first read again after a lock, and fails as one", async () => {
    of = READS[1];
    await firstOvertaken();
    await act(async () => closeWalletGate(client, undefined, true));
    await show(null);
    resetWalletGate();
    await show("w1");
    await act(async () => reads.at(-1)!.fail());
    await settle();
    expect(shown).toBeUndefined();
    expect(client.getQueryState(keys.shieldedStatus("w1"))).toMatchObject({ status: "error", error: { message: "unreadable" } });
  });
});

describe.each(READS.filter((r) => r.name !== "sendRoutes"))("$name, whose second read fails", (its) => {
  beforeEach(() => {
    of = its;
  });

  it("keeps the first answer when the second read fails, and tries once more", async () => {
    await show("w1");
    await changed("w1", 50);
    await land(0);
    vi.useFakeTimers();
    const pass = (ms: number) => act(async () => void (await vi.advanceTimersByTimeAsync(ms)));
    const fail = async (i: number) => {
      await act(async () => reads[i].fail());
      await pass(20);
    };
    await fail(1);
    expect(shown).toBe(0);
    expect(client.getQueryState(its.key("w1"))).toMatchObject({ status: "success", error: null });
    expect(reads).toHaveLength(2);
    await pass(OVERTAKEN_RETRY_MS);
    expect(reads).toHaveLength(3);
    await fail(2);
    expect(shown).toBe(0);
    expect(client.getQueryState(its.key("w1"))?.status).toBe("error");
    await pass(OVERTAKEN_RETRY_MS);
    expect(reads).toHaveLength(3);
  });

  it("keeps the first answer too when changes begin the second read anew and each fails", async () => {
    await show("w1");
    await changed("w1", 50);
    await land(0);
    for (const i of [1, 2]) {
      await changed("w1", 100 * i);
      await act(async () => reads[i].fail());
      await settle();
    }
    await act(async () => reads[3].fail());
    await settle();
    expect(shown).toBe(0);
    expect(client.getQueryState(its.key("w1"))?.status).toBe("success");
  });
});
