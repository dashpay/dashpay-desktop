import { expect, test, type Page } from "@playwright/test";
import { FIXTURE_WALLET_ID, SECOND_WALLET_ID } from "../src/fixture/scenarios";
import { seriousAxeViolations } from "./axe";
import { fixtureUrl, openPaySection, selectWallet } from "./helpers";
import { landed, made, REACHED } from "./sendFunds";

async function openPay(page: Page, scenario = "two-wallets", theme: "light" | "dark" = "light") {
  await page.goto(fixtureUrl(scenario, theme));
  await page.getByTestId("sidebar-pay").click();
  return page.getByRole("combobox", { name: "Send to" });
}

test("single-wallet hides My wallets button", async ({ page }) => {
  await openPay(page, "funded");
  await expect(page.getByTestId("pay-wallets")).toHaveCount(0);
  await expect(page.getByTestId("pay-contacts")).toBeVisible();
});

test("My wallets picker sends between wallets end-to-end, labels both sides, tags transfer categories, and rotates receive addresses", async ({ page }) => {
  await openPay(page, "two-wallets");
  const walletsBtn = page.getByTestId("pay-wallets");
  await expect(walletsBtn).toBeVisible();
  await walletsBtn.click();

  const group = page.getByRole("group", { name: "My wallets" });
  await expect(group).toBeVisible();
  const row = group.getByTestId("pay-wallet-row");
  await expect(row).toHaveCount(1);
  await expect(row).toContainText("Savings");
  expect(await seriousAxeViolations(page)).toEqual([]);

  await row.click();
  await expect(page.getByTestId("pay-recipient-chip")).toContainText("Savings");
  await expect(page.getByTestId("pay-wallet-payee-name")).toHaveText("Savings");
  await expect(page.getByTestId("pay-recipient-chip")).toContainText("My wallet");

  const firstAddress = await page.evaluate(() =>
    window.__dwFixture!.world.wallets[1].receive.firstUnused,
  );

  const amount = page.getByTestId("pay-amount");
  await expect(amount).toBeFocused();
  await amount.fill("0.25");
  await openPaySection(page, "pay-add-note");
  await page.getByTestId("pay-note").fill("Rainy day fund");
  await expect(page.getByTestId("pay-add-note")).toContainText("Kept with the transaction in this wallet and the wallet it pays.");

  await page.getByTestId("pay-continue").click();
  await expect(page.getByTestId("pay-confirm-wallet")).toContainText("Savings");
  await expect(page.getByTestId("pay-confirm-wallet")).toContainText("My wallet");
  await expect(page.getByTestId("pay-confirm")).toContainText("Rainy day fund");
  await expect(page.getByTestId("pay-confirm-amount")).toContainText("0.25");

  await page.getByTestId("pay-confirm-passphrase").fill("demo");
  await page.getByTestId("pay-confirm-send").click();
  await expect(page.getByTestId("pay-result-sent")).toBeVisible();
  await page.getByTestId("pay-result-close").click();

  // Receive address rotated on Savings and both wallets received labels + tax categories.
  const state = await page.evaluate(({ fromId, toId }) => {
    const w = window.__dwFixture!.world;
    const from = w.wallets.find((x) => x.summary.walletId === fromId)!;
    const to = w.wallets.find((x) => x.summary.walletId === toId)!;
    const txid = from.rows[0].txid;
    return {
      firstUnused: to.receive.firstUnused,
      fromLabel: from.rows[0].label,
      fromTax: from.notes?.[txid]?.category ?? null,
      toBalance: to.summary.balances?.total ?? 0,
      toLabel: to.rows[0]?.label ?? null,
      toTax: to.notes?.[txid]?.category ?? null,
      toNote: to.notes?.[txid]?.note ?? null,
    };
  }, { fromId: FIXTURE_WALLET_ID, toId: SECOND_WALLET_ID });

  expect(state.firstUnused).toBe(firstAddress + 1);
  expect(state.fromLabel).toBe("Savings");
  expect(state.fromTax).toBe("transferOut");
  expect(state.toBalance).toBe(25_000_000);
  expect(state.toLabel).toBe("Main");
  expect(state.toTax).toBe("transferIn");
  expect(state.toNote).toBe("Rainy day fund");

  // Switching to Savings shows the incoming payment labeled with Main.
  await selectWallet(page, { label: "Savings" });
  await page.getByTestId("sidebar-activity").click();
  await expect(page.getByTestId("tx-list")).toContainText("Main");
});

