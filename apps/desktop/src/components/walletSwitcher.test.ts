import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { clearMocks } from "@tauri-apps/api/mocks";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, expect, it, vi } from "vitest";
import { BackendContext, keys, type WalletDashPayInfo } from "../api/queries";
import { IpcBackend } from "../api/tauri";
import { dashpayKeys } from "../dashpay/queries";
import { installFixture } from "../fixture";
import { FIXTURE_WALLET_ID as walletId, type ScenarioName } from "../fixture/scenarios";
import { Toolbar, type ChipState } from "./shell";

vi.mock("react", async (original) => {
  const react = await original<typeof import("react")>();
  const useSyncExternalStore: typeof react.useSyncExternalStore = (subscribe, get, server) => react.useSyncExternalStore(subscribe, get, server ?? get);
  return { ...react, default: { ...react, useSyncExternalStore }, useSyncExternalStore };
});

afterEach(() => {
  clearMocks();
  vi.unstubAllGlobals();
});

type Reads = { registrations?: boolean; map?: boolean; chip?: ChipState };

/** The switcher's trigger label for `scenario`'s wallet with no custom name and no verified
 * username in the wallet list, given which reads have answered. */
async function triggerLabel(scenario: ScenarioName, reads: Reads = {}) {
  vi.stubGlobal("window", globalThis);
  installFixture({ scenario });
  const backend = new IpcBackend("fixture");
  const client = new QueryClient();
  const status = await backend.dashpayStatus(walletId);
  const identities = await backend.identities(walletId);
  const rows = await backend.registrations(walletId);
  client.setQueryData(keys.dashpayStatus(walletId), status);
  client.setQueryData(keys.identities(walletId), identities);
  if (reads.registrations) client.setQueryData(dashpayKeys.registrations(walletId), rows);
  const wallet = { ...(await backend.listWallets()).find((w) => w.walletId === walletId)!, name: "Wallet 1", customName: null, dpnsUsername: null };
  const main = status.kind === "contestPending" ? status.identity : status.kind === "ready" ? status.main : null;
  const map = new Map<string, WalletDashPayInfo>([[walletId, { identity: main, mainName: identities.find((i) => i.identity === main)?.mainName ?? null }]]);
  const html = renderToStaticMarkup(
    createElement(
      QueryClientProvider,
      { client },
      createElement(
        BackendContext.Provider,
        { value: backend },
        createElement(Toolbar, {
          wallets: [wallet],
          wallet,
          chip: reads.chip ?? null,
          walletDashPay: reads.map === false ? undefined : map,
          unread: null,
          canLock: false,
          onLock: () => {},
        }),
      ),
    ),
  );
  const trigger = /data-testid="toolbar-wallet-picker"[\s\S]*?<bdi[^>]*>([^<]*)<\/bdi>/.exec(html)?.[1];
  return trigger?.replace(/[⁦-⁩]/g, "");
}

it("hides a contest's temporary name while the registrations are unread, as My profile does", async () => {
  expect(await triggerLabel("dashpay-instant-ok")).toBe("Wallet 1");
});

it("hides a contest's temporary name until its ownership is confirmed", async () => {
  expect(await triggerLabel("dashpay-instant-ok", { registrations: true })).toBe("Wallet 1");
});

it("shows a contested identity's name when its registration asked for no temporary name", async () => {
  expect(await triggerLabel("dashpay-contest-pending", { registrations: true })).toBe("alice007.dash");
});

it("falls back to the identity chip's username for the current wallet before the map has it", async () => {
  const chip: ChipState = { kind: "identity", identity: "A", username: "alice", names: "named" };
  expect(await triggerLabel("dashpay-registered", { map: false, chip })).toBe("alice.dash");
  expect(await triggerLabel("dashpay-registered", { map: false })).toBe("Wallet 1");
});
