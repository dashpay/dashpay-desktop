import { expect, test, type Page } from "@playwright/test";
import { fixtureUrl } from "./helpers";

// Fields whose text can be a secret in the clear (`useClearTextGuard`, app/ui.ts): it is drawn as dots until
// the window is kept out of captures, and stays so when that fails.

const LINK = "dashpay://invite?du=bob&assetlocktx=00ff&pk=cMadeUpKey&islock=00";
const FIELDS = {
  "Open an invitation": {
    scenario: "dashpay-no-identity",
    field: "claim-paste-field",
    text: LINK,
    open: async (page: Page) => {
      await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "joinDashPay" }));
      await page.getByTestId("join-invitation").click();
    },
  },
  "Open URI": {
    scenario: "funded",
    field: "open-uri-input",
    text: LINK,
    open: (page: Page) => page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "openUri" })),
  },
  Console: {
    scenario: "funded",
    field: "console-line",
    text: "walletpassphrase made-up 60",
    open: (page: Page) => page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "tools", tab: "console" })),
  },
} as const;

for (const [name, { scenario, field, text, open }] of Object.entries(FIELDS)) {
  const start = async (page: Page) => {
    await page.goto(fixtureUrl(scenario, "light"));
    await page.getByTestId("toolbar").waitFor();
    await open(page);
    await page.getByTestId(field).waitFor();
  };
  const dots = (page: Page) => page.getByTestId(field).evaluate((f) => getComputedStyle(f).getPropertyValue("-webkit-text-security") === "disc");

  test(`${name}: a secret is drawn as dots until the window is protected`, async ({ page }) => {
    await start(page);
    const release = await page.evaluateHandle(() => window.__dwFixture!.hold("shell_sync"));
    await page.getByTestId(field).fill(text);
    expect(await dots(page)).toBe(true);
    await page.waitForTimeout(300);
    expect(await dots(page)).toBe(true);
    await release.evaluate((f) => f());
    await expect.poll(() => dots(page)).toBe(false);
    await expect(page.getByTestId(field)).toHaveValue(text);
  });

  test(`${name}: an OS without such a protection shows it`, async ({ page }) => {
    await start(page);
    await page.evaluate(() => (window.__dwFixture!.world.captureUnavailable = true));
    await page.getByTestId(field).fill(text);
    await expect.poll(() => dots(page)).toBe(false);
  });

  test(`${name}: emptied and filled again, a secret is dots until the window is protected again`, async ({ page }) => {
    await start(page);
    await page.getByTestId(field).fill(text);
    await expect.poll(() => dots(page)).toBe(false);
    await page.getByTestId(field).fill("");
    await expect.poll(() => page.evaluate(() => window.__dwFixture!.world.shellSync?.secretShown)).toBe(false);
    const release = await page.evaluateHandle(() => window.__dwFixture!.hold("shell_sync"));
    await page.getByTestId(field).fill(text);
    expect(await dots(page)).toBe(true);
    await release.evaluate((f) => f());
    await expect.poll(() => dots(page)).toBe(false);
  });

  test(`${name}: a secret stays dots when the window can't be protected now`, async ({ page }) => {
    await start(page);
    await page.evaluate(() => window.__dwFixture!.fail("shell_sync", "none"));
    await page.getByTestId(field).fill(text);
    await page.waitForTimeout(500);
    expect(await dots(page)).toBe(true);
    await expect(page.getByTestId(field)).toHaveValue(text);
  });
}
