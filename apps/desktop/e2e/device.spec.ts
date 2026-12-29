import { expect, test, type Page } from "@playwright/test";
import { FIXTURE_PASSPHRASE } from "../src/fixture/scenarios";
import { armed, fixtureUrl, fontsReady, lockEnrolled, openPaySection, openToolsTab, FUNCTIONAL_THEMES, type Theme, sendFromDash } from "./helpers";
import { PAYEE } from "./wallet";

async function capture(page: Page, theme: Theme, id: string, state = id) {
  const dir = process.env.DW_ROUTE_SHOTS;
  if (!dir) return;
  await fontsReady(page);
  await page.getByTestId(id).screenshot({ path: `${dir}/after-${state}-${theme}.png`, animations: "disabled", caret: "hide" });
}

async function security(page: Page) {
  await page.getByTestId("sidebar-settings").click();
  await page.getByTestId("settings-tabs-security").click();
}

async function confirm(page: Page, id: string) {
  await page.getByTestId(`${id}-field`).fill(FIXTURE_PASSPHRASE);
  await page.getByTestId(`${id}-submit`).click();
}

test("one stable unlock action, with device prompts only on explicit activation", async ({ page }) => {
  await page.setViewportSize({ width: 920, height: 600 });
  await page.goto(fixtureUrl("funded", "dark"));
  await lockEnrolled(page);
  const field = page.getByTestId("lock-field");
  const device = page.getByTestId("lock-device");
  const submit = page.getByTestId("lock-submit");
  const mixing = page.getByTestId("lock-mixing-only");
  await expect(device).toBeEnabled();
  await expect(submit).toHaveCount(0);
  await expect(field).toBeFocused();
  await fontsReady(page);
  const position = await device.boundingBox();
  await field.press("Enter");
  await field.fill("wrong");
  await expect(device).toHaveCount(0);
  await expect(submit).toBeEnabled();
  expect(await submit.boundingBox()).toEqual(position);
  await submit.click();
  await expect(page.getByTestId("lock-error")).toContainText("7 attempts remaining");
  await expect(field).toBeFocused();
  await expect(field).toHaveValue("");
  await mixing.check();
  await expect(submit).toBeDisabled();
  await expect(device).toHaveCount(0);
  expect(await submit.boundingBox()).toEqual(position);
  await mixing.uncheck();
  expect(await device.boundingBox()).toEqual(position);
  await field.press("Tab");
  await expect(device).toBeFocused();
  // The window's Touch ID / Windows Hello unlock is `quick_unlock` on this branch (`unlock_with_device` is a
  // phone's device-protected wallet).
  expect(await page.evaluate(() => window.__dwFixture!.calls)).not.toContain("quick_unlock");
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("lock-screen")).toHaveCount(0);
  expect(await page.evaluate(() => window.__dwFixture!.calls.filter((call) => call === "quick_unlock"))).toHaveLength(1);
});

async function review(page: Page) {
  await page.getByTestId("sidebar-pay").click();
  await page.getByTestId("pay-address").fill(PAYEE);
  await sendFromDash(page);
  await page.getByTestId("pay-amount").fill("0.5");
  await openPaySection(page, "pay-add-note");
  await page.getByTestId("pay-label").fill("Alice");
  await page.getByTestId("pay-fee-line").waitFor();
  await page.getByTestId("pay-continue").click();
  await page.getByTestId("pay-confirm-passphrase").waitFor();
}

