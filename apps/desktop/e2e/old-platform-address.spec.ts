import { expect, test, type Page } from "@playwright/test";
import { seriousAxeViolations } from "./axe";
import { authorize, endOldAddresses, fixtureUrl, fontsReady, FUNCTIONAL_THEMES, savePlatformRequest, trackPageErrors, type Theme } from "./helpers";

// From protocol version 16 Dash Platform pays no address of the old types (#3282). Someone's old address is
// refused as it is entered, a held move or payment can no longer be cancelled to the wallet's own one, and
// the way out of it, Move to Dash wallet, still works.

const PAYEE = "tdash1kq7r3m9x2v5c8n4z6w0e2t4y6u8p0s2a4d6f8h";
const TOO_OLD = "This Platform address is too old to receive. Ask for a new one.";
const CLOSED = "This can't be cancelled any more. You can move the same funds to your Dash wallet instead.";
const REQUEST_ENDED = "This request can't be paid any more. Its Platform address is too old to receive.";

const shots = process.env.DW_ROUTE_SHOTS;
const themes = shots ? (["light", "dark"] as const) : FUNCTIONAL_THEMES;

async function shot(page: Page, theme: Theme, state: string) {
  if (!shots) return;
  await fontsReady(page);
  await page.screenshot({ path: `${shots}/old-address-${state}-${theme}.png` });
}

const calls = (page: Page, name: string) => page.evaluate((n) => window.__dwFixture!.calls.filter((c) => c === n).length, name);

