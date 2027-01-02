import { expect, test, type Page } from "@playwright/test";
import { seriousAxeViolations } from "./axe";
import { authorize, expectWhole, fixtureUrl, fontsReady, trackPageErrors } from "./helpers";

// A two-step payment on Home (src/screens/RoutePending.tsx): one pending row To the recipient, no card;
// Finish only where the user must authenticate (the Dash sheet and the payment's sheet); Home's one
// line only for a payment in trouble; Cancel from the payment's sheet.

const ROUTE_ROW = '[data-txid="route:route-1"]';

async function open(page: Page, scenario: string) {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl(scenario, "light"));
  await page.getByTestId("hero").waitFor();
  return errors;
}

test.describe("a two-step payment is one pending payment on Home", () => {
  test("ready, waiting on the user: a pending row To the recipient, no card, and the Dash sheet's Finish pays it once", async ({ page }) => {
    const errors = await open(page, "two-step-ready");
    await expect(page.getByTestId("pay-routes")).toHaveCount(0);
    await expect(page.getByTestId("page-home")).not.toContainText(/two-step|unfinished|Finish to send/i);
    await expect(page.getByTestId("transfer-attention")).toHaveCount(0);
    const row = page.locator(ROUTE_ROW);
    await expect(row).toContainText("To");
    await expect(row).toContainText("Not sent");
    await expect(row.locator(".address-line")).toHaveCount(1);
    expect(await seriousAxeViolations(page)).toEqual([]);
    await page.getByTestId("breakdown-core").click();
    await expectWhole(page.getByTestId("balance-info-sheet").getByTestId("route-finish-row").locator(".route-to"));
    await authorize(page, page.getByTestId("balance-info-sheet").getByTestId("route-finish"));
    await expect(row).toHaveCount(0);
    expect(await page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "send_route_finish").length)).toBe(1);
    expect(errors).toEqual([]);
  });

  test("ready, waiting on the user: the row's sheet says that Resume sends it, and not Pending", async ({ page }) => {
    const errors = await open(page, "two-step-ready");
    await page.locator(ROUTE_ROW).click();
    const sheet = page.getByTestId("route-sheet");
    await expect(sheet.getByTestId("route-sheet-text")).toHaveText("Resume this payment to send it to the recipient.");
    await expect(sheet.getByTestId("route-sheet-pending")).toHaveCount(0);
    await expect(sheet.getByTestId("route-sheet-finish")).toBeVisible();
    expect(errors).toEqual([]);
  });

  test("armed, the engine sends it itself: pending, and nothing asks the user", async ({ page }) => {
    const errors = await open(page, "two-step-ready-auto");
    await expect(page.locator(ROUTE_ROW)).toContainText("Pending");
    await expect(page.getByTestId("transfer-attention")).toHaveCount(0);
    await page.getByTestId("breakdown-core").click();
    await expect(page.getByTestId("route-finish")).toHaveCount(0);
    expect(errors).toEqual([]);
  });

  test("ready with the engine's own step 2 armed: the row's sheet offers Cancel and no Finish", async ({ page }) => {
    const errors = await open(page, "two-step-ready-armed");
    await page.locator(ROUTE_ROW).click();
    const sheet = page.getByTestId("route-sheet");
    await expect(sheet.getByTestId("route-sheet-facts")).toHaveAttribute("data-auto", "armed");
    await expect(sheet.getByTestId("route-sheet-pending")).toHaveText("Pending");
    await expect(sheet.getByTestId("route-sheet-cancel")).toBeVisible();
    await expect(sheet.getByTestId("route-sheet-finish")).toHaveCount(0);
    expect(errors).toEqual([]);
  });

  test("the row's sheet says where it goes, and Cancel keeps the money in the Dash wallet", async ({ page }) => {
    const errors = await open(page, "two-step-moving");
    await page.locator(ROUTE_ROW).click();
    const sheet = page.getByTestId("route-sheet");
    // The window shows the address whole (a phone keeps it to one line).
    await expectWhole(sheet.getByTestId("route-sheet-to"));
    await expect(sheet.getByTestId("route-sheet-pending")).toHaveText("Pending");
    await expect(sheet.getByTestId("route-sheet-finish")).toHaveCount(0);
    await expect(sheet.getByTestId("route-sheet-text")).toHaveCount(0);
    expect(await seriousAxeViolations(page)).toEqual([]);
    await sheet.getByTestId("route-sheet-cancel").click();
    await page.getByTestId("pay-route-cancel-yes").click();
    await expect(sheet.getByTestId("route-sheet-text")).toHaveText("Payment cancelled. Any funds already withdrawn stay in your Dash wallet.");
    await expect(page.locator(ROUTE_ROW)).toHaveCount(0);
    expect(errors).toEqual([]);
  });

  test("a refused automatic step 2 asks on Home in one line, and its sheet says why and offers Finish", async ({ page }) => {
    const errors = await open(page, "two-step-auto-refused");
    const line = page.getByTestId("route-refused");
    await expect(line).toHaveText(/^Couldn't send 0\.25\S* tDASH/);
    await page.getByTestId("route-refused-action").click();
    const sheet = page.getByTestId("route-sheet");
    await expect(sheet.getByTestId("route-sheet-refused")).toHaveText("Couldn't send automatically. The network rejected the transaction. The payment was not sent.");
    // Only where the vault asks: the prompt, else the result.
    await authorize(page, sheet.getByTestId("route-sheet-finish"));
    await expect(sheet.getByTestId("route-sheet-text")).toHaveText("Payment sent.");
    await sheet.getByTestId("route-sheet-dismiss").click();
    await expect(sheet).toHaveCount(0);
    await expect(page.getByTestId("route-refused")).toHaveCount(0);
    expect(errors).toEqual([]);
  });

  test("step 1 that didn't go through asks on Home until its sheet is dismissed", async ({ page }) => {
    const errors = await open(page, "two-step-not-moved-unknown");
    await expect(page.locator(ROUTE_ROW)).toHaveCount(0);
    await page.getByTestId("route-notMoved-action").click();
    const sheet = page.getByTestId("route-sheet");
    await expect(sheet.getByTestId("route-sheet-text")).toContainText("Nothing was sent to the recipient.");
    await sheet.getByTestId("route-sheet-dismiss").click();
    await expect(page.getByTestId("route-notMoved")).toHaveCount(0);
    expect(errors).toEqual([]);
  });

  test("a payment short of funds, and a Finish refused for it, are never hidden as pending", async ({ page }) => {
    const errors = await open(page, "two-step-finish-short");
    // Less arrived than it pays: Home says so in one line, and its sheet's Finish draws on other coins.
    await expect(page.getByTestId("route-short")).toHaveText(/^Not enough arrived to send 0\.25/);
    await page.getByTestId("route-short-action").click();
    await authorize(page, page.getByTestId("route-sheet-finish"));
    await expect(page.getByTestId("route-sheet-refused")).toHaveText("Add funds to your Dash wallet to resume this payment, or cancel it.");
    expect(errors).toEqual([]);
  });

  test("a payment abandoned since Start is warned of before Finish pays its recipient", async ({ page }) => {
    const errors = await open(page, "two-step-ready");
    await page.evaluate(() => void (window.__dwFixture!.world.send.abandoned = [{ txid: "ab".repeat(32), duffs: 50_000_000, to: "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf" }]));
    const paid = () => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "send_route_finish").length);
    const finish = async () => {
      await page.getByTestId("breakdown-core").click();
      await page.getByTestId("route-finish").click();
    };
    await finish();
    await expect(page.getByTestId("earlier-warning-text")).toHaveText(/^Your earlier payment of 0\.50 tDASH to yNPbcFfa…\w+ may still go through\. If you pay again, they could get both\.$/);
    await page.getByTestId("earlier-back").click();
    await expect(page.getByTestId("earlier-warning-text")).toHaveCount(0);
    expect(await paid()).toBe(0);
    await finish();
    await authorize(page, page.getByTestId("earlier-go"));
    await expect.poll(paid).toBe(1);
    await expect(page.locator(ROUTE_ROW)).toHaveCount(0);
    expect(errors).toEqual([]);
  });

  test("the warning before Finish goes with a lock, and Finish is there again", async ({ page }) => {
    await open(page, "two-step-ready");
    await page.evaluate(() => void (window.__dwFixture!.world.send.abandoned = [{ txid: "ab".repeat(32), duffs: 50_000_000, to: "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf" }]));
    const finish = page.getByTestId("route-sheet-finish");
    await page.locator(ROUTE_ROW).first().click();
    await finish.click();
    await expect(page.getByTestId("earlier-warning-text")).toBeVisible();
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }));
    await page.getByTestId("lock-field").fill("demo");
    await page.getByTestId("lock-submit").click();
    await expect(page.getByTestId("lock-screen")).toHaveCount(0);
    await expect(page.locator(ROUTE_ROW).first()).toBeVisible();
    await expect(page.getByTestId("earlier-warning-text")).toHaveCount(0);
    if (!(await finish.isVisible())) await page.locator(ROUTE_ROW).first().click();
    await finish.click();
    await authorize(page, page.getByTestId("earlier-go"));
    await expect.poll(() => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "send_route_finish").length)).toBe(1);
  });

  test("where the payments from Shielded can't be read, Finish says so first, and pays past it", async ({ page }) => {
    await open(page, "two-step-ready");
    await page.evaluate(() => void (window.__dwFixture!.world.pending.shielded!.sendsUnread = true));
    await page.locator(ROUTE_ROW).first().click();
    await page.getByTestId("route-sheet-finish").click();
    await expect(page.getByRole("dialog", { name: "Earlier payments can't be checked" })).toBeVisible();
    await authorize(page, page.getByTestId("earlier-go"));
    await expect.poll(() => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "send_route_finish").length)).toBe(1);
    await expect(page.getByTestId("route-sheet-refused")).toHaveCount(0);
  });

  test("one that arrived is said once, and then Finish pays", async ({ page }) => {
    await open(page, "two-step-ready");
    await page.evaluate(() => void (window.__dwFixture!.world.send.abandoned = [{ txid: "ab".repeat(32), duffs: 50_000_000, to: "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf", arrived: true }]));
    await page.locator(ROUTE_ROW).first().click();
    await authorize(page, page.getByTestId("route-sheet-finish"));
    await expect(page.getByTestId("route-sheet-refused")).toHaveText("Your earlier payment arrived after all, so this one wasn't sent.");
    await authorize(page, page.getByTestId("route-sheet-finish"));
    await expect.poll(() => page.evaluate(() => window.__dwFixture!.world.send.abandoned!.length)).toBe(0);
    await expect(page.getByTestId("route-sheet-refused")).toHaveCount(0);
  });

  test("Activity shows the same one pending row, and it opens the same sheet", async ({ page }) => {
    await open(page, "two-step-ready");
    await page.getByTestId("sidebar-activity").click();
    await page.getByTestId("tx-list").waitFor();
    await fontsReady(page);
    await page.locator(ROUTE_ROW).first().click();
    await expect(page.getByTestId("route-sheet").getByTestId("route-sheet-finish")).toBeVisible();
  });
});
