import { type Page } from "@playwright/test";
import type { Route, ToolsTab } from "../../src/api/generated/types";
import type { SettingsTab } from "../../src/app/ui";
import { fromMore } from "./phone";

// Every route, Settings tab and Tools tab in the phone layout, and how to reach each (routes.spec,
// a11y-names.spec).

export const navigate = (page: Page, route: Route) => page.evaluate((r) => window.__dwFixture!.shellCommand({ kind: "navigate", route: r }), route);

export type Case = { name: string; scenario?: string; extra?: string; open: (page: Page) => Promise<void> };

export const ROUTES: Case[] = [
  ...(["home", "pay", "receive", "activity", "coinJoin", "swap", "notifications", "marketplace"] as Route[]).map((route) => ({
    name: route,
    open: async (p: Page) => {
      await navigate(p, route);
      await p.getByTestId(`page-${route}`).waitFor();
    },
  })),
  ...(["contacts", "profile"] as Route[]).map((route) => ({
    name: route,
    scenario: "dashpay-registered",
    open: async (p: Page) => {
      await navigate(p, route);
      await p.getByTestId(`page-${route}`).waitFor();
    },
  })),
  { name: "joinDashPay", open: async (p) => void (await fromMore(p, "joinDashPay"), await p.getByTestId("page-joinDashPay").waitFor()) },
  {
    name: "masternodes",
    scenario: "mn-list",
    open: async (p) => {
      await fromMore(p, "masternodes");
      await p.getByTestId("page-masternodes").waitFor();
    },
  },
  {
    name: "governance",
    scenario: "governance",
    open: async (p) => {
      await fromMore(p, "masternodes");
      await p.getByTestId("page-masternodes").waitFor();
    },
  },
  {
    name: "explore",
    extra: "&network=mainnet",
    open: async (p) => {
      await fromMore(p, "settings-advanced");
      await p.getByTestId("settings-gift-cards-piggycards").check();
      await navigate(p, "explore");
      await p.getByTestId("page-explore").waitFor();
    },
  },
  {
    name: "walletConnect",
    extra: "&network=testnet",
    open: async (p) => {
      await fromMore(p, "settings-advanced");
      await p.getByTestId("settings-walletconnect-toggle").check();
      await navigate(p, "walletConnect");
      await p.getByTestId("page-walletConnect").waitFor();
    },
  },
  ...(["general", "security", "wallets", "coinjoin", "backups", "advanced", "about"] as SettingsTab[]).map((tab) => ({
    name: `settings-${tab}`,
    open: async (p: Page) => {
      await fromMore(p, `settings-${tab}`);
      await p.getByTestId("page-settings").waitFor();
    },
  })),
  ...(["information", "console", "peers", "repair", "addressBook", "signVerify", "psbt", "coinSelection"] as ToolsTab[]).map((tab) => ({
    name: `tools-${tab}`,
    open: async (p: Page) => {
      await fromMore(p, `tools-${tab}`);
      await p.getByTestId("page-tools").waitFor();
    },
  })),
];
