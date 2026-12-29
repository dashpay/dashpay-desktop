import { expect, test, type Page } from "@playwright/test";
import { fixtureUrl } from "./helpers";

// A transaction's Details in a window open as their own sheet: opening and closing them moves
// nothing on the transaction's sheet.

const IDS = ["tx-detail-amount", "tx-detail-label", "tx-detail-technical", "tx-detail-header"];
const boxes = (page: Page) => Promise.all(IDS.map((id) => page.getByTestId(id).boundingBox()));

test("a transaction's Details open over it; nothing on the sheet moves", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("hero").waitFor();
  await page.getByTestId("sidebar-activity").click();
  await page.getByTestId("tx-list").waitFor();
  await page.locator(".tx-row").first().click();
  await page.getByTestId("tx-detail-facts").waitFor();
  await page.evaluate(() => Promise.all(document.getAnimations().map((a) => a.finished.catch(() => undefined))));
  // In view before measuring, so the click's own scroll is not counted as a move.
  await page.getByTestId("tx-detail-technical").scrollIntoViewIfNeeded();
  const before = await boxes(page);
  expect(before.every((b) => b !== null)).toBe(true);
  await page.getByTestId("tx-detail-technical").click();
  const sheet = page.getByTestId("tx-detail-technical-sheet");
  await expect(sheet).toBeVisible();
  await expect(sheet.getByTestId("tx-detail-txid")).toBeVisible();
  expect(await boxes(page)).toEqual(before);
  await page.keyboard.press("Escape");
  await expect(sheet).toHaveCount(0);
  await expect(page.getByTestId("tx-detail")).toBeVisible();
  expect(await boxes(page)).toEqual(before);
});
