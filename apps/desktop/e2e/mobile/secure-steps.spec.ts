import { expect, test, type Locator, type Page } from "./base";
import { FIXTURE_PASSPHRASE } from "../../src/fixture/scenarios";
import { MAIN_PHRASE } from "../../src/fixture/vault";
import { backUpNow, fromMore, leaveAndReturn, openPhone, settle } from "./phone";
import { enterPin, FIXTURE_PIN_DIGITS as PIN } from "./pin";

// The views that show or take a secret keep the screen out of screenshots, recordings and the app
// switcher (Android FLAG_SECURE, iOS's cover): the recovery phrase, its check, the restore field. On
// Android so does every PIN pad and passphrase field; an iPhone could only cover the window, so its pad
// draws no press while the screen is captured. Welcome and the network choice do not.

const secure = (page: Page) => page.evaluate(() => window.__dwFixture!.world.shellSync?.secretShown === true);
async function expectSecure(page: Page, on: boolean) {
  await expect.poll(() => secure(page)).toBe(on);
  if (on) return;
  // Off, and not only before a view's own call has arrived.
  await page.waitForTimeout(300);
  expect(await secure(page)).toBe(false);
}

for (const os of ["ios", "android"] as const) {
  const pin = os === "android";
test(`create: off on Welcome; on for the phrase and its check, and for the PIN on Android alone (${os})`, async ({ page }) => {
  await openPhone(page, "no-wallet-mainnet", "light", "", os);
  await expect(page.getByTestId("onboarding-welcome").getByRole("heading", { level: 1 })).toBeFocused();
  await expectSecure(page, false);
  await page.getByTestId("onboarding-create").tap();
  await page.getByTestId("onboarding-pin-keys").waitFor();
  await expectSecure(page, pin);
  await enterPin(page, "onboarding-pin", PIN);
  await enterPin(page, "onboarding-pin", PIN);
  await page.getByTestId("onboarding-biometric-yes").tap();
  await page.getByTestId("onboarding-backup-now").waitFor();
  await expectSecure(page, false);
  await backUpNow(page);
  await page.getByTestId("onboarding-showPhrase").tap();
  await page.getByTestId("onboarding-phrase-words").waitFor();
  await expectSecure(page, true);
  await page.getByTestId("onboarding-written-down").check();
  await page.getByTestId("onboarding-phrase-continue").tap();
  await page.getByTestId("verify-slot").first().waitFor();
  await expectSecure(page, true);
  await page.getByTestId("onboarding-back").tap();
  await page.getByTestId("onboarding-phrase-words").waitFor();
  await expectSecure(page, true);
});

test(`restore: on for the phrase field, and for the PIN that follows on Android alone (${os})`, async ({ page }) => {
  await openPhone(page, "no-wallet-mainnet", "light", "", os);
  await page.getByTestId("onboarding-restore").tap();
  await page.getByTestId("restore-input").waitFor();
  await expectSecure(page, true);
  await page.getByTestId("restore-input").fill(MAIN_PHRASE);
  await page.getByTestId("restore-finish").tap();
  await page.getByTestId("onboarding-pin-keys").waitFor();
  await expectSecure(page, pin);
  // Back to the phrase: protected again before it shows.
  await page.getByTestId("onboarding-back").tap();
  await page.getByTestId("restore-input").waitFor();
  await expect.poll(() => secure(page)).toBe(true);
});
}

const lockNow = (page: Page) => page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }));

test("Android: the lock screen's PIN pad and its passphrase field keep captures out, and both let go once open", async ({ page }) => {
  for (const [wallet, view] of [["pin-nobio", "lock-pin-keys"], ["passphrase", "lock-field"]] as const) {
    await openPhone(page, "funded", "light", `&unlock=${wallet}`, "android");
    await expectSecure(page, false);
    await lockNow(page);
    await page.getByTestId(view).waitFor();
    await expectSecure(page, true);
    // Leaving the app keeps it: the pad is still there on the return.
    await leaveAndReturn(page);
    await expectSecure(page, true);
    if (wallet === "pin-nobio") await enterPin(page, "lock-pin", PIN);
    else {
      await page.getByTestId("lock-field").fill(FIXTURE_PASSPHRASE);
      await page.getByTestId("lock-submit").tap();
    }
    await expect(page.getByTestId("lock-screen")).toHaveCount(0);
    await expectSecure(page, false);
  }
});

