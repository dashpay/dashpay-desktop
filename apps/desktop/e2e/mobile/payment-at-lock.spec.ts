import { expectNotShown, expectSaidOnce, holdLock, keepToasts, lockReported, paymentArrives, paymentArrivesAsItLocks } from "../paymentAtLock";
import { expect, test, type Page } from "./base";
import { fromMore, openPhone, tab } from "./phone";
import { enterPin, FIXTURE_PIN_DIGITS as PIN } from "./pin";

// A payment that arrives while the phone's app is locking is shown after the unlock, once.

const home = (page: Page) => expect(page.getByTestId("compact-topbar")).toBeVisible({ timeout: 15_000 });

async function unlock(page: Page) {
  await page.getByTestId("lock-pin-keys").waitFor();
  await enterPin(page, "lock-pin", PIN);
  await home(page);
}

async function open(page: Page) {
  await keepToasts(page);
  await openPhone(page, "funded", "light", "&unlock=pin-nobio");
  await home(page);
}

test("a payment that arrives while Lock wallet is under way is in the bell after the unlock, without a toast", async ({ page }) => {
  await open(page);
  const lock = await holdLock(page);
  await fromMore(page, "lock");
  await lock.asked();
  await paymentArrives(page);
  await expectNotShown(page);
  await lock.release();
  await page.getByTestId("lock-pin-keys").waitFor();
  await expectNotShown(page);
  await unlock(page);
  await tab(page, "home");
  await expectSaidOnce(page, "compact-bell", 0);
});

test("a payment that arrives as the app locks by itself is in the bell after the unlock, without a toast", async ({ page }) => {
  await open(page);
  await paymentArrivesAsItLocks(page);
  await expectNotShown(page);
  await lockReported(page);
  await page.getByTestId("lock-pin-keys").waitFor();
  await expectNotShown(page);
  await unlock(page);
  await expectSaidOnce(page, "compact-bell", 0);
});
