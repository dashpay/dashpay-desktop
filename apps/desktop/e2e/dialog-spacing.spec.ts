import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { expect, test, type Page } from "@playwright/test";
import { FIXTURE_NOW } from "../src/fixture/wallet";
import type { Route, ShellCommand } from "../src/api/generated/types";
import { FIXTURE_WALLET_ID } from "../src/fixture/scenarios";
import { HOME } from "../src/fixture/masternodes";
import { seedExplainerDismissed } from "./coinjoin";
import { payFromDashWallet } from "./dashpay";
import { fixtureUrl, fontsReady, THEMES, sendFromDash } from "./helpers";
import { spacingIssues } from "./spacing";
import { PAYEE } from "./wallet";

// Dialog and form spacing: each state below opens a dialog or an inline form and checks that no
// two stacked blocks sit closer than the form rhythm allows (e2e/spacing.ts), in light and dark,
// at the smallest window and the default one. DW_SPACING_SHOTS=<dir> also writes a shot of each
// state's dialog or form there, for before and after comparisons.
test.skip(({ browserName }) => browserName !== "chromium", "spacing is measured in Chromium");

const SHOTS = process.env.DW_SPACING_SHOTS;
const SIZES: [number, number][] = [
  [920, 600],
  [1280, 820],
];

type Go = (page: Page) => Promise<unknown>;
/** `within`: the form checked, when it isn't a dialog. */
type State = { scenario: string; extra?: string; clock?: boolean; within?: string; go: Go };

const MAINNET = "&network=mainnet";
const enableGiftCards = async (page: Page, ...providers: ("PiggyCards" | "CTX" | "Bitrefill")[]) => {
  await page.getByTestId("sidebar-settings").click();
  for (const p of providers) await page.getByRole("checkbox", { name: p, exact: true }).check();
  await page.getByTestId("sidebar-explore").click();
  await page.getByTestId("explore-scope-all").click();
};
const piggySignup = async (page: Page, within = page.getByTestId("piggy-account-panel")) => {
  await within.getByLabel("Email", { exact: true }).fill("fixture@example.invalid");
  await within.getByLabel("I accept the PiggyCards terms and conditions").check();
  await within.getByRole("button", { name: "Send email code" }).click();
  await within.getByLabel("Email code", { exact: true }).waitFor();
};
const ctxLogin = async (page: Page) => {
  const panel = page.getByTestId("ctx-account-panel");
  await panel.getByLabel("Email", { exact: true }).fill("ctx@example.invalid");
  await panel.getByRole("button", { name: "Send login code" }).click();
  await panel.getByLabel("Verification code", { exact: true }).waitFor();
};
/** The providers' accounts, behind Stores ▸ My gift cards. */
const openAccounts = async (page: Page) => {
  if (!(await page.getByTestId("gift-accounts-toggle").isVisible())) await page.getByTestId("explore-my-cards").click();
  await page.getByTestId("gift-accounts-toggle").click();
  await page.getByTestId("gift-accounts-drawer").waitFor();
};
const command = (page: Page, c: ShellCommand) => page.evaluate((c) => window.__dwFixture!.shellCommand(c), c);
const navigate = async (page: Page, route: Route) => {
  await command(page, { kind: "navigate", route });
  await page.getByTestId(`page-${route}`).waitFor();
};
const settingsSheet = (tab: string, button: string, ready: string) => async (page: Page) => {
  await navigate(page, "settings");
  await page.getByTestId(`settings-tabs-${tab}`).click();
  await page.getByTestId(button).click();
  await page.getByTestId(ready).waitFor();
};
const shell = (c: ShellCommand, ready: string) => async (page: Page) => {
  await command(page, c);
  await page.getByTestId(ready).waitFor();
};
const masternodes = async (page: Page, ready: string) => {
  await page.getByTestId("sidebar-masternodes").click();
  await page.getByTestId(ready).waitFor();
};
const profile = async (page: Page) => {
  await navigate(page, "profile");
  await page.getByTestId("profile-outcomes").waitFor();
};

