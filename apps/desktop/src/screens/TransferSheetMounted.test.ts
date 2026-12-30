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

describe("Transfer left on Mixing with CoinJoin off, the balances not read yet", () => {
  let root: Root;
  let client: QueryClient;
  let transfer: TransferModel;
  let settingsReads: number;

  beforeEach(() => {
    const noop = () => {};
    const doc = { addEventListener: noop, removeEventListener: noop, querySelector: () => null };
    vi.stubGlobal("window", { HTMLIFrameElement: class {}, setTimeout, clearTimeout, addEventListener: noop, removeEventListener: noop });
    vi.stubGlobal("document", doc);
    vi.stubGlobal("HTMLElement", class {});
    vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
    root = createRoot({ nodeType: 1, tagName: "DIV", textContent: "", ownerDocument: doc, addEventListener: noop, removeEventListener: noop } as unknown as Element);
    client = new QueryClient({ defaultOptions: QUERY_DEFAULTS });
    settingsReads = 0;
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

  const settle = () => act(async () => new Promise((r) => setTimeout(r, 20)));

  /** Mounts the sheet of a wallet that used Mixing: CoinJoin's settings answer "off", every other read stays out. */
  async function mount(open: boolean) {
    const coinjoinSettings = async () => (settingsReads++, { enabled: false });
    const backend = new Proxy({}, { get: (_, name) => (name === "coinjoinSettings" ? coinjoinSettings : name === "locale" ? "en-US" : never) }) as Backend;
    transfer = transferFor(backend as unknown as TransferApi, WALLET);
    transfer.start("coreToMixing");
    if (!open) transfer.close();
    await act(async () => root.render(createElement(BackendContext.Provider, { value: backend }, createElement(QueryClientProvider, { client }, createElement(TransferSheet, { walletId: WALLET, network })))));
    await settle();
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
