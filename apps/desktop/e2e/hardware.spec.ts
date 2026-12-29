import { expect, test, type Page } from "@playwright/test";
import { FIXTURE_PASSPHRASE } from "../src/fixture/scenarios";
import { fixtureUrl, openToolsTab, FUNCTIONAL_THEMES, trackPageErrors } from "./helpers";
import { seriousAxeViolations } from "./axe";

const UNSUPPORTED = ["platform_activity", "platform_addresses", "pending_platform_funds", "unfinished_transfers", "shielded_history", "shielded_status", "shielded_sync_info", "send_routes"];
const HIDDEN = "Fixture hidden wallet";
const OTHER = "Fixture alternate wallet";

const replies = (page: Page) => page.evaluate(() => window.__dwFixture!.calls.filter((cmd) => cmd === "trezor_reply").length);

async function pressPin(page: Page, cells: [number, number][]) {
  for (const [row, column] of cells) await page.getByTestId(`trezor-pin-${row}-${column}`).click();
}

async function expectBlankGrid(page: Page) {
  const cells = page.getByTestId("trezor-pin").locator(".trezor-pin-cell");
  await expect(cells).toHaveCount(9);
  for (const text of await cells.allInnerTexts()) expect(text.trim()).toBe("");
  await expect(page.getByTestId("trezor-pin")).not.toContainText(/[0-9]/);
}

async function expectNothingKept(page: Page, secrets: string[]) {
  const kept = await page.evaluate(() => JSON.stringify({ calls: window.__dwFixture!.calls, world: window.__dwFixture!.world }));
  for (const secret of secrets) expect(kept).not.toContain(secret);
}

test("Model One PIN positions follow the device in right-to-left languages", async ({ page }) => {
  await page.goto(fixtureUrl("no-wallet", "light", "&lang=ar&trezorPin=73"));
  await page.getByTestId("onboarding-trezor").click();
  await page.getByTestId("hardware-connect").click();
  await expect(page.locator("html")).toHaveAttribute("dir", "rtl");
  const topLeft = page.getByTestId("trezor-pin-1-1");
  const bottomRight = page.getByTestId("trezor-pin-3-3");
  await expect(topLeft).toBeVisible();
  const first = await topLeft.boundingBox();
  const last = await bottomRight.boundingBox();
  expect(first!.x).toBeLessThan(last!.x);
  expect(first!.y).toBeLessThan(last!.y);
  await pressPin(page, [[1, 1], [3, 3]]);
  await page.getByTestId("trezor-pin-submit").click();
  await expect(page.getByTestId("onboarding-passphrase-new")).toBeVisible();
});

test("a failed prompt read releases the pending Trezor operation before retry", async ({ page }) => {
  await page.goto(fixtureUrl("no-wallet", "light", "&trezorPin=73&fail=trezor_prompt:hardware"));
  await page.getByTestId("onboarding-trezor").click();
  await page.getByTestId("hardware-connect").click();
  await expect(page.getByRole("alert")).toContainText("does not match");
  await expect(page.getByTestId("trezor-prompt")).toHaveCount(0);
  await page.evaluate(() => window.__dwFixture!.fail("trezor_prompt", null));
  await page.getByTestId("hardware-connect").click();
  await pressPin(page, [[1, 1], [3, 3]]);
  await page.getByTestId("trezor-pin-submit").click();
  await expect(page.getByTestId("onboarding-passphrase-new")).toBeVisible();
});

test("cancelling an address comparison discards late device approval", async ({ page }) => {
  await page.goto(fixtureUrl("no-wallet", "light", "&hold=trezor_account"));
  await page.getByTestId("onboarding-trezor").click();
  await page.getByTestId("hardware-connect").click();
  await expect(page.getByTestId("hardware-address")).toBeVisible();
  await page.getByTestId("hardware-cancel").click();
  await page.evaluate(() => window.__dwFixture!.release("trezor_account"));
  await expect(page.getByTestId("hardware-connect")).toBeEnabled();
  await expect(page.getByTestId("hardware-address")).toHaveCount(0);
  expect(await page.evaluate(() => window.__dwFixture!.calls)).not.toContain("import_trezor_account");
});

