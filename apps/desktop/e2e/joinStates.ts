import { expect, type Page } from "@playwright/test";
import { payFrom, setDash, setShielded, setSyncing, shieldForUsername } from "./dashpay";
import { authorize } from "./helpers";

// Join DashPay and its payment step without the Dash for a username, and a username another device paid for first, for the window's and the phone's languages-fit.

const NO_SHIELDED = { balance: "0", notes: undefined };
const press = (page: Page) => (id: string) => page.getByTestId(id).click();
const go = (page: Page, route: "home" | "joinDashPay") => page.evaluate((r) => window.__dwFixture!.shellCommand({ kind: "navigate", route: r }), route);

async function join(page: Page) {
  await go(page, "joinDashPay");
  await page.getByTestId("join-intro").waitFor();
}

/** The Join page's line, with `duffs` in the Dash wallet. */
const line = (says: string | RegExp, duffs: number, how?: "confirming" | "locked") => async (page: Page) => {
  await join(page);
  await setDash(page, duffs, how);
  await expect(page.getByTestId("join-shortfall")).toHaveText(says);
};

/** The payment step with nothing to pay from, reached with the name typed first (a phone skips it otherwise). */
async function step(page: Page) {
  await join(page);
  await setSyncing(page, true);
  await page.getByTestId("join-waiting").waitFor();
  await press(page)("join-create");
  await page.getByTestId("registration-name-field").fill("sunny");
  await setSyncing(page, false);
  await press(page)("registration-next");
  await page.getByTestId("registration-receive").waitFor();
}

/** A username paid from Shielded, whose notes another device registered with; its identity is not found. A phone asks
 * for no source. */
async function payAfterAnotherDevice(page: Page) {
  await join(page);
  await press(page)("join-create");
  if (await page.locator("html:not([data-layout=compact])").count()) await payFrom(page, "shielded");
  await page.getByTestId("registration-name-field").fill("alice-77");
  await press(page)("registration-next");
  await authorize(page, page.getByTestId("registration-pay"));
}

export const JOIN_STATES: Record<string, { scenario: string; extra?: string; go: (page: Page) => Promise<unknown> }> = {
  "join-mixed": {
    scenario: "empty-activity",
    go: async (page) => {
      await join(page);
      await page.getByTestId("join-shortfall").waitFor();
      await setDash(page, 10_000_100, "spendable", "mixed");
      await page.getByTestId("join-move").waitFor();
    },
  },
  "join-mixed-short": {
    scenario: "empty-activity",
    go: async (page) => {
      await join(page);
      await page.getByTestId("join-shortfall").waitFor();
      await setDash(page, 1_000_010, "spendable", "mixed");
      await expect(page.getByTestId("join-shortfall")).toContainText("Only unmixed Dash");
    },
  },
  "join-short": { scenario: "empty-activity", go: line(/^Add about 0\.031 tDASH to/, 0) },
  "join-short-of-some": { scenario: "empty-activity", go: line(/^Add about 0\.016 tDASH more/, 1_500_000) },
  "join-short-hidden": {
    scenario: "empty-activity",
    go: async (page) => {
      await page.locator("[data-testid=toolbar-discreet], [data-testid=compact-discreet]").first().click();
      await line(/^You need about 0\.031 tDASH/, 1_500_000)(page);
    },
  },
  "join-arriving": { scenario: "empty-activity", go: line(/^Your Dash is arriving/, 3_100_000, "confirming") },
  "join-locked": { scenario: "empty-activity", go: line(/yet: 0\.05 tDASH locked\.$/, 5_000_000, "locked") },
  "join-step-short": { scenario: "empty-activity", extra: "&network=mainnet", go: step },
  "join-step-arriving": { scenario: "empty-activity", extra: "&network=mainnet", go: async (page) => (await step(page), await setDash(page, 3_100_000, "confirming"), await expect(page.getByTestId("registration-no-funds")).toHaveText(/^Your Dash is arriving/)) },
  "join-step-locked": { scenario: "empty-activity", extra: "&network=mainnet", go: async (page) => (await step(page), await setDash(page, 5_000_000, "locked"), await expect(page.getByTestId("registration-no-funds")).toHaveText(/yet: 0\.05 DASH locked\.$/)) },
  "join-step-to-shielded": {
    scenario: "empty-activity",
    go: async (page) => {
      await go(page, "home");
      await shieldForUsername(page, "applied", press(page));
      if (await page.locator("html:not([data-layout=compact])").count()) await page.keyboard.press("Escape");
      await join(page);
      await press(page)("join-create");
      await expect(page.getByTestId("privacy-tip")).toHaveAttribute("data-kind", "arriving");
    },
  },
  "join-step-public": {
    scenario: "empty",
    go: async (page) => {
      await setShielded(page, NO_SHIELDED);
      await join(page);
      await press(page)("join-create");
      await expect(page.getByTestId("pay-with-platform-note")).toHaveText("This payment will be public");
    },
  },
  "join-step-shielded-unread": {
    scenario: "dashpay-no-identity-mainnet",
    go: async (page) => {
      await setDash(page, 0);
      await page.evaluate(() => void (window.__dwFixture!.world.pending.shielded!.quoteFails = true));
      await join(page);
      await press(page)("join-create");
      await expect(page.getByTestId("pay-with-shielded-reason")).toHaveText("Dash Platform did not answer. Try again.");
    },
  },
  "registration-not-found": {
    scenario: "dashpay-no-identity",
    go: async (page) => {
      await page.evaluate(() => (window.__dwFixture!.world.dashpay.shieldedCreates = ["notFound"]));
      await payAfterAnotherDevice(page);
      await page.evaluate(() => {
        const d = window.__dwFixture!.world.dashpay.registrations.at(-1)!.draft;
        while (window.__dwFixture!.advanceRegistration(d));
      });
      await expect(page.getByTestId("registration-screen")).toHaveAttribute("data-kind", "failed");
    },
  },
  "registration-start-refused": {
    scenario: "dashpay-no-identity",
    go: async (page) => {
      await page.evaluate(() => (window.__dwFixture!.world.dashpay.elsewhere = "notFound"));
      await payAfterAnotherDevice(page);
      await page.getByTestId("registration-error").waitFor();
    },
  },
};
