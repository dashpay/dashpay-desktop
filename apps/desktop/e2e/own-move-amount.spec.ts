import { expect, test, type Page } from "@playwright/test";
import { seriousAxeViolations } from "./axe";
import { fixtureUrl, THEMES, trackPageErrors } from "./helpers";

// A move between the wallet's own balances shows the amount that arrived. Until the app has read it, or when no
// record says it, Home, Activity, its Table and the details say so, and never show the amount sent in its place.

const MOVES = [
  { name: "Shield", txid: "11".repeat(32), sent: "5.00", left: "5.00000226", arrived: "4.998" },
  { name: "Top Up", txid: "13".repeat(32), sent: "1.00", left: "1.00000226", arrived: "0.9994" },
] as const;

const row = (page: Page, txid: string) => page.locator(`button.tx-row[data-txid="${txid}"]`);
const cells = (page: Page, txid: string) => page.locator("tr", { has: page.locator(`[data-txid="${txid}"]`) }).locator("td.num");

for (const theme of THEMES) {
  test(`after a start, a move shows no amount until the app has read what arrived (${theme})`, async ({ page }) => {
    const errors = trackPageErrors(page);
    await page.goto(fixtureUrl("move-names", theme, "&hold=shielded_history&hold=platform_activity"));
    await page.getByTestId("toolbar").waitFor();
    for (const screen of ["home", "activity"]) {
      if (screen === "activity") await page.getByTestId("sidebar-activity").click();
      for (const move of MOVES) {
        await expect(row(page, move.txid).getByTestId("tx-amount-placeholder")).toBeVisible();
        await expect(row(page, move.txid).locator(".tx-row-amount")).toHaveCount(0);
        await expect(row(page, move.txid)).not.toContainText(move.sent);
      }
    }
    await page.getByTestId("tx-mode-table").click();
    for (const move of MOVES) await expect(cells(page, move.txid).first().getByTestId("tx-amount-placeholder")).toBeVisible();
    await page.getByTestId("tx-mode-list").click();
    const height = (await row(page, MOVES[0].txid).boundingBox())!.height;
    await page.evaluate(() => {
      window.__dwFixture!.release("shielded_history");
      window.__dwFixture!.release("platform_activity");
    });
    for (const move of MOVES) await expect(row(page, move.txid).locator(".tx-row-amount")).toContainText(move.arrived);
    await expect(page.getByTestId("tx-amount-placeholder")).toHaveCount(0);
    expect((await row(page, MOVES[0].txid).boundingBox())!.height).toBe(height);
    expect(errors).toEqual([]);
  });

  test(`in a restored wallet without a record of what arrived, a move says its amount isn't known (${theme})`, async ({ page }) => {
    const errors = trackPageErrors(page);
    await page.goto(fixtureUrl("move-names-not-known", theme));
    await page.getByTestId("toolbar").waitFor();
    for (const screen of ["home", "activity"]) {
      if (screen === "activity") await page.getByTestId("sidebar-activity").click();
      for (const move of MOVES) {
        await expect(row(page, move.txid)).toContainText(move.name);
        await expect(row(page, move.txid)).toContainText("Amount not known");
        await expect(row(page, move.txid).locator(".tx-row-amount")).toHaveCount(0);
        await expect(row(page, move.txid)).not.toContainText(move.sent);
      }
    }
    for (const move of MOVES) {
      await row(page, move.txid).click();
      await expect(page.getByTestId("tx-detail-title")).toHaveText(move.name);
      await expect(page.getByTestId("tx-detail-no-amount")).toHaveText("Amount not known");
      await expect(page.getByTestId("tx-detail-amount")).toHaveCount(0);
      // What left the Dash wallet is known, and said as that.
      await expect(page.getByTestId("tx-detail-left-core")).toContainText("Dash wallet");
      await expect(page.getByTestId("tx-detail-left-core")).toContainText(move.left);
      expect(await seriousAxeViolations(page)).toEqual([]);
      await page.keyboard.press("Escape");
      await expect(page.getByTestId("tx-detail-title")).toHaveCount(0);
    }
    await page.getByTestId("tx-mode-table").click();
    for (const move of MOVES) {
      await expect(cells(page, move.txid).first()).toHaveText("Amount not known");
      await expect(cells(page, move.txid).first()).not.toHaveAttribute("title");
    }
    expect(errors).toEqual([]);
  });
}
