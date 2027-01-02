// Remove wallet says what an open wallet holds, as Home's total counts it, in place of the question
// (one warning, audit C-23); an empty wallet, or one whose balance is not read, gets the question.

import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Backend } from "../../api/backend";
import type { Balances, NetworkInfo, PendingPlatformFund, PlatformAddressBalance, ShieldedStatus } from "../../api/generated/types";
import { BackendContext, keys } from "../../api/queries";
import { ui } from "../../app/ui";
import type { WalletRow } from "../../settings/wallets";
import { RemoveSheet } from "./Wallets";

vi.mock("react", async (importOriginal) => {
  const real = await importOriginal<typeof import("react")>();
  const useSyncExternalStore: typeof real.useSyncExternalStore = (subscribe, get, server) => real.useSyncExternalStore(subscribe, get, server ?? get);
  return { ...real, default: { ...real, useSyncExternalStore }, useSyncExternalStore };
});

const TESTNET: NetworkInfo = { kind: "testnet", dirName: "testnet", unitName: "tDASH" };
const ID = "a".repeat(64);
const ROW: WalletRow = { walletId: ID, name: "Wallet 1", customName: null, dpnsUsername: null, loaded: true, loadOnStartup: true, watchOnly: false, trezor: false, trezorPath: null, hasMnemonic: true, account: null, restored: false, canHaveAccounts: true, legacyIssued: false };
const EMPTY: Balances = { confirmed: 0, unconfirmed: 0, restoreHeld: 0, immature: 0, locked: 0, total: 0, coinjoin: 0, withheld: 0, catchingUp: false, heldUnfinished: 0, heldUnvalued: 0, heldAwaiting: false };

type Render = { row?: WalletRow; balances?: Balances; shielded?: ShieldedStatus | null | "unread"; platform?: number | null | "unread"; incoming?: number | "unread"; funds?: PendingPlatformFund[] | "unread"; unfinished?: null | "unread"; keepsBackups?: boolean | null };

function render({ row = ROW, balances, shielded = null, platform = null, incoming = 0, funds = [], unfinished = null, keepsBackups }: Render): string {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false, staleTime: Infinity } } });
  if (balances) client.setQueryData(keys.balance(ID), balances);
  if (shielded !== "unread") client.setQueryData(keys.shieldedStatus(ID), shielded);
  if (platform !== "unread")
    client.setQueryData(keys.platformAddresses(ID), platform === null ? null : ({ credits: String(platform * 1000), movableCredits: String(platform * 1000), duffs: platform } as PlatformAddressBalance));
  if (funds !== "unread") client.setQueryData(keys.pendingPlatformFunds(ID), funds);
  if (unfinished !== "unread") client.setQueryData(keys.unfinishedTransfers(ID), unfinished);
  if (incoming !== "unread") client.setQueryData([...keys.balance(ID), "incoming"], incoming === 0 ? [] : [{ id: "pm-1", from: "platform", to: "core", credits: String(incoming * 1000), duffs: incoming, since: 1 }]);
  const backend = { kind: "fixture", locale: "en-US" } as unknown as Backend;
  const sheet = createElement(RemoveSheet, { row, displayName: row.name, network: TESTNET, keepsBackups, onClose: () => {} });
  return renderToStaticMarkup(createElement(QueryClientProvider, { client }, createElement(BackendContext.Provider, { value: backend }, sheet)));
}

const funded = (html: string) => html.match(/<p class="sheet-warning" role="note" data-testid="settings-remove-funded">(.*?)<\/p>/s)?.[1]?.replace(/<[^>]+>/g, "") ?? null;

afterEach(() => ui.set({ discreet: false }));

