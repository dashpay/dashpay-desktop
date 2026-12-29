import { expect, test } from "@playwright/test";
import { fixtureUrl } from "./helpers";

test("Activity: an overlong raw transaction search is an empty result without a history request", async ({ page }) => {
  await page.setViewportSize({ width: 1000, height: 820 });
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("hero").waitFor();
  await page.getByTestId("sidebar-activity").click();
  await page.getByTestId("tx-list").waitFor();
  await page.waitForTimeout(500);
  const before = await page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "history_page").length);
  await page.getByTestId("tx-search").locator("input").fill("00".repeat(225));
  await expect(page.getByTestId("tx-empty")).toBeVisible();
  await expect(page.getByTestId("tx-error")).toHaveCount(0);
  await expect(page.getByTestId("tx-export-csv")).toBeDisabled();
  await expect.poll(() => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "history_page").length)).toBe(before);
});