const STATES: Record<string, State> = {
  "gift-piggy-signup": {
    scenario: "funded",
    extra: MAINNET,
    within: "[data-testid=piggy-account-panel]",
    go: async (page) => {
      await enableGiftCards(page, "PiggyCards");
      await openAccounts(page);
      await page.getByLabel("Email", { exact: true }).waitFor();
    },
  },
  "gift-piggy-code": {
    scenario: "funded",
    extra: MAINNET,
    within: "[data-testid=piggy-account-panel]",
    go: async (page) => {
      await enableGiftCards(page, "PiggyCards");
      await openAccounts(page);
      await piggySignup(page);
    },
  },
  "gift-piggy-code-error": {
    scenario: "funded",
    extra: MAINNET,
    within: "[data-testid=piggy-account-panel]",
    go: async (page) => {
      await enableGiftCards(page, "PiggyCards");
      await openAccounts(page);
      await piggySignup(page);
      await page.getByLabel("Email code", { exact: true }).fill("000000");
      await page.getByRole("button", { name: "Verify email" }).click();
      await page.getByTestId("piggy-account-panel").getByRole("alert").waitFor();
    },
  },
  "gift-accounts-signed-out": {
    scenario: "funded",
    extra: MAINNET,
    go: async (page) => {
      await enableGiftCards(page, "PiggyCards", "CTX", "Bitrefill");
      await openAccounts(page);
      await page.getByTestId("bitrefill-sign-in").waitFor();
    },
  },
  "gift-accounts-codes": {
    scenario: "funded",
    extra: MAINNET,
    go: async (page) => {
      await enableGiftCards(page, "PiggyCards", "CTX", "Bitrefill");
      await openAccounts(page);
      await piggySignup(page);
      await ctxLogin(page);
    },
  },
  "gift-accounts-signed-in": {
    scenario: "funded",
    extra: MAINNET,
    go: async (page) => {
      await enableGiftCards(page, "PiggyCards", "CTX", "Bitrefill");
      await openAccounts(page);
      await piggySignup(page);
      await page.getByLabel("Email code", { exact: true }).fill("123456");
      await page.getByRole("button", { name: "Verify email" }).click();
      await ctxLogin(page);
      await page.getByLabel("Verification code", { exact: true }).fill("123456");
      await page.getByTestId("ctx-account-panel").getByRole("button", { name: "Verify" }).click();
      await page.getByTestId("bitrefill-sign-in").click();
      await page.getByTestId("bitrefill-sign-out").waitFor();
      await page.getByTestId("ctx-account-panel").getByRole("button", { name: "Sign out" }).waitFor();
      await page.getByTestId("piggy-account-panel").getByRole("button", { name: "Sign out" }).waitFor();
    },
  },
  "gift-accounts-can-sign-in": {
    scenario: "funded",
    extra: MAINNET,
    go: async (page) => {
      await STATES["gift-accounts-signed-in"].go(page);
      await page.getByTestId("piggy-account-panel").getByRole("button", { name: "Sign out" }).click();
      await page.getByTestId("ctx-account-panel").getByRole("button", { name: "Sign out" }).click();
      await page.getByTestId("piggy-account-panel").getByRole("button", { name: "Use another account" }).waitFor();
      await page.getByTestId("ctx-account-panel").getByRole("button", { name: "Send login code" }).waitFor();
    },
  },
  "gift-checkout-sign-in": {
    scenario: "funded",
    extra: MAINNET,
    within: "[data-testid=ctx-account-panel]",
    go: async (page) => {
      await enableGiftCards(page, "CTX");
      await page.locator('[data-testid="explore-merchant-row"][data-gift-key="hudson market"]').click();
      await page.getByTestId("gift-custom-input").fill("25");
      await page.getByTestId("gift-quote-submit").click();
      await page.getByTestId("ctx-account-panel").waitFor();
    },
  },
  "settings-change-passphrase": { scenario: "funded", go: settingsSheet("security", "settings-change-passphrase", "settings-change-current") },
  "settings-wipe": { scenario: "funded", go: settingsSheet("security", "settings-wipe", "settings-wipe-sentence") },
  "settings-xpub": { scenario: "funded", go: settingsSheet("wallets", `settings-wallet-${FIXTURE_WALLET_ID.slice(0, 8)}-xpub`, "settings-xpub-key") },
  "recovery-phrase": { scenario: "funded", go: shell({ kind: "recoveryPhrase" }, "recovery-passphrase-field") },
  about: { scenario: "funded", go: shell({ kind: "about" }, "about") },
  "open-uri": { scenario: "funded", go: shell({ kind: "openUri" }, "open-uri") },
  "sync-status": { scenario: "funded", go: async (page) => (await page.getByTestId("status-sync").click(), page.getByTestId("sync-sheet").waitFor()) },
  "balance-info": { scenario: "funded", go: async (page) => (await page.getByTestId("breakdown-core").click(), page.getByTestId("balance-info-sheet").waitFor()) },
  "receive-request": {
    scenario: "funded",
    go: async (page) => {
      await navigate(page, "receive");
      await page.getByTestId("request-label").fill("Rent");
      await page.getByTestId("request-amount").fill("0.25");
      await page.getByTestId("request-create").and(page.locator(":enabled")).click();
      await page.getByTestId("request-qr").waitFor();
    },
  },
  "pay-confirm": {
    scenario: "funded",
    go: async (page) => {
      await navigate(page, "pay");
      await page.getByTestId("pay-address").fill(PAYEE);
      await sendFromDash(page);
      await page.getByTestId("pay-amount").fill("0.5");
      await page.getByTestId("pay-continue").and(page.locator(":enabled")).click();
      await page.getByTestId("pay-confirm-passphrase").waitFor();
    },
  },
  "coinjoin-explainer": {
    scenario: "coinjoin-enabled",
    go: async (page) => {
      await navigate(page, "coinJoin");
      await page.getByTestId("coinjoin-explainer-open").click();
      await page.getByTestId("coinjoin-explainer").waitFor();
    },
  },
  "dashpay-faq": {
    scenario: "dashpay-no-identity",
    go: async (page) => {
      await navigate(page, "joinDashPay");
      await page.getByTestId("join-faq").click();
      await page.getByTestId("dashpay-faq").waitFor();
    },
  },
  "dashpay-voting-info": {
    scenario: "dashpay-contest-pending",
    go: async (page) => {
      await page.getByTestId("dashpay-card-action").click();
      await page.getByTestId("voting-info").waitFor();
    },
  },
  "contacts-add": {
    scenario: "dashpay-registered",
    within: "[data-testid=add-contact]",
    go: async (page) => {
      await navigate(page, "contacts");
      await page.getByTestId("contacts-add").click();
      await page.getByRole("searchbox", { name: "Search username" }).waitFor();
    },
  },
  "profile-share": {
    scenario: "dashpay-registered",
    go: async (page) => {
      await profile(page);
      await page.getByTestId("profile-share").click();
      await page.getByTestId("profile-share-sheet").getByTestId("add-contact-qr").waitFor();
    },
  },
  "profile-edit": {
    scenario: "dashpay-registered",
    go: async (page) => {
      await profile(page);
      await page.getByTestId("profile-edit").click();
      await page.getByTestId("edit-profile-sheet").waitFor();
    },
  },
  "governance-vote": {
    scenario: "governance-vote-refused",
    clock: true,
    go: async (page) => {
      await masternodes(page, "proposal-pane-chip");
      await page.getByTestId("proposal-row-dashcon-2027-venue").click();
      await page.getByTestId("proposal-vote").click();
      await page.getByTestId("vote-outcome-yes").click();
      await page.getByTestId("vote-privacy").waitFor();
    },
  },
  "governance-numbers": {
    scenario: "governance",
    clock: true,
    go: async (page) => {
      await masternodes(page, "proposal-pane-chip");
      await page.getByTestId("governance-more").click();
      await page.getByTestId("governance-more-numbers").click();
      await page.getByTestId("numbers-votes").waitFor();
    },
  },
  "governance-create": {
    scenario: "governance",
    clock: true,
    go: async (page) => {
      await masternodes(page, "proposal-pane-chip");
      await page.getByTestId("governance-create").click();
      await page.getByTestId("create-name").waitFor();
    },
  },
  "masternode-keys": {
    scenario: "mn-list",
    clock: true,
    go: async (page) => {
      await masternodes(page, "mn-facts");
      await page.getByTestId("mn-page-more").click();
      await page.getByRole("menuitem", { name: "Masternode keys" }).click();
      await page.getByTestId("mn-keys").waitFor();
    },
  },
  "masternode-register": {
    scenario: "reg",
    clock: true,
    go: async (page) => {
      await masternodes(page, "page-masternodes");
      await page.getByTestId("mn-set-up").click();
      await page.getByTestId("reg-step-type").waitFor();
    },
  },
  "masternode-change-keys": {
    scenario: "mn-list",
    clock: true,
    go: async (page) => {
      await masternodes(page, "page-masternodes");
      await page.getByTestId(`mn-row-${HOME}`).click();
      await page.getByTestId("mn-change-keys").click();
      await page.getByTestId("mn-change-nothing").waitFor();
    },
  },
  "username-instant-offer": {
    scenario: "dashpay-no-identity",
    extra: MAINNET,
    go: async (page) => {
      await navigate(page, "joinDashPay");
      await page.getByTestId("join-create").click();
      await payFromDashWallet(page);
      await page.getByTestId("registration-name-field").fill("alice");
      await page.getByTestId("registration-next").and(page.locator(":enabled")).click();
      await page.getByTestId("instant-offer").waitFor();
    },
  },
  "onboarding-restore-file": {
    scenario: "no-wallet-backup-file",
    within: "[data-testid=onboarding-restoreFile]",
    go: async (page) => {
      await page.getByTestId("onboarding-restore-file").click();
      await page.getByTestId("restore-file-choose").waitFor();
    },
  },
  "swap-sell": {
    scenario: "funded",
    extra: MAINNET,
    within: "[data-testid=dex-sell-flow]",
    go: async (page) => {
      await page.getByTestId("sidebar-swap").click();
      await page.getByTestId("dex-start-sell").click();
      await page.getByTestId("dex-sell-amount").fill("1.5");
      await page.getByTestId("dex-sell-dry-quote").waitFor();
    },
  },
};