test("typing a wallet name suggests My wallets without DashPay, supports keyboard selection and 25+ char names, with no layout shift", async ({ page }) => {
  const field = await openPay(page, "two-wallets");
  const amount = page.getByTestId("pay-amount");
  const before = await amount.boundingBox();

  await field.fill("Sav");
  const option = page.getByRole("group", { name: "My wallets" }).getByRole("option");
  await expect(option).toHaveCount(1);
  await expect(option).toContainText("Savings");
  await expect(page.locator(".pay-recipient-feedback .field-error")).toHaveCount(0);
  await expect(page.getByTestId("pay-contact-none")).toHaveCount(0);
  expect(await amount.boundingBox()).toEqual(before);

  await field.press("ArrowDown");
  await expect(field).toHaveAttribute("aria-activedescendant", /wallet-/);
  await field.press("Escape");
  await expect(field).toHaveAttribute("aria-expanded", "false");
  await field.press("ArrowDown");
  await field.press("Enter");
  await expect(page.getByTestId("pay-wallet-payee-name")).toHaveText("Savings");

  // Clearing returns focus to the Send to combobox.
  await page.getByTestId("pay-wallet-change").click();
  await expect(field).toBeFocused();
  await expect(field).toHaveValue("");

  // A 25+ character wallet name still matches My wallets instead of failing as an invalid address.
  const longName = "LongTermHardwareSavingsVault2026";
  await page.evaluate((name) => {
    const f = window.__dwFixture!;
    f.world.wallets[1].summary = { ...f.world.wallets[1].summary, name, customName: name };
    f.emit({ kind: "walletCreated", network: f.world.launch.network.dirName, walletId: f.world.wallets[1].summary.walletId });
  }, longName);
  await field.fill(longName);
  const longOption = page.getByRole("group", { name: "My wallets" }).getByRole("option");
  await expect(longOption).toContainText(longName);
  await expect(page.locator(".pay-recipient-feedback .field-error")).toHaveCount(0);
  await longOption.click();
  await expect(page.getByTestId("pay-wallet-payee-name")).toHaveText(longName);
});

test("wallet with DPNS username and avatar shows cleanly alongside DashPay contacts", async ({ page }) => {
  await openPay(page, "dashpay-dpns-two-wallets");
  // Switch to Savings so alice.dash (with DPNS avatar) is the target wallet.
  await selectWallet(page, { label: "Savings" });
  const field = page.getByRole("combobox", { name: "Send to" });
  await field.fill("alice");
  const walletOpt = page.getByRole("group", { name: "My wallets" }).getByRole("option");
  await expect(walletOpt).toContainText("alice.dash");
  await walletOpt.click();
  await expect(page.getByTestId("pay-wallet-payee-name")).toHaveText("alice.dash");
  await expect(page.getByTestId("pay-wallet-payee").locator("img.contact-avatar-img")).toBeVisible();
});

test("sending from Shielded balance to another wallet names the wallet in its review, and records it in both", async ({ page }) => {
  await openPay(page, "dashpay-dpns-two-wallets");
  await page.getByTestId("pay-wallets").click();
  await page.getByTestId("pay-wallet-row").click();
  await expect(page.getByTestId("pay-wallet-payee-name")).toHaveText("Savings");

  // Select Shielded as the From source.
  await page.getByTestId("pay-from-shielded").click();
  await page.getByTestId("pay-amount").fill("0.2");
  await expect(page.getByTestId("pay-continue")).toBeEnabled();
  await page.getByTestId("pay-continue").click();

  await expect(page.getByTestId("pay-confirm-wallet")).toContainText("Savings");
  await expect(page.getByTestId("pay-confirm-wallet")).toContainText("My wallet");
  await expect(page.getByTestId("pay-confirm-from-shielded")).toHaveText("Shielded balance");
  const line = page.getByTestId("pay-confirm-wallet-address");
  const address = (await line.getAttribute("title"))!;
  expect(address).toMatch(/^[1-9A-HJ-NP-Za-km-z]{26,35}$/);
  await expect(line).toHaveText(`${address.slice(0, 10)}…${address.slice(-9)}`);

  const passphrase = page.getByTestId("pay-confirm-passphrase");
  if (await passphrase.isVisible()) await passphrase.fill("demo");
  await page.getByTestId("pay-confirm-send").click();
  await expect.poll(() => made(page, ["unshield_to_core"])).toHaveLength(1);
  await landed(page);
  await expect(page.getByTestId("pay-result-sent")).toBeVisible({ timeout: REACHED });
  await expect.poll(() => made(page, ["set_tx_tax_category"])).toHaveLength(2);
});

