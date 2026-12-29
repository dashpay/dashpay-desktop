import { expect, test, type Page } from "./base";
import { FIXTURE_PASSPHRASE, SECOND_WALLET_ID } from "../../src/fixture/scenarios";
import { FIXTURE_FILES, FIXTURE_RESTORE_BACKUP, FIXTURE_RESTORE_BACKUP_PASSPHRASE } from "../../src/fixture/settings";
import { MAIN_PHRASE, SECOND_PHRASE } from "../../src/fixture/vault";
import { fixtureUrl, trackPageErrors, sendFromDash } from "../helpers";
import { backUpNow, fromMore, leaveAndReturn, openPhone, protectWallet, pickDate } from "./phone";
import { enterPin, FIXTURE_PIN_DIGITS } from "./pin";

// Unlocking, locking and setting up on a phone (docs/design/MOBILE-UNLOCK.md): wallets the phone's
// lock protects (`unlock=device`, made before the app PIN, still open as they did), passphrase
// wallets, and onboarding; the PIN itself is pin.spec.ts. The system prompt can be cancelled or held.

const prompts = (page: Page) => page.evaluate(() => window.__dwFixture!.world.phone!.prompts);
const lockState = (page: Page) => page.evaluate(() => window.__dwFixture!.world.lock.state);
/** The phone's next system prompts pass. */
const answerOk = (page: Page) => page.evaluate(() => window.__dwFixture!.setPromptAnswers(["ok"]));

/** The page can be sent to the background (`document.visibilityState`), as the OS does. */
async function controllableVisibility(page: Page) {
  await page.addInitScript(() => {
    let hidden = false;
    Object.defineProperty(document, "visibilityState", { configurable: true, get: () => (hidden ? "hidden" : "visible") });
    Object.defineProperty(document, "hidden", { configurable: true, get: () => hidden });
    (window as unknown as { __setHidden: (h: boolean) => void }).__setHidden = (h) => {
      hidden = h;
      document.dispatchEvent(new Event("visibilitychange"));
    };
  });
}
const setHidden = (page: Page, hidden: boolean) => page.evaluate((h) => (window as unknown as { __setHidden: (h: boolean) => void }).__setHidden(h), hidden);

/** Locks, then leaves the app and comes back: the lock screen asks by itself (lock-waits.spec.ts
 * has Lock wallet alone, which waits for a tap). */
async function lock(page: Page) {
  await fromMore(page, "lock");
  await page.getByTestId("lock-screen").waitFor();
  await leaveAndReturn(page);
}

async function refuseSecureHardware(page: Page, command: "unlock_with_device" | "unlock_with_biometrics" | "enroll_biometric_unlock") {
  await page.evaluate((commandToRefuse) => {
    const ipc = (window as unknown as { __TAURI_INTERNALS__: { invoke: (c: string, a?: unknown, o?: unknown) => Promise<unknown> } }).__TAURI_INTERNALS__;
    const invoke = ipc.invoke.bind(ipc);
    ipc.invoke = (command, args, options) => command === commandToRefuse
      ? Promise.reject({ code: "app.device_unlock_unsupported", message: "No secure hardware", data: null })
      : invoke(command, args, options);
  }, command);
}

test.describe.configure({ timeout: 120_000 });

test("a device-protected wallet asks the phone once when the lock screen appears, and opens", async ({ page }) => {
  const errors = trackPageErrors(page);
  await openPhone(page, "funded", "light", "&unlock=device");
  const before = await prompts(page);
  await lock(page);
  await expect(page.getByTestId("lock-screen")).toHaveAttribute("data-unlock", "device");
  await expect(page.getByTestId("compact-topbar")).toBeVisible({ timeout: 15_000 });
  expect(await prompts(page)).toBe(before + 1);
  expect(await lockState(page)).toBe("unlocked");
  expect(errors).toEqual([]);
});

test("a cancelled prompt leaves the wallet locked, says nothing and is not asked again by itself", async ({ page }) => {
  await openPhone(page, "funded", "light", "&unlock=device&prompt=cancel");
  await lock(page);
  await expect(page.getByTestId("lock-device")).toBeEnabled();
  await expect(page.getByTestId("lock-error")).toHaveText("");
  expect(await lockState(page)).toBe("locked");
  const after = await prompts(page);
  await page.waitForTimeout(1500);
  expect(await prompts(page)).toBe(after);
  // No passphrase field, no "For mixing only", and the one button names the phone's method.
  await expect(page.getByTestId("lock-field")).toHaveCount(0);
  await expect(page.getByTestId("lock-mixing-only")).toBeHidden();
  const unlock = page.getByTestId("lock-device");
  await expect(unlock).toHaveText("Unlock with Face ID");
  await answerOk(page);
  await unlock.tap();
  await expect(page.getByTestId("compact-topbar")).toBeVisible({ timeout: 15_000 });
});

test("when secure hardware is unavailable, a device-lock wallet explains recovery in the chosen language", async ({ page }) => {
  await openPhone(page, "funded", "light", "&unlock=device&lang=es");
  await refuseSecureHardware(page, "unlock_with_device");
  await lock(page);
  await expect(page.getByTestId("lock-error")).toHaveText(
    "Este teléfono no puede desbloquear esta billetera ahora mismo. Restáurala con tu frase de recuperación.",
  );
  await expect(page.getByTestId("lock-forgot")).toBeVisible();
  expect(await lockState(page)).toBe("locked");
});

test("a timed-out prompt's line goes after a few seconds and nothing moves", async ({ page }) => {
  await openPhone(page, "funded", "light", "&unlock=device&prompt=timeout");
  await lock(page);
  const line = page.getByTestId("lock-error");
  await expect(line).toHaveText("The unlock prompt timed out. Try again.");
  await expect(line).toBeVisible();
  const unlock = page.getByTestId("lock-device");
  const before = await unlock.boundingBox();
  // The line hides after FLEETING_MS (6 s), keeping its room.
  await expect(line).toBeHidden({ timeout: 10_000 });
  expect(await unlock.boundingBox()).toEqual(before);
  // A cancelled next try says nothing, and still nothing moves.
  await page.evaluate(() => window.__dwFixture!.setPromptAnswers(["cancel"]));
  await unlock.tap();
  await expect(unlock).toBeEnabled();
  await expect(line).toBeHidden();
  expect(await unlock.boundingBox()).toEqual(before);
  // A second timeout is news again, for its own few seconds.
  await page.evaluate(() => window.__dwFixture!.setPromptAnswers(["timeout"]));
  await unlock.tap();
  await expect(line).toBeVisible();
  await expect(line).toHaveText("The unlock prompt timed out. Try again.");
  await expect(line).toBeHidden({ timeout: 10_000 });
  // Another failure is said, over the faded line.
  await page.evaluate(() => window.__dwFixture!.setPromptAnswers(["lockedOut"]));
  await unlock.tap();
  await expect(line).toBeVisible();
  await expect(line).toHaveText("Too many attempts. Wait, then try again, or unlock another way.");
  expect(await lockState(page)).toBe("locked");
});

