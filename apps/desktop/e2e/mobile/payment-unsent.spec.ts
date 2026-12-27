import { expect, test, type Page } from "./base";
import { expectLanguagesFit } from "../languageFit";
import { confirmSend, openPhone } from "./phone";

// A payment from Shielded cut short while its Dash moves, on a phone: the window says it was not sent, once nothing
// is in front of it, the full-screen scanner included.

const os = (name: string) => (name.startsWith("android") ? "android" : "ios");
const UNSENT = "Nothing was paid. What moved from your Shielded balance is in your Dash wallet now, or on its way there. Review the payment again to send it.";

/** A merchant's request confirmed with nothing in the Dash wallet: its Dash is on the way from Shielded. */
async function sending(page: Page, project: string, extra = "") {
  await openPhone(page, "funded", "light", extra, os(project));
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    const w = f.world.wallets[0];
    w.coins = w.coins.map((c) => ({ ...c, spendable: false }));
    f.emit({ kind: "balances", network: f.world.launch.network.dirName, walletId: w.summary.walletId, balances: null });
  });
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "openUri" }));
  await page.getByTestId("open-uri-input").fill("dash:?r=https://shop.example/pr/1042");
  await page.getByTestId("open-uri-open").tap();
  await page.getByTestId("pay-request-review").tap();
  await confirmSend(page);
  await expect.poll(() => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "unshield_to_core").length)).toBe(1);
}

test("a lock ends it, and the unlock says so", async ({ page }, info) => {
  await sending(page, info.project.name);
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    f.world.lock = { ...f.world.lock, state: "locked" };
    f.emit({ kind: "vaultLockState", network: f.world.launch.network.dirName, state: "locked" });
  });
  await expect(page.getByTestId("lock-screen")).toBeVisible();
  await expect(page.getByTestId("pay-result")).toHaveCount(0);
  // The phone unlocks it by itself, as after any automatic lock.
  await expect(page.getByTestId("lock-screen")).toHaveCount(0);
  await expect(page.getByTestId("pay-result-text")).toHaveText(UNSENT);
  await page.getByTestId("pay-result-back").tap();
  await expect(page.getByTestId("pay-result")).toHaveCount(0);
  await expect(page.getByTestId("pay-request")).toBeVisible();
});

test("one that ends while the scanner is open says so once the scanner closed", async ({ page }, info) => {
  await page.clock.install();
  await sending(page, info.project.name);
  await page.evaluate(() => window.__dwFixture!.deliverLinks([{ kind: "pay", uri: { address: "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf", amount: null, label: null, message: null, memo: null }, username: null }]));
  await expect(page.getByTestId("pay-request")).toHaveCount(0);
  await page.getByRole("button", { name: "Clear recipient" }).tap();
  await page.getByTestId("pay-scan-open").tap();
  const scanner = page.getByTestId("pay-scanner");
  await expect(scanner).toBeVisible();
  await page.clock.fastForward(16 * 60_000);
  await page.clock.fastForward(5_000);
  await expect(page.getByTestId("pay-result")).toHaveCount(0);
  await page.goBack();
  await expect(scanner).toHaveCount(0);
  await expect(page.getByTestId("pay-result-text")).toContainText(UNSENT);
});

