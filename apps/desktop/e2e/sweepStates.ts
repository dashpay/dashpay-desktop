import { expect, type Page } from "@playwright/test";
import type { Route, ShellCommand, ToolsTab } from "../src/api/generated/types";
import { FIXTURE_WALLET_ID } from "../src/fixture/scenarios";
import { EXPLORE_NETWORK, openExplore, openTransfer, sendFromDash } from "./helpers";
import { PAYEE } from "./wallet";

// The window's screens and the sheets that open over one, and how to reach each: the layout sweep
// (layout-sweep.spec.ts) and the languages' fit (languages-fit.spec.ts).

type Go = (page: Page) => Promise<unknown>;
/** `covered`: the screen covers the sidebar (onboarding, the lock screen, a launch sheet), so it has no collapsed variant. */
export type State = { scenario: string; extra?: string; clock?: boolean; covered?: boolean; go: Go };

const command = (page: Page, c: ShellCommand) => page.evaluate((c) => window.__dwFixture!.shellCommand(c), c);
const navigate = (route: Route) => async (page: Page) => {
  await command(page, { kind: "navigate", route });
  await page.getByTestId(`page-${route}`).waitFor();
};
const tools = (tab: ToolsTab, ready: string) => async (page: Page) => {
  await command(page, { kind: "tools", tab });
  await page.getByTestId(ready).waitFor();
};
const settings = (tab: string, open?: [button: string, ready: string]) => async (page: Page) => {
  await navigate("settings")(page);
  await page.getByTestId(`settings-tabs-${tab}`).click();
  if (open) {
    await page.getByTestId(open[0]).click();
    await page.getByTestId(open[1]).waitFor();
  }
};
const masternodes = (ready: string) => async (page: Page) => {
  await page.getByTestId("sidebar-masternodes").click();
  await page.getByTestId(ready).waitFor();
};
const profile = (ready: string) => async (page: Page) => {
  await navigate("profile")(page);
  await page.getByTestId(ready).waitFor();
};