test("Android names its fingerprint, and a phone with only a passcode names that", async ({ page }) => {
  await openPhone(page, "funded", "light", "&unlock=device&prompt=cancel", "android");
  await lock(page);
  await expect(page.getByTestId("lock-device")).toHaveText("Unlock with your fingerprint");
  await openPhone(page, "funded", "light", "&unlock=device&prompt=cancel&phoneLock=passcode");
  await lock(page);
  await expect(page.getByTestId("lock-device")).toHaveText("Unlock with your passcode");
});

test("the lock screen does not ask while the app is in the background; Immediately locks on leaving", async ({ page }) => {
  await controllableVisibility(page);
  await openPhone(page, "funded", "light", "&unlock=device");
  await fromMore(page, "settings-security");
  const autoLock = page.getByTestId("settings-auto-lock");
  // A phone starts at one minute, and offers Immediately first.
  await expect(autoLock).toContainText("1 minute");
  await autoLock.tap();
  const values = page.getByTestId("settings-auto-lock-sheet").getByRole("radio");
  await expect(values.first()).toHaveText("Immediately");
  await values.first().tap();
  await expect(autoLock).toContainText("Immediately");
  const before = await prompts(page);
  await setHidden(page, true);
  await expect(page.getByTestId("lock-screen")).toBeVisible();
  await page.waitForTimeout(1200);
  expect(await prompts(page)).toBe(before);
  await setHidden(page, false);
  await expect(page.getByTestId("compact-topbar")).toBeVisible({ timeout: 15_000 });
  expect(await prompts(page)).toBe(before + 1);
});

test("a passphrase wallet: the field with Unlock right under it, and a wrong passphrase said plainly", async ({ page }) => {
  await openPhone(page, "funded", "light", "&unlock=passphrase");
  await lock(page);
  const field = page.getByTestId("lock-field");
  // iOS types only into a field the person tapped (WKWebView starts no input session for a script's
  // focus): the field waits for the tap rather than read as focused while it takes no keys.
  await expect(field).not.toBeFocused();
  await field.tap();
  await expect(field).toBeFocused();
  const fieldBox = (await field.boundingBox())!;
  const submitBox = (await page.getByTestId("lock-submit").boundingBox())!;
  expect(submitBox.y - (fieldBox.y + fieldBox.height)).toBeLessThan(40);
  await expect(page.getByTestId("lock-mixing-only")).toBeHidden();
  await field.fill("not it");
  await field.press("Enter");
  await expect(page.getByTestId("lock-error")).toContainText("Wrong passphrase.");
  await field.fill("demo");
  await page.getByTestId("lock-submit").tap();
  await expect(page.getByTestId("compact-topbar")).toBeVisible({ timeout: 15_000 });
  expect(await prompts(page)).toBe(0);
});

test("back in the app the lock screen reads the vault's wait again, never one it timed before a sleep", async ({ page }) => {
  await controllableVisibility(page);
  await openPhone(page, "funded", "light", "&unlock=passphrase");
  await lock(page);
  await expect(page.getByTestId("lock-error")).toHaveText("");
  // While the page was away the vault's count and wait changed (another window, a sleep).
  const vaultWait = (secs: number | null) =>
    page.evaluate((s) => {
      const w = window.__dwFixture!.world;
      w.lock = { ...w.lock, failedAttempts: s ? 6 : 0, retryAfterSecs: s };
    }, secs);
  await setHidden(page, true);
  await vaultWait(300);
  await setHidden(page, false);
  await expect(page.getByTestId("lock-error")).toContainText("Try again in 5 minutes");
  await setHidden(page, true);
  await vaultWait(null);
  await setHidden(page, false);
  await expect(page.getByTestId("lock-error")).not.toContainText("Try again");
});

test("biometric unlock of a passphrase wallet: asked by itself; its own Use passphrase button shows the field", async ({ page }) => {
  await openPhone(page, "funded", "light", "&unlock=biometric&prompt=cancel");
  await lock(page);
  await expect(page.getByTestId("lock-field")).toBeVisible();
  // Shown after the prompt, not in a tap: on iOS it waits for one.
  await expect(page.getByTestId("lock-field")).not.toBeFocused();
  await expect(page.getByTestId("lock-biometric")).toHaveText(/Unlock with Face ID/);
  expect(await prompts(page)).toBe(1);
  await answerOk(page);
  await page.getByTestId("lock-biometric").tap();
  await expect(page.getByTestId("compact-topbar")).toBeVisible({ timeout: 15_000 });
});

test("a passphrase wallet can still unlock when secure hardware is unavailable", async ({ page }) => {
  await openPhone(page, "funded", "light", "&unlock=biometric&lang=en");
  await refuseSecureHardware(page, "unlock_with_biometrics");
  await lock(page);
  const field = page.getByTestId("lock-field");
  await expect(field).toBeVisible();
  await expect(page.getByTestId("lock-error")).toHaveText("");
  await field.fill(FIXTURE_PASSPHRASE);
  await page.getByTestId("lock-submit").tap();
  await expect(page.getByTestId("compact-topbar")).toBeVisible();
  expect(await lockState(page)).toBe("unlocked");
});

test("a PIN wallet stays usable after biometric enrollment finds secure hardware unavailable", async ({ page }) => {
  await openPhone(page, "funded", "light", "&unlock=pin-nobio&lang=en");
  await fromMore(page, "settings-security");
  await refuseSecureHardware(page, "enroll_biometric_unlock");
  const toggle = page.getByTestId("settings-biometric-unlock");
  await toggle.tap();
  await enterPin(page, "settings-biometric-passphrase-pin", FIXTURE_PIN_DIGITS);
  await expect(page.getByTestId("settings-biometric-passphrase-pin-status")).toHaveText("Biometric unlock didn't change. Try again.");
  expect(await lockState(page)).toBe("unlocked");
  await page.getByTestId("settings-biometric-sheet").getByRole("button", { name: "Close", exact: true }).tap();
  await expect(toggle).not.toBeChecked();
  await lock(page);
  await enterPin(page, "lock-pin", FIXTURE_PIN_DIGITS);
  await expect(page.getByTestId("compact-topbar")).toBeVisible();
  expect(await lockState(page)).toBe("unlocked");
});

test("Android's passphrase field waits for a tap too: no phone raises a keyboard unasked", async ({ page }) => {
  await openPhone(page, "funded", "light", "&unlock=passphrase", "android");
  await lock(page);
  await expect(page.getByTestId("lock-field")).not.toBeFocused();
  await page.getByTestId("lock-field").tap();
  await expect(page.getByTestId("lock-field")).toBeFocused();
});