for (const textScale of [1, 1.3])
  test(`the app closed while its Dash moved: Home has one row for it, and where the Dash is in its sheet (text scale ${textScale})`, async ({ page }, info) => {
    test.slow();
    await sending(page, info.project.name, textScale === 1 ? "" : `&textScale=${textScale}`);
    await page.evaluate(() => window.__dwFixture!.relaunch());
    const row = page.getByTestId("unsent-payment-notice");
    await expect(row).toBeVisible({ timeout: 20_000 });
    await expect(row).toContainText("A payment wasn't sent");
    await expect(page.getByTestId("unsent-payment-text")).toHaveCount(0);
    // Activity's own row of the withdrawal breaks its longest Russian word at this size, notice or not.
    await expectLanguagesFit(page, undefined, /tx-row-shielded.*“экранированного”/);
    await page.evaluate(() => window.__dwFixture!.setLanguage("en"));
    await page.getByTestId("unsent-payment-open").tap();
    const sheet = page.getByTestId("unsent-payment-sheet");
    await expect(sheet.getByTestId("unsent-payment-text")).toHaveText("The Dash moved from your Shielded balance is on its way to your Dash wallet. Your next payment can use it.");
    await expectLanguagesFit(page, undefined, /tx-row-shielded.*“экранированного”/);
    await page.evaluate(() => window.__dwFixture!.setLanguage("en"));
    await sheet.locator(".sheet-close").tap();
    await expect(sheet).toHaveCount(0);
    await page.getByTestId("unsent-payment-dismiss").tap();
    await expect(row).toHaveCount(0);
    // The next payment takes that Dash, and its review says that it waits for it.
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "openUri" }));
    await page.getByTestId("open-uri-input").fill("dash:?r=https://shop.example/pr/1042");
    await page.getByTestId("open-uri-open").tap();
    await page.getByTestId("pay-request-review").tap();
    await expect(page.getByTestId("pay-confirm-waits-moved")).toHaveText("Waits for Dash on its way from your Shielded balance.");
    await expectLanguagesFit(page);
    await page.evaluate(() => window.__dwFixture!.setLanguage("en"));
    expect(await page.evaluate(() => window.__dwFixture!.calls.filter((c) => /broadcast|shielded_move$|^authorize/.test(c)))).toEqual([]);
  });

test("Dash an unsent payment moved has arrived, and the sync waits for Wi-Fi: the next payment says so, and Home has Download now", async ({ page }, info) => {
  test.slow();
  await sending(page, info.project.name);
  await page.evaluate(() => window.__dwFixture!.relaunch());
  await expect(page.getByTestId("unsent-payment-notice")).toBeVisible({ timeout: 20_000 });
  await page.evaluate(() => {
    const { world, emit, shellEvent } = window.__dwFixture!;
    const w = world.wallets[0];
    const { activity, purchases } = world.pending.shielded!;
    w.coins = [...w.coins, { ...w.coins[0], outpoint: { txid: "5d".repeat(32), vout: 0 }, address: activity[0].counterparty!, amount: 15_200_000, isChange: false, spendable: true, reserved: false, userLocked: false }];
    for (const p of purchases ?? []) p.arrived = true;
    world.paymentSync = "onHold";
    world.tools.wait = { number: 1, waits: true, paused: false, waitsLater: false };
    emit({ kind: "balances", network: world.launch.network.dirName, walletId: w.summary.walletId, balances: null });
    shellEvent({ kind: "syncWait" });
  });
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "openUri" }));
  await page.getByTestId("open-uri-input").fill("dash:?r=https://shop.example/pr/1042");
  await page.getByTestId("open-uri-open").tap();
  await page.getByTestId("pay-request-review").tap();
  await expect(page.getByTestId("pay-sync-hold")).toHaveText("Syncing waits for Wi-Fi, so this payment can't be sent. Nothing was paid. To sync again, connect to Wi-Fi, or choose Download now on Home.");
  expect(await page.evaluate(() => window.__dwFixture!.calls.filter((c) => /broadcast|shielded_move$|^authorize/.test(c)))).toEqual([]);
  await page.locator(".sheet-close").tap();
  // Back from the request, then from Send.
  await page.getByRole("button", { name: "Back" }).tap();
  await expect(page.getByTestId("pay-request")).toHaveCount(0);
  await page.getByRole("button", { name: "Back" }).tap();
  await page.getByTestId("wifi-wait-now").tap({ timeout: 10_000 });
  await expect(page.getByTestId("wifi-wait")).toHaveCount(0);
  expect(await page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "answer_wifi"))).toHaveLength(1);
});
