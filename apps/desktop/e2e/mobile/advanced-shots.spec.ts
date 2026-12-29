import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { expect, test, type Page } from "./base";
import { FIXTURE_NOW } from "../../src/fixture/wallet";
import { THEMES } from "../helpers";
import { fromMore, giftSignInOnPhone, horizontalOverflow, openGiftOnPhone, openPhone, settle } from "./phone";

// The expert screens on a phone (Tools, Masternodes, Governance, CoinJoin, Swap, WalletConnect and
// the gift-card merchant page), light and dark, at both phone widths. DW_ADV_SHOTS=<dir> writes
// <dir>/<theme>/NN-name.png from the 390-wide iPhone and <dir>/360/<theme>/NN-name.png from the
// 360-wide Android; without it the spec walks every screen and checks nothing spills sideways.

const OUT = process.env.DW_ADV_SHOTS;
const FILTER = process.env.DW_ADV_FILTER;

type Shot = { name: string; scenario?: string; extra?: string; clock?: boolean; go: (page: Page) => Promise<void> };

const tools = (tab: string, ready: string) => async (p: Page) => {
  await fromMore(p, `tools-${tab}`);
  await p.getByTestId(ready).first().waitFor();
};
const turnOn = async (p: Page, id: string) => {
  await fromMore(p, "settings-advanced");
  await p.getByTestId(id).check();
  await p.getByTestId("compact-back").tap();
};
const masternodes = (tabId?: string) => async (p: Page) => {
  await fromMore(p, "masternodes");
  await p.getByTestId("page-masternodes").waitFor();
  if (tabId) await p.getByTestId(`masternodes-tabs-${tabId}`).tap();
};
const governance = masternodes("governance");

async function sellAmount(p: Page) {
  await fromMore(p, "swap");
  await p.getByTestId("dex-start-sell").tap();
  await p.getByTestId("dex-sell-amount").fill("1.5");
  await p.getByTestId("dex-sell-dry-quote").waitFor();
}
async function sellToReview(p: Page) {
  await sellAmount(p);
  await p.getByTestId("dex-sell-next-dest").tap();
  await p.getByTestId("dex-sell-address").fill("bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4");
  await p.getByTestId("dex-sell-next-review").tap();
  await p.getByTestId("dex-sell-summary-line").waitFor();
}
async function buyAmount(p: Page) {
  await fromMore(p, "swap");
  await p.getByTestId("dex-start-buy").tap();
  await p.getByTestId("dex-asset-fold").tap();
  await p.getByLabel("Search coins").fill("btc");
  await p.getByTestId("dex-asset-BTC.BTC").tap();
  await p.getByTestId("dex-buy-amount").fill("0.01");
  await p.getByTestId("dex-buy-dry-quote").waitFor();
}

async function giftSignIn(p: Page) {
  await turnOn(p, "settings-gift-cards-piggycards");
  await fromMore(p, "explore-spend");
  await giftSignInOnPhone(p);
  await openGiftOnPhone(p, "hudson market");
  await p.getByTestId("gift-amount-2500").waitFor();
}