test("a send to another wallet from Platform: its review names the wallet for a PIN step as it shows it, with the address ends", async ({ page }) => {
  await openPay(page, "dashpay-dpns-two-wallets");
  await page.getByTestId("pay-wallets").click();
  await page.getByTestId("pay-wallet-row").click();
  await page.getByTestId("pay-from-platform").click();
  await page.getByTestId("pay-amount").fill("0.2");
  await page.getByTestId("pay-continue").click();
  const review = page.getByTestId("pay-route-confirm");
  await expect(review).toBeVisible();
  await expect(page.getByTestId("pay-route-confirm-to")).toContainText("Savings");
  await expect(page.getByTestId("pay-route-confirm-to")).toContainText("My wallet");
  const line = page.getByTestId("pay-route-confirm-wallet-address");
  const address = (await line.getAttribute("title"))!;
  await expect(line).toHaveText(`${address.slice(0, 10)}…${address.slice(-9)}`);
  const ends = (await line.textContent())!;
  const sub = (await page.getByTestId("pay-route-confirm-to").locator(".contact-row-username").first().textContent())!;
  await expect(review).toHaveAttribute("data-step-summary", /^Send 0\.20+ tDASH$/);
  await expect(review).toHaveAttribute("data-step-summary-tail", `to Savings ${sub} · ${ends}`);
});

test("watch-only wallet can receive funds and a watch-only sender can review an unsigned PSBT to another wallet", async ({ page }) => {
  await openPay(page, "two-wallets");
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    f.world.wallets[1].summary = { ...f.world.wallets[1].summary, watchOnly: true, hasMnemonic: false };
    f.emit({ kind: "walletCreated", network: f.world.launch.network.dirName, walletId: f.world.wallets[1].summary.walletId });
  });

  await page.getByTestId("pay-wallets").click();
  const row = page.getByTestId("pay-wallet-row");
  await expect(row).toContainText("Savings");
  await expect(row).toContainText("Watch-only");
  await row.click();
  await expect(page.getByTestId("pay-wallet-payee-name")).toHaveText("Savings");
  await page.getByTestId("pay-amount").fill("0.1");
  await expect(page.getByTestId("pay-continue")).toBeEnabled();

  // Now test a watch-only sender creating an unsigned PSBT to another wallet.
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    f.world.wallets[0].summary = { ...f.world.wallets[0].summary, watchOnly: true, hasMnemonic: false };
    f.world.wallets[1].summary = { ...f.world.wallets[1].summary, watchOnly: false, hasMnemonic: true };
    f.emit({ kind: "walletCreated", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId });
  });
  await expect(page.getByTestId("pay-continue")).toHaveText("Review PSBT");
  await page.getByTestId("pay-continue").click();
  await expect(page.getByTestId("pay-confirm-wallet")).toContainText("Savings");
  await expect(page.getByTestId("pay-confirm-unsigned")).toBeVisible();
});

test("Review keeps the wallet it showed when the target is renamed or made watch-only while Review is open", async ({ page }) => {
  await openPay(page, "two-wallets");
  await page.getByTestId("pay-wallets").click();
  await page.getByTestId("pay-wallet-row").click();
  await expect(page.getByTestId("pay-wallet-payee-name")).toHaveText("Savings");
  await page.getByTestId("pay-amount").fill("0.1");
  await expect(page.getByTestId("pay-continue")).toBeEnabled();

  // The rename's wallet list is asked for before Review opens and answers after it.
  const listCalls = () => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "list_wallets").length);
  const listedBefore = await listCalls();
  const release = await page.evaluateHandle(() => window.__dwFixture!.hold("list_wallets"));
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    f.world.wallets[1].summary = { ...f.world.wallets[1].summary, name: "Renamed", customName: "Renamed", watchOnly: true, hasMnemonic: false };
    f.emit({ kind: "walletCreated", network: f.world.launch.network.dirName, walletId: f.world.wallets[1].summary.walletId });
  });
  await expect.poll(listCalls).toBeGreaterThan(listedBefore);
  await expect(page.getByTestId("pay-wallet-payee-name")).toHaveText("Savings");
  await page.getByTestId("pay-continue").click();
  const reviewed = page.getByTestId("pay-confirm-wallet");
  await expect(reviewed).toContainText("Savings");
  await expect(reviewed).not.toContainText("Watch-only");
  await release.evaluate((r) => r());

  // The form under the sheet reads the wallet live: it shows the change, so the list has landed.
  await expect(page.getByTestId("pay-wallet-payee-name")).toHaveText("Renamed");
  await expect(page.getByTestId("pay-recipient-chip")).toContainText("Watch-only");
  await expect(reviewed).toContainText("Savings");
  await expect(reviewed).not.toContainText("Renamed");
  await expect(reviewed).not.toContainText("Watch-only");
});

