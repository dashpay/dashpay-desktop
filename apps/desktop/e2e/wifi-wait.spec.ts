import { expect, test } from "@playwright/test";
import { fixtureUrl } from "./helpers";

// "Wait for Wi-Fi" is a phone's (e2e/mobile/wifi-wait.spec.ts).
test("a computer shows no wait, whatever the app says", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("hero").waitFor();
  await page.evaluate(() => {
    const { world, shellEvent } = window.__dwFixture!;
    world.tools.wait = { number: 1, waits: true, paused: false, waitsLater: false };
    shellEvent({ kind: "syncWait" });
  });
  await expect(page.getByTestId("hero")).toBeVisible();
  await page.waitForTimeout(500);
  await expect(page.getByTestId("wifi-wait")).toHaveCount(0);
});