test("Quick Receive shows the receive QR and the wallet stays locked", async ({ page }) => {
  await openPhone(page, "funded", "light", "&unlock=device&prompt=cancel");
  await lock(page);
  const receive = page.getByTestId("lock-receive");
  const scan = page.getByTestId("lock-scan-pay");
  // In the thumb zone: the screen's lower third.
  const viewport = page.viewportSize()!;
  for (const tile of [receive, scan]) {
    const box = (await tile.boundingBox())!;
    expect(box.y).toBeGreaterThan(viewport.height * 0.66);
    expect(box.height).toBeGreaterThanOrEqual(44);
  }
  await receive.tap();
  await expect(page.getByTestId("quick-receive-qr")).toBeVisible();
  await expect(page.getByTestId("quick-receive-address")).toBeVisible();
  expect(await lockState(page)).toBe("locked");
});

test("a wallet this phone can no longer open offers its recovery phrase, and no Scan to pay", async ({ page }) => {
  await openPhone(page, "funded", "light", "&unlock=device&prompt=cancel");
  await page.evaluate(() => void (window.__dwFixture!.world.phone!.keyLost = true));
  await lock(page);
  await expect(page.getByTestId("lock-forgot")).toBeVisible();
  await expect(page.getByTestId("lock-receive")).toBeVisible();
  await expect(page.getByTestId("lock-scan-pay")).toHaveCount(0);
});

for (const { wallet, tablet } of [
  { wallet: "device", tablet: false },
  { wallet: "device", tablet: true },
  { wallet: "pin-nobio", tablet: false },
  { wallet: "pin-nobio", tablet: true },
])
  test(`a locked ${wallet} wallet without a phrase, whose key ${tablet ? "a tablet" : "the phone"} lost, says what brings it back`, async ({ page }) => {
    const lockIt = async (gone: boolean) => {
      if (tablet) {
        await page.setViewportSize({ width: 1024, height: 768 });
        await page.goto(fixtureUrl("funded", "light", `&device=ios&unlock=${wallet}&prompt=cancel`));
        await page.getByTestId("hero").waitFor();
      } else await openPhone(page, "funded", "light", `&unlock=${wallet}&prompt=cancel`);
      await page.evaluate((gone) => {
        const phone = window.__dwFixture!.world.phone!;
        phone.keyLost = gone;
        phone.pinDestroyed = gone;
        return (window as unknown as { __TAURI_INTERNALS__: { invoke: (c: string) => Promise<unknown> } }).__TAURI_INTERNALS__.invoke("lock");
      }, gone);
      await page.getByTestId("lock-screen").waitFor();
      await leaveAndReturn(page);
    };
    // Not while the wallet still opens: nobody should delete the app then.
    await lockIt(false);
    await expect(page.getByTestId(wallet === "device" ? "lock-device" : "lock-pin-key-1")).toBeVisible();
    await expect(page.getByTestId("lock-start-over")).toHaveCount(0);
    await lockIt(true);
    await expect(page.getByTestId("lock-forgot")).toBeVisible();
    const link = page.getByTestId("lock-start-over");
    await expect(link).toHaveText("No recovery phrase?");
    await expect(link).toBeInViewport({ ratio: 1 });
    await link.tap();
    const sheet = page.getByTestId("start-over");
    await expect(sheet).toContainText("The file or keys you added it with bring it back");
    // The way that deletes nothing first, and never without what deleting costs.
    const text = await sheet.innerText();
    const at = ["the recovery phrase of another wallet on this network", "but the file or keys outside DashPay, delete the app and install it again", "on Mainnet and Testnet"].map((part) => text.indexOf(part));
    expect(at[0]).toBeGreaterThan(-1);
    expect(at).toEqual([...at].sort((a, b) => a - b));
    await page.getByTestId("start-over-close").tap();
    await expect(sheet).toHaveCount(0);
    await expect(page.getByTestId("lock-forgot")).toBeVisible();
    expect(await lockState(page)).toBe("locked");
  });

test("Send on a device-protected wallet: no passphrase field; a cancelled prompt keeps the review, then it sends", async ({ page }) => {
  await openPhone(page, "funded", "light", "&unlock=device&prompt=cancel");
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await page.getByTestId("pay-address").fill("yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf");
  await sendFromDash(page);
  await page.getByTestId("pay-amount").fill("0.25");
  await page.getByTestId("pay-fee-line").waitFor();
  await page.getByTestId("pay-continue").tap();
  const send = page.getByTestId("pay-confirm-send");
  await expect(send).toHaveText("Send with Face ID", { timeout: 15_000 });
  await expect(page.getByTestId("pay-confirm-passphrase")).toHaveCount(0);
  await send.tap();
  await expect(page.getByTestId("pay-confirm-error")).toHaveText("Cancelled. Nothing changed.", { timeout: 15_000 });
  await expect(page.getByTestId("pay-confirm")).toBeVisible();
  await answerOk(page);
  await send.tap();
  await expect(page.getByTestId("pay-result-sent")).toBeVisible({ timeout: 15_000 });
});

test("Security on a phone: one line on what protects the wallet, no Forgot passphrase, no coming-soon row", async ({ page }) => {
  await openPhone(page, "funded", "light", "&unlock=device");
  await fromMore(page, "settings-security");
  const settings = page.getByTestId("page-settings");
  await expect(page.getByTestId("settings-encryption-state")).toHaveText("Protected by Face ID and your iPhone passcode");
  await expect(page.getByTestId("settings-forgot")).toHaveCount(0);
  await expect(page.getByTestId("settings-change-passphrase")).toHaveText("Add a passphrase");
  await expect(page.getByTestId("settings-payment-auth").locator("..")).toContainText("Confirm every payment with Face ID");
  await expect(settings).not.toContainText(/coming soon|key press|this computer|…/i);

  await openPhone(page, "funded", "light", "&unlock=passphrase", "android");
  await fromMore(page, "settings-security");
  await expect(page.getByTestId("settings-encryption-state")).toHaveText("Protected by your passphrase");
  await expect(page.getByTestId("settings-biometric-unlock")).toBeVisible();
  await expect(page.getByTestId("page-settings")).not.toContainText(/coming soon|key press|this computer/i);
});

test("a phone without a biometric hides biometric unlock rather than apologising", async ({ page }) => {
  await openPhone(page, "funded", "light", "&unlock=passphrase&phoneLock=passcode");
  await fromMore(page, "settings-security");
  await expect(page.getByTestId("settings-biometric-row")).toHaveCount(0);
  await expect(page.getByTestId("page-settings")).not.toContainText(/coming soon/i);
});

