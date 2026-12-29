import { expect, test, type Page } from "@playwright/test";
import { FIXTURE_PASSPHRASE } from "../src/fixture/scenarios";
import { fixtureUrl, trackPageErrors } from "./helpers";
import { calls, keepToasts, paymentArrives, SHOWN, toastsWith } from "./paymentAtLock";

// What came of a wallet's first passphrase is said, however long it took and whatever took the page away meanwhile.

const PASS = `${FIXTURE_PASSPHRASE}-new`;
const UNCLEAR = "Keep the new passphrase. Close and reopen the app. If it asks for a passphrase, use the new one.";
const sheet = (page: Page) => page.getByTestId("settings-encrypt-sheet");

const security = async (page: Page) => {
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "settings" }));
  await page.getByTestId("settings-tabs-security").click();
};

/** Sets the first passphrase; the engine has it and has not answered yet. `end`: how it will. */
async function setPassphrase(page: Page, end: "works" | "fails" | "unclear") {
  await keepToasts(page);
  await page.clock.install();
  await page.goto(fixtureUrl("unencrypted", "light"));
  await page.getByTestId("hero").waitFor();
  await security(page);
  await page.getByTestId("settings-encrypt").click();
  await page.getByTestId("settings-encrypt-new").fill(PASS);
  await page.getByTestId("settings-encrypt-repeat").fill(PASS);
  const held = await page.evaluateHandle((end) => {
    const f = window.__dwFixture!;
    if (end === "unclear") f.world.changeUnclear = true;
    if (end === "fails") f.fail("encrypt_vault", "io");
    const tauri = (window as unknown as { __TAURI_INTERNALS__: { invoke: (cmd: string, ...rest: unknown[]) => Promise<unknown> } }).__TAURI_INTERNALS__;
    const invoke = tauri.invoke;
    const call = { asked: false, release: () => undefined as void };
    const released = new Promise<void>((r) => (call.release = r));
    tauri.invoke = async (cmd, ...rest) => {
      if (cmd === "encrypt_vault") {
        call.asked = true;
        await released;
      }
      // It has used its grant: nothing is left to take back.
      if (cmd === "revoke_grant") return null;
      return invoke(cmd, ...rest);
    };
    return call;
  }, end);
  await page.getByTestId("settings-encrypt-submit").click();
  await expect.poll(() => held.evaluate((c) => c.asked)).toBe(true);
  return () => held.evaluate((c) => c.release());
}

/** The page goes behind the lock screen until the wallet's state is known, and comes back. */
async function pageGoesAndComes(page: Page, meanwhile: () => Promise<unknown> = async () => undefined) {
  const release = await page.evaluateHandle(() => {
    const f = window.__dwFixture!;
    const release = f.hold("lock_status", undefined, true);
    f.emit({ kind: "eventsOverflowed" });
    return release;
  });
  await expect(page.locator(".app-chrome")).toHaveCount(0);
  await meanwhile();
  await release.evaluate((r) => r());
  await expect(page.locator(".app-chrome")).toBeVisible();
}

/** Opens the wallet with its new passphrase: nothing is left to say of it. */
async function opensWithIt(page: Page) {
  await page.getByTestId("lock-field").fill(PASS);
  await page.getByTestId("lock-field").press("Enter");
  await expect(page.locator(".app-chrome")).toBeVisible();
  await security(page);
  await expect(page.getByTestId("settings-change-passphrase")).toBeVisible();
  await expect(sheet(page)).toHaveCount(0);
  await expect(page.getByTestId("settings-security-notice")).toHaveCount(0);
}

test("one that works after 15 seconds locks the wallet, which the new passphrase opens", async ({ page }) => {
  const errors = trackPageErrors(page);
  const release = await setPassphrase(page, "works");
  await page.clock.runFor(15_000);
  await expect(sheet(page).getByRole("status")).toBeVisible();
  await release();
  await opensWithIt(page);
  expect(errors).toEqual([]);
});

