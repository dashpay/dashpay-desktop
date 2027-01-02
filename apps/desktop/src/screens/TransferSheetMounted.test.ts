// Transfer's sheet mounted while CoinJoin is off and the last destination was Mixing: it leaves Mixing once, with the
// balances read or not. A model test can't see the sheet's effect run again on each render.

import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Backend } from "../api/backend";
import type { NetworkInfo, ShieldedStatus } from "../api/generated/types";
import { BackendContext, keys } from "../api/queries";
import { QUERY_DEFAULTS } from "../api/queryDefaults";
import { resetMixAmounts } from "../coinjoin/mixAmount";
import { resetPlatformFunds } from "../platform/fund";
import { resetPlatformMoves } from "../platform/move";
import { resetPlatformShields } from "../platform/shield";
import { resetShielded } from "../shielded/flow";
import { resetTransfers, transferFor, type TransferApi, type TransferModel } from "../transfer/model";
import { TransferSheet } from "./TransferSheet";

// The node test environment has no DOM to draw the open sheet's contents in.
vi.mock("../components/sheet", async (original) => ({ ...(await original<typeof import("../components/sheet")>()), Sheet: () => null }));

const WALLET = "w";
const network = { kind: "testnet", dirName: "testnet", unitName: "tDASH" } as NetworkInfo;
const never = () => new Promise<never>(() => undefined);

let root: Root;
let client: QueryClient;
let transfer: TransferModel;

const settle = (ms = 20) => act(async () => new Promise((r) => setTimeout(r, ms)));

function harness() {
  beforeEach(() => {
    const noop = () => {};
    const doc = { addEventListener: noop, removeEventListener: noop, querySelector: () => null };
    vi.stubGlobal("window", { HTMLIFrameElement: class {}, setTimeout, clearTimeout, addEventListener: noop, removeEventListener: noop });
    vi.stubGlobal("document", doc);
    vi.stubGlobal("HTMLElement", class {});
    vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
    root = createRoot({ nodeType: 1, tagName: "DIV", textContent: "", ownerDocument: doc, addEventListener: noop, removeEventListener: noop } as unknown as Element);
    client = new QueryClient({ defaultOptions: QUERY_DEFAULTS });
  });

  afterEach(async () => {
    await act(async () => root.unmount());
    client.clear();
    resetTransfers();
    resetPlatformFunds();
    resetPlatformMoves();
    resetPlatformShields();
    resetShielded();
    resetMixAmounts();
    vi.unstubAllGlobals();
  });
}

/** Mounts the sheet over `answers`; every other read stays out. */
async function mountOver(answers: Record<string, unknown>, open: (t: TransferModel) => void) {
  const backend = new Proxy({}, { get: (_, name: string) => answers[name] ?? (name === "locale" ? "en-US" : never) }) as Backend;
  transfer = transferFor(backend as unknown as TransferApi, WALLET);
  open(transfer);
  await act(async () => root.render(createElement(BackendContext.Provider, { value: backend }, createElement(QueryClientProvider, { client }, createElement(TransferSheet, { walletId: WALLET, network })))));
  await settle();
}

describe("Transfer left on Mixing with CoinJoin off, the balances not read yet", () => {
  harness();
  let settingsReads: number;

  /** Mounts the sheet of a wallet that used Mixing: CoinJoin's settings answer "off", every other read stays out. */
  async function mount(open: boolean) {
    settingsReads = 0;
    const coinjoinSettings = async () => (settingsReads++, { enabled: false });
    await mountOver({ coinjoinSettings }, (t) => {
      t.start("coreToMixing");
      if (!open) t.close();
    });
    expect(settingsReads).toBe(1);
  }

  const readShielded = async () => {
    await act(async () => void client.setQueryData(keys.shieldedStatus(WALLET), { active: true, ready: true, spendsAvailable: true, balance: "0", pending: "0", held: "0" } as unknown as ShieldedStatus));
    await settle();
  };

  it("a closed sheet forgets Mixing at once and stays closed as the balances are read", async () => {
    await mount(false);
    expect([transfer.open, transfer.awaitingDefault, transfer.route]).toEqual([false, false, "coreToShielded"]);
    await readShielded();
    expect([transfer.open, transfer.awaitingDefault, transfer.route]).toEqual([false, false, "coreToShielded"]);
  });

  it("an open sheet waits for its default route, then opens on it", async () => {
    await mount(true);
    expect([transfer.open, transfer.awaitingDefault]).toEqual([true, true]);
    await readShielded();
    expect([transfer.open, transfer.awaitingDefault, transfer.route]).toEqual([true, false, "coreToShielded"]);
  });
});

