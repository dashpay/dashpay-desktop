import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { expect, test, type Page } from "./base";
import { THEMES } from "../helpers";
import { fromMore, giftSignInOnPhone, horizontalOverflow, openGiftOnPhone, openPhone, settle } from "./phone";

// Everything behind More on a phone, light and dark, written as PNGs for review:
// DW_MORE_SHOTS=<dir> writes <dir>/<theme>/NN-name.png. Without it the spec only walks the screens.

const OUT = process.env.DW_MORE_SHOTS;
const FILTER = process.env.DW_MORE_FILTER;

type Shot = { name: string; scenario?: string; extra?: string; go: (page: Page) => Promise<void> };

const settings = (tab: string) => async (p: Page) => {
  await fromMore(p, `settings-${tab}`);
  await p.getByTestId("page-settings").waitFor();
};
const tools = (tab: string, ready: string) => async (p: Page) => {
  await fromMore(p, `tools-${tab}`);
  await p.getByTestId(ready).first().waitFor();
};
const turnOn = async (p: Page, id: string) => {
  await fromMore(p, "settings-advanced");
  await p.getByTestId(id).check();
  await p.getByTestId("compact-back").tap();
};

async function sellToReview(p: Page) {
  await fromMore(p, "swap");
  await p.getByTestId("dex-start-sell").tap();
  await p.getByTestId("dex-sell-amount").fill("1.5");
  await p.getByTestId("dex-sell-dry-quote").waitFor();
  await p.getByTestId("dex-sell-next-dest").tap();
  await p.getByTestId("dex-sell-address").fill("bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4");
  await p.getByTestId("dex-sell-next-review").tap();
  await p.getByTestId("dex-sell-summary-line").waitFor();
}

/** Explore with PiggyCards on and its account signed in: the catalog. */
async function giftSignIn(p: Page) {
  await turnOn(p, "settings-gift-cards-piggycards");
  await fromMore(p, "explore-spend");
  await giftSignInOnPhone(p);
}

