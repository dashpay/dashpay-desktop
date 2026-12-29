import { expect, test, type Page } from "@playwright/test";
import { payFrom, payFromDashWallet } from "./dashpay";
import { fixtureUrl, trackPageErrors } from "./helpers";
import { holdsWhilePriced, walkVote } from "./usernameVoteFit";

// The vote, its fee and the money at risk fit in every shipped language in the window, however the name is paid.

const go = (page: Page, route: "joinDashPay" | "profile") => page.evaluate((r) => window.__dwFixture!.shellCommand({ kind: "navigate", route: r }), route);
const join = async (page: Page, pay: (page: Page) => Promise<void>, name = "alice") => {
  await go(page, "joinDashPay");
  await page.getByTestId("join-create").click();
  await pay(page);
  await page.getByTestId("registration-name-field").fill(name);
};

const WAYS: Record<string, { scenario: string; extra?: string; name: (page: Page) => Promise<void> }> = {
  "from the Dash wallet": { scenario: "dashpay-no-identity", extra: "&network=mainnet", name: (page) => join(page, payFromDashWallet) },
  "from Shielded": { scenario: "dashpay-no-identity", name: (page) => join(page, (p) => payFrom(p, "shielded")) },
  "from Shielded on mainnet": { scenario: "dashpay-no-identity", extra: "&network=mainnet", name: (page) => join(page, (p) => payFrom(p, "shielded")) },
  "from Platform": { scenario: "dashpay-no-identity", name: (page) => join(page, (p) => payFrom(p, "platform")) },
  "with no known end": { scenario: "dashpay-no-identity", name: (page) => join(page, payFromDashWallet, "carol") },
  "from the DashPay balance": {
    scenario: "dashpay-one-username",
    name: async (page) => {
      await go(page, "profile");
      await page.getByTestId("profile-add-username").click();
      await page.getByTestId("registration-name-field").fill("diana");
    },
  },
  "from an invitation": {
    scenario: "invitation-contested",
    name: async (page) => {
      await page.getByTestId("saved-links").getByTestId("saved-link-open").first().click();
      await page.getByTestId("claim-accept").click();
      await page.getByTestId("registration-name-field").fill("diana");
    },
  },
};

for (const [way, { scenario, extra, name }] of Object.entries(WAYS))
  for (const size of [{ width: 1280, height: 820 }, { width: 920, height: 600 }])
    test(`a voted username ${way} fits in every language at ${size.width}`, async ({ page }) => {
      test.slow();
      const errors = trackPageErrors(page);
      await page.setViewportSize(size);
      await page.goto(fixtureUrl(scenario, "light", extra ?? ""));
      await page.getByTestId("toolbar").waitFor();
      await name(page);
      await walkVote(page, (testId) => page.getByTestId(testId).click(), size.width === 1280);
      expect(errors).toEqual([]);
    });

for (const source of ["core", "shielded", "platform"] as const)
  test(`a voted username's fee from ${source} arrives on the name step and nothing moves, in every language`, async ({ page }) => {
    test.slow();
    await page.goto(fixtureUrl("dashpay-no-identity", "light"));
    await page.getByTestId("toolbar").waitFor();
    await join(page, source === "core" ? payFromDashWallet : (p) => payFrom(p, source), "");
    await holdsWhilePriced(page, ["alice", "carol"]);
  });

test("a voted username's fee from the DashPay balance arrives on the name step and nothing moves, in every language", async ({ page }) => {
  test.slow();
  await page.goto(fixtureUrl("dashpay-one-username", "light"));
  await page.getByTestId("toolbar").waitFor();
  await go(page, "profile");
  await page.getByTestId("profile-add-username").click();
  await holdsWhilePriced(page, ["diana", "carol"], "grant_request");
});