test("a Trezor still reports a failed Core history read", async ({ page }) => {
  await page.goto(fixtureUrl("trezor", "light", "&fail=history_page:none"));
  await expect(page.getByTestId("history-retry")).toBeVisible();
  await page.evaluate(() => window.__dwFixture!.fail("history_page", null));
  await page.getByTestId("history-retry").click();
  await expect(page.locator(".tx-row").first()).toBeVisible();
  await expect(page.getByTestId("history-error")).toHaveCount(0);
});

test("pairing a watch-only account in place hides cached Platform errors", async ({ page }) => {
  await page.goto(fixtureUrl("trezor-unpaired", "light", "&fail=platform_activity:none"));
  await expect(page.getByTestId("history-error")).toBeVisible();
  const walletId = await page.evaluate(() => window.__dwFixture!.world.wallets[0].summary.walletId);
  await page.getByTestId("sidebar-settings").click();
  await page.getByTestId("settings-tabs-wallets").click();
  await page.getByTestId("settings-add-wallet").click();
  await page.getByTestId("onboarding-trezor").click();
  await page.getByTestId("hardware-connect").click();
  await expect(page.getByTestId("onboarding-done")).toBeVisible();
  const wallets = await page.evaluate(() => window.__dwFixture!.world.wallets.map((w) => w.summary));
  expect(wallets).toMatchObject([{ walletId, trezor: true }]);
  await page.getByTestId("onboarding-open").click();
  await expect(page.getByTestId("page-home").locator(".tx-row").first()).toBeVisible();
  await expect(page.getByTestId("history-error")).toHaveCount(0);
  await page.getByTestId("sidebar-activity").click();
  await expect(page.getByTestId("tx-list").locator(".tx-row").first()).toBeVisible();
  await expect(page.getByTestId("tx-error")).toHaveCount(0);
  const calls = await page.evaluate(() => window.__dwFixture!.calls);
  const pairedAt = calls.indexOf("import_trezor_account");
  expect(pairedAt).toBeGreaterThan(0);
  expect(calls.slice(0, pairedAt)).toContain("platform_activity");
  expect(calls.slice(pairedAt + 1).filter((cmd) => UNSUPPORTED.includes(cmd))).toEqual([]);
});