for (const theme of themes) {
  test(`someone's old address is refused as it is entered, whatever the amount (${theme})`, async ({ page }) => {
    const errors = trackPageErrors(page);
    await page.goto(fixtureUrl("platform-old-addresses", theme));
    await page.getByTestId("sidebar-pay").click();
    await page.getByTestId("pay-address").fill(PAYEE);
    await expect(page.getByTestId("pay-problem")).toHaveText(TOO_OLD);
    await shot(page, theme, "send");
    await page.getByTestId("pay-amount").fill("0.01");
    await expect(page.getByTestId("pay-problem")).toHaveText(TOO_OLD);
    await expect(page.getByTestId("pay-continue")).toBeDisabled();
    expect(await seriousAxeViolations(page)).toEqual([]);
    expect(errors).toEqual([]);
  });

  test(`an old address is refused with nothing on Platform, and from the Dash wallet too (${theme})`, async ({ page }) => {
    const errors = trackPageErrors(page);
    await page.goto(fixtureUrl("platform-empty-old-addresses", theme));
    await page.getByTestId("sidebar-pay").click();
    await page.getByTestId("pay-address").fill(PAYEE);
    await expect(page.getByText(TOO_OLD).first()).toBeVisible();
    await page.getByTestId("pay-from-core").click();
    await expect(page.getByTestId("pay-from-core-reason")).toHaveText(TOO_OLD);
    await expect(page.getByTestId("pay-from-core-next")).toHaveCount(0);
    await expect(page.getByTestId("pay-continue")).toHaveCount(0);
    await shot(page, theme, "balances");
    expect(await seriousAxeViolations(page)).toEqual([]);
    expect(errors).toEqual([]);
  });

  test(`one of this wallet's own addresses still says so (${theme})`, async ({ page }) => {
    await page.goto(fixtureUrl("platform-old-addresses", theme));
    await page.getByTestId("sidebar-pay").click();
    const own = await page.evaluate(() => window.__dwFixture!.world.pending.platform!.addresses[0]!.address);
    await page.getByTestId("pay-address").fill(own);
    await page.getByTestId("pay-amount").fill("0.01");
    await expect(page.getByTestId("pay-problem")).toBeVisible();
    await expect(page.getByTestId("pay-problem")).not.toHaveText(TOO_OLD);
    await expect(page.getByTestId("pay-continue")).toBeDisabled();
  });

  for (const { kind, scenario, txid, moved } of [
    { kind: "move", scenario: "platform-move-failed-may-land", txid: "platform:moveToCore:pm-held:mayland", moved: "platform-move-outcome-title" },
    { kind: "payment", scenario: "platform-payout-failed-may-land", txid: "platform:contactPayment:cp-held:mayland", moved: "platform-move-outcome-title" },
  ] as const) {
    test(`a held ${kind} can't be cancelled any more, and moves to the Dash wallet instead (${theme})`, async ({ page }) => {
      const errors = trackPageErrors(page);
      await page.goto(fixtureUrl(scenario, theme));
      await page.getByTestId("sidebar-activity").click();
      await page.locator(`button[data-txid="${txid}"]`).click();
      await endOldAddresses(page);
      await page.getByTestId("source-detail-cancel").click();
      await expect(page.getByTestId("platform-cancel-quote-error")).toHaveText(CLOSED);
      await expect(page.getByTestId("platform-cancel-go")).toHaveCount(0);
      await shot(page, theme, `cancel-${kind}`);
      expect(await seriousAxeViolations(page)).toEqual([]);
      await page.getByTestId("source-detail-move-to-core").click();
      await page.getByTestId("transfer-continue").click();
      await authorize(page, page.getByTestId("platform-move-go"));
      await expect(page.getByTestId(moved)).toBeVisible();
      expect(await calls(page, "platform_cancel")).toBe(0);
      expect(errors).toEqual([]);
    });
  }

  test(`a saved request on Platform can't be paid any more, and says so while it is open (${theme})`, async ({ page }) => {
    const errors = trackPageErrors(page);
    await page.goto(fixtureUrl("funded", theme));
    await page.getByTestId("sidebar-home").waitFor();
    await savePlatformRequest(page, null);
    await savePlatformRequest(page);
    await page.getByTestId("sidebar-receive").click();
    await page.locator('[data-testid^="request-show-"]').first().click();
    const sheet = page.getByTestId("request-sheet");
    await expect(sheet.getByTestId("request-qr")).toBeVisible();
    await expect(sheet.getByTestId("request-uri")).toBeVisible();
    await shot(page, theme, "request-before");
    await endOldAddresses(page, true);
    await expect(sheet.getByTestId("request-ended")).toHaveText(REQUEST_ENDED);
    for (const gone of ["request-qr", "request-uri", "request-address"]) await expect(sheet.getByTestId(gone)).toHaveCount(0);
    await expect(sheet.getByRole("button", { name: /copy|share/i })).toHaveCount(0);
    await expect(sheet).not.toContainText("tdash1");
    await expect(sheet.getByTestId("request-amount-value")).toContainText("0.25");
    await expect(sheet).toContainText("Rent");
    await expect(sheet.getByTestId("request-date")).toBeVisible();
    await shot(page, theme, "request");
    expect(await seriousAxeViolations(page)).toEqual([]);
    await page.keyboard.press("Escape");
    await expect(sheet).toHaveCount(0);
    const removes = page.locator('[data-testid^="request-remove-"]');
    await expect(removes).toHaveCount(2);
    for (const remove of await removes.all()) await expect(remove).not.toHaveAccessibleName(/tdash1/);
    await removes.first().click();
    await expect(removes).toHaveCount(1);
    await removes.first().click();
    await expect(page.getByTestId("requests-empty")).toBeVisible();
    expect(errors).toEqual([]);
  });

  test(`Receive shows no old Platform address (${theme})`, async ({ page }) => {
    const errors = trackPageErrors(page);
    await page.goto(fixtureUrl("platform-old-addresses", theme));
    await page.getByTestId("sidebar-receive").click();
    await page.getByTestId("platform-receive-toggle").click();
    await expect(page.getByTestId("platform-receive-error")).toBeVisible();
    await expect(page.getByTestId("platform-receive-qr")).toHaveCount(0);
    await expect(page.getByTestId("platform-receive-address")).toHaveCount(0);
    await shot(page, theme, "receive");
    expect(errors).toEqual([]);
  });
}