for (const theme of THEMES) {
  for (const [name, state] of Object.entries(STATES)) {
    test(`dialog spacing ${name} ${theme}`, async ({ page }) => {
      await seedExplainerDismissed(page);
      if (state.clock) await page.clock.setFixedTime(FIXTURE_NOW);
      await page.setViewportSize({ width: SIZES[1][0], height: SIZES[1][1] });
      await page.goto(fixtureUrl(state.scenario, theme, state.extra ?? ""));
      await page.locator("[data-testid=toolbar], [data-testid=lock-screen], [data-testid=onboarding-welcome]").first().waitFor();
      await state.go(page);
      if (state.within) await expect(page.locator(state.within).first()).toBeVisible();
      await page.mouse.move(0, 0);
      for (const [width, height] of SIZES) {
        await page.setViewportSize({ width, height });
        await fontsReady(page);
        const issues = await spacingIssues(page, state.within);
        if (process.env.DW_SPACING_REPORT_ONLY) console.log(`SPACING ${name} ${theme} ${width}x${height} ${JSON.stringify(issues)}`);
        else expect(issues, `${name} at ${width}x${height}`).toEqual([]);
      }
      if (SHOTS) {
        mkdirSync(SHOTS, { recursive: true });
        const target = page.locator(state.within ?? "[role=dialog]").filter({ visible: true }).last();
        await target.screenshot({ path: join(SHOTS, `${name}-${theme}.png`), animations: "disabled", caret: "hide" });
      }
    });
  }
}
