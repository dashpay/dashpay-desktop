import { expect, test, type Page } from "./base";
import { fromMore, openPhone, settle } from "./phone";

// The OS asks about notifications once, in context: the first time Receive opens, never at a
// payment and with nothing of the app's own before it. Refused, the Notifications page says so and
// opens the OS settings.

const asked = (page: Page) => page.evaluate(() => (window as { __dwNotifyAsked?: number }).__dwNotifyAsked ?? -1);

async function openReceive(page: Page) {
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-receive").tap();
  await page.getByTestId("receive-qr").waitFor();
}

test("a payment does not raise the OS question; the first Receive does, once", async ({ page }) => {
  await openPhone(page, "fiat-contacts", "light", "&notifications=1");
  await page.evaluate("window.__dwFixture.receivePayment(150000000, undefined, undefined, 'live')");
  await expect(page.locator(".toast")).toBeVisible();
  expect(await asked(page)).toBe(0);
  await openReceive(page);
  await expect.poll(() => asked(page)).toBe(1);
  await expect(page.locator('[role="dialog"], [role="alertdialog"]')).toHaveCount(0);
  await page.getByTestId("compact-back").tap();
  await openReceive(page);
  await page.waitForTimeout(300);
  expect(await asked(page)).toBe(1);
  // Next launch: already asked.
  await page.reload();
  await page.getByTestId("compact-topbar").waitFor();
  await openReceive(page);
  await page.waitForTimeout(300);
  expect(await asked(page)).toBe(0);
});

test("refused: Notifications says they are off and opens the OS settings", async ({ page }) => {
  await openPhone(page, "fiat-contacts", "light", "&notifications=refuse&appSettings=1");
  await openReceive(page);
  await expect.poll(() => asked(page)).toBe(1);
  await page.getByTestId("compact-back").tap();
  await fromMore(page, "notifications");
  const off = page.getByTestId("notifications-off");
  await expect(off).toBeVisible();
  await expect(off).toContainText("Notifications are off");
  await off.getByTestId("notifications-open-settings").tap();
  expect(await page.evaluate(() => (window as { __dwAppSettingsOpened?: number }).__dwAppSettingsOpened)).toBe(1);
});

test("allowed, or not asked yet: no line about them", async ({ page }) => {
  for (const extra of ["&notifications=granted", "&notifications=1"]) {
    await openPhone(page, "fiat-contacts", "light", `${extra}&appSettings=1`);
    await fromMore(page, "notifications");
    await page.getByTestId("page-notifications").waitFor();
    await expect(page.getByTestId("notifications-off")).toHaveCount(0);
  }
});

test("locked, nothing asks: not a payment, not unlocking; Receive does, once unlocked", async ({ page }) => {
  await openPhone(page, "funded", "light", "&notifications=1&unlock=passphrase");
  await fromMore(page, "lock");
  await page.getByTestId("lock-screen").waitFor();
  await page.evaluate("window.__dwFixture.receivePayment(150000000, undefined, undefined, 'live')");
  await page.waitForTimeout(800);
  expect(await asked(page)).toBe(0);
  const field = page.getByTestId("lock-field");
  await field.tap();
  await field.fill("demo");
  await page.getByTestId("lock-submit").tap();
  await expect(page.getByTestId("compact-topbar")).toBeVisible({ timeout: 15_000 });
  await settle(page);
  expect(await asked(page)).toBe(0);
  await openReceive(page);
  await expect.poll(() => asked(page)).toBe(1);
});

test("onboarding asks nothing", async ({ page }) => {
  await openPhone(page, "no-wallet", "light", "&notifications=1");
  await page.getByTestId("onboarding-advanced").tap();
  await page.keyboard.press("Escape");
  await page.getByTestId("onboarding-restore").tap();
  await page.waitForTimeout(500);
  expect(await asked(page)).toBe(0);
});