test("Android: a sheet's PIN pad keeps captures out while it is open, and a lock over it hands over to the lock screen's", async ({ page }) => {
  await openPhone(page, "funded", "light", "&unlock=pin-nobio", "android");
  await fromMore(page, "settings-security");
  await expectSecure(page, false);
  await page.getByTestId("settings-change-pin").tap();
  await page.getByTestId("settings-pin-keys").waitFor();
  await expectSecure(page, true);
  await page.getByTestId("settings-pin-sheet").getByRole("button", { name: "Close" }).tap();
  await expect(page.getByTestId("settings-pin-sheet")).toHaveCount(0);
  await expectSecure(page, false);
  await page.getByTestId("settings-change-pin").tap();
  await expectSecure(page, true);
  await lockNow(page);
  await page.getByTestId("lock-pin-keys").waitFor();
  await expectSecure(page, true);
  await enterPin(page, "lock-pin", PIN);
  await expect(page.getByTestId("lock-screen")).toHaveCount(0);
  await expectSecure(page, false);
});

const keyLook = (key: Locator) => key.evaluate((k) => { const s = getComputedStyle(k); return `${s.backgroundColor} ${s.color}`; });
/** How a pad's key looks while it is pressed; lifted beside the pad, so that no digit is typed. */
async function pressedLook(page: Page, key: Locator) {
  const box = (await key.boundingBox())!;
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  await page.mouse.down();
  const drawn = await keyLook(key);
  await page.mouse.move(1, 1);
  await page.mouse.up();
  return drawn;
}

test("iPhone: the pad draws its press, but none while the screen is captured, and it still unlocks", async ({ page }) => {
  await openPhone(page, "funded", "light", "&unlock=pin-nobio");
  await lockNow(page);
  const key = page.getByTestId("lock-pin-key-5");
  await key.waitFor();
  await expectSecure(page, false);
  const still = await keyLook(key);
  expect(await pressedLook(page, key)).not.toBe(still);
  await expect.poll(() => keyLook(key)).toBe(still);
  await page.evaluate(() => document.documentElement.toggleAttribute("data-captured", true));
  expect(await pressedLook(page, key)).toBe(still);
  await enterPin(page, "lock-pin", PIN);
  await expect(page.getByTestId("lock-screen")).toHaveCount(0);
});

for (const os of ["ios", "android"] as const)
  test(`${os}: Hide PIN key presses in Settings ▸ Security draws no press on any pad until it is off again`, async ({ page }) => {
    await openPhone(page, "funded", "light", "&unlock=pin-nobio", os);
    await fromMore(page, "settings-security");
    const hide = page.getByTestId("settings-hide-pin-presses");
    await expect(hide).not.toBeChecked();
    await expect(hide).toHaveAccessibleDescription(/don't light up/);
    await hide.check();
    await expect.poll(() => page.evaluate(() => window.__dwFixture!.world.settings.ui.hidePinPresses)).toBe(true);
    await page.getByTestId("settings-change-pin").tap();
    const sheetKey = page.getByTestId("settings-pin-key-5");
    await expect(sheetKey).toBeEnabled();
    await settle(page);
    const sheetStill = await keyLook(sheetKey);
    expect(await pressedLook(page, sheetKey)).toBe(sheetStill);
    await lockNow(page);
    const key = page.getByTestId("lock-pin-key-5");
    await key.waitFor();
    const still = await keyLook(key);
    expect(await pressedLook(page, key)).toBe(still);
    // A tapped key, then a hardware keyboard: no ring tells which key was tapped.
    await page.getByTestId(`lock-pin-key-${PIN[0]}`).tap();
    await page.keyboard.press(PIN[1]!);
    await expect(page.getByTestId("lock-pin-dots")).toHaveAttribute("data-count", "2");
    expect(await page.getByTestId("lock-pin-keys").evaluate((pad) => [...pad.querySelectorAll("button")].filter((k) => getComputedStyle(k).outlineStyle !== "none").length)).toBe(0);
    await enterPin(page, "lock-pin", PIN.slice(2));
    await expect(page.getByTestId("lock-screen")).toHaveCount(0);
    await page.getByTestId("settings-hide-pin-presses").uncheck();
    await lockNow(page);
    await key.waitFor();
    expect(await pressedLook(page, key)).not.toBe(still);
  });

test("a passphrase wallet has no switch for PIN keys", async ({ page }) => {
  await openPhone(page, "funded", "light", "&unlock=passphrase");
  await fromMore(page, "settings-security");
  await expect(page.getByTestId("settings-autohide")).toBeVisible();
  await expect(page.getByTestId("settings-hide-pin-presses")).toHaveCount(0);
});

const masked = (page: Page, field: string) => page.getByTestId(field).evaluate((f) => getComputedStyle(f).getPropertyValue("-webkit-text-security") === "disc");
const capture = (page: Page, on: boolean) => page.evaluate((v) => document.documentElement.toggleAttribute("data-captured", v), on);

test("Android: Open URI keeps captures out while it is open", async ({ page }) => {
  await openPhone(page, "funded", "light", "", "android");
  await expectSecure(page, false);
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "openUri" }));
  await page.getByTestId("open-uri-input").waitFor();
  await expectSecure(page, true);
  await page.getByTestId("open-uri").getByRole("button", { name: "Close" }).tap();
  await expectSecure(page, false);
});

