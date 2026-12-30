import { mkdirSync } from "node:fs";
import { fontsReady } from "../helpers";
import { expect, test, type Page } from "./base";
import { openPhone, settle } from "./phone";

// A connected sync that has not moved for minutes, on a phone: one line on Home, whose sheet says the
// rest and offers the reset; × is Not now. The sync progress sheet says and offers the same.

const shots = process.env.DW_ROUTE_SHOTS;
const TEXT = "DashPay is connected, but syncing hasn't moved for a while. Restart DashPay first. If that doesn't help, reset chain data and resync. Your wallets and keys are kept. A resync can take a while, and you can't send until it finishes.";

async function shoot(page: Page, name: string) {
  if (!shots) return;
  mkdirSync(shots, { recursive: true });
  await fontsReady(page);
  await settle(page);
  await page.screenshot({ path: `${shots}/${name}.png` });
}

for (const theme of shots ? (["light", "dark"] as const) : (["light"] as const)) {
  test(`one line on Home opens the reset (${theme})`, async ({ page }) => {
    await openPhone(page, "sync-stuck-history-gap", theme, "&safeTop=47&safeBottom=34");
    const row = page.getByTestId("sync-stuck-notice");
    await expect(row).toContainText("Sync is stuck");
    await expect(page.getByTestId("history-gap-notice")).toHaveCount(0);
    await shoot(page, `phone-home-${theme}`);
    await row.locator(".home-join-open").tap();
    await expect(page.getByTestId("sync-stuck-text")).toHaveText(TEXT);
    await shoot(page, `phone-notice-${theme}`);
    await page.getByTestId("sync-stuck-reset").tap();
    await page.getByTestId("sync-stuck-confirm-ok").tap();
    await expect(row).toHaveCount(0);
    await expect(page.getByTestId("history-gap-notice")).toHaveCount(0);
  });

  test(`the sync progress sheet says and offers it too (${theme})`, async ({ page }) => {
    await openPhone(page, "sync-stuck", theme, "&safeTop=47&safeBottom=34");
    await page.getByTestId("tab-more").tap();
    await page.getByTestId("more-sync").tap();
    await expect(page.getByTestId("sync-sheet-stuck")).toHaveText(TEXT);
    await shoot(page, `phone-sheet-${theme}`);
    await page.getByTestId("sync-sheet-stuck-reset").tap();
    await page.getByTestId("sync-sheet-stuck-confirm-ok").tap();
    await expect(page.getByTestId("sync-sheet-stuck")).toHaveCount(0);
  });
}

test("Not now takes the line away", async ({ page }) => {
  await openPhone(page, "sync-stuck", "light");
  await page.getByTestId("sync-stuck-not-now").tap();
  await expect(page.getByTestId("sync-stuck-notice")).toHaveCount(0);
});