const SHOTS: Shot[] = [
  { name: "10-coinjoin", go: async (p) => void (await fromMore(p, "coinJoin")) },
  { name: "11-coinjoin-mixing", scenario: "coinjoin-mixing", go: async (p) => void (await fromMore(p, "coinJoin")) },
  {
    name: "12-coinjoin-explainer",
    extra: "&coinjoin=on",
    go: async (p) => {
      await fromMore(p, "coinJoin");
      await p.getByTestId("coinjoin-explainer-open").tap();
      await p.getByTestId("coinjoin-explainer").waitFor();
    },
  },
  {
    name: "13-coinjoin-details",
    scenario: "coinjoin-mixing",
    go: async (p) => {
      await fromMore(p, "coinJoin");
      await p.getByTestId("coinjoin-details-open").tap();
      await p.getByTestId("coinjoin-sessions").waitFor();
    },
  },
  { name: "20-swap", extra: "&network=mainnet", go: async (p) => void (await fromMore(p, "swap")) },
  { name: "21-swap-sell", extra: "&network=mainnet", go: sellAmount },
  { name: "22-swap-review", extra: "&network=mainnet", go: sellToReview },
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
    name: "21b-swap-coins",
    extra: "&network=mainnet",
    go: async (p) => {
      await fromMore(p, "swap");
      await p.getByTestId("dex-start-sell").tap();
      await p.getByTestId("dex-asset-fold").tap();
      await p.getByTestId("dex-asset-fold-sheet").waitFor();
    },
  },
  { name: "24-swap-buy", extra: "&network=mainnet", go: buyAmount },
  {
    name: "25-swap-buy-deposit",
    extra: "&network=mainnet",
    go: async (p) => {
      await buyAmount(p);
      await p.getByTestId("dex-buy-next-refund").tap();
      await p.getByTestId("dex-buy-refund").fill("bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4");
      await p.getByTestId("dex-buy-create-order").tap();
      await p.getByTestId("dex-buy-qr").waitFor();
    },
  },
  { name: "32-explore-merchant", extra: "&network=mainnet", go: giftSignIn },
  {
    name: "33-explore-amount",
    extra: "&network=mainnet",
    go: async (p) => {
      await giftSignIn(p);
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
  { name: "50-masternodes", scenario: "mn-list", clock: true, go: masternodes() },
  {
    name: "51-governance",
    scenario: "governance",
    clock: true,
    go: async (p) => {
      await governance(p);
      await p.getByTestId("governance-clock").waitFor();
    },
  },
  {
    name: "52-governance-list",
    scenario: "governance",
    clock: true,
    go: async (p) => {
      await governance(p);
      await p.getByTestId("proposal-list").scrollIntoViewIfNeeded();
    },
  },
  {
    name: "52b-governance-sort",
    scenario: "governance",
    clock: true,
    go: async (p) => {
      await governance(p);
      await p.getByTestId("governance-sort").tap();
      await p.getByTestId("governance-sort-menu").waitFor();
    },
  },
  { name: "53-names", scenario: "names-vote-mixed", clock: true, go: masternodes("names") },
  {
    name: "54-proposal-sheet",
    scenario: "governance",
    clock: true,
    go: async (p) => {
      await governance(p);
      await p.getByTestId("proposal-row-dash-incubator-nov").tap();
      await p.getByTestId("proposal-detail-sheet").waitFor();
    },
  },
  {
    name: "55-masternode-sheet",
    scenario: "mn-list",
    clock: true,
    go: async (p) => {
      await masternodes()(p);
      await p.locator("[data-testid^='mn-row-']").first().tap();
      await p.getByTestId("mn-detail-sheet").waitFor();
    },
  },
  {
    name: "56-vote-sheet",
    scenario: "governance",
    clock: true,
    go: async (p) => {
      await governance(p);
      await p.getByTestId("proposal-row-dash-incubator-nov").tap();
      await p.getByTestId("proposal-vote").tap();
      await p.getByTestId("vote-sheet").waitFor();
    },
  },
  {
    name: "57-register-type",
    scenario: "reg",
    clock: true,
    go: async (p) => {
      await masternodes()(p);
      await p.getByTestId("mn-set-up").tap();
      await p.getByTestId("reg-step-type").waitFor();
    },
  },
  {
    name: "58-register-collateral",
    scenario: "reg",
    clock: true,
    go: async (p) => {
      await masternodes()(p);
      await p.getByTestId("mn-set-up").tap();
      await p.getByTestId("reg-continue").tap();
      await p.getByTestId("reg-step-collateral").waitFor();
    },
  },
  {
    name: "59-register-operator",
    scenario: "reg",
    clock: true,
    go: async (p) => {
      await masternodes()(p);
      await p.getByTestId("mn-set-up").tap();
      await p.getByTestId("reg-continue").tap();
      await p.getByTestId("reg-step-collateral").waitFor();
      await p.getByTestId("reg-continue").tap();
      await p.getByTestId("reg-step-operator").waitFor();
      await p.getByTestId("reg-operator-key").fill("ab".repeat(48));
      await p.getByTestId("reg-service").fill("1.2.3.20:19999");
    },
  },
  { name: "60-masternodes-empty", scenario: "reg", clock: true, go: masternodes() },
  {
    name: "61-masternodes-more",
    scenario: "mn-list",
    clock: true,
    go: async (p) => {
      await masternodes()(p);
      await p.getByTestId("mn-page-more").tap();
      await p.getByRole("menu").or(p.locator(".sheet")).first().waitFor();
    },
  },
  {
    name: "62-masternode-keys",
    scenario: "mn-list",
    clock: true,
    go: async (p) => {
      await masternodes()(p);
      await p.getByTestId("mn-page-more").tap();
      await p.getByRole("menuitem", { name: /Masternode keys/ }).tap();
      await p.getByTestId("mn-keys").waitFor();
    },
  },
  {
    name: "62b-masternode-key",
    scenario: "mn-list",
    clock: true,
    go: async (p) => {
      await masternodes()(p);
      await p.getByTestId("mn-page-more").tap();
      await p.getByRole("menuitem", { name: /Masternode keys/ }).tap();
      await p.getByTestId("mn-key-0-show").tap();
      await p.getByTestId("mn-key-0-panel").waitFor();
    },
  },
  {
    name: "63-governance-create",
    scenario: "governance",
    clock: true,
    go: async (p) => {
      await governance(p);
      await p.getByTestId("governance-create").tap();
      await p.getByTestId("create-name").waitFor();
    },
  },
  {
    name: "64-governance-numbers",
    scenario: "governance",
    clock: true,
    go: async (p) => {
      await governance(p);
      await p.getByTestId("governance-more").tap();
      await p.getByTestId("governance-more-numbers").tap();
      await p.getByTestId("numbers-votes").waitFor();
    },
  },
  {
    name: "65-masternode-track",
    scenario: "mn-list",
    clock: true,
    go: async (p) => {
      await masternodes()(p);
      await p.getByTestId("mn-page-more").tap();
      await p.getByRole("menuitem", { name: /Track/ }).first().tap();
      await p.getByTestId("mn-track-sheet").waitFor();
    },
  },
  {
    name: "66-name-vote",
    scenario: "names-vote-mixed",
    clock: true,
    go: async (p) => {
      await masternodes("names")(p);
      await p.locator("[data-testid^='name-row-']").first().tap();
      await p.getByTestId("name-pane-lead").waitFor();
    },
  },
  { name: "70-tools-information", go: tools("information", "tools-information") },
  { name: "71-tools-console", go: tools("console", "page-tools") },
  { name: "72-tools-peers", go: tools("peers", "peers-table") },
  { name: "73-tools-repair", go: tools("repair", "tools-repair") },
  {
    name: "73b-tools-repair-advanced",
    go: async (p) => {
      await tools("repair", "tools-repair")(p);
      await p.getByTestId("repair-advanced").tap();
      await p.getByTestId("repair-advanced-sheet").waitFor();
    },
  },
  {
    name: "73c-tools-repair-height",
    go: async (p) => {
      await tools("repair", "tools-repair")(p);
      await p.getByTestId("repair-birth-by-height").tap();
      await p.getByTestId("repair-birth-height").fill("1200000");
      await p.getByTestId("repair-birth-save").scrollIntoViewIfNeeded();
    },
  },
  { name: "74-tools-address-book", go: tools("addressBook", "page-tools") },
  { name: "75-tools-sign-verify", go: tools("signVerify", "page-tools") },
  { name: "76-tools-psbt", go: tools("psbt", "page-tools") },
  {
    name: "77-tools-psbt-loaded",
    go: async (p) => {
      await tools("psbt", "page-tools")(p);
      await p.getByTestId("psbt-paste").fill(Buffer.from("psbt\xffunsigned", "latin1").toString("base64"));
      await p.getByTestId("psbt-load-text").tap();
      await p.getByTestId("psbt-lines").waitFor();
    },
  },
  { name: "78-tools-coin-selection", go: tools("coinSelection", "coin-table") },
  {
    name: "79-tools-coin-tree",
    go: async (p) => {
      await tools("coinSelection", "coin-table")(p);
      await p.getByTestId("coins-mode-tree").tap();
    },
  },
];

for (const theme of THEMES) {
  for (const shot of SHOTS) {
    if (FILTER && !new RegExp(FILTER).test(shot.name)) continue;
    test(`Advanced ▸ ${shot.name}, ${theme}`, async ({ page }, info) => {
      if (process.env.DW_ADV_TALL) await page.setViewportSize({ width: page.viewportSize()!.width, height: Number(process.env.DW_ADV_TALL) });
      if (shot.clock) await page.clock.setFixedTime(FIXTURE_NOW);
      await openPhone(page, shot.scenario ?? "funded", theme, shot.extra ?? "");
      await shot.go(page);
      await settle(page);
      if (!process.env.DW_ADV_LOOSE) expect(await horizontalOverflow(page)).toEqual([]);
      if (!OUT || info.project.name === "iphone-chromium") return;
      const dir = info.project.name === "android-chromium" ? join(OUT, "360", theme) : join(OUT, theme);
      mkdirSync(dir, { recursive: true });
      await page.screenshot({ path: join(dir, `${shot.name}.png`), animations: "disabled", caret: "hide" });
    });
  }
}