const SHOTS: Shot[] = [
  { name: "01-more", go: async (p) => void (await p.getByTestId("tab-more").tap()) },
  { name: "02-settings-general", go: settings("general") },
  { name: "03-settings-security", go: settings("security") },
  { name: "04-settings-wallets", go: settings("wallets") },
  { name: "05-settings-coinjoin", go: settings("coinjoin") },
  { name: "06-settings-backups", go: settings("backups") },
  { name: "07-settings-advanced", go: settings("advanced") },
  { name: "08-settings-about", go: settings("about") },
  { name: "09-settings-security-face-id", extra: "&biometrics=1", go: settings("security") },
  { name: "10-coinjoin", go: async (p) => void (await fromMore(p, "coinJoin")) },
  { name: "11-coinjoin-mixing", scenario: "coinjoin-mixing", go: async (p) => void (await fromMore(p, "coinJoin")) },
  { name: "20-swap", extra: "&network=mainnet", go: async (p) => void (await fromMore(p, "swap")) },
  {
    name: "21-swap-sell",
    extra: "&network=mainnet",
    go: async (p) => {
      await fromMore(p, "swap");
      await p.getByTestId("dex-start-sell").tap();
      await p.getByTestId("dex-sell-amount").fill("1.5");
      await p.getByTestId("dex-sell-dry-quote").waitFor();
    },
  },
  {
    name: "22-swap-review",
    extra: "&network=mainnet",
    go: async (p) => {
      await sellToReview(p);
    },
  },
  {
    name: "23-swap-progress",
    extra: "&network=mainnet",
    go: async (p) => {
      await sellToReview(p);
      await p.getByTestId("dex-sell-confirm").tap();
      const pass = p.getByTestId("pay-confirm-passphrase");
      await p.getByTestId("pay-confirm").waitFor();
      if (await pass.isVisible()) await pass.fill("demo");
      await p.getByTestId("pay-confirm-send").tap();
      await p.getByTestId("dex-sell-progress").waitFor();
    },
  },
  {
    name: "24-swap-buy-deposit",
    extra: "&network=mainnet",
    go: async (p) => {
      await fromMore(p, "swap");
      await p.getByTestId("dex-start-buy").tap();
      await p.getByTestId("dex-asset-fold").tap();
      await p.getByLabel("Search coins").fill("btc");
      await p.getByTestId("dex-asset-BTC.BTC").tap();
      await p.getByTestId("dex-buy-amount").fill("0.01");
      await p.getByTestId("dex-buy-dry-quote").waitFor();
      await p.getByTestId("dex-buy-next-refund").tap();
      await p.getByTestId("dex-buy-refund").fill("bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4");
      await p.getByTestId("dex-buy-create-order").tap();
      await p.getByTestId("dex-buy-qr").waitFor();
    },
  },
  {
    name: "30-explore",
    extra: "&network=mainnet",
    go: async (p) => {
      await turnOn(p, "settings-gift-cards-piggycards");
      await fromMore(p, "explore-spend");
      await p.getByTestId("explore-scope").waitFor();
    },
  },
  { name: "31-explore-catalog", extra: "&network=mainnet", go: async (p) => void (await giftSignIn(p)) },
  {
    name: "32-explore-merchant",
    extra: "&network=mainnet",
    go: async (p) => {
      await giftSignIn(p);
      await openGiftOnPhone(p, "hudson market");
      await p.getByTestId("gift-amount-2500").waitFor();
    },
  },
  {
    name: "33-explore-amount",
    extra: "&network=mainnet",
    go: async (p) => {
      await giftSignIn(p);
      await openGiftOnPhone(p, "hudson market");
      await p.getByTestId("gift-amount-2500").tap();
      await p.getByTestId("gift-summary").waitFor();
    },
  },
  {
    name: "40-walletconnect",
    extra: "&network=testnet",
    go: async (p) => {
      await turnOn(p, "settings-walletconnect-toggle");
      await fromMore(p, "walletConnect");
      await p.getByTestId("walletconnect-pair-card").waitFor();
    },
  },
  {
    name: "41-walletconnect-proposal",
    extra: "&network=testnet",
    go: async (p) => {
      await turnOn(p, "settings-walletconnect-toggle");
      await fromMore(p, "walletConnect");
      await p.getByTestId("walletconnect-uri").fill(`wc:${"ab".repeat(32)}@2?relay-protocol=irn&symKey=${"cd".repeat(32)}`);
      await p.getByTestId("walletconnect-pair").tap();
      await p.getByTestId("walletconnect-proposal-sheet").waitFor();
    },
  },
  { name: "50-masternodes", scenario: "mn-list", go: async (p) => void (await fromMore(p, "masternodes")) },
  {
    name: "51-governance",
    scenario: "governance",
    go: async (p) => {
      await fromMore(p, "masternodes");
      await p.getByTestId("masternodes-tabs-governance").tap();
      await p.getByTestId("governance-clock").waitFor();
    },
  },
  {
    name: "52-governance-list",
    scenario: "governance",
    go: async (p) => {
      await fromMore(p, "masternodes");
      await p.getByTestId("masternodes-tabs-governance").tap();
      await p.getByTestId("proposal-list").scrollIntoViewIfNeeded();
    },
  },
  {
    name: "54-proposal-sheet",
    scenario: "governance",
    go: async (p) => {
      await fromMore(p, "masternodes");
      await p.getByTestId("masternodes-tabs-governance").tap();
      await p.getByTestId("proposal-row-dash-incubator-nov").tap();
      await p.getByTestId("proposal-detail-sheet").waitFor();
    },
  },
  {
    name: "55-masternode-sheet",
    scenario: "mn-list",
    go: async (p) => {
      await fromMore(p, "masternodes");
      await p.locator("[data-testid^='mn-row-']").first().tap();
      await p.getByTestId("mn-detail-sheet").waitFor();
    },
  },
  {
    name: "56-vote-sheet",
    scenario: "governance",
    go: async (p) => {
      await fromMore(p, "masternodes");
      await p.getByTestId("masternodes-tabs-governance").tap();
      await p.getByTestId("proposal-row-dash-incubator-nov").tap();
      await p.getByTestId("proposal-vote").tap();
      await p.getByTestId("vote-sheet").waitFor();
    },
  },
  {
    name: "57-register-type",
    scenario: "reg",
    go: async (p) => {
      await fromMore(p, "masternodes");
      await p.getByTestId("mn-set-up").tap();
      await p.getByTestId("reg-step-type").waitFor();
    },
  },
  {
    name: "58-register-operator",
    scenario: "reg",
    go: async (p) => {
      await fromMore(p, "masternodes");
      await p.getByTestId("mn-set-up").tap();
      await p.getByTestId("reg-continue").tap();
      await p.getByTestId("reg-step-collateral").waitFor();
      await p.getByTestId("reg-continue").tap();
      await p.getByTestId("reg-step-operator").waitFor();
      await p.getByTestId("reg-operator-key").fill("ab".repeat(48));
      await p.getByTestId("reg-service").fill("1.2.3.20:19999");
    },
  },
  {
    name: "53-names",
    scenario: "governance",
    go: async (p) => {
      await fromMore(p, "masternodes");
      await p.getByTestId("masternodes-tabs-names").tap();
    },
  },
  { name: "59-masternodes-empty", scenario: "reg", go: async (p) => void (await fromMore(p, "masternodes")) },
  { name: "60-tools-information", go: tools("information", "tools-information") },
  { name: "61-tools-console", go: tools("console", "page-tools") },
  { name: "62-tools-peers", go: tools("peers", "peers-table") },
  { name: "63-tools-repair", go: tools("repair", "page-tools") },
  { name: "64-tools-address-book", go: tools("addressBook", "page-tools") },
  { name: "65-tools-sign-verify", go: tools("signVerify", "page-tools") },
  { name: "66-tools-psbt", go: tools("psbt", "page-tools") },
  { name: "67-tools-coin-selection", go: tools("coinSelection", "coin-table") },
];

for (const theme of THEMES) {
  for (const shot of SHOTS) {
    if (FILTER && !shot.name.includes(FILTER)) continue;
    test(`More ▸ ${shot.name}, ${theme}`, async ({ page }, info) => {
      if (process.env.DW_MORE_TALL) await page.setViewportSize({ width: page.viewportSize()!.width, height: Number(process.env.DW_MORE_TALL) });
      await openPhone(page, shot.scenario ?? "funded", theme, shot.extra ?? "");
      await shot.go(page);
      await settle(page);
      expect(await horizontalOverflow(page)).toEqual([]);
      if (!OUT || info.project.name !== (process.env.DW_SHOT_PROJECT ?? "iphone-webkit")) return;
      const dir = join(OUT, theme);
      mkdirSync(dir, { recursive: true });
      await page.screenshot({ path: join(dir, `${shot.name}.png`), fullPage: false });
    });
  }
}
