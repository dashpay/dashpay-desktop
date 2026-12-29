import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { clearMocks } from "@tauri-apps/api/mocks";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, expect, it, vi } from "vitest";
import { BackendContext, keys } from "../api/queries";
import { IpcBackend } from "../api/tauri";
import { installFixture } from "../fixture";
import { FIXTURE_WALLET_ID as walletId } from "../fixture/scenarios";
import { Overview } from "./Overview";

vi.mock("react", async (original) => {
  const react = await original<typeof import("react")>();
  const useSyncExternalStore: typeof react.useSyncExternalStore = (subscribe, get, server) => react.useSyncExternalStore(subscribe, get, server ?? get);
  return { ...react, default: { ...react, useSyncExternalStore }, useSyncExternalStore };
});

afterEach(() => {
  clearMocks();
  vi.unstubAllGlobals();
});

const COIN = 100_000_000;

/** Home with `confirmed` duffs, `mixed` of them in the CoinJoin pool, while the engine's
 * `max_spendable(Any)` reports only `spendable` of the plain coins. */
async function home(confirmed: number, mixed: number, spendable: number) {
  vi.stubGlobal("window", globalThis);
  const { world } = installFixture({ scenario: "funded" });
  const backend = new IpcBackend("fixture");
  const client = new QueryClient();
  const balances = (await backend.balance(walletId))!;
  const shielded = (await backend.shieldedStatus(walletId))!;
  const platform = (await backend.platformAddresses(walletId))!;
  const coinjoin = (await backend.coinjoinStatus(walletId))!;
  client.setQueryData(keys.balance(walletId), { ...balances, confirmed, unconfirmed: 0, immature: 0, locked: 0, total: confirmed, coinjoin: mixed, withheld: 0 });
  client.setQueryData([...keys.balance(walletId), "incoming"], []);
  client.setQueryData(keys.homePools(walletId), { shielded: null, platform: null });
  client.setQueryData(keys.shieldedStatus(walletId), { ...shielded, balance: "0", pending: "0" });
  client.setQueryData(keys.platformAddresses(walletId), { ...platform, credits: "0", movableCredits: "0", duffs: 0, addresses: [] });
  client.setQueryData(keys.platformActivity(walletId), []);
  client.setQueryData(keys.coinjoinStatus(walletId), { ...coinjoin, state: "idle", balances: { ...coinjoin.balances, poolBalance: mixed, mixedBalance: mixed, mixingBalance: 0, used: mixed > 0 } });
  client.setQueryData([...keys.coinsAll(walletId), "plainSpendable"], spendable);
  const html = renderToStaticMarkup(
    createElement(QueryClientProvider, { client }, createElement(BackendContext.Provider, { value: backend }, createElement(Overview, { walletId, network: world.launch.network, onOpen: () => {} }))),
  );
  const cell = (pool: string) => new RegExp('data-testid="breakdown-' + pool + '"[^>]*>.*?class="amount-number[^"]*"[^>]*>([^<]*)<').exec(html)?.[1];
  const hero = /data-testid="hero-amount"[^>]*>.*?title="([\d.]+) tDASH"/.exec(html)?.[1];
  return { core: cell("core"), mixed: cell("mixed"), hero };
}

it("keeps a coin the user locked in Core and in the total", async () => {
  expect(await home(3 * COIN, 0, 2 * COIN)).toMatchObject({ core: undefined, mixed: undefined, hero: "3.00" });
});

it("keeps a coin a pending send reserved in Core and in the total", async () => {
  expect(await home(3 * COIN, 0, 2.5 * COIN)).toMatchObject({ core: undefined, hero: "3.00" });
});

it("keeps trusted change in Core and in the total while unconfirmed change can't be spent", async () => {
  expect(await home(3 * COIN, 0, 2.6 * COIN)).toMatchObject({ core: undefined, hero: "3.00" });
});

it("splits the confirmed balance into Core and Mixed, which add up to it, while a plain coin is locked", async () => {
  expect(await home(5 * COIN, 2 * COIN, 2 * COIN)).toMatchObject({ core: "3.00", mixed: "2.00", hero: "5.00" });
});