test("welcome on a phone: light status-bar icons on its blue; a first run's Advanced shows Mainnet chosen", async ({ page }) => {
  await openPhone(page, "no-wallet-mainnet", "light", "", "android");
  await expect(page.getByTestId("onboarding")).toHaveAttribute("data-hero", "true");
  await expect(page.locator("html")).toHaveAttribute("data-status-bar", "light");
  await page.getByTestId("onboarding-advanced").tap();
  await expect(page.getByTestId("onboarding-network-mainnet")).toHaveAttribute("aria-checked", "true");
  await expect(page.getByTestId("onboarding-network-testnet")).toHaveAttribute("aria-checked", "false");
  // The default is pressed already: tapping it opens nothing.
  await page.getByTestId("onboarding-network-mainnet").tap();
  await expect(page.getByTestId("network-switching")).toHaveCount(0);
  await page.getByTestId("onboarding-advanced-sheet").locator(".sheet-close").tap();
  await page.getByTestId("onboarding-create").tap();
  await page.getByTestId("onboarding-pin-keys").waitFor();
  await expect(page.locator("html")).toHaveAttribute("data-status-bar", "dark");
});

test("welcome on a phone: Testnet whose choice could not be saved stays Testnet on Create", async ({ page }) => {
  const errors = trackPageErrors(page);
  const activeNetwork = () =>
    page
      .evaluate(async () => {
        const ipc = (window as unknown as { __TAURI_INTERNALS__?: { invoke(c: string, a: unknown): Promise<{ dirName: string } | null> } }).__TAURI_INTERNALS__;
        return ipc ? ((await ipc.invoke("active_network", {}))?.dirName ?? null) : null;
      })
      .catch(() => null);
  await openPhone(page, "no-wallet-mainnet", "light", "", "android");
  await page.evaluate(() => void (window.__dwFixture!.world.networkSwitch = { saveFails: true }));
  await page.getByTestId("onboarding-advanced").tap();
  await page.getByTestId("onboarding-network-testnet").tap();
  await expect.poll(activeNetwork).toBe("testnet");
  await expect(page.locator(".toast")).toContainText("The network choice could not be saved.");
  await expect(page.getByTestId("onboarding-network-capsule")).toHaveText("TESTNET");
  await page.getByTestId("onboarding-advanced").tap();
  await expect(page.getByTestId("onboarding-network-testnet")).toHaveAttribute("aria-checked", "true");
  await page.getByTestId("onboarding-advanced-sheet").locator(".sheet-close").tap();
  await page.evaluate(() => void (window.__dwFixture!.world.networkSwitch = {}));
  await page.getByTestId("onboarding-create").tap();
  await expect(page.getByTestId("onboarding-choosePassphrase")).toBeVisible();
  await expect(page.getByTestId("onboarding-network-capsule")).toHaveText("TESTNET");
  expect(await activeNetwork()).toBe("testnet");
  expect(await page.evaluate(() => window.__dwFixture!.world.pending.networkChoice)).toEqual({ chosen: "testnet", saved: true });
  expect(errors).toEqual([]);
});

test("onboarding: a brand welcome with one primary action, the network under Advanced", async ({ page }) => {
  await openPhone(page, "no-wallet");
  await expect(page.getByTestId("onboarding")).toHaveAttribute("data-hero", "true");
  await expect(page.getByTestId("onboarding-create")).toHaveText("Create a new wallet");
  await expect(page.getByTestId("onboarding-restore")).toHaveText("I already have a wallet");
  await expect(page.getByTestId("onboarding-network")).toBeHidden();
  await expect(page.getByTestId("onboarding-restore-file")).toBeHidden();
  await page.getByTestId("onboarding-advanced").tap();
  await expect(page.getByTestId("onboarding-network")).toBeVisible();
  await expect(page.getByTestId("onboarding-restore-file")).toBeVisible();
});

test("a first run's Restore from a backup file opens Mainnet, then goes on to the file", async ({ page }) => {
  await openPhone(page, "no-wallet-mainnet");
  const chosen = () => page.evaluate(() => window.__dwFixture!.world.pending.networkChoice!.saved);
  expect(await chosen()).toBe(false);
  await page.getByTestId("onboarding-advanced").tap();
  await page.getByTestId("onboarding-restore-file").tap();
  await expect(page.getByTestId("restore-file-choose")).toBeVisible();
  expect(await chosen()).toBe(true);
});

test("a file is restored on Testnet when that choice could not be saved", async ({ page }) => {
  await openPhone(page, "no-wallet-mainnet", "light", "", "android");
  await page.evaluate(() => void (window.__dwFixture!.world.networkSwitch = { saveFails: true }));
  await page.getByTestId("onboarding-advanced").tap();
  await page.getByTestId("onboarding-network-testnet").tap();
  await expect(page.getByTestId("onboarding-network-capsule")).toHaveText("TESTNET");
  await page.evaluate(() => void (window.__dwFixture!.world.networkSwitch = {}));
  await page.getByTestId("onboarding-advanced").tap();
  await page.getByTestId("onboarding-restore-file").tap();
  await expect(page.getByTestId("restore-file-choose")).toBeVisible();
  await expect(page.getByTestId("onboarding-network-capsule")).toHaveText("TESTNET");
  expect(await page.evaluate(() => window.__dwFixture!.world.pending.networkChoice)).toEqual({ chosen: "testnet", saved: true });
});

test("a phone that picks a wallet.dat says how to copy it, and Continue waits for a file", async ({ page }) => {
  const COPY = "Close Dash Core before you copy its wallet.dat. A copy made while it runs can miss the last changes.";
  const pick = (path: string) => page.evaluate((name) => void (window.__dwFixture!.world.tools.files.open = { name, data: "" }), path);
  await openPhone(page, "no-wallet");
  await page.getByTestId("onboarding-advanced").tap();
  await page.getByTestId("onboarding-restore-file").tap();
  await pick(FIXTURE_FILES.walletDat);
  await page.getByTestId("restore-file-choose").tap();
  await expect(page.getByTestId("restore-file-copy")).toHaveText(COPY);

  await openPhone(page, "funded");
  await fromMore(page, "settings-backups");
  for (const [path, says] of [[FIXTURE_FILES.walletDatBdb, 1], [FIXTURE_FILES.dumpwallet, 0]] as const) {
    await page.getByTestId("settings-import-file").tap();
    const go = page.getByTestId("settings-import-inspect");
    await expect(go).toBeDisabled();
    await pick(path);
    await page.getByTestId("settings-import-browse").tap();
    await expect(go).toBeEnabled();
    await go.tap();
    await page.getByTestId("settings-import-run").waitFor();
    await expect(page.getByTestId("settings-import-copy")).toHaveCount(says);
    await page.getByTestId("settings-import-file-sheet").locator(".sheet-close").tap();
  }
});

