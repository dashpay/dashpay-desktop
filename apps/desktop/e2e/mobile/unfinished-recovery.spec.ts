import { expect, test, type Page } from "./base";
import { fromMore, openPhone } from "./phone";
import { enterPin, FIXTURE_PIN_DIGITS } from "./pin";

const message = "Finish restoring this wallet. Start recovery from the lock screen and enter your recovery phrase again.";

async function interruptRecovery(page: Page) {
  await page.evaluate(() => Object.assign(window.__dwFixture!.world.phone!, { recoveryUnfinished: true }));
}

for (const unlock of ["device", "pin-nobio"] as const) {
  test(`an unfinished recovery explains the passphrase refusal on a ${unlock} wallet`, async ({ page }, info) => {
    const os = info.project.name === "android-chromium" ? "android" : "ios";
    await openPhone(page, "funded", "light", `&unlock=${unlock}&prompt=fail`, os);
    const state = () => page.evaluate(() => {
      const { phone } = window.__dwFixture!.world;
      return { prompts: phone!.prompts, pinFailed: phone!.pinFailed };
    });
    await fromMore(page, "settings-security");
    let form = "settings-change";
    if (unlock === "device") {
      await page.getByTestId("settings-change-passphrase").tap();
    } else {
      await page.getByTestId("settings-protection-advanced").tap();
      await page.getByTestId("settings-use-passphrase").tap();
      await enterPin(page, "settings-pin", FIXTURE_PIN_DIGITS);
      form = "settings-pin-passphrase";
    }
    await interruptRecovery(page);
    await page.getByTestId(`${form}-new`).fill("Fixture pass 42!");
    await page.getByTestId(`${form}-repeat`).fill("Fixture pass 42!");
    const before = await state();
    await page.getByTestId(`${form}-submit`).tap();
    await expect(page.getByTestId(`${form}-error`)).toHaveText(message);
    expect(await state()).toEqual(before);
  });
}

test("Change PIN's passphrase link says an unfinished recovery at once, before a passphrase is typed", async ({ page }, info) => {
  const os = info.project.name === "android-chromium" ? "android" : "ios";
  await openPhone(page, "funded", "light", "&unlock=pin-nobio", os);
  await fromMore(page, "settings-security");
  await page.getByTestId("settings-change-pin").tap();
  await enterPin(page, "settings-pin", FIXTURE_PIN_DIGITS);
  await expect(page.getByTestId("settings-pin-sheet")).toContainText("New PIN");
  await enterPin(page, "settings-pin", "246810");
  await expect(page.getByTestId("settings-pin-sheet")).toContainText("Confirm PIN");
  await interruptRecovery(page);
  await page.getByTestId("settings-pin-use-passphrase").tap();
  await expect(page.getByTestId("settings-pin-status")).toHaveText(message);
  // Back at the new PIN's first entry: nothing is left to confirm.
  await expect(page.getByTestId("settings-pin-sheet")).toContainText("New PIN");
  // A new PIN is still allowed, and takes the message with it.
  await enterPin(page, "settings-pin", "246810");
  await expect(page.getByTestId("settings-pin-sheet")).toContainText("Confirm PIN");
  await expect(page.getByTestId("settings-pin-status")).toHaveText("");
  await expect(page.getByTestId("settings-pin-passphrase-new")).toHaveCount(0);
});

test("Use a passphrase refuses unfinished recovery before counting the current PIN", async ({ page }, info) => {
  const os = info.project.name === "android-chromium" ? "android" : "ios";
  await openPhone(page, "funded", "light", "&unlock=pin-nobio", os);
  await interruptRecovery(page);
  await fromMore(page, "settings-security");
  await page.getByTestId("settings-protection-advanced").tap();
  await page.getByTestId("settings-use-passphrase").tap();
  await enterPin(page, "settings-pin", "000000");
  await expect(page.getByTestId("settings-pin-status")).toHaveText(message);
  expect(await page.evaluate(() => window.__dwFixture!.world.phone!.pinFailed)).toBe(0);
});
