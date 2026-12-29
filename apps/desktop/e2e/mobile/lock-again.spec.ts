import { expect, test, type Page } from "./base";
import { fromMore, openPhone } from "./phone";
import { enterPin, FIXTURE_PIN_DIGITS as PIN } from "./pin";

// After unlocking, the next lock always locks, also when the previous one is still finishing.

async function unlock(page: Page) {
  await page.getByTestId("lock-pin-keys").waitFor();
  await enterPin(page, "lock-pin", PIN);
  await page.getByTestId("lock-screen").waitFor({ state: "detached" });
}

test("unlocked while a lock is still finishing, Lock wallet locks again, and the first lock's end changes nothing", async ({ page }) => {
  await openPhone(page, "funded", "light", "&unlock=pin-nobio");
  const finish = await page.evaluateHandle(() => window.__dwFixture!.hold("lock"));
  await fromMore(page, "lock");
  await unlock(page);
  await fromMore(page, "lock");
  await page.getByTestId("lock-pin-keys").waitFor();
  expect(await page.evaluate(() => [window.__dwFixture!.calls.filter((c) => c === "lock").length, window.__dwFixture!.world.lock.state])).toEqual([2, "locked"]);
  await unlock(page);
  await finish.evaluate((f) => f());
  await page.evaluate(() => new Promise((r) => setTimeout(r, 300)));
  await expect(page.getByTestId("lock-screen")).toHaveCount(0);
  expect(await page.evaluate(() => window.__dwFixture!.world.lock.state)).toBe("unlocked");
});