for (const theme of FUNCTIONAL_THEMES) {
  for (const provider of ["Touch ID", "Windows Hello"] as const) {
    test(`${provider} enrollment, unlock and capped send, ${theme}`, async ({ page }) => {
      const name = provider === "Touch ID" ? "mac" : "windows";
      await page.goto(fixtureUrl("funded", theme));
      await page.getByTestId("hero").waitFor();
      await page.evaluate((value) => { window.__dwFixture!.world.deviceProvider = value; }, provider);
      await security(page);
      const toggle = page.getByTestId("settings-device-toggle");
      await expect(toggle).toBeEnabled();
      await capture(page, theme, "settings-unlocking", `${name}-off`);
      await toggle.click();
      await expect(page.getByTestId("settings-device-sheet")).toContainText(provider);
      await capture(page, theme, "settings-device-sheet", `${name}-setup`);
      await page.keyboard.press("Escape");
      await expect(toggle).not.toBeChecked();
      await toggle.click();
      await confirm(page, "settings-device");
      await expect(toggle).toBeChecked();
      await capture(page, theme, "settings-unlocking", `${name}-on`);
      const limit = page.getByTestId("settings-spend-limit");
      await limit.selectOption("100000000");
      if (name === "mac") await capture(page, theme, "settings-spend-limit-sheet");
      await confirm(page, "settings-spend-limit-passphrase");
      await expect(limit).toHaveValue("100000000");
      if (name === "mac") await capture(page, theme, "settings-payments");
      await page.getByTestId("toolbar-lock").click();
      await expect(page.getByTestId("lock-device")).toContainText(provider);
      await capture(page, theme, "lock-column", `${name}-lock`);
      await page.getByTestId("lock-device").click();
      await expect(page.getByTestId("lock-screen")).toHaveCount(0);
      await review(page);
      const send = page.getByTestId("pay-confirm-device");
      await expect(send).toBeEnabled();
      await capture(page, theme, "pay-confirm", `${name}-send`);
      if (name === "mac") {
        await page.evaluate(() => { window.__dwFixture!.world.deviceProvider = undefined; });
        await send.click();
        await expect(page.getByTestId("pay-confirm-error")).toContainText("passphrase");
        await capture(page, theme, "pay-confirm", "send-denied");
        await page.evaluate(() => { window.__dwFixture!.world.deviceProvider = "Touch ID"; });
      }
      await send.click();
      await expect(page.getByTestId("pay-result-sent")).toBeVisible();
    });
  }

  test(`failed setup can be retried and changing the passphrase retires enrollment, ${theme}`, async ({ page }) => {
    await page.goto(fixtureUrl("funded", theme));
    await page.getByTestId("hero").waitFor();
    await page.evaluate(() => {
      window.__dwFixture!.world.deviceProvider = "Windows Hello";
      window.__dwFixture!.fail("enroll_quick_unlock", "call");
    });
    await security(page);
    const toggle = page.getByTestId("settings-device-toggle");
    await toggle.click();
    await confirm(page, "settings-device");
    await expect(page.getByTestId("settings-device-error")).toContainText("try again");
    await expect(toggle).not.toBeChecked();
    await capture(page, theme, "settings-device-sheet", "setup-failed");
    await page.evaluate(() => window.__dwFixture!.fail("enroll_quick_unlock", null));
    for (const [code, message] of [["vault.attestation_unsupported", "requires TPM attestation"], ["vault.attestation_failed", "Try again later"]] as const) {
      await page.evaluate((error) => { window.__dwFixture!.world.deviceAttestationError = error; }, code);
      await confirm(page, "settings-device");
      await expect(page.getByTestId("settings-device-error")).toContainText(message);
      await expect(toggle).not.toBeChecked();
      await capture(page, theme, "settings-device-sheet", code.slice(6));
    }
    await page.evaluate(() => { window.__dwFixture!.world.deviceAttestationError = undefined; });
    await confirm(page, "settings-device");
    await expect(toggle).toBeChecked();
    await page.getByTestId("settings-change-passphrase").click();
    await page.getByTestId("settings-change-current").fill(FIXTURE_PASSPHRASE);
    await page.getByTestId("settings-change-new").fill("next");
    await page.getByTestId("settings-change-repeat").fill("next");
    await page.getByTestId("settings-change-submit").click();
    await expect(page.getByTestId("settings-security-notice")).toContainText("Quick unlock is off");
    await expect(toggle).not.toBeChecked();
    await capture(page, theme, "settings-encryption", "changed");
    await page.getByTestId("settings-payment-auth").click();
    await capture(page, theme, "settings-payment-auth-sheet", "turn-off");
    await page.getByTestId("settings-payment-auth-passphrase-field").fill("next");
    await page.getByTestId("settings-payment-auth-passphrase-submit").click();
    await expect(page.getByTestId("settings-payment-auth")).not.toBeChecked();
    await capture(page, theme, "settings-payments", "window");
    await page.getByTestId("settings-payment-auth").click();
    await capture(page, theme, "settings-payment-auth-sheet", "turn-on");
  });

  test(`legacy enrollment can be removed but cannot unlock, ${theme}`, async ({ page }) => {
    await page.goto(fixtureUrl("funded", theme));
    await lockEnrolled(page, true);
    await expect(page.getByTestId("lock-device")).toHaveCount(0);
    await page.getByTestId("lock-field").fill(FIXTURE_PASSPHRASE);
    await page.getByTestId("lock-field").press("Enter");
    await security(page);
    await expect(page.getByTestId("settings-quick-unlock")).toContainText("older setup");
    await capture(page, theme, "settings-unlocking", "legacy");
    await page.getByTestId("settings-device-toggle").click();
    await expect(page.getByTestId("settings-device-toggle")).not.toBeChecked();
    await expect(page.getByTestId("settings-quick-unlock")).toContainText("Touch ID");
  });

  test(`identity discovery offers a passphrase after device unlock, ${theme}`, async ({ page }) => {
    await page.goto(fixtureUrl("dashpay-identity-unsettled", theme));
    await lockEnrolled(page);
    await page.getByTestId("lock-device").click();
    await expect(page.getByTestId("dashpay-card-action")).toHaveText("Enter passphrase");
    await capture(page, theme, "dashpay-card");
    await page.getByTestId("dashpay-card-action").click();
    await confirm(page, "unlock-sheet");
    await expect(page.getByTestId("unlock-sheet")).toHaveCount(0);
    await expect(page.getByTestId("dashpay-card")).not.toContainText("Enter passphrase");
  });

  test(`device unlock leaves an older automatic payment ready to resume, ${theme}`, async ({ page }) => {
    await page.goto(fixtureUrl("two-step-ready-auto", theme));
    await lockEnrolled(page);
    await page.getByTestId("lock-device").click();
    // The payment's history row opens its sheet, which says why it waits and offers Finish.
    await page.locator('[data-txid="route:route-1"]').click();
    const sheet = page.getByTestId("route-sheet");
    await expect(sheet.getByTestId("route-sheet-text")).toContainText("wallet passphrase");
    await expect(sheet.getByTestId("route-sheet-finish")).toBeEnabled();
    await capture(page, theme, "pay-routes");
    await sheet.getByTestId("route-sheet-finish").click();
    await page.getByTestId("grant-device").click();
    await expect(sheet.getByTestId("route-sheet-facts")).toHaveAttribute("data-state", "sent");
    await expect(sheet.getByTestId("route-sheet-finish")).toHaveCount(0);
    expect(await page.evaluate(() => window.__dwFixture!.calls.filter((call) => call === "send_route_finish"))).toHaveLength(1);
  });

  test(`a single device approval pays the quoted Shielded recipient, ${theme}`, async ({ page }) => {
    await page.goto(fixtureUrl("shielded-empty", theme));
    await lockEnrolled(page);
    await page.getByTestId("lock-device").click();
    await page.getByTestId("sidebar-pay").click();
    await page.getByTestId("pay-amount").fill("0.1");
    await page.getByTestId("pay-address").fill("tdash1zq0k8yv6m2e3x9n4c5w7a8s0d2f4g6h8j0k2l4m6n8p0q2r4s6t8u0v2w4x6y8z0a2c4e6g8j0m2");
    await page.getByTestId("pay-continue").click();
    await page.getByTestId("pay-route-go").click();
    await page.getByTestId("grant-device").click();
    await expect(page.getByTestId("pay-route-sheet")).toContainText("Payment sent");
    const calls = await page.evaluate(() => window.__dwFixture!.calls);
    expect(calls.filter((call) => call === "authorize")).toHaveLength(1);
    expect(calls.filter((call) => call === "shield_payment")).toHaveLength(1);
  });

  for (const amount of ["0.1", "0.25"]) test(`device approval checks both payment grants for ${amount} DASH, ${theme}`, async ({ page }) => {
    const overLimit = amount === "0.25";
    await page.goto(fixtureUrl("funded", theme, overLimit ? "&hold=device_approval_eligible" : ""));
    await lockEnrolled(page);
    await page.getByTestId("lock-device").click();
    await page.getByTestId("sidebar-pay").click();
    await sendFromDash(page);
    await page.getByTestId("pay-amount").fill(amount);
    await page.getByTestId("pay-address").fill(PAYEE);
    await page.getByTestId("pay-from-platform").getByRole("radio").check();
    await page.getByTestId("pay-continue").click();
    // Send takes no press for its first 600 ms (components/arm.ts).
    await armed(page.getByTestId("pay-route-go"));
    await page.getByTestId("pay-route-go").click();
    await expect(page.getByTestId("grant-sheet")).toBeVisible();
    await expect.poll(() => page.evaluate(() => window.__dwFixture!.calls.includes("device_approval_eligible"))).toBe(true);
    const approve = page.getByTestId("grant-device");
    if (overLimit) {
      await page.evaluate(() => window.__dwFixture!.release("device_approval_eligible"));
      await expect.poll(() => page.evaluate(() => {
        const queries = JSON.parse(window.__dwCachedText!())[0] as [unknown[], unknown][];
        return queries.find(([key]) => key[0] === "deviceApprovalEligible" && Array.isArray(key[1]) && key[1].length === 2)?.[1];
      })).toBe(false);
      await page.evaluate(() => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve))));
      await expect(approve).toHaveCount(0);
      return;
    }
    await approve.click();
    await expect(page.getByTestId("pay-route-progress")).toHaveAttribute("data-state", "sent");
    await expect(page.getByTestId("pay-route-finish")).toHaveCount(0);
    const calls = await page.evaluate(() => window.__dwFixture!.calls);
    expect(calls.filter((call) => call === "authorize_set")).toHaveLength(1);
    expect(calls.filter((call) => call === "send_route_start")).toHaveLength(1);
  });

  test(`an unencrypted wallet cannot enroll, ${theme}`, async ({ page }) => {
    await page.goto(fixtureUrl("unencrypted", theme));
    await page.getByTestId("toolbar").waitFor();
    await page.evaluate(() => { window.__dwFixture!.world.deviceProvider = "Touch ID"; });
    await security(page);
    await expect(page.getByTestId("settings-device-toggle")).toBeDisabled();
    await capture(page, theme, "settings-unlocking", "unencrypted");
  });

  test(`device refusal preserves passphrase fallback and removable enrollment, ${theme}`, async ({ page }) => {
    await page.goto(fixtureUrl("funded", theme));
    await page.getByTestId("hero").waitFor();
    await security(page);
    await expect(page.getByTestId("settings-quick-unlock")).toContainText("Not available");
    await capture(page, theme, "settings-unlocking", "unavailable");
    await page.getByTestId("sidebar-pay").click();
    await page.evaluate(() => { window.__dwFixture!.world.deviceProvider = "Touch ID"; });
    await security(page);
    await page.getByTestId("settings-device-toggle").click();
    await confirm(page, "settings-device");
    await expect(page.getByTestId("settings-device-toggle")).toBeChecked();
    await page.getByTestId("toolbar-lock").click();
    await page.getByTestId("lock-device").waitFor();
    await page.evaluate(() => { window.__dwFixture!.world.deviceProvider = undefined; });
    await page.getByTestId("lock-device").click();
    await expect(page.getByTestId("lock-error")).toContainText("passphrase");
    await expect(page.getByTestId("lock-field")).toBeFocused();
    await capture(page, theme, "lock-column", "denied");
    expect(await page.evaluate(() => window.__dwFixture!.world.lock.failedAttempts)).toBe(0);
    await page.getByTestId("lock-field").fill(FIXTURE_PASSPHRASE);
    await page.getByTestId("lock-field").press("Enter");
    await security(page);
    await expect(page.getByTestId("settings-device-toggle")).toBeChecked();
    await expect(page.getByTestId("settings-quick-unlock")).toContainText("Not available");
    await capture(page, theme, "settings-unlocking", "missing");
    await page.getByTestId("settings-device-toggle").click();
    await expect(page.getByTestId("settings-device-toggle")).toHaveCount(0);
  });

  test(`device approvals apply to a scoped grant, ${theme}`, async ({ page }) => {
    await page.goto(fixtureUrl("tools-stuck-funding", theme));
    await page.getByTestId("toolbar").waitFor();
    await page.evaluate(() => { window.__dwFixture!.world.deviceProvider = "Touch ID"; });
    await security(page);
    await page.getByTestId("settings-device-toggle").click();
    await confirm(page, "settings-device");
    await expect(page.getByTestId("settings-device-toggle")).toBeChecked();
    await openToolsTab(page, "repair");
    await page.getByTestId("repair-stuck").getByRole("button").first().click();
    await page.getByTestId("repair-confirm-ok").click();
    await page.getByTestId("grant-device").waitFor();
    await capture(page, theme, "grant-sheet");
    await page.getByTestId("grant-device").click();
    await expect(page.getByTestId("grant-sheet")).toHaveCount(0);
  });
}

test("fees count against the device limit", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("hero").waitFor();
  await page.evaluate(() => { window.__dwFixture!.world.deviceProvider = "Touch ID"; });
  await security(page);
  await page.getByTestId("settings-device-toggle").click();
  await confirm(page, "settings-device");
  await expect(page.getByTestId("settings-device-toggle")).toBeChecked();
  await review(page);
  await page.getByTestId("pay-confirm-passphrase").fill(FIXTURE_PASSPHRASE);
  await expect(page.getByTestId("pay-confirm-send")).toBeEnabled();
  await expect(page.getByTestId("pay-confirm-device")).toHaveCount(0);
});