export const STATES: Record<string, State> = {
  // Pages.
  home: { scenario: "funded", go: (page) => page.getByTestId("hero").waitFor() },
  "home-dashpay": { scenario: "dashpay-registered", go: (page) => page.getByTestId("home-frequent").waitFor() },
  "home-empty": { scenario: "empty", go: (page) => page.getByTestId("hero").waitFor() },
  pay: { scenario: "funded", go: navigate("pay") },
  // Max where all that can be sent is in Mixed: the form says so under the amount (#3244).
  "pay-max-in-mixed": {
    scenario: "coins-all-mixed",
    go: async (page) => {
      await page.evaluate(() => {
        const f = window.__dwFixture!;
        const w = f.world.wallets[0];
        const network = f.world.launch.network.dirName;
        const { walletId } = w.summary;
        f.world.coinjoin.mixers[walletId] = {
          state: "mixing", stopReason: null, status: { kind: "idle" },
          progress: { overallPercent: 100, denominatedPercent: 100, partiallyMixedPercent: 100, mixedPercent: 100, averageRounds: 4 },
          sessions: [], queueSize: 0,
        } as never;
        Object.assign(w.summary.balances!, { unconfirmed: 0 });
        w.rows = w.rows.filter((r) => r.status.kind !== "unconfirmed");
        w.coins = w.coins.filter((c) => c.confirmations > 0);
        Object.assign(f.world.pending.shielded!, { account: "binding", ready: false });
        f.emit({ kind: "coinJoin", network, walletId });
        f.emit({ kind: "balances", network, walletId, balances: null });
        f.emit({ kind: "platform", network, walletId, change: { domain: "shielded" } });
      });
      await navigate("pay")(page);
      await page.getByTestId("pay-max").click();
      await page.getByTestId("pay-amount").and(page.locator('[aria-invalid="true"]')).waitFor();
    },
  },
  receive: { scenario: "funded", go: async (page) => (await navigate("receive")(page), page.getByTestId("receive-qr").waitFor()) },
  contacts: { scenario: "dashpay-registered", go: navigate("contacts") },
  activity: { scenario: "funded", go: async (page) => (await navigate("activity")(page), page.getByTestId("tx-list").waitFor()) },
  "activity-table": {
    scenario: "funded",
    go: async (page) => {
      await navigate("activity")(page);
      await page.getByTestId("tx-mode-table").click();
      await page.getByTestId("tx-table").waitFor();
    },
  },
  coinjoin: { scenario: "coinjoin-enabled", go: navigate("coinJoin") },
  explore: { scenario: "funded", extra: EXPLORE_NETWORK, go: openExplore },
  marketplace: { scenario: "dashpay-registered", go: navigate("marketplace") },
  notifications: { scenario: "dashpay-registered", go: async (page) => (await navigate("notifications")(page), page.getByTestId("notifications-earlier").waitFor()) },
  profile: { scenario: "dashpay-registered", go: profile("profile-outcomes") },
  "profile-no-username": { scenario: "dashpay-no-username", go: profile("profile-choose-name") },
  "join-dashpay": { scenario: "dashpay-no-identity", go: navigate("joinDashPay") },
  "settings-general": { scenario: "funded", go: settings("general") },
  "settings-security": { scenario: "funded", go: settings("security") },
  "settings-wallets": { scenario: "funded", go: settings("wallets") },
  "settings-coinjoin": { scenario: "funded", go: settings("coinjoin") },
  "settings-backups": { scenario: "funded", go: settings("backups") },
  "settings-advanced": { scenario: "funded", go: settings("advanced") },
  "settings-about": { scenario: "funded", go: settings("about") },
  "tools-information": { scenario: "funded", go: tools("information", "tools-information") },
  "tools-console": { scenario: "funded", go: tools("console", "console-line") },
  "tools-peers": { scenario: "funded", go: tools("peers", "peers-table") },
  "tools-repair": { scenario: "funded", go: tools("repair", "tools-repair") },
  "tools-address-book": { scenario: "funded", go: tools("addressBook", "address-book-table") },
  "tools-sign-verify": { scenario: "funded", go: tools("signVerify", "tools-signVerify") },
  "tools-psbt": { scenario: "funded", go: tools("psbt", "psbt-paste") },
  "tools-coin-selection": { scenario: "funded", go: tools("coinSelection", "coin-table") },
  governance: { scenario: "governance", clock: true, go: masternodes("proposal-pane-chip") },
  "governance-names": {
    scenario: "names-vote-mixed",
    clock: true,
    go: async (page) => {
      await masternodes("page-masternodes")(page);
      await page.getByTestId("masternodes-tabs-names").click();
      await page.getByTestId("name-pane-lead").waitFor();
    },
  },
  "my-masternodes": { scenario: "mn-list", clock: true, go: masternodes("mn-facts") },
  "my-masternodes-empty": { scenario: "mn-empty", clock: true, go: masternodes("mn-empty") },
  "onboarding-welcome": { scenario: "no-wallet", covered: true, go: (page) => page.getByTestId("onboarding-welcome").waitFor() },
  "onboarding-passphrase": {
    scenario: "no-wallet",
    covered: true,
    go: async (page) => {
      await page.getByTestId("onboarding-create").click();
      await page.getByTestId("onboarding-passphrase-new").waitFor();
    },
  },
  "onboarding-restore": {
    scenario: "no-wallet",
    covered: true,
    go: async (page) => {
      await page.getByTestId("onboarding-restore").click();
      await page.getByTestId("restore-input").waitFor();
    },
  },
  lock: { scenario: "locked", covered: true, go: (page) => page.getByTestId("lock-screen").waitFor() },

  // Sheets and popovers.
  "sheet-tx-detail": {
    scenario: "funded",
    go: async (page) => {
      await navigate("activity")(page);
      await page.locator("[data-txid]").first().click();
      await page.getByTestId("tx-detail-facts").waitFor();
    },
  },
  "sheet-balance-info": {
    scenario: "funded",
    go: async (page) => {
      await page.getByTestId("breakdown-core").click();
      await page.getByTestId("balance-info-sheet").waitFor();
    },
  },
  "sheet-sync": { scenario: "funded", go: async (page) => (await page.getByTestId("status-sync").click(), page.getByTestId("sync-sheet").waitFor()) },
  "sheet-transfer": { scenario: "funded", go: (page) => openTransfer(page, "coreToShielded") },
  "sheet-request": {
    scenario: "funded",
    go: async (page) => {
      await navigate("receive")(page);
      await page.getByTestId("request-label").fill("Rent");
      await page.getByTestId("request-amount").fill("0.25");
      const create = page.getByTestId("request-create");
      await create.and(page.locator(":enabled")).waitFor();
      await create.click();
      await page.getByTestId("request-qr").waitFor();
    },
  },
  "sheet-pay-confirm": {
    scenario: "funded",
    go: async (page) => {
      await navigate("pay")(page);
      await page.getByTestId("pay-address").fill(PAYEE);
      await sendFromDash(page);
      await page.getByTestId("pay-amount").fill("0.5");
      await page.getByTestId("pay-continue").and(page.locator(":enabled")).click();
      await page.getByTestId("pay-confirm-passphrase").waitFor();
    },
  },
  "sheet-about": { scenario: "funded", go: async (page) => (await command(page, { kind: "about" }), page.getByTestId("about").waitFor()) },
  "sheet-open-uri": { scenario: "funded", go: async (page) => (await command(page, { kind: "openUri" }), page.getByTestId("open-uri").waitFor()) },
  "sheet-recovery-phrase": {
    scenario: "funded",
    go: async (page) => (await command(page, { kind: "recoveryPhrase" }), page.getByTestId("recovery-passphrase-field").waitFor()),
  },
  "sheet-saved-links": { scenario: "saved-links", covered: true, go: (page) => page.getByTestId("saved-links").getByTestId("saved-link").nth(2).waitFor() },
  "sheet-change-passphrase": { scenario: "funded", go: settings("security", ["settings-change-passphrase", "settings-change-current"]) },
  "sheet-wipe": { scenario: "funded", go: settings("security", ["settings-wipe", "settings-wipe-sentence"]) },
  "sheet-xpub": { scenario: "funded", go: settings("wallets", [`settings-wallet-${FIXTURE_WALLET_ID.slice(0, 8)}-xpub`, "settings-xpub-key"]) },
  "sheet-coinjoin-explainer": {
    scenario: "coinjoin-enabled",
    go: async (page) => {
      await navigate("coinJoin")(page);
      await page.getByTestId("coinjoin-explainer-open").click();
      await page.getByTestId("coinjoin-explainer").waitFor();
    },
  },
  "sheet-dashpay-faq": {
    scenario: "dashpay-no-identity",
    go: async (page) => {
      await navigate("joinDashPay")(page);
      await page.getByTestId("join-faq").click();
      await page.getByTestId("dashpay-faq").waitFor();
    },
  },
  "sheet-voting-info": {
    scenario: "dashpay-contest-pending",
    go: async (page) => {
      await page.getByTestId("dashpay-card-action").click();
      await page.getByTestId("voting-info").waitFor();
    },
  },
  "sheet-add-contact": {
    scenario: "dashpay-registered",
    go: async (page) => {
      await navigate("contacts")(page);
      await page.getByTestId("contacts-add").click();
      await page.getByRole("searchbox", { name: "Search username" }).waitFor();
    },
  },
  "sheet-profile-share": {
    scenario: "dashpay-registered",
    go: async (page) => {
      await profile("profile-outcomes")(page);
      await page.getByTestId("profile-share").click();
      await page.getByTestId("profile-share-sheet").getByTestId("add-contact-qr").waitFor();
    },
  },
  "sheet-edit-profile": {
    scenario: "dashpay-registered",
    go: async (page) => {
      await profile("profile-outcomes")(page);
      await page.getByTestId("profile-edit").click();
      await page.getByTestId("edit-profile-sheet").waitFor();
    },
  },
  "sheet-top-up": {
    scenario: "dashpay-registered",
    go: async (page) => {
      await profile("profile-outcomes")(page);
      await page.getByTestId("profile-top-up").click();
      await page.getByTestId("topup-next").waitFor();
    },
  },
  "sheet-withdraw": {
    scenario: "dashpay-registered",
    go: async (page) => {
      await profile("profile-outcomes")(page);
      await page.getByTestId("profile-withdraw").click();
      await expect(page.getByTestId("withdraw-next")).toBeEnabled();
    },
  },
  "popover-bell": {
    scenario: "dashpay-registered",
    go: async (page) => {
      await page.getByTestId("home-frequent").waitFor();
      await page.getByTestId("toolbar-bell").click();
      await page.getByTestId("bell-new").waitFor();
    },
  },
  "popover-wallet-menu": {
    scenario: "dashpay-two-wallets",
    go: async (page) => {
      await page.getByTestId("toolbar-wallet-picker").click();
      await page.getByTestId("toolbar-wallet-menu").waitFor();
    },
  },
  "sheet-governance-vote": {
    scenario: "governance-vote-refused",
    clock: true,
    go: async (page) => {
      await masternodes("proposal-pane-chip")(page);
      await page.getByTestId("proposal-row-dashcon-2027-venue").click();
      await page.getByTestId("proposal-vote").click();
      await page.getByTestId("vote-outcome-yes").click();
      await page.getByTestId("vote-privacy").waitFor();
    },
  },
  "sheet-governance-numbers": {
    scenario: "governance",
    clock: true,
    go: async (page) => {
      await masternodes("proposal-pane-chip")(page);
      await page.getByTestId("governance-more").click();
      await page.getByTestId("governance-more-numbers").click();
      await page.getByTestId("numbers-votes").waitFor();
    },
  },
  "sheet-governance-create": {
    scenario: "governance",
    clock: true,
    go: async (page) => {
      await masternodes("proposal-pane-chip")(page);
      await page.getByTestId("governance-create").click();
      await page.getByTestId("create-name").waitFor();
    },
  },
  "sheet-mn-keys": {
    scenario: "mn-list",
    clock: true,
    go: async (page) => {
      await masternodes("mn-facts")(page);
      await page.getByTestId("mn-page-more").click();
      await page.getByRole("menuitem", { name: "Masternode keys" }).click();
      await page.getByTestId("mn-keys").waitFor();
    },
  },
  "sheet-mn-register": {
    scenario: "reg",
    clock: true,
    go: async (page) => {
      await masternodes("page-masternodes")(page);
      await page.getByTestId("mn-set-up").click();
      await page.getByTestId("reg-step-type").waitFor();
    },
  },
};
