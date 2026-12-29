import { expect, test } from "@playwright/test";
import { fixtureUrl } from "./helpers";

// A window keeps CoinJoin as Settings' own tab: Settings ▸ General's Privacy card has no CoinJoin row,
// which is a phone's way in (screens/settings/Privacy.tsx).
test("a window's Privacy card holds no CoinJoin row", async ({ page }) => {
  await page.setViewportSize({ width: 920, height: 720 });
  await page.goto(fixtureUrl("funded-no-coinjoin", "light"));
  await page.getByTestId("toolbar").waitFor();
  await expect(page.locator("html")).not.toHaveAttribute("data-layout", "compact");
  await page.getByTestId("sidebar-settings").click();
  await page.getByTestId("settings-tabs-general").click();
  const card = page.getByTestId("settings-privacy");
  await expect(card).toBeVisible();
  await expect(card.getByTestId("settings-username-in-requests").or(card.getByTestId("settings-contact-pictures")).first()).toBeVisible();
  await expect(page.getByTestId("settings-coinjoin-open")).toHaveCount(0);
});