test("iPhone: a link typed in Open URI and a passphrase shown on the lock screen are hidden while the screen is captured, and the window is not covered", async ({ page }) => {
  await openPhone(page, "funded", "light", "&unlock=passphrase");
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "openUri" }));
  await page.getByTestId("open-uri-input").fill("dashpay://invite?du=bob&pk=cMadeUpKey");
  expect(await masked(page, "open-uri-input")).toBe(false);
  await capture(page, true);
  expect(await masked(page, "open-uri-input")).toBe(true);
  await expectSecure(page, false);
  await page.getByTestId("open-uri").getByRole("button", { name: "Close" }).tap();
  await lockNow(page);
  await page.getByTestId("lock-field").fill(FIXTURE_PASSPHRASE);
  // A password field, not only a mask: the keyboard then shows no key either.
  await page.getByTestId("lock-reveal").tap();
  await expect(page.getByTestId("lock-field")).toHaveAttribute("type", "password");
  await capture(page, false);
  await expect(page.getByTestId("lock-field")).toHaveAttribute("type", "text");
  await capture(page, true);
  await expect(page.getByTestId("lock-field")).toHaveAttribute("type", "password");
  await page.getByTestId("lock-submit").tap();
  await expect(page.getByTestId("lock-screen")).toHaveCount(0);
});

/** Join's "Open an invitation": its link carries the invitation's key. */
async function openInvitation(page: Page, os: "ios" | "android") {
  await openPhone(page, "dashpay-no-identity", "light", "", os);
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "joinDashPay" }));
  await page.getByTestId("join-invitation").tap();
  await page.getByTestId("claim-paste-field").waitFor();
}

test("Android: Open an invitation keeps captures out while it is open", async ({ page }) => {
  await openInvitation(page, "android");
  await expectSecure(page, true);
  await page.getByTestId("claim-paste").getByRole("button", { name: "Cancel" }).tap();
  await expectSecure(page, false);
});

test("iPhone: a link in Open an invitation is hidden while the screen is captured, and the window is not covered", async ({ page }) => {
  await openInvitation(page, "ios");
  await page.getByTestId("claim-paste-field").fill("dashpay://invite?du=bob&pk=cMadeUpKey");
  expect(await masked(page, "claim-paste-field")).toBe(false);
  await capture(page, true);
  expect(await masked(page, "claim-paste-field")).toBe(true);
  await expectSecure(page, false);
});

test("Android: a crash of the whole screen lets go of it", async ({ page }) => {
  await openPhone(page, "funded", "light", "&unlock=pin-nobio", "android");
  await fromMore(page, "settings-security");
  await page.getByTestId("settings-change-pin").tap();
  await page.getByTestId("settings-pin-keys").waitFor();
  await expectSecure(page, true);
  await page.evaluate(() => {
    const fx = window.__dwFixture!;
    const { walletId } = fx.world.wallets[0]!.summary;
    // A wallet list no part of the app can read: the whole window falls back to its error screen.
    Object.assign(fx.world.wallets, { filter: () => ({ map: () => [null] }) });
    fx.emit({ kind: "walletLoadChanged", network: fx.world.launch.network.dirName, walletId, loaded: true });
  });
  await page.getByTestId("app-error").waitFor();
  await expectSecure(page, false);
});