test("one that works and answers only after the unlock leaves no sheet behind", async ({ page }) => {
  const send = await setPassphrase(page, "works");
  const answer = await page.evaluateHandle(() => window.__dwFixture!.hold("encrypt_vault"));
  await send();
  await opensWithIt(page);
  await answer.evaluate((r) => r());
  await page.clock.runFor(61_000);
  await expect(sheet(page)).toHaveCount(0);
  await expect(page.getByTestId("settings-security-notice")).toHaveCount(0);
});

test("one that works after more than a minute leaves nothing to say after the unlock", async ({ page }) => {
  const release = await setPassphrase(page, "works");
  await page.clock.runFor(61_000);
  await expect(sheet(page).getByRole("alert")).toContainText(UNCLEAR);
  await release();
  await opensWithIt(page);
});

test("one that failed says so again after another page was shown", async ({ page }) => {
  const release = await setPassphrase(page, "fails");
  await release();
  const alert = sheet(page).getByRole("alert");
  await expect(alert).toBeVisible();
  const text = await alert.innerText();
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "activity" }));
  await expect(page.getByTestId("page-activity")).toBeVisible();
  await expect(sheet(page)).toHaveCount(0);
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "settings" }));
  await expect(alert).toHaveText(text);
});

for (const [end, says] of [["fails", null], ["unclear", UNCLEAR]] as const) {
  const name = end === "fails" ? "fails and leaves the wallet as it was" : "may be in force all the same";
  const said = async (page: Page) => {
    await expect(sheet(page).getByRole("alert")).toBeVisible();
    return sheet(page).getByRole("alert").innerText();
  };

  test(`one that after 15 seconds ${name} says so, also once the page went and came back`, async ({ page }) => {
    const release = await setPassphrase(page, end);
    await page.clock.runFor(15_000);
    await expect(sheet(page).getByRole("status")).toBeVisible();
    await release();
    const text = await said(page);
    if (says) expect(text).toContain(says);
    else expect(text).not.toContain(UNCLEAR);
    await pageGoesAndComes(page);
    expect(await said(page)).toBe(text);
  });

  test(`one that ${name} while the page is gone says so once it is back`, async ({ page }) => {
    const release = await setPassphrase(page, end);
    await pageGoesAndComes(page, release);
    if (says) await expect(sheet(page).getByRole("alert")).toContainText(says);
    else expect(await said(page)).not.toContain(UNCLEAR);
  });
}

test("one that may be in force says so again when its sheet is opened again", async ({ page }) => {
  const release = await setPassphrase(page, "unclear");
  await release();
  await page.getByTestId("settings-encrypt-unclear-close").click();
  await expect(sheet(page)).toHaveCount(0);
  await pageGoesAndComes(page);
  await expect(page.getByTestId("settings-encrypt")).toBeVisible();
  await expect(sheet(page)).toHaveCount(0);
  await page.getByTestId("settings-encrypt").click();
  await expect(sheet(page).getByRole("alert")).toContainText(UNCLEAR);
  await expect(page.getByTestId("settings-encrypt-new")).toHaveCount(0);
});

test("one that never answers says after a minute that it may be in force, and the app goes on", async ({ page }) => {
  await setPassphrase(page, "works");
  await paymentArrives(page);
  await page.clock.runFor(50_000);
  await expect(sheet(page).getByRole("status")).toBeVisible();
  expect(await toastsWith(page, SHOWN)).toEqual([]);
  await page.clock.runFor(11_000);
  await expect(sheet(page).getByRole("alert")).toContainText(UNCLEAR);
  await page.getByTestId("settings-encrypt-unclear-close").click();
  await expect(sheet(page)).toHaveCount(0);
  await expect.poll(() => toastsWith(page, SHOWN)).toEqual([SHOWN]);
  await page.getByTestId("toolbar-bell").click();
  await expect(page.getByTestId("bell-payment")).toHaveCount(1);
  expect(await calls(page)).not.toContain("encrypt_vault");
});
