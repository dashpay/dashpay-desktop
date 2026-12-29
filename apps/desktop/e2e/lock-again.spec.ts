import { expect, test, type Page } from "@playwright/test";
import { FIXTURE_PASSPHRASE } from "../src/fixture/scenarios";
import { fixtureUrl, trackPageErrors } from "./helpers";

// After unlocking, the next lock always locks, also when the previous one is still finishing.

const locks = (page: Page) => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "lock").length);
const lockState = (page: Page) => page.evaluate(() => window.__dwFixture!.world.lock.state);

async function unlock(page: Page) {
  await page.getByTestId("lock-field").fill(FIXTURE_PASSPHRASE);
  await page.getByTestId("lock-field").press("Enter");
  await page.getByTestId("lock-screen").waitFor({ state: "detached" });
  await page.getByTestId("hero").waitFor();
}

for (const [way, lock] of [
  ["the button", (page: Page) => page.getByTestId("toolbar-lock").click()],
  ["the menu", (page: Page) => page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }))],
] as const)
  test(`unlocked while a lock is still finishing, ${way} locks again, and the first lock's end changes nothing`, async ({ page }) => {
    const errors = trackPageErrors(page);
    await page.goto(fixtureUrl("locked", "light"));
    await unlock(page);
    const finish = await page.evaluateHandle(() => window.__dwFixture!.hold("lock"));
    await page.getByTestId("toolbar-lock").click();
    await page.getByTestId("lock-field").waitFor();
    await unlock(page);
    expect(await locks(page)).toBe(1);
    await lock(page);
    await page.getByTestId("lock-field").waitFor();
    expect([await locks(page), await lockState(page)]).toEqual([2, "locked"]);
    await unlock(page);
    await finish.evaluate((f) => f());
    await page.evaluate(() => new Promise((r) => setTimeout(r, 300)));
    await expect(page.getByTestId("lock-screen")).toHaveCount(0);
    expect(await lockState(page)).toBe("unlocked");
    expect(errors).toEqual([]);
  });
