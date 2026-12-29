import { expect, test, type Page } from "./base";
import { fromMore, openPhone } from "./phone";
import { enterPin, FIXTURE_PIN_DIGITS as PIN } from "./pin";

// After a lock the user asked for (More ▸ Lock wallet), the lock screen waits for a tap on its
// unlock control: no system prompt starts by itself (docs/design/MOBILE-UNLOCK.md, "Lock screen").
// At app start and after the user left the app and came back it asks by itself, as before.

const prompts = (page: Page) => page.evaluate(() => window.__dwFixture!.world.phone!.prompts);
const lockState = (page: Page) => page.evaluate(() => window.__dwFixture!.world.lock.state);
const home = (page: Page) => expect(page.getByTestId("compact-topbar")).toBeVisible({ timeout: 15_000 });

async function lockByHand(page: Page) {
  await fromMore(page, "lock");
  await page.getByTestId("lock-screen").waitFor();
}

/** No prompt starts by itself: the count stays and the lock screen stays, locked. */
async function waitsForTap(page: Page, before: number) {
  await page.waitForTimeout(1_500);
  expect(await prompts(page)).toBe(before);
  await expect(page.getByTestId("lock-screen")).toBeVisible();
  expect(await lockState(page)).toBe("locked");
}

test("a wallet the phone's lock protects: after Lock wallet, the prompt starts only at the tap", async ({ page }) => {
  await openPhone(page, "funded", "light", "&unlock=device");
  const before = await prompts(page);
  await lockByHand(page);
  await expect(page.getByTestId("lock-device")).toBeEnabled();
  await waitsForTap(page, before);
  await page.getByTestId("lock-device").tap();
  await home(page);
  expect(await prompts(page)).toBe(before + 1);
});

test("a PIN wallet with Face ID: after Lock wallet, the pad waits and its biometric key asks", async ({ page }) => {
  await openPhone(page, "funded");
  const before = await prompts(page);
  await lockByHand(page);
  await expect(page.getByTestId("lock-pin-keys")).toBeVisible();
  await waitsForTap(page, before);
  await page.getByTestId("lock-pin-biometric").tap();
  await home(page);
  expect(await prompts(page)).toBe(before + 1);
});

test("a PIN typed on the waiting pad opens the wallet, and Face ID is never asked", async ({ page }) => {
  await openPhone(page, "funded");
  const before = await prompts(page);
  await lockByHand(page);
  await waitsForTap(page, before);
  await enterPin(page, "lock-pin", PIN);
  await home(page);
  await page.waitForTimeout(1_000);
  expect(await prompts(page)).toBe(before);
});

test("after Lock wallet, leaving the app and coming back asks by itself", async ({ page }) => {
  await page.addInitScript(() => {
    let hidden = false;
    Object.defineProperty(document, "visibilityState", { configurable: true, get: () => (hidden ? "hidden" : "visible") });
    Object.defineProperty(document, "hidden", { configurable: true, get: () => hidden });
    (window as unknown as { __setHidden: (h: boolean) => void }).__setHidden = (h) => {
      hidden = h;
      document.dispatchEvent(new Event("visibilitychange"));
    };
  });
  const setHidden = (h: boolean) => page.evaluate((x) => (window as unknown as { __setHidden: (h: boolean) => void }).__setHidden(x), h);
  await openPhone(page, "funded", "light", "&unlock=device");
  const before = await prompts(page);
  await lockByHand(page);
  await waitsForTap(page, before);
  await setHidden(true);
  await setHidden(false);
  await home(page);
  expect(await prompts(page)).toBe(before + 1);
});

test("at app start a locked wallet asks by itself", async ({ page }) => {
  await openPhone(page, "locked", "light", "&unlock=device");
  await home(page);
  expect(await prompts(page)).toBeGreaterThanOrEqual(1);
});