test("I4: Welcome shows the network once it is not Mainnet, the switch is a labelled radio group, and the recovery field is named by its label", async ({ page }) => {
  await openPhone(page, "no-wallet-mainnet", "light", "", "android");
  await expect(page.getByTestId("onboarding-network-capsule")).toHaveCount(0);
  await openPhone(page, "no-wallet", "light", "", "android");
  await expect(page.getByTestId("onboarding-network-capsule")).toBeVisible();
  await expect(page.getByTestId("onboarding-network-capsule")).toHaveText("TESTNET");
  await page.getByTestId("onboarding-advanced").tap();
  const group = page.getByRole("radiogroup", { name: "Network" });
  await expect(group).toBeVisible();
  await expect(group.getByRole("radio", { name: "Mainnet" })).toHaveAttribute("aria-checked", "false");
  await expect(group.getByRole("radio", { name: "Testnet" })).toHaveAttribute("aria-checked", "true");
  await page.getByTestId("onboarding-advanced-sheet").locator(".sheet-close").tap();
  await page.getByTestId("onboarding-restore").tap();
  await expect(page.getByRole("textbox", { name: "Recovery phrase", exact: true })).toBeVisible();
});

test("a phone whose shell picks files restores from one with Choose File and no path field", async ({ page }) => {
  await openPhone(page, "no-wallet", "light");
  await page.getByTestId("onboarding-advanced").tap();
  await page.getByTestId("onboarding-restore-file").tap();
  await expect(page.getByTestId("restore-file-choose")).toBeVisible();
  await expect(page.getByTestId("restore-file-path")).toHaveCount(0);
  await page.evaluate(() => (window.__dwFixture!.world.tools.files.open = { name: "/gone.dwbackup", data: "" }));
  await page.getByTestId("restore-file-choose").tap();
  await expect(page.getByTestId("restore-file-error")).toHaveText("The file could not be read.");
  await expect(page.locator("body")).not.toContainText("full path");
});

test("a phone's Backups offers no file import until its shell picks files, and then no path field", async ({ page }) => {
  await openPhone(page, "funded", "light", "&filePicker=0");
  await fromMore(page, "settings-backups");
  await expect(page.getByTestId("settings-import-keys")).toBeVisible();
  await expect(page.getByTestId("settings-import-file")).toHaveCount(0);
  await openPhone(page, "funded", "light");
  await fromMore(page, "settings-backups");
  await page.getByTestId("settings-import-file").tap();
  await expect(page.getByTestId("settings-import-browse")).toBeVisible();
  await expect(page.getByTestId("settings-import-path")).toHaveCount(0);
  // Choosing a file through the picker authorizes inspecting and importing it on phone.
  await page.evaluate(() => (window.__dwFixture!.world.tools.files.open = { name: "dash-core-dumpwallet.txt", data: "" }));
  await page.getByTestId("settings-import-browse").tap();
  await expect(page.getByTestId("settings-import-browse")).toHaveText("dash-core-dumpwallet.txt");
  await page.getByTestId("settings-import-inspect").tap();
  await expect(page.getByTestId("settings-import-kind")).toContainText("dumpwallet");
  await page.getByTestId("settings-import-run").tap();
  await expect(page.getByTestId("settings-import-done-0")).toBeVisible();
});

/** A Dash Core dump in the phone's picker, with or without its recovery phrase. */
const pickDump = (page: Page, hasMnemonic: boolean) =>
  page.evaluate(
    ([path, hasMnemonic]) => {
      const { settings, tools } = window.__dwFixture!.world;
      settings.files[path] = { ...settings.files[path], info: { ...settings.files[path].info, hasMnemonic } as never, report: undefined };
      tools.files.open = { name: path, data: "" };
    },
    [FIXTURE_FILES.dumpwallet, hasMnemonic] as const,
  );
const KEEP_FILE = "Its backup is the file or keys you added it with. Keep them.";

/** Every `command` waits from now until the answer is called. */
const holdRead = async (page: Page, command: "device_unlock_status" | "list_wallets") => {
  const release = await page.evaluateHandle((c) => window.__dwFixture!.hold(c, undefined, true), command);
  return () => release.evaluate((answer) => answer());
};

test("a first run's PIN wallet from a file without a recovery phrase says to keep the file, then opens", async ({ page }) => {
  await openPhone(page, "no-wallet");
  await page.getByTestId("onboarding-advanced").tap();
  await page.getByTestId("onboarding-restore-file").tap();
  await pickDump(page, false);
  await page.getByTestId("restore-file-choose").tap();
  await page.getByTestId("restore-file-restore").tap();
  await enterPin(page, "onboarding-pin", FIXTURE_PIN_DIGITS);
  await enterPin(page, "onboarding-pin", FIXTURE_PIN_DIGITS);
  // The line does not wait for a phone that is slow to say how the wallet opens; the button waits for the wallets.
  const says = await holdRead(page, "device_unlock_status");
  const lists = await holdRead(page, "list_wallets");
  await page.getByTestId("onboarding-biometric-no").tap();
  await expect(page.getByTestId("onboarding-open")).toBeDisabled();
  await lists();
  await expect(page.getByTestId("onboarding-keep-file")).toHaveText(KEEP_FILE);
  await expect(page.getByTestId("onboarding-open")).toBeEnabled();
  await says();
  await page.getByTestId("onboarding-open").tap();
  await expect(page.getByTestId("onboarding-done")).toHaveCount(0);
  await expect(page.getByTestId("tab-money")).toBeVisible();
});

for (const { unlock, hasMnemonic, says } of [
  { unlock: "", hasMnemonic: false, says: 1 },
  { unlock: "", hasMnemonic: true, says: 0 },
  { unlock: "&unlock=passphrase", hasMnemonic: false, says: 1 },
  { unlock: "&unlock=passphrase", hasMnemonic: true, says: 0 },
])
  test(`Import a wallet file ${says ? "says" : "does not say"} to keep the file: ${unlock ? "a passphrase" : "a PIN"}, ${hasMnemonic ? "with" : "without"} a phrase in it`, async ({ page }) => {
    await openPhone(page, "funded", "light", unlock);
    await fromMore(page, "settings-backups");
    await page.getByTestId("settings-import-file").tap();
    await pickDump(page, hasMnemonic);
    await page.getByTestId("settings-import-browse").tap();
    await page.getByTestId("settings-import-inspect").tap();
    await page.getByTestId("settings-import-run").tap();
    await expect(page.getByTestId("settings-import-done-0")).toBeVisible();
    await page.waitForTimeout(500);
    await expect(page.getByTestId("settings-import-keep-file")).toHaveCount(says);
    if (says) await expect(page.getByTestId("settings-import-keep-file")).toHaveText(KEEP_FILE);
  });

const importDump = async (page: Page, hasMnemonic = false) => {
  await page.getByTestId("settings-import-file").tap();
  await pickDump(page, hasMnemonic);
  await page.getByTestId("settings-import-browse").tap();
  await page.getByTestId("settings-import-inspect").tap();
  await page.getByTestId("settings-import-run").waitFor();
};
const importKey = async (page: Page) => {
  await page.getByTestId("settings-import-keys").tap();
  await page.getByTestId("settings-keys-text").fill("0f".repeat(64));
};

