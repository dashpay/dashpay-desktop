import { expect, test, type Page } from "@playwright/test";
import { fixtureUrl } from "./helpers";

// A tablet or a desktop window with a keyboard: a hardware keyboard types a PIN only into a pad that
// is drawn and on top. With Quick receive over the PIN lock, digits are not a PIN.

const PIN = "123456";
const pinFailed = (page: Page) => page.evaluate(() => window.__dwFixture!.world.phone!.pinFailed);

async function pinLock(page: Page, size: { width: number; height: number }) {
  await page.setViewportSize(size);
  await page.goto(fixtureUrl("funded", "light", "&device=ios&unlock=pin-nobio&prompt=cancel"));
  // The wallet is open first, so the lock screen knows which wallet Quick receive is for.
  await expect(page.getByTestId("page-home")).toBeVisible({ timeout: 20_000 });
  await expect.poll(async () => {
    await page.evaluate(() => window.__dwFixture?.shellCommand({ kind: "lock" }));
    return page.getByTestId("lock-screen").count();
  }, { timeout: 20_000 }).toBe(1);
  await page.evaluate(() => {
    window.__dwFixture!.shellEvent({ kind: "presence", state: "away" });
    window.__dwFixture!.shellEvent({ kind: "presence", state: "front" });
  });
  await expect(page.getByTestId("lock-pin-keys")).toBeVisible();
}

for (const [name, size] of [["a tablet", { width: 820, height: 1180 }], ["a narrow window", { width: 600, height: 900 }]] as const) {
  test(`${name}: with Quick receive over the PIN lock, digits on a hardware keyboard are not a PIN`, async ({ page }) => {
    await pinLock(page, size);
    await page.getByTestId("lock-receive").click();
    await page.getByTestId("quick-receive").waitFor();
    for (const d of "000000") await page.keyboard.press(d);
    await page.waitForTimeout(500);
    expect(await pinFailed(page)).toBe(0);
    await expect(page.getByTestId("lock-pin-dots")).toHaveAttribute("data-count", "0");
  });

  test(`${name}: with the pad showing, a hardware keyboard types the PIN`, async ({ page }) => {
    await pinLock(page, size);
    await page.keyboard.press("9");
    await expect(page.getByTestId("lock-pin-dots")).toHaveAttribute("data-count", "1");
    await page.keyboard.press("Backspace");
    await expect(page.getByTestId("lock-pin-dots")).toHaveAttribute("data-count", "0");
    for (const d of PIN) await page.keyboard.press(d);
    await expect(page.getByTestId("lock-screen")).toHaveCount(0, { timeout: 15_000 });
  });
}
