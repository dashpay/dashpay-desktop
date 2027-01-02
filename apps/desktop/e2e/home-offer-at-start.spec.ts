import { expect, test } from "@playwright/test";

import { setSyncing } from "./dashpay";
import { fixtureUrl } from "./helpers";
import { seen, watch } from "./offerAtStart";

// A window's Home, from a start behind the network to the end of its sync (phones: e2e/mobile/home-offer-at-start.spec.ts).
for (const width of [700, 1280])
  test(`last seen with the username offer, ${width} wide: the next start has it as it stays, and History never moves`, async ({ page }) => {
    await page.setViewportSize({ width, height: 820 });
    await page.goto(fixtureUrl("funded", "light"));
    await expect(page.locator('[data-testid="dashpay-card"][data-state="join"]')).toBeAttached();
    await watch(page);
    await page.goto(fixtureUrl("dashpay-waiting-for-sync", "light"));
    await page.getByTestId("hero-amount").waitFor();
    await page.waitForTimeout(1_000);
    const atStart = await seen(page);
    await setSyncing(page, false);
    await page.waitForTimeout(1_000);
    const { tops, cards } = await seen(page);
    expect(atStart.tops).not.toEqual([]);
    expect(cards).toHaveLength(1);
    expect(tops).toHaveLength(1);
  });

test("a window's first sync has the card that says to wait", async ({ page }) => {
  await page.goto(fixtureUrl("dashpay-waiting-for-sync", "light"));
  await expect(page.getByTestId("dashpay-card-note")).toBeVisible();
});