for (const { what, start, run, sheet } of [
  { what: "a wallet file", start: importDump, run: "settings-import-run", sheet: "settings-import-file-sheet" },
  { what: "keys", start: importKey, run: "settings-keys-import", sheet: "settings-import-keys-sheet" },
])
  test(`Import ${what} cannot be left before it says to keep the file, however late the phone answers`, async ({ page }) => {
    await openPhone(page, "funded");
    await fromMore(page, "settings-backups");
    const says = await holdRead(page, "device_unlock_status");
    await start(page);
    const lists = await holdRead(page, "list_wallets");
    const before = await page.evaluate(() => window.__dwFixture!.world.wallets.length);
    await page.getByTestId(run).tap();
    await expect.poll(() => page.evaluate(() => window.__dwFixture!.world.wallets.length)).toBe(before + 1);
    await page.waitForTimeout(300);
    await page.keyboard.press("Escape");
    await expect(page.getByTestId(run)).toBeDisabled();
    await expect(page.getByTestId(sheet).locator(".sheet-close")).toBeDisabled();
    await expect(page.getByTestId("settings-import-close")).toHaveCount(0);
    await lists();
    await expect(page.getByTestId("settings-import-keep-file")).toHaveText(KEEP_FILE);
    await says();
    await page.getByTestId("settings-import-close").tap();
    await expect(page.getByTestId(sheet)).toHaveCount(0);
  });

const NO_LIST = {
  "can't be read": (page: Page) => page.evaluate(() => window.__dwFixture!.fail("list_wallets", "none")),
  "never come": (page: Page) => holdRead(page, "list_wallets"),
  "come without the new one": (page: Page) =>
    page.evaluate(() => {
      const known = window.__dwFixture!.world.wallets.map((w) => w.summary.walletId);
      const tauri = (window as unknown as { __TAURI_INTERNALS__: { invoke: (c: string, ...rest: unknown[]) => Promise<unknown> } }).__TAURI_INTERNALS__;
      const invoke = tauri.invoke;
      tauri.invoke = async (c, ...rest) => {
        const answer = await invoke(c, ...rest);
        return c === "list_wallets" ? (answer as { walletId: string }[]).filter((w) => known.includes(w.walletId)) : answer;
      };
    }),
};
for (const unlock of ["", "&unlock=passphrase"])
  for (const [how, list] of Object.entries(NO_LIST))
    test(`Import a wallet file says to keep the file where the wallets ${how}: ${unlock ? "a passphrase" : "a PIN"}`, async ({ page }) => {
      await openPhone(page, "funded", "light", unlock);
      await fromMore(page, "settings-backups");
      await importDump(page, true);
      await list(page);
      await page.getByTestId("settings-import-run").tap();
      await expect(page.getByTestId("settings-import-keep-file")).toHaveText(KEEP_FILE, { timeout: 15_000 });
      await page.getByTestId("settings-import-close").tap();
      await expect(page.getByTestId("settings-import-file-sheet")).toHaveCount(0);
    });

for (const how of ["can't be read", "never come"] as const)
  test(`a first run's wallet from a file says to keep the file where the wallets ${how}`, async ({ page }) => {
    await openPhone(page, "no-wallet");
    await page.getByTestId("onboarding-advanced").tap();
    await page.getByTestId("onboarding-restore-file").tap();
    await pickDump(page, true);
    await page.getByTestId("restore-file-choose").tap();
    await page.getByTestId("restore-file-restore").tap();
    await enterPin(page, "onboarding-pin", FIXTURE_PIN_DIGITS);
    await enterPin(page, "onboarding-pin", FIXTURE_PIN_DIGITS);
    await NO_LIST[how](page);
    await page.getByTestId("onboarding-biometric-no").tap();
    await expect(page.getByTestId("onboarding-keep-file")).toHaveText(KEEP_FILE, { timeout: 15_000 });
  });

test("a wallet.dat that Dash Core had not finished writing says to close Dash Core", async ({ page }) => {
  const NOT_FLUSHED = "Dash Core had not finished writing this wallet.dat. Close Dash Core, or open it and close it again. Then choose the file again or make a new copy.";
  const pick = () =>
    page.evaluate((path) => {
      const { settings, tools } = window.__dwFixture!.world;
      settings.files[path] = { ...settings.files[path], refusal: "compat.not_flushed" };
      tools.files.open = { name: path, data: "" };
    }, FIXTURE_FILES.walletDatBdb);
  await openPhone(page, "no-wallet");
  await page.getByTestId("onboarding-advanced").tap();
  await page.getByTestId("onboarding-restore-file").tap();
  await pick();
  await page.getByTestId("restore-file-choose").tap();
  await expect(page.getByTestId("restore-file-error")).toHaveText(NOT_FLUSHED);

  await openPhone(page, "funded");
  await fromMore(page, "settings-backups");
  await page.getByTestId("settings-import-file").tap();
  await pick();
  await page.getByTestId("settings-import-browse").tap();
  await page.getByTestId("settings-import-inspect").tap();
  await expect(page.getByTestId("settings-import-error")).toHaveText(NOT_FLUSHED);
});

test("phone Forgot PIN -> restore a backup file refuses unchosen paths and succeeds via the picker", async ({ page }) => {
  await openPhone(page, "funded", "light", "&unlock=pin-nobio");
  await lock(page);
  await page.getByTestId("lock-forgot").tap();
  await page.getByTestId("forgot-passphrase").waitFor();
  await page.locator('[data-testid="forgot-wallet"], [data-testid="forgot-accept"], [data-testid="forgot-phrase-input"]').first().waitFor();
  if (await page.getByTestId("forgot-wallet").count()) await page.getByTestId("forgot-wallet").first().tap();
  if (await page.getByTestId("forgot-accept").count()) await page.getByTestId("forgot-accept").tap();
  await page.getByTestId("forgot-phrase-input").fill(MAIN_PHRASE);
  await page.getByTestId("forgot-continue").tap();
  await enterPin(page, "forgot-pin", "246810");
  await enterPin(page, "forgot-pin", "246810");
  await page.getByTestId("forgot-done").waitFor({ timeout: 15_000 });
  await page.getByTestId("forgot-close").tap();
  await expect(page.getByTestId("forgot-passphrase")).toHaveCount(0);

  // Seed a backup of a second wallet; calling inspect/restore before picking must be refused.
  const refusedCode = await page.evaluate(
    async ([path, pass, wid, phrase]) => {
      const s = window.__dwFixture!.world.settings;
      s.files[path] = {
        info: { kind: "dwBackup", network: { kind: "testnet", dirName: "testnet", unitName: "tDASH" }, walletCount: 1, createdAt: 1_760_000_000, formatVersion: 1 },
        passphrase: pass,
        wallets: [{ walletId: wid, name: "Savings", phrase }],
        automatic: false,
      };
      const ipc = (window as unknown as { __TAURI_INTERNALS__: { invoke: (c: string, a?: unknown) => Promise<unknown> } }).__TAURI_INTERNALS__;
      try {
        await ipc.invoke("inspect_wallet_file", { path });
        return "unexpected-ok";
      } catch (e) {
        return (e as { code?: string })?.code ?? "unknown";
      }
    },
    [FIXTURE_RESTORE_BACKUP, FIXTURE_RESTORE_BACKUP_PASSPHRASE, SECOND_WALLET_ID, SECOND_PHRASE],
  );
  expect(refusedCode).toBe("invalid_argument");

  await fromMore(page, "settings-backups");
  await page.getByTestId("settings-import-file").tap();
  await page.evaluate((p) => (window.__dwFixture!.world.tools.files.open = { name: p, data: "" }), FIXTURE_RESTORE_BACKUP);
  await page.getByTestId("settings-import-browse").tap();
  await expect(page.getByTestId("settings-import-browse")).toHaveText("Main and Savings.dwbackup");
  await page.getByTestId("settings-import-inspect").tap();
  await expect(page.getByTestId("settings-import-kind")).toContainText("backup of 1 wallet");
  await page.getByTestId("settings-import-passphrase").fill(FIXTURE_RESTORE_BACKUP_PASSPHRASE);
  await page.getByTestId("settings-import-run").tap();
  await expect(page.getByTestId("settings-import-done-0")).toContainText("restored");
  const ids = await page.evaluate(() => window.__dwFixture!.world.wallets.map((w) => w.summary.walletId));
  expect(ids).toContain(SECOND_WALLET_ID);
});