describe("Remove wallet on a funded wallet", () => {
  it("says what an open wallet holds, in the display unit, in place of the question", () => {
    const html = render({ balances: { ...EMPTY, confirmed: 319_999_774, total: 319_999_774 } });
    expect(funded(html)).toBe(
      "Wallet 1 holds 3.19 tDASH. Once it is removed, only its recovery phrase (and BIP39 passphrase, if you set one) or a backup can bring these funds back.",
    );
    expect(html).toMatch(/data-testid="settings-remove-funded"><bdi>Wallet 1<\/bdi> holds /);
    // One warning: the question that says the same is not under it.
    expect(html).not.toContain("Remove <bdi>Wallet 1</bdi> from this computer?");
  });

  it("counts what Home counts: pending Core and Platform too", () => {
    expect(funded(render({ balances: { ...EMPTY, unconfirmed: 50_000_000, total: 50_000_000 }, platform: 25_000_000 }))).toMatch(/^Wallet 1 holds 0\.75 tDASH\./);
    expect(funded(render({ balances: EMPTY, platform: 10_000_000 }))).toMatch(/^Wallet 1 holds 0\.10 tDASH\./);
    // All of it on its way from Platform to the Dash wallet: still the wallet's.
    expect(funded(render({ balances: EMPTY, incoming: 40_000_000 }))).toMatch(/^Wallet 1 holds 0\.40 tDASH\./);
    // Out of the Dash wallet and not at Platform yet, once its lock is proved.
    const fund = { txid: "f", duffs: 30_000_000, proved: true, consumptionUnknown: false, state: "ready" } as PendingPlatformFund;
    expect(funded(render({ balances: EMPTY, funds: [fund] }))).toMatch(/^Wallet 1 holds 0\.30 tDASH\./);
    expect(funded(render({ balances: EMPTY, funds: [{ ...fund, proved: false }] }))).toBeNull();
  });

  it("follows the question's recovery material", () => {
    const balances = { ...EMPTY, confirmed: 100_000_000, total: 100_000_000 };
    expect(funded(render({ row: { ...ROW, hasMnemonic: false }, balances }))).toMatch(/only a wallet backup made beforehand, or the file or keys you added it with, can bring these funds back\.$/);
    const watch = funded(render({ row: { ...ROW, watchOnly: true, hasMnemonic: false }, balances }));
    expect(watch).toBe("Wallet 1 watches 1.00 tDASH. Removing it does not move these funds: their keys are not on this computer.");
  });

  it("says its automatic backups stay, only when it has some", () => {
    const line = "Its automatic backups stay on this computer.";
    expect(render({ balances: EMPTY, keepsBackups: true })).toContain(line);
    expect(render({ balances: EMPTY })).not.toContain(line);
  });

  it("says what a Trezor account past the first needs, also when it can't be read", () => {
    const trezor = (trezorPath: string | null) => render({ row: { ...ROW, watchOnly: true, hasMnemonic: false, trezor: true, trezorPath }, balances: EMPTY });
    expect(trezor("m/44'/1'/0'")).not.toContain("settings-remove-trezor-path");
    expect(trezor("m/44'/1'/2'")).toContain("choose account 3 under Advanced options");
    expect(trezor(null)).toContain("Unless it&#x27;s account 1, you need that to add the account again and find its funds.");
    expect(render({ balances: EMPTY })).not.toContain("settings-remove-trezor-path");
  });

  it("says backups may stay while their list isn't known", () => {
    const html = render({ balances: EMPTY, keepsBackups: null });
    expect(html).toContain("Backup files may stay behind.");
    expect(html).not.toContain("Its automatic backups stay");
    expect(render({ balances: EMPTY })).not.toContain("may stay behind");
  });

  it("masks the amount in discreet mode", () => {
    ui.set({ discreet: true });
    const line = funded(render({ balances: { ...EMPTY, confirmed: 100_000_000, total: 100_000_000 } }));
    expect(line).toMatch(/^Wallet 1 holds #\.## tDASH\./);
    expect(line).not.toContain("1.00 tDASH");
  });

  it("says nothing while a part of Home's total is unread or not ready, or Core is catching up", () => {
    const balances = { ...EMPTY, confirmed: 1_000_000, total: 1_000_000 };
    const notReady = { active: true, ready: false, balance: "0", pending: "0", held: "0", heldSpends: [], pendingShields: [] } as unknown as ShieldedStatus;
    expect(funded(render({ balances }))).toMatch(/^Wallet 1 holds 0\.01 tDASH\./);
    expect(funded(render({ balances, shielded: notReady }))).toBeNull();
    expect(funded(render({ balances, shielded: "unread" }))).toBeNull();
    expect(funded(render({ balances, platform: "unread" }))).toBeNull();
    for (const unread of ["incoming", "funds", "unfinished"] as const) expect(funded(render({ balances, [unread]: "unread" })), unread).toBeNull();
    expect(funded(render({ balances: { ...balances, catchingUp: true } }))).toBeNull();
  });

  it("says nothing of an empty wallet, one not read yet, or a closed one", () => {
    expect(funded(render({ balances: EMPTY }))).toBeNull();
    expect(funded(render({}))).toBeNull();
    expect(funded(render({ row: { ...ROW, loaded: false }, balances: { ...EMPTY, confirmed: 100_000_000, total: 100_000_000 } }))).toBeNull();
    expect(render({ balances: EMPTY })).toContain("Remove <bdi>Wallet 1</bdi> from this computer?");
  });
});