test("a watch-only target says Watch-only on the chip and on Review, and Review shows the address's ends", async ({ page }) => {
  await openPay(page, "two-wallets");
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    f.world.wallets[1].summary = { ...f.world.wallets[1].summary, name: "Main", customName: "Main", watchOnly: true, hasMnemonic: false };
    f.emit({ kind: "walletCreated", network: f.world.launch.network.dirName, walletId: f.world.wallets[1].summary.walletId });
  });
  await page.getByTestId("pay-wallets").click();
  await expect(page.getByTestId("pay-wallet-row")).toContainText("Watch-only");
  await page.getByTestId("pay-wallet-row").click();
  await expect(page.getByTestId("pay-recipient-chip")).toContainText("My wallet · Watch-only");
  await page.getByTestId("pay-amount").fill("0.1");
  await page.getByTestId("pay-continue").click();
  await expect(page.getByTestId("pay-confirm-wallet")).toContainText("My wallet · Watch-only");
  const line = page.getByTestId("pay-confirm-wallet-address");
  const address = (await line.getAttribute("title"))!;
  expect(address).toMatch(/^[1-9A-HJ-NP-Za-km-z]{26,35}$/);
  await expect(line).toHaveText(`${address.slice(0, 10)}…${address.slice(-9)}`);
});

test("closing the target wallet while selected shows an inline error and disables Review", async ({ page }) => {
  await openPay(page, "two-wallets");
  await page.getByTestId("pay-wallets").click();
  await page.getByTestId("pay-wallet-row").click();
  await expect(page.getByTestId("pay-wallet-payee-name")).toHaveText("Savings");
  await page.getByTestId("pay-amount").fill("0.1");
  await expect(page.getByTestId("pay-continue")).toBeEnabled();

  await page.evaluate(() => {
    const f = window.__dwFixture!;
    const removed = f.world.wallets[1].summary.walletId;
    f.world.wallets = [f.world.wallets[0]];
    f.emit({ kind: "walletRemoved", network: f.world.launch.network.dirName, walletId: removed });
  });

  await expect(page.getByTestId("pay-scan")).toContainText("This wallet is no longer open.");
  await expect(page.getByTestId("pay-continue")).toBeDisabled();
});

test("compact layout offers My wallets on focus and completes send cleanly", async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto(fixtureUrl("two-wallets", "light", "&device=ios"));
  await page.getByTestId("tab-money").click();
  await page.getByTestId("money-send").click();
  await expect(page.getByTestId("compact-title")).toHaveText("Send");

  // Desktop buttons stay hidden on compact layout.
  await expect(page.getByTestId("pay-wallets")).toBeHidden();

  // Focusing Send to opens the unified popover with My wallets right inside.
  await page.getByTestId("pay-address").click();
  const row = page.getByRole("group", { name: "My wallets" }).getByTestId("pay-wallet-row");
  await expect(row).toContainText("Savings");
  await row.click();

  await expect(page.getByTestId("pay-wallet-payee-name")).toHaveText("Savings");
  await expect(page.getByTestId("amount-keypad")).toBeVisible();
  for (const k of ["0", "point", "1"]) {
    await page.getByTestId(`amount-key-${k}`).click();
  }
  await page.getByTestId("pay-fee-line").waitFor();
  await page.getByTestId("pay-continue").click();
  await expect(page.getByTestId("pay-confirm-wallet")).toContainText("Savings");
  const sendBtn = page.getByTestId("pay-confirm-send");
  await expect(sendBtn).toBeEnabled({ timeout: 15_000 });
  const passField = page.getByTestId("pay-confirm-passphrase");
  if (await passField.isVisible()) await passField.fill("demo");
  await sendBtn.click();
  await expect(page.getByTestId("pay-result-sent")).toBeVisible();
  await expect(page.getByTestId("pay-result-to")).toContainText("Savings");
});