// A build without app PINs (the app until its PIN commands land: `pin=unsupported`) keeps the
// round-1 flows: the phone's lock in one tap, and a passphrase with the reason on a phone without one.
test("a build without app PINs: create protects with Face ID in one tap; launch to Home in 8 taps", async ({ page }) => {
  await openPhone(page, "no-wallet", "light", "&pin=unsupported");
  let taps = 0;
  const tap = async (id: string) => {
    taps++;
    await page.getByTestId(id).tap();
  };
  await tap("onboarding-create");
  await expect(page.getByTestId("onboarding-device-lock")).toHaveText("Protect with Face ID");
  await expect(page.getByTestId("onboarding-pin-keys")).toHaveCount(0);
  await tap("onboarding-device-lock");
  await backUpNow(page);
  const words = await page.getByTestId("onboarding-phrase-words").locator(".phrase-word").allTextContents();
  taps++;
  await page.getByTestId("onboarding-written-down").check();
  await tap("onboarding-phrase-continue");
  await page.getByTestId("onboarding-verifyPhrase").waitFor();
  for (const slot of await page.getByTestId("verify-slot").all()) {
    const n = Number((await slot.locator(".verify-slot-label").textContent())!.replace(/\D/g, ""));
    const word = words[n - 1].trim();
    taps++;
    await page.getByTestId("verify-chip").filter({ hasText: new RegExp(`^${word}$`) }).first().tap();
  }
  await expect(page.getByTestId("onboarding")).toHaveCount(0, { timeout: 15_000 });
  expect(taps).toBe(8);
  expect(await page.evaluate(() => window.__dwFixture!.world.phone!.protected)).toBe(true);
  expect(await page.evaluate(() => window.__dwFixture!.world.phone!.pin)).toBe(false);
});

test("a build without app PINs on a phone without a screen lock: a passphrase only, and it says why", async ({ page }) => {
  await openPhone(page, "no-wallet", "light", "&pin=unsupported&phoneLock=none");
  await page.getByTestId("onboarding-create").tap();
  await expect(page.getByTestId("onboarding-device-no-lock")).toBeVisible();
  await expect(page.getByTestId("onboarding-device-lock")).toHaveCount(0);
  await expect(page.getByTestId("onboarding-use-pin")).toHaveCount(0);
  await expect(page.getByTestId("onboarding-passphrase-new")).toBeVisible();
});

test("a build without app PINs: Security offers no PIN", async ({ page }) => {
  await openPhone(page, "funded", "light", "&pin=unsupported&unlock=device");
  await fromMore(page, "settings-security");
  await expect(page.getByTestId("settings-change-pin")).toHaveCount(0);
  await expect(page.getByTestId("settings-protection-advanced")).toHaveCount(0);
});

test("create on a phone without a screen lock: the app PIN still protects it", async ({ page }) => {
  await openPhone(page, "no-wallet", "light", "&phoneLock=none");
  await page.getByTestId("onboarding-create").tap();
  await expect(page.getByRole("heading", { name: "Set a PIN" })).toBeVisible();
  await expect(page.getByTestId("onboarding-device-no-lock")).toHaveCount(0);
});

test("restore on a phone: a word not in the list is underlined and named under the field, the words are counted, Continue waits for a valid phrase", async ({ page }) => {
  await openPhone(page, "no-wallet");
  await page.getByTestId("onboarding-restore").tap();
  const advanced = await page.getByTestId("restore-advanced").boundingBox();
  await page.getByTestId("restore-input").fill("abandon zzzz ability ");
  await expect(page.getByTestId("restore-count")).toHaveText("3 of 12");
  await expect(page.getByTestId("restore-marks").locator("mark")).toHaveText(["zzzz"]);
  // The marks lie under the field's own letters: the same type and box.
  const style = (id: string) => page.getByTestId(id).evaluate((el) => { const s = getComputedStyle(el); return [s.font, s.lineHeight, s.padding, s.borderWidth]; });
  expect(await style("restore-marks")).toEqual(await style("restore-input"));
  // One line under the field names it, where the eye is.
  await expect(page.getByTestId("restore-problem")).toHaveText("“zzzz” isn't in the word list.");
  await expect(page.getByTestId("restore-problem")).toBeVisible();
  await expect(page.getByTestId("restore-problem")).not.toHaveClass(/sr-only/);
  // Right under the field, and nothing under it moves.
  const field = (await page.getByTestId("restore-input").boundingBox())!;
  const line = (await page.getByTestId("restore-problem").boundingBox())!;
  expect(line.y - (field.y + field.height)).toBeLessThan(24);
  expect(await page.getByTestId("restore-advanced").boundingBox()).toEqual(advanced);
  await page.getByTestId("restore-input").fill("abandon zzzz ability yyyy ");
  await expect(page.getByTestId("restore-problem")).toHaveText("2 words aren't in the word list.");
  await expect(page.getByTestId("restore-marks").locator("mark")).toHaveText(["zzzz", "yyyy"]);
  // The phone's own spelling help stays off: no red underline of its own, no capital, no correction.
  const input = page.getByTestId("restore-input");
  for (const [name, value] of [["spellcheck", "false"], ["autocorrect", "off"], ["autocapitalize", "off"], ["autocomplete", "off"]]) await expect(input).toHaveAttribute(name, value);
  await expect(page.getByTestId("restore-finish")).toBeDisabled();
  await page.getByTestId("restore-input").fill(MAIN_PHRASE);
  await expect(page.getByTestId("restore-count")).toHaveText("12 of 12");
  await expect(page.getByTestId("restore-marks")).toHaveCount(0);
  await expect(page.getByTestId("restore-finish")).toBeEnabled();
});