for (const theme of FUNCTIONAL_THEMES) {
  test(`the pairing address stays visible while the device is waiting (${theme})`, async ({ page }) => {
    await page.goto(fixtureUrl("no-wallet", theme, "&hold=trezor_account"));
    await page.getByTestId("onboarding-trezor").click();
    await page.getByTestId("hardware-connect").click();
    const address = page.getByTestId("hardware-address");
    await expect(address).toHaveText(/^[a-zA-Z0-9]{34}$/);
    await expect.poll(() => replies(page)).toBe(1);
    await expect(page.getByTestId("onboarding-passphrase-new")).toHaveCount(0);
    expect(await seriousAxeViolations(page)).toEqual([]);
    await expect(address).toBeVisible();
    await page.evaluate(() => window.__dwFixture!.release("trezor_account"));
    await expect(page.getByTestId("onboarding-passphrase-new")).toBeVisible();
    await expect(address).toHaveCount(0);
  });

  test(`Trezor history only reads Core and Receive keeps three actions (${theme})`, async ({ page }) => {
    const errors = trackPageErrors(page);
    await page.goto(fixtureUrl("trezor", theme, UNSUPPORTED.map((cmd) => `&fail=${cmd}:none`).join("")));
    await expect(page.getByTestId("page-home").locator(".tx-row").first()).toBeVisible();
    for (const id of ["history-error", "breakdown-platform", "breakdown-shielded", "unfinished-card"]) {
      await expect(page.getByTestId(id)).toHaveCount(0);
    }
    await page.getByTestId("sidebar-activity").click();
    await expect(page.getByTestId("tx-list").locator(".tx-row").first()).toBeVisible();
    await expect(page.getByTestId("tx-error")).toHaveCount(0);
    await page.getByTestId("sidebar-receive").click();
    await expect(page.getByTestId("receive-verify")).toHaveAccessibleName("Verify on Trezor");
    await expect(page.getByTestId("receive-card").locator(".card-actions button")).toHaveCount(3);
    await expect(page.getByTestId("platform-receive-toggle")).toHaveCount(0);
    await expect(page.getByTestId("request-include-username")).toHaveCount(0);
    await page.getByTestId("receive-verify").click();
    await expect(page.getByTestId("receive-verify")).toHaveAccessibleName("Address verified on Trezor");
    await page.getByTestId("sidebar-pay").click();
    await expect(page.getByTestId("pay-trezor-source")).toBeVisible();
    const calls = await page.evaluate(() => window.__dwFixture!.calls);
    expect(calls.filter((cmd) => UNSUPPORTED.includes(cmd))).toEqual([]);
    expect(errors).toEqual([]);
  });
  test(`other Trezor accounts and custom paths are added as their own wallets (${theme})`, async ({ page }) => {
    const errors = trackPageErrors(page);
    const wallets = page.getByTestId("settings-tabs-wallets");
    const add = async () => {
      await page.getByTestId("settings-add-wallet").click();
      await page.getByTestId("onboarding-trezor").click();
      await page.getByTestId("hardware-advanced").locator("summary").click();
    };
    const openSettings = async () => {
      await page.getByTestId("onboarding-open").click();
      await page.getByTestId("sidebar-settings").click();
      await wallets.click();
    };
    const account = page.getByTestId("hardware-account");
    const problem = page.getByTestId("hardware-account-problem");
    const paired = () => page.evaluate(() => window.__dwFixture!.calls.filter((cmd) => cmd === "trezor_account").length);
    await page.goto(fixtureUrl("trezor", theme));
    await page.getByTestId("sidebar-settings").click();
    await wallets.click();
    await expect(page.locator(".settings-wallet")).toHaveText([/Account 1/]);

    await add();
    await expect(account).toHaveValue("1");
    await expect(page.getByTestId("hardware-account-path")).toHaveText("m/44'/1'/0'");
    await account.fill("0");
    await page.getByTestId("hardware-connect").click();
    await expect(problem).toHaveText("Enter an account number from 1 to 101.");
    expect(await paired()).toBe(0);
    await page.getByTestId("hardware-advanced").locator("summary").click();
    await expect(account).toBeHidden();
    await expect(problem).toBeVisible();
    await expect(page.getByTestId("hardware-advanced")).toContainText("Advanced options (customized)");
    await page.getByTestId("hardware-advanced").locator("summary").click();
    await account.fill("3");
    await expect(problem).toHaveCount(0);
    await expect(page.getByTestId("hardware-account-path")).toHaveText("m/44'/1'/2'");
    expect(await seriousAxeViolations(page)).toEqual([]);
    await account.press("Enter");
    await expect(page.getByTestId("onboarding-done")).toBeVisible();
    await openSettings();
    await expect(page.locator(".settings-wallet")).toHaveText([/Account 1/, /Account 3/]);

    await add();
    await expect(page.getByTestId("hardware-by-account")).toHaveAttribute("aria-pressed", "true");
    await page.getByTestId("hardware-by-path").click();
    await expect(page.getByTestId("hardware-by-path")).toHaveAttribute("aria-pressed", "true");
    await account.fill("m/x");
    await page.getByTestId("hardware-connect").click();
    await expect(problem).toContainText("such as m/44'/5'/0'");
    await account.fill("0h/7");
    await page.getByTestId("hardware-connect").click();
    await expect(page.getByTestId("hardware-failure")).toContainText("strict safety checks don't allow this path");
    await expect(account).toHaveValue("0h/7");
    expect(await seriousAxeViolations(page)).toEqual([]);
    await page.evaluate(() => { window.__dwFixture!.world.settings.trezor = { prompts: true }; });
    await page.getByTestId("hardware-connect").click();
    await expect(page.getByTestId("onboarding-done")).toBeVisible();
    await openSettings();
    const removal = page.getByTestId("settings-remove-trezor-path");
    for (const [index, text] of [[0, null], [1, "choose account 3"], [2, "m/0'/7. Without the path"]] as const) {
      await page.locator(".settings-wallet").nth(index).getByRole("button", { name: /remove/i }).click();
      await expect(page.getByTestId("settings-remove-sheet")).toBeVisible();
      if (text === null) await expect(removal).toHaveCount(0);
      else await expect(removal).toContainText(text);
      await page.keyboard.press("Escape");
      await expect(page.getByTestId("settings-remove-sheet")).toHaveCount(0);
    }
    const custom = page.locator(".settings-wallet").nth(2);
    await expect(custom).toContainText("m/0'/7");
    expect(await seriousAxeViolations(page)).toEqual([]);
    await custom.getByRole("button", { name: /public key/i }).click();
    await expect(page.getByTestId("settings-xpub-path")).toContainText("m/0'/7");
    await page.keyboard.press("Escape");
    await page.getByTestId("settings-tabs-security").click();
    await page.getByTestId("settings-wipe").click();
    await expect(page.getByTestId("settings-wipe-trezors").getByRole("listitem")).toHaveText([/Account 3$/, /m\/0'\/7$/]);
    expect(await seriousAxeViolations(page)).toEqual([]);
    expect(errors).toEqual([]);
  });

  test(`Trezor pairing expires during vault setup (${theme})`, async ({ page }) => {
    await page.goto(fixtureUrl("no-wallet", theme));
    await page.getByTestId("onboarding-trezor").click();
    await page.getByTestId("hardware-connect").click();
    await expect(page.getByTestId("onboarding-passphrase-new")).toBeVisible();
    await page.evaluate(() => { window.__dwFixture!.world.settings.trezorPairedAt = Date.now() - 600_000; });
    await page.getByTestId("onboarding-passphrase-new").fill("Fixture pass 42!");
    await page.getByTestId("onboarding-passphrase-repeat").fill("Fixture pass 42!");
    await page.getByTestId("onboarding-passphrase-submit").click();
    await expect(page.getByTestId("onboarding-failure")).toContainText("Pairing expired. Reconnect your Trezor");
    await page.getByTestId("onboarding-retry").click();
    await expect(page.getByTestId("onboarding-trezor")).toBeVisible();
    expect(await page.evaluate(() => window.__dwFixture!.world.wallets.length)).toBe(0);
  });

  test(`Trezor first wallet without a recovery phrase (${theme})`, async ({ page }) => {
    const errors = trackPageErrors(page);
    await page.goto(fixtureUrl("no-wallet", theme));
    await page.getByTestId("onboarding-trezor").click();
    await page.evaluate(() => window.__dwFixture!.fail("trezor_account", "hardware"));
    await page.getByTestId("hardware-connect").click();
    await expect(page.getByRole("alert")).toContainText("does not match");
    await expect(page.getByTestId("hardware-address")).toHaveCount(0);
    await page.evaluate(() => window.__dwFixture!.fail("trezor_account", null));
    await page.getByTestId("hardware-connect").click();
    await expect(page.getByTestId("onboarding-passphrase-new")).toBeVisible();
    expect(await page.evaluate(() => window.__dwFixture!.world.wallets.length)).toBe(0);
    expect(await seriousAxeViolations(page)).toEqual([]);
    await expect(page.getByText("Never enter its recovery words", { exact: false })).toBeVisible();
    await page.getByText("Advanced options").click();
    await expect(page.getByText("Spending still requires your Trezor.", { exact: false })).toBeVisible();
    await page.getByTestId("onboarding-passphrase-new").fill("Fixture pass 42!");
    await page.getByTestId("onboarding-passphrase-repeat").fill("Fixture pass 42!");
    await page.getByTestId("onboarding-passphrase-submit").click();
    await expect(page.getByTestId("onboarding-done")).toContainText("Your Trezor is ready");
    expect(await page.evaluate(() => window.__dwFixture!.world.wallets[0].summary)).toMatchObject({ watchOnly: true, trezor: true, hasMnemonic: false });
    await page.getByTestId("onboarding-open").click();
    await expect(page.getByTestId("shortcut-send")).toBeVisible();
    await expect(page.getByTestId("shortcut-receive")).toBeVisible();
    for (const id of ["shortcut-transfer", "shortcut-backup", "sidebar-swap", "sidebar-coinJoin", "sidebar-joinDashPay"]) {
      await expect(page.getByTestId(id)).toHaveCount(0);
    }
    await expect(page.getByTestId("page-home")).not.toContainText(/watch-only|needs this wallet.s keys/i);
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "joinDashPay" }));
    await expect(page.getByTestId("join-readiness")).toContainText("Use a separate software wallet to join.");
    await expect(page.getByTestId("join-readiness")).toContainText("Never enter your hardware wallet");
    await expect(page.getByTestId("join-readiness")).not.toContainText(/watch-only/i);
    expect(errors).toEqual([]);
  });

  test(`Trezor receive verification and signed message (${theme})`, async ({ page }) => {
    const errors = trackPageErrors(page);
    await page.goto(fixtureUrl("watch-only", theme));
    await page.getByTestId("sidebar-receive").click();
    const address = (await page.getByTestId("receive-address").textContent())!.trim();
    await page.getByTestId("receive-verify").click();
    await expect(page.getByTestId("receive-verify")).toHaveText("Address verified on Trezor");
    await page.getByTestId("receive-new-address").click();
    await expect(page.getByTestId("receive-verify")).toHaveText("Verify on Trezor");
    await page.getByTestId("request-label").fill("Device request");
    await page.getByTestId("request-create").click();
    const verify = page.getByTestId("request-sheet").getByTestId("receive-verify");
    await expect(page.getByTestId("request-address")).not.toContainText(address);
    await verify.click();
    await expect(verify).toHaveText("Address verified on Trezor");
    await page.keyboard.press("Escape");
    await page.getByTestId("requests-table").getByRole("row").filter({ hasText: "Device request" }).getByRole("button", { name: "Show" }).click();
    await expect(verify).toHaveText("Verify on Trezor");
    await verify.click();
    await expect(verify).toHaveText("Address verified on Trezor");
    await page.keyboard.press("Escape");
    await openToolsTab(page, "signVerify");
    await page.getByTestId("sign-address").fill(address);
    await expect(page.getByTestId("sign-sign")).toBeDisabled();
    await page.getByTestId("sign-message").fill("café");
    await page.getByTestId("sign-sign").click();
    await expect(page.getByText(/Use printable ASCII/)).toBeVisible();
    await page.getByTestId("sign-message").fill("Fixture message");
    await expect(page.getByTestId("sign-sign")).toHaveText("Sign on Trezor");
    await page.getByTestId("sign-sign").click();
    await expect(page.getByTestId("sign-signature")).toBeVisible();
    expect(await page.evaluate(() => window.__dwFixture!.calls.filter((cmd) => cmd.endsWith("sign_message")))).toEqual(["trezor_sign_message"]);
    expect(errors).toEqual([]);
  });

  test(`Model One PIN grid, wrong PIN and hidden wallet pairing (${theme})`, async ({ page }) => {
    const errors = trackPageErrors(page);
    await page.goto(fixtureUrl("no-wallet", theme, "&trezorPin=73&trezorPassphrase=standard"));
    await page.getByTestId("onboarding-trezor").click();
    await expect(page.getByText("Close Trezor Suite and plug in your Model One or Model T by USB.")).toBeVisible();
    await page.getByTestId("hardware-connect").click();
    const prompt = page.getByTestId("trezor-prompt");
    await expect(prompt.getByRole("heading", { name: "Enter your Trezor PIN" })).toBeVisible();
    await expectBlankGrid(page);
    await expect(page.getByTestId("trezor-pin-submit")).toBeDisabled();
    await expect(page.getByTestId("trezor-pin-1-1")).toBeFocused();
    await page.keyboard.type("73");
    await expect(page.getByTestId("trezor-pin-entered")).toHaveAttribute("data-count", "0");
    expect(await seriousAxeViolations(page)).toEqual([]);
    const firstCell = page.getByTestId("trezor-pin-1-1");
    const initialBox = await firstCell.boundingBox();
    await pressPin(page, [[1, 1], [1, 1]]);
    expect(await firstCell.boundingBox()).toEqual(initialBox);
    await expect(page.getByTestId("trezor-pin-entered")).toHaveAttribute("data-count", "2");
    await expect(page.getByTestId("trezor-pin-entered")).toContainText("2 digits entered");
    await page.getByTestId("trezor-pin-submit").click();
    await expect(prompt).toHaveCount(0);
    await expect(page.getByRole("alert")).toContainText("Wrong PIN. Your Trezor waits longer after each wrong PIN");
    await expect(page.getByTestId("hardware-connect")).toBeEnabled();
    expect(await page.evaluate(() => window.__dwFixture!.calls.filter((cmd) => cmd === "trezor_account").length)).toBe(1);

    await page.getByTestId("hardware-connect").click();
    await expect(page.getByTestId("trezor-pin-entered")).toHaveAttribute("data-count", "0");
    await pressPin(page, [[1, 1], [2, 2]]);
    await page.getByTestId("trezor-pin-backspace").click();
    await pressPin(page, [[3, 3]]);
    await expect(page.getByTestId("trezor-pin-entered")).toHaveAttribute("data-count", "2");
    await page.getByTestId("trezor-pin-submit").click();

    const form = page.getByTestId("trezor-passphrase");
    await expect(form).toHaveAttribute("data-kind", "pairPassphrase");
    await expect(prompt.getByRole("heading", { name: "Open a wallet on your Trezor" })).toBeVisible();
    await expect(page.getByTestId("trezor-passphrase-trust")).toContainText("you trust this computer.");
    await expect(form).toContainText("Never enter your recovery words on this computer.");
    expect(await seriousAxeViolations(page)).toEqual([]);
    const sent = await replies(page);
    await page.getByTestId("trezor-passphrase-field").fill(HIDDEN);
    await expect(page.getByTestId("trezor-passphrase-standard")).toBeDisabled();
    await page.getByTestId("trezor-passphrase-repeat").fill(`${HIDDEN}!`);
    await page.getByTestId("trezor-passphrase-submit").click();
    await expect(page.getByTestId("trezor-passphrase-error")).toHaveText("The passphrases don't match. Enter them again.");
    await expect(page.getByTestId("trezor-passphrase-field")).toHaveValue("");
    await expect(page.getByTestId("trezor-passphrase-repeat")).toHaveValue("");
    await expect(page.getByTestId("trezor-passphrase-submit")).toBeDisabled();
    expect(await replies(page)).toBe(sent);
    await page.getByTestId("trezor-passphrase-field").fill(HIDDEN);
    await page.getByTestId("trezor-passphrase-repeat").fill(HIDDEN);
    await page.getByTestId("trezor-passphrase-submit").click();
    await expect(prompt).toHaveCount(0);
    await expect(page.getByTestId("onboarding-passphrase-new")).toBeVisible();
    expect(await page.evaluate(() => window.__dwFixture!.world.settings.trezor)).toMatchObject({ account: "hidden" });
    await expectNothingKept(page, [HIDDEN]);
    expect(errors).toEqual([]);
  });

  test(`Model One prompt: Cancel, then a lock clears it (${theme})`, async ({ page }) => {
    const errors = trackPageErrors(page);
    await page.goto(fixtureUrl("watch-only", theme, "&trezorPin=73"));
    await page.getByTestId("sidebar-receive").click();
    await page.getByTestId("receive-verify").click();
    await pressPin(page, [[1, 1]]);
    await page.getByTestId("trezor-prompt-cancel").click();
    await expect(page.getByTestId("trezor-prompt")).toHaveCount(0);
    await expect(page.getByRole("alert").filter({ hasText: "Trezor request cancelled." })).toBeVisible();
    await expect(page.getByTestId("receive-verify")).toHaveText("Verify on Trezor");

    await page.getByTestId("receive-verify").click();
    await expect(page.getByTestId("trezor-pin-entered")).toHaveAttribute("data-count", "0");
    await pressPin(page, [[3, 3]]);
    await page.keyboard.press("Escape");
    await expect(page.getByTestId("trezor-prompt")).toHaveCount(0);
    await expect(page.getByRole("alert").filter({ hasText: "Trezor request cancelled." })).toBeVisible();

    await page.getByTestId("receive-verify").click();
    await pressPin(page, [[1, 1]]);
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }));
    await expect(page.getByTestId("lock-screen")).toBeVisible();
    await expect(page.getByTestId("trezor-prompt")).toHaveCount(0);
    await page.getByTestId("lock-field").fill(FIXTURE_PASSPHRASE);
    await page.getByTestId("lock-field").press("Enter");
    await expect(page.getByTestId("lock-screen")).toHaveCount(0);
    await expect(page.getByTestId("trezor-prompt")).toHaveCount(0);
    await page.getByTestId("sidebar-receive").click();
    await expect(page.getByTestId("receive-verify")).toHaveText("Verify on Trezor");
    await page.getByTestId("receive-verify").click();
    await expect(page.getByTestId("trezor-pin-entered")).toHaveAttribute("data-count", "0");
    await pressPin(page, [[1, 1], [3, 3]]);
    await page.getByTestId("trezor-pin-submit").click();
    await expect(page.getByTestId("receive-verify")).toHaveText("Address verified on Trezor");
    expect(errors).toEqual([]);
  });

  test(`Switching Tools from the native menu cancels a pending Model One signature (${theme})`, async ({ page }) => {
    const errors = trackPageErrors(page);
    await page.goto(fixtureUrl("watch-only", theme, "&trezorPin=73"));
    await page.getByTestId("sidebar-receive").click();
    const address = (await page.getByTestId("receive-address").textContent())!.trim();
    await openToolsTab(page, "signVerify");
    await page.getByTestId("sign-address").fill(address);
    await page.getByTestId("sign-message").fill("Fixture message");
    await page.getByTestId("sign-sign").click();
    await pressPin(page, [[1, 1]]);
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "tools", tab: "information" }));
    await expect(page.getByTestId("tools-information")).toBeVisible();
    await expect(page.getByTestId("trezor-prompt")).toHaveCount(0);
    await expect.poll(() => page.evaluate(() => window.__dwFixture!.calls.includes("trezor_cancel"))).toBe(true);
    expect(await replies(page)).toBe(0);
    await page.getByTestId("tools-tabs-signVerify").click();
    await expect(page.getByTestId("sign-signature")).toHaveCount(0);
    await page.getByTestId("sidebar-receive").click();
    await page.getByTestId("receive-verify").click();
    await expect(page.getByTestId("trezor-pin-entered")).toHaveAttribute("data-count", "0");
    await pressPin(page, [[1, 1], [3, 3]]);
    await page.getByTestId("trezor-pin-submit").click();
    await expect(page.getByTestId("receive-verify")).toHaveText("Address verified on Trezor");
    expect(errors).toEqual([]);
  });

  test(`Only the paired Model One hidden wallet signs a message (${theme})`, async ({ page }) => {
    const errors = trackPageErrors(page);
    await page.goto(fixtureUrl("watch-only", theme, "&trezorPassphrase=hidden"));
    await page.getByTestId("sidebar-receive").click();
    const address = (await page.getByTestId("receive-address").textContent())!.trim();
    await openToolsTab(page, "signVerify");
    await page.getByTestId("sign-address").fill(address);
    await page.getByTestId("sign-message").fill("Fixture message");
    await page.getByTestId("sign-sign").click();
    const form = page.getByTestId("trezor-passphrase");
    await expect(form).toHaveAttribute("data-kind", "passphrase");
    await expect(page.getByTestId("trezor-passphrase-repeat")).toHaveCount(0);
    await expect(page.getByTestId("trezor-passphrase-trust")).toBeVisible();
    await page.getByTestId("trezor-passphrase-standard").click();
    await expect(page.getByText("This account does not match.")).toBeVisible();
    await expect(page.getByTestId("sign-signature")).toHaveCount(0);

    await page.getByTestId("sign-sign").click();
    await page.getByTestId("trezor-passphrase-field").fill(OTHER);
    await page.getByTestId("trezor-passphrase-submit").click();
    await expect(form).toHaveCount(0);
    await expect(page.getByText("This account does not match.")).toBeVisible();
    await expect(page.getByTestId("sign-signature")).toHaveCount(0);

    await page.getByTestId("sign-sign").click();
    await page.getByTestId("trezor-passphrase-field").fill("x".repeat(51));
    await expect(page.getByTestId("trezor-passphrase-error")).toHaveText("This passphrase is longer than 50 bytes. Trezor can't use it.");
    await expect(page.getByTestId("trezor-passphrase-submit")).toBeDisabled();
    await page.getByTestId("trezor-passphrase-field").fill(HIDDEN);
    await expect(page.getByTestId("trezor-passphrase-error")).toHaveText("");
    await page.getByTestId("trezor-passphrase-submit").click();
    await expect(page.getByTestId("trezor-prompt")).toHaveCount(0);
    await expect(page.getByTestId("sign-signature")).toBeVisible();
    await expect(page.getByTestId("sign-signature")).not.toHaveValue("");
    await expectNothingKept(page, [HIDDEN, OTHER]);
    expect(errors).toEqual([]);
  });
}
