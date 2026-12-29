import { expect, type Locator, type Page } from "@playwright/test";
import { CLUB, EXTERNAL_SIGNATURE, HOME, KEY_OWNER, OP_PREPARED, OP_UPDATE_SAVED } from "../src/fixture/masternodes";

// Every masternode sheet that asks a credential, opened up to the press that asks it.

export const SH_ROW = `mn-row-${"ec".repeat(32)}`;
export const nav = (page: Page, route: string) => page.evaluate((route) => window.__dwFixture!.shellCommand({ kind: "navigate", route } as never), route);

export const masternodes = async (page: Page) => {
  await nav(page, "masternodes");
  await expect(page.getByTestId("page-masternodes")).toBeVisible({ timeout: 20_000 });
};
export const sharedPane = async (page: Page) => {
  await masternodes(page);
  await page.getByTestId(SH_ROW).click();
  await expect(page.getByTestId("sh-detail")).toBeVisible({ timeout: 20_000 });
};
export const tick = async (target: Locator) => {
  const input = (await target.evaluate((e) => e.tagName === "INPUT")) ? target : target.locator("input");
  await input.check();
};

export type MasternodeSheet = { name: string; scenario: string; pad: string; go: (page: Page) => Promise<Locator> };
export const SHEETS: MasternodeSheet[] = [
  {
    name: "a vote",
    scenario: "governance",
    pad: "vote-pin",
    go: async (page) => {
      await masternodes(page);
      await page.getByTestId("masternodes-tabs-governance").click();
      await page.getByTestId("proposal-row-dash-incubator-nov").click();
      await page.getByTestId("proposal-vote").click();
      await page.getByTestId("vote-outcome-yes").click();
      return page.getByTestId("vote-send");
    },
  },
  {
    name: "a username vote",
    scenario: "names-vote-mixed",
    pad: "name-vote-pin",
    go: async (page) => {
      await masternodes(page);
      await page.getByTestId("masternodes-tabs-names").click();
      await page.getByTestId("name-row-a11ce").click();
      await page.getByTestId("name-vote").click();
      await page.getByTestId("name-choice-abstain").click();
      return page.getByTestId("name-vote-send");
    },
  },
  {
    name: "Register",
    scenario: "reg",
    pad: "reg-pin",
    go: async (page) => {
      await masternodes(page);
      await page.getByTestId("mn-set-up").click();
      await page.getByTestId("reg-continue").click();
      await page.getByTestId("reg-step-collateral").waitFor();
      await page.getByTestId("reg-continue").click();
      await page.getByTestId("reg-operator-key").fill("ab".repeat(48));
      await page.getByTestId("reg-service").fill("1.2.3.20:19999");
      await page.getByTestId("reg-continue").click();
      await page.getByTestId("reg-owner").waitFor();
      await page.getByTestId("reg-continue").click();
      await expect(page.getByTestId("reg-review-total")).toBeVisible();
      return page.getByTestId("reg-register");
    },
  },
  {
    name: "Register ▸ Prove",
    scenario: "reg-prepared",
    pad: "reg-pin",
    go: async (page) => {
      await masternodes(page);
      await page.getByTestId(`mn-op-continue-${OP_PREPARED}`).click();
      await page.getByTestId("reg-signature").fill(EXTERNAL_SIGNATURE);
      return page.getByTestId("reg-submit");
    },
  },
  {
    name: "a key change",
    scenario: "mn-list",
    pad: "mn-change-pin",
    go: async (page) => {
      await masternodes(page);
      await page.getByTestId(`mn-row-${HOME}`).click();
      await page.getByTestId("mn-change-keys").click();
      await page.getByTestId("mn-change-operator-keychain").click();
      await expect(page.getByTestId("mn-change-review-fee")).toBeVisible();
      return page.getByTestId("mn-change-send");
    },
  },
  {
    name: "Create a proposal",
    scenario: "governance",
    pad: "create-pin",
    go: async (page) => {
      await masternodes(page);
      await page.getByTestId("masternodes-tabs-governance").click();
      await page.getByTestId("governance-create").click();
      await page.getByTestId("create-name").fill("desktop-translations");
      await page.getByTestId("create-url").fill("https://www.dashcentral.org/p/desktop-translations");
      await page.getByTestId("create-continue").click();
      await page.getByTestId("create-amount").fill("10");
      await page.getByTestId("create-continue").click();
      await expect(page.getByTestId("create-review-total")).toBeVisible();
      return page.getByTestId("create-pay");
    },
  },
  {
    name: "Resend",
    scenario: "mn-update-saved-behind-sent",
    pad: "mn-op-resend-pin",
    go: async (page) => {
      await masternodes(page);
      await page.getByTestId(`mn-op-resend-${OP_UPDATE_SAVED}`).click();
      await expect(page.getByTestId("mn-op-resend-sheet")).toBeVisible({ timeout: 20_000 });
      return page.getByTestId("mn-op-resend-confirm");
    },
  },
  {
    name: "a key change saved unsent",
    scenario: "mn-update-saved-behind-sent",
    pad: "mn-change-unsent-pin",
    go: async (page) => {
      await masternodes(page);
      await page.getByTestId(`mn-row-${HOME}`).click();
      await page.getByTestId("mn-change-keys").click();
      await expect(page.getByTestId("mn-change-unsent")).toBeVisible({ timeout: 20_000 });
      return page.getByTestId("mn-change-unsent-resend");
    },
  },
  {
    name: "a rewards withdrawal",
    scenario: "mn-track",
    pad: "mn-withdraw-pin",
    go: async (page) => {
      await masternodes(page);
      await page.getByTestId(`mn-row-${CLUB}`).click();
      await page.getByTestId("mn-withdraw-open").click();
      await page.getByTestId("mn-withdraw-add").click();
      await page.getByTestId("mn-add-owner").click();
      await page.getByTestId("mn-add-key-input").fill(KEY_OWNER);
      await page.getByTestId("mn-add-key-submit").click();
      await expect(page.getByTestId("mn-add-key-result")).toBeVisible({ timeout: 20_000 });
      await page.getByTestId("mn-add-key-done").click();
      await page.getByTestId("mn-withdraw-max").click();
      await page.getByTestId("mn-withdraw-next").click();
      await expect(page.getByTestId("mn-withdraw-review")).toBeVisible({ timeout: 20_000 });
      return page.getByTestId("mn-withdraw-send");
    },
  },
  {
    name: "a shared masternode's Dissolve",
    scenario: "sh-detail",
    pad: "sh-dissolve-credential-pin",
    go: async (page) => {
      await sharedPane(page);
      await page.getByTestId("sh-dissolve-open").click();
      await expect(page.getByTestId("sh-dissolve-figures")).toBeVisible({ timeout: 20_000 });
      await tick(page.getByTestId("sh-dissolve-accept"));
      return page.getByTestId("sh-dissolve-now");
    },
  },
  {
    name: "a shared masternode's Dissolve together",
    scenario: "sh-detail",
    pad: "sh-together-credential-pin",
    go: async (page) => {
      await sharedPane(page);
      await page.getByTestId("sh-dissolve-open").click();
      await page.getByTestId("sh-dissolve-together").click();
      await expect(page.getByTestId("sh-together-fee")).toBeVisible({ timeout: 20_000 });
      return page.getByTestId("sh-together-start");
    },
  },
  {
    name: "a shared masternode's key change",
    scenario: "sh-detail",
    pad: "sh-keychange-credential-pin",
    go: async (page) => {
      await sharedPane(page);
      await page.getByTestId("sh-keychange-open").click();
      await tick(page.getByTestId("sh-keychange-voting-keychain"));
      return page.getByTestId("sh-keychange-start");
    },
  },
  {
    name: "a shared masternode's standby",
    scenario: "sh-standby-none",
    pad: "sh-standby-create-credential-pin",
    go: async (page) => {
      await sharedPane(page);
      await page.getByTestId("sh-standby-create").click();
      await expect(page.getByTestId("sh-standby-create-sheet")).toBeVisible({ timeout: 20_000 });
      return page.getByTestId("sh-standby-create-confirm");
    },
  },
  {
    name: "a shared session's maintenance approval",
    scenario: "sh-together-approve",
    pad: "sh-credential-pin",
    go: async (page) => {
      await masternodes(page);
      await page.getByTestId("mn-shared").click();
      await page.getByTestId("sh-in-progress").getByRole("button").first().click();
      await expect(page.getByTestId("sh-row-togetherApprove")).toBeVisible({ timeout: 20_000 });
      return page.getByTestId("sh-approve-maintenance");
    },
  },
];