test("restore on a phone: the creation date is the app's own date control, not the browser's", async ({ page }) => {
  await openPhone(page, "no-wallet", "light", "", "android");
  await page.getByTestId("onboarding-restore").tap();
  await expect(page.locator('input[type="date"]')).toHaveCount(0);
  await pickDate(page, "restore-first-used", "2024-03-15");
  await expect(page.getByTestId("restore-first-used")).toHaveAttribute("data-value", "2024-03-15");
  await expect(page.getByRole("alert")).toHaveCount(0);
});

test("restore on a phone asks when the wallet was first used beside the phrase: skipped by default, a date can be taken back, nothing moves", async ({ page }) => {
  await openPhone(page, "no-wallet");
  await page.getByTestId("onboarding-restore").tap();
  const field = page.getByTestId("restore-first-used");
  const clear = page.getByTestId("restore-first-used-clear");
  await expect(page.getByTestId("onboarding")).toContainText("When did you first use this wallet?");
  await expect(field).toHaveText("I don't know");
  await expect(page.locator(".first-used")).toContainText("Dash received before it won't show in your balance.");
  await expect(clear).toBeHidden();
  await page.getByTestId("restore-input").fill(MAIN_PHRASE);
  await expect(page.getByTestId("restore-finish")).toBeEnabled();
  const places = () => Promise.all([field, page.getByTestId("restore-advanced"), page.getByTestId("restore-finish")].map((l) => l.boundingBox()));
  const before = await places();
  await pickDate(page, "restore-first-used", "2024-03-15");
  await expect(field).toHaveText("Mar 15, 2024");
  expect(await places()).toEqual(before);
  // Advanced names the same start, and a height there takes its place.
  const advanced = page.getByTestId("restore-advanced");
  await expect(advanced).toHaveText("Advanced options: extra recovery word");
  await advanced.tap();
  const sheet = page.getByTestId("restore-advanced-sheet");
  await expect(sheet.locator(".check-row").filter({ has: page.getByTestId("restore-scan-genesis") })).toHaveText("From Mar 15, 2024");
  await expect(page.getByTestId("restore-scan-genesis")).toBeChecked();
  await expect(page.getByTestId("restore-scan-date")).toHaveCount(0);
  await expect(page.getByTestId("restore-scan-start")).toContainText("The scan starts at block");
  await sheet.locator(".sheet-close").tap();
  await clear.tap();
  await expect(field).toHaveText("I don't know");
  expect(await places()).toEqual(before);
});

test("restore on a phone: one screen with the options under Advanced, then the PIN", async ({ page }) => {
  await openPhone(page, "no-wallet");
  await page.getByTestId("onboarding-restore").tap();
  await page.getByTestId("onboarding-restorePhrase").waitFor();
  // Advanced opens in a sheet: the field and Continue stay where they are.
  const field = await page.getByTestId("restore-input").boundingBox();
  await page.getByTestId("restore-advanced").tap();
  await expect(page.getByTestId("restore-advanced-sheet")).toContainText("Extra recovery word");
  expect(await page.getByTestId("restore-input").boundingBox()).toEqual(field);
  await page.getByTestId("restore-advanced-sheet").locator(".sheet-close").tap();
  await page.getByTestId("restore-input").fill(MAIN_PHRASE);
  await page.getByTestId("restore-finish").tap();
  // The phrase, the PIN, and Use Face ID? as create asks it.
  await expect(page.getByTestId("onboarding-progress")).toHaveAttribute("aria-valuemax", "3");
  await protectWallet(page);
  await expect(page.getByTestId("onboarding")).toHaveCount(0, { timeout: 15_000 });
  expect(await page.evaluate(() => window.__dwFixture!.world.phone!.pin)).toBe(true);
});

test("restore on a phone: Back from Protect returns to the phrase, not to a separate options screen", async ({ page }) => {
  await openPhone(page, "no-wallet");
  await page.getByTestId("onboarding-restore").tap();
  await page.getByTestId("restore-input").fill(MAIN_PHRASE);
  await page.getByTestId("restore-finish").tap();
  await page.getByTestId("onboarding-choosePassphrase").waitFor();
  await page.getByTestId("onboarding-back").tap();
  await expect(page.getByTestId("onboarding-restorePhrase")).toBeVisible();
});

test("a phone never asks about prices in onboarding: they are on, and the switch stays in Settings", async ({ page }) => {
  await openPhone(page, "fiat-first-run");
  await page.getByTestId("onboarding-create").tap();
  await protectWalletAndVerify(page);
  await expect(page.getByTestId("onboarding")).toHaveCount(0, { timeout: 15_000 });
  await expect(page.getByTestId("onboarding-rates")).toHaveCount(0);
  await expect(page.getByTestId("rates-consent-card")).toHaveCount(0);
  await expect.poll(() => page.evaluate(() => window.__dwFixture!.world.rates.settings)).toMatchObject({ enabled: true, disclosed: true });
});

/** Protect with the app PIN, then write down and verify the phrase. */
async function protectWalletAndVerify(page: Page) {
  await protectWallet(page);
  await backUpNow(page);
  const words = await page.getByTestId("onboarding-phrase-words").locator(".phrase-word").allTextContents();
  await page.getByTestId("onboarding-written-down").check();
  await page.getByTestId("onboarding-phrase-continue").tap();
  for (const slot of await page.getByTestId("verify-slot").all()) {
    const n = Number((await slot.locator(".verify-slot-label").textContent())!.replace(/\D/g, ""));
    await page.getByTestId("verify-chip").filter({ hasText: new RegExp(`^${words[n - 1].trim()}$`) }).first().tap();
  }
}

test("a typed passphrase the engine refuses as device-protected turns the lock screen to the phone's prompt, counting nothing", async ({ page }) => {
  await openPhone(page, "funded", "light", "&unlock=passphrase&prompt=cancel");
  await lock(page);
  const field = page.getByTestId("lock-field");
  await expect(field).toBeVisible();
  // The wallet became device-protected after the screen read its status.
  await page.evaluate(() => void (window.__dwFixture!.world.phone!.protected = true));
  await field.tap();
  await field.fill("anything");
  await page.getByTestId("lock-submit").tap();
  await expect(page.getByTestId("lock-device")).toBeVisible({ timeout: 15_000 });
  await expect(field).toHaveCount(0);
  expect(await page.evaluate(() => window.__dwFixture!.world.lock.failedAttempts)).toBe(0);
});
