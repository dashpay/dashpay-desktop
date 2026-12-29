// #1867: a first run opens no network until Welcome acts. Mainnet is the default under closed
// Advanced options and every action button is ready at once.

import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Backend } from "../api/backend";
import type { NetworkChoiceView } from "../api/generated/types";
import { BackendContext, keys } from "../api/queries";
import { ui } from "../app/ui";
import { OnboardingModel } from "../onboarding/onboarding";
import { Welcome } from "./Onboarding";

vi.mock("react", async (importOriginal) => {
  const real = await importOriginal<typeof import("react")>();
  const useSyncExternalStore: typeof real.useSyncExternalStore = (subscribe, get, server) => real.useSyncExternalStore(subscribe, get, server ?? get);
  return { ...real, default: { ...real, useSyncExternalStore }, useSyncExternalStore };
});

afterEach(() => ui.set({ switching: null }));

const choice = (saved: boolean): NetworkChoiceView => ({ chosen: "mainnet", saved, active: { kind: "mainnet", dirName: "mainnet", unitName: "DASH" }, forcedByFlag: false, firstRun: !saved });

function renderWelcome(saved: boolean | "loading", onCancel: (() => void) | null = null): string {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false, staleTime: Infinity } } });
  client.setQueryData(keys.restored, false);
  if (saved !== "loading") client.setQueryData(keys.networkChoice, choice(saved));
  client.setQueryData(keys.wallets, []);
  const backend = { kind: "fixture" } as unknown as Backend;
  const model = new OnboardingModel(backend, "mainnet", { device: backend, files: { api: backend, network: "mainnet" } });
  const welcome = createElement(Welcome, { model, onCancel });
  return renderToStaticMarkup(createElement(QueryClientProvider, { client }, createElement(BackendContext.Provider, { value: backend }, welcome)));
}

const button = (html: string, id: string) => new RegExp(`<button[^>]*data-testid="${id}"[^>]*>`).exec(html)?.[0] ?? "";
const ACTIONS = ["onboarding-create", "onboarding-restore", "onboarding-restore-file", "onboarding-trezor"];

describe("Welcome on a first run (#1867)", () => {
  it("defaults to Mainnet under closed Advanced options and enables every action with Create as the lone primary button", () => {
    const html = renderWelcome(false);
    expect(html).toContain('<details class="onboarding-advanced" data-testid="onboarding-advanced">');
    expect(html).not.toContain('data-testid="onboarding-advanced" open');
    expect(button(html, "onboarding-network-mainnet")).toContain('aria-checked="true"');
    expect(button(html, "onboarding-network-testnet")).toContain('aria-checked="false"');
    expect(button(html, "onboarding-create")).toContain("dash-button-filledBlue");
    for (const id of ACTIONS) expect(button(html, id), id).not.toContain("disabled");
    for (const id of ACTIONS.slice(1)) expect(button(html, id), id).toContain("dash-button-tintedBlue");
  });

  it("keeps the network picker under closed Advanced options once a choice is saved", () => {
    const html = renderWelcome(true);
    expect(html).toContain('<details class="onboarding-advanced" data-testid="onboarding-advanced">');
    expect(button(html, "onboarding-network-mainnet")).toContain('aria-checked="true"');
    for (const id of ACTIONS) expect(button(html, id), id).not.toContain("disabled");
  });

  it("holds actions while the network choice is loading or switching", () => {
    const loading = renderWelcome("loading");
    for (const id of ACTIONS) expect(button(loading, id), id).toContain("disabled");
    ui.set({ switching: "mainnet" });
    const switching = renderWelcome(false);
    for (const id of ACTIONS) expect(button(switching, id), id).toContain("disabled");
  });

  it("omits Advanced options and the network picker for Add a wallet", () => {
    const html = renderWelcome(true, () => {});
    expect(html).not.toContain('data-testid="onboarding-advanced"');
    expect(html).not.toContain('data-testid="onboarding-network"');
  });
});
