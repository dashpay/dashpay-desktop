import { expect, test, type Page } from "@playwright/test";
import { seriousAxeViolations } from "./axe";
import { fixtureUrl, FUNCTIONAL_THEMES, trackPageErrors } from "./helpers";

const txid = (i: number) => (0xd0 + i).toString(16).repeat(32);
const row = (page: Page, i: number) => page.locator(`button.tx-row[data-txid="${txid(i)}"]`);

async function openActivity(page: Page) {
  await page.getByTestId("sidebar-activity").click();
  await page.getByTestId("tx-list").waitFor();
}

test.describe("Dropped payments", () => {
  for (const theme of FUNCTIONAL_THEMES) {
    test(`Home names a payment dropped for a never-valid source, and its details say why (${theme})`, async ({ page }) => {
      const errors = trackPageErrors(page);
      await page.goto(fixtureUrl("dropped-one", theme));
      const notice = page.getByTestId("dropped-notice");
      await expect(notice).toBeVisible();
      // One line: what happened; Details says why and that nothing left the wallet.
      await expect(page.getByTestId("dropped-notice-text")).toHaveText(/^Payment of 0\.25\S* tDASH didn't go through$/);
      expect(await seriousAxeViolations(page)).toEqual([]);
      await page.getByTestId("dropped-notice-details").click();
      await expect(page.getByTestId("tx-detail")).toBeVisible();
      await expect(page.getByTestId("tx-detail-status")).toContainText("Dropped");
      await expect(page.getByTestId("tx-detail-dropped")).toContainText("This payment to");
      await expect(page.getByTestId("tx-detail-dropped")).toContainText("If");
      await expect(page.getByTestId("tx-resend")).toHaveCount(0);
      expect(await seriousAxeViolations(page)).toEqual([]);
      await page.keyboard.press("Escape");
      await expect(page.getByTestId("tx-detail")).toHaveCount(0);
      await page.getByTestId("dropped-notice-dismiss").click();
      await expect(notice).toHaveCount(0);
      expect(errors).toEqual([]);
    });
  }

  test("Home counts several dropped payments, and Details opens Activity", async ({ page }) => {
    await page.goto(fixtureUrl("dropped-several", "light"));
    await expect(page.getByTestId("dropped-notice-text")).toHaveText("2 payments didn't go through");
    await page.getByTestId("dropped-notice-details").click();
    await expect(page.getByTestId("tx-list")).toBeVisible();
    await expect(row(page, 0)).toContainText("Dropped");
    await expect(row(page, 1)).toContainText("Dropped");
  });

  test("the notice hides the amount in discreet mode", async ({ page }) => {
    await page.goto(fixtureUrl("dropped-one", "light"));
    await expect(page.getByTestId("dropped-notice-text")).toContainText("0.25");
    await page.getByTestId("hero-amount").click();
    await expect(page.getByTestId("dropped-notice-text")).not.toContainText("0.25");
  });

  for (const theme of FUNCTIONAL_THEMES) {
    test(`each state the engine gives has its own line, and no notice until the coins are back (${theme})`, async ({ page }) => {
      const errors = trackPageErrors(page);
      await page.goto(fixtureUrl("dropped-states", theme));
      await expect(page.getByTestId("hero-amount")).toBeVisible();
      await expect(page.getByTestId("dropped-notice")).toHaveCount(0);
      await openActivity(page);
      const lines: [number, string][] = [
        [0, "when the current check finishes."],
        [1, "open Tools and run Rescan from the wallet's birth."],
        [2, "open Tools and set Wallet birth height to 2103500 or lower."],
        [3, "if the payment that funded them confirms."],
        [4, "open What can I do? under the held amount on Home."],
        [5, "was never valid. It no longer counts toward your balance."],
      ];
      for (const [i, line] of lines) {
        await expect(row(page, i)).toContainText("Dropped");
        await row(page, i).click();
        await expect(page.getByTestId("tx-detail-status")).toContainText("Dropped");
        await expect(page.getByTestId("tx-detail-dropped")).toContainText(line);
        await expect(page.getByTestId("tx-resend")).toHaveCount(0);
        if (i === 0) expect(await seriousAxeViolations(page)).toEqual([]);
        await page.keyboard.press("Escape");
        await expect(page.getByTestId("tx-detail")).toHaveCount(0);
      }
      expect(errors).toEqual([]);
    });
  }
});
