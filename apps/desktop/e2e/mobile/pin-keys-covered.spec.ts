import { expect, test, type Page } from "./base";
import { fromMore, leaveAndReturn, openPhone } from "./phone";
import { enterPin, FIXTURE_PIN_DIGITS as PIN } from "./pin";

// A hardware keyboard types a PIN only into a pad that is drawn and on top. Digits typed while a sheet
// covers the lock screen's pad, or while no pad is drawn, are not a PIN: no attempt is made and the
// count of wrong PINs does not move.

const world = <T,>(page: Page, read: string) => page.evaluate(`window.__dwFixture.world.${read}`) as Promise<T>;
const pinFailed = (page: Page) => world<number>(page, "phone.pinFailed");
const lockState = (page: Page) => world<string>(page, "lock.state");

async function lockToPad(page: Page, extra = "") {
  await openPhone(page, "funded", "light", `&prompt=cancel${extra}`);
  await fromMore(page, "lock");
  await page.getByTestId("lock-screen").waitFor();
  await leaveAndReturn(page);
  await expect(page.getByTestId("lock-screen")).toHaveAttribute("data-unlock", "pin");
}

/** Six digits and a Backspace on a hardware keyboard, wherever focus is. */
async function typeDigits(page: Page, digits = "000000") {
  for (const d of digits) await page.keyboard.press(d);
  await page.keyboard.press("Backspace");
}

const sheets: [string, (page: Page) => Promise<void>][] = [
  ["Quick receive", async (page) => {
    await page.getByTestId("lock-receive").tap();
    await page.getByTestId("quick-receive").waitFor();
  }],
  ["Scan to pay", async (page) => {
    await page.getByTestId("lock-scan-pay").tap();
    await page.getByTestId("lock-scan-camera-sheet").waitFor();
  }],
  ["About", async (page) => {
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "about" }));
    await expect(page.getByRole("dialog").filter({ hasNot: page.getByTestId("lock-screen") }).last()).toBeVisible();
  }],
];

for (const [name, open] of sheets)
  test(`with ${name} over the PIN lock, digits on a hardware keyboard are not a PIN`, async ({ page }) => {
    await lockToPad(page);
    await open(page);
    await typeDigits(page);
    await page.waitForTimeout(500);
    expect(await pinFailed(page)).toBe(0);
    expect(await lockState(page)).toBe("locked");
    await expect(page.getByTestId("lock-pin-dots")).toHaveAttribute("data-count", "0");
  });

test("with the PIN gone, digits on a hardware keyboard are not a PIN", async ({ page }) => {
  await lockToPad(page, "&pinFailed=10").catch(() => undefined);
  // The PIN-gone lock screen itself, not somewhere else without a pad.
  await expect(page.getByTestId("lock-screen")).toBeVisible();
  await expect(page.getByTestId("lock-forgot")).toHaveText("Restore with recovery phrase");
  await expect(page.getByTestId("lock-pin-keys")).toHaveCount(0);
  const before = await page.evaluate(() => window.__dwFixture!.calls.length);
  await typeDigits(page);
  await page.waitForTimeout(500);
  const calls = await page.evaluate((n) => window.__dwFixture!.calls.slice(n), before);
  expect(calls.filter((c) => /unlock/.test(c))).toEqual([]);
});

test("at the new-PIN step, a hardware keyboard types the new PIN and makes no unlock attempt", async ({ page }) => {
  await lockToPad(page, "&pinInvalidated=1&prompt=ok");
  await enterPin(page, "lock-pin", PIN.slice(0, 4));
  await page.getByTestId("lock-set-new-pin").tap();
  await expect(page.getByTestId("lock-pin-keys")).toHaveCount(0);
  const before = await page.evaluate(() => window.__dwFixture!.calls.length);
  for (const d of "246810") await page.keyboard.press(d);
  await expect(page.getByRole("heading", { name: "Confirm PIN" })).toBeVisible();
  const calls = await page.evaluate((n) => window.__dwFixture!.calls.slice(n), before);
  expect(calls.filter((c) => /unlock/.test(c))).toEqual([]);
});

test("with the pad showing, a hardware keyboard still types the PIN and Backspace deletes", async ({ page }) => {
  await lockToPad(page, "&unlock=pin-nobio");
  await page.keyboard.press("1");
  await page.keyboard.press("2");
  await expect(page.getByTestId("lock-pin-dots")).toHaveAttribute("data-count", "2");
  await page.keyboard.press("Backspace");
  await expect(page.getByTestId("lock-pin-dots")).toHaveAttribute("data-count", "1");
  await page.keyboard.press("Backspace");
  for (const d of PIN) await page.keyboard.press(d);
  await expect(page.getByTestId("lock-screen")).toHaveCount(0, { timeout: 15_000 });
});

test("Set a PIN: a hardware keyboard types it", async ({ page }) => {
  await openPhone(page, "no-wallet");
  await page.getByTestId("onboarding-create").tap();
  for (const d of PIN) await page.keyboard.press(d);
  await expect(page.getByRole("heading", { name: "Confirm PIN" })).toBeVisible();
});