describe("Transfer opens whatever its reads do", () => {
  harness();

  const DASH = 100_000_000;
  const status = { active: true, ready: true, spendsAvailable: true, balance: String(8 * DASH * 1000), pending: "0", held: "0", heldSpends: [], account: "bound" };
  const info = { active: true, established: true, syncing: true, spendsAvailable: true, account: "bound", used: true, scan: null, lastPassFailed: false };
  const coin = { outpoint: { txid: "a", vout: 0 }, amount: DASH, assetLockSpendable: true };
  const balance = { confirmed: DASH, unconfirmed: 0, restoreHeld: 0, immature: 0, locked: 0, total: DASH, coinjoin: 0, withheld: 0, catchingUp: false, heldUnfinished: 0, heldUnvalued: 0, heldAwaiting: false };
  const failed = () => Promise.reject({ code: "internal", message: "", data: null });
  const healthy = {
    shieldedStatus: async () => status,
    shieldedSyncInfo: async () => info,
    homePools: async () => ({ shielded: 8 * DASH, platform: null }),
    setHomePools: async () => null,
    utxos: async () => [coin],
    balance: async () => balance,
    maxSpendable: async () => DASH,
    platformAddresses: async () => null,
    coinjoinSettings: async () => ({ enabled: false }),
  };

  it.each([
    ["the Shielded status never answers", { shieldedStatus: never }],
    ["the Shielded status never answers and no figure of it was ever read here", { shieldedStatus: never, homePools: async () => ({ shielded: null, platform: null }) }],
    ["the Shielded status fails", { shieldedStatus: failed }],
    ["the coin list never answers", { utxos: never }],
    ["the coin list fails", { utxos: failed }],
    ["the Platform balance never answers", { platformAddresses: never }],
    ["the Platform balance fails", { platformAddresses: failed }],
  ])("at once when %s", async (_, over) => {
    await mountOver({ ...healthy, ...over }, (t) => t.start(undefined));
    expect([transfer.open, transfer.awaitingDefault, transfer.route]).toEqual([true, false, "coreToShielded"]);
  });

  it.each([
    ["every read stays out", Object.fromEntries(Object.keys(healthy).map((k) => [k, never]))],
    ["the Dash wallet is empty and the Platform balance never answers", { ...healthy, utxos: async () => [], balance: async () => ({ ...balance, confirmed: 0, total: 0 }), platformAddresses: never }],
  ])("within seconds when %s", async (_, answers) => {
    await mountOver(answers, (t) => t.start(undefined));
    expect(transfer.awaitingDefault).toBe(true);
    await settle(2_100);
    expect([transfer.open, transfer.awaitingDefault, transfer.route]).toEqual([true, false, "coreToShielded"]);
  });

  it("asks for a coin list that failed again by itself", async () => {
    let reads = 0;
    await mountOver({ ...healthy, utxos: () => (reads++ === 0 ? failed() : Promise.resolve([coin])) }, (t) => t.start(undefined));
    await settle(2_100);
    expect(reads).toBe(2);
    expect(client.getQueryState(keys.utxos(WALLET))?.status).toBe("success");
  });
});
