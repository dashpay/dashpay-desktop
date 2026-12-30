import { expect, test, type Page } from "@playwright/test";
import { chooseCoin, fixtureUrl, openTransfer, sendFromDash } from "./helpers";

const reportBalance = 199_999_810;
const evm = "0x00000000000000000000000000000000000000ab";

/** Leaves nothing in Shielded, which a swap also counts on. */
const noShielded = (page: Page) =>
  page.evaluate(() => {
    const f = window.__dwFixture!;
    f.world.pending.shielded!.balance = "0";
    f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } } as never);
  });

/** Leaves the wallet `confirmed` Dash and `unconfirmed` Dash neither mined nor locked: someone
 * else's payment, or with `own` the wallet's own change (which a normal payment may spend). */
async function setFunds(page: Page, confirmed: number, unconfirmed: number, own = false) {
  await page.evaluate(({ confirmed, unconfirmed, own }) => {
    const fixture = window.__dwFixture!;
    const wallet = fixture.world.wallets[0];
    const coin = wallet.coins[0]!;
    wallet.coins = [
      ...(confirmed > 0 ? [{ ...coin, amount: confirmed, spendable: true }] : []),
      ...(unconfirmed > 0 ? [{
        ...coin,
        outpoint: { ...coin.outpoint, vout: 1 },
        amount: unconfirmed,
        confirmations: 0,
        instantLocked: false,
        chainLocked: false,
        spendable: false,
        assetLockSpendable: false,
        isChange: own,
      }] : []),
    ];
    const balances = { ...wallet.summary.balances!, confirmed, unconfirmed, total: confirmed + unconfirmed };
    wallet.summary = { ...wallet.summary, balances };
    fixture.emit({ kind: "balances", walletId: wallet.summary.walletId, network: fixture.world.launch.network.dirName, balances });
  }, { confirmed, unconfirmed, own });
}

/** "Spend unconfirmed funds" (QT-065), set before any screen reads it: on by default, a normal
 * payment spends the wallet's own Dash that is still confirming (owner ruling 2026-12-12), never
 * someone else's payment before it is locked or confirmed, as in Dash Core; off, only confirmed or
 * InstantSend-locked Dash. A shortfall the Dash a payment may not spend would cover says it is
 * still confirming. */
async function spendUnconfirmed(page: Page, on: boolean) {
  await page.getByTestId("sidebar-pay").waitFor();
  await page.evaluate((on) => {
    window.__dwFixture!.world.settings.spendUnconfirmedChange = on;
  }, on);
}

async function openSwap(page: Page, confirmed: number, pending: number, spendPending = true, own = false) {
  await page.goto(fixtureUrl("funded", "light", "&network=mainnet"));
  await spendUnconfirmed(page, spendPending);
  await noShielded(page);
  await page.getByTestId("sidebar-swap").click();
  await setFunds(page, confirmed, pending, own);
  await page.getByTestId("dex-start-sell").click();
  await chooseCoin(page, /^dex-asset-ARB\.USDC-/, "usdc");
}

async function openExternalPayWithMixing(page: Page) {
  await page.goto(fixtureUrl("funded", "light", "&network=mainnet"));
  await page.getByTestId("sidebar-pay").click();
  await setFunds(page, 300_000_000, 0);
  await page.evaluate(() => {
    const fixture = window.__dwFixture!;
    const walletId = fixture.world.wallets[0].summary.walletId;
    fixture.world.coinjoin.settings.targetAmountDash = 2;
    fixture.world.coinjoin.settings.enabled = true;
    fixture.world.coinjoin.mixers[walletId] = {
      state: "mixing",
      stopReason: null,
      status: { kind: "idle" },
      progress: { overallPercent: 0, denominatedPercent: 0, partiallyMixedPercent: 0, mixedPercent: 0, averageRounds: 0 },
      sessions: [],
      queueSize: 0,
    };
    fixture.emit({ kind: "coinJoin", walletId, network: fixture.world.launch.network.dirName });
  });
  await page.getByTestId("pay-address").fill(evm);
  await expect(page.getByTestId("pay-recipient-note")).toBeVisible();
}

test("while CoinJoin runs, external Pay takes one balance or the other, never both together", async ({ page }) => {
  await openExternalPayWithMixing(page);
  // 1 DASH of the Dash wallet is free, and Shielded brings 1.24.
  await expect(page.getByTestId("pay-external-available")).toContainText("1.24 DASH");
  await page.getByTestId("pay-amount").fill("1.2");
  await expect(page.getByTestId("pay-continue-dex")).toBeEnabled();
  await page.getByTestId("pay-amount").fill("2");
  await expect(page.getByTestId("pay-continue-dex")).toBeDisabled();
  // Swap keeps to that for the payment Send handed over: 3 DASH and 1.24 don't pay 4.
  await page.getByTestId("pay-amount").fill("1.2");
  await page.getByTestId("pay-continue-dex").click();
  await expect(page.getByTestId("dex-sell-confirm")).toBeEnabled();
  await page.getByRole("button", { name: "Amount", exact: true }).click();
  await expect(page.getByTestId("pay-from-auto-balance")).toHaveText("3.00 DASH");
  await page.getByTestId("dex-sell-amount").fill("4");
  await expect(page.getByTestId("dex-sell-next-dest")).toBeDisabled();
  await page.getByTestId("dex-sell-max").click();
  await expect(page.getByTestId("dex-sell-amount")).toHaveValue(/^2\.99/);
  await expect(page.getByTestId("dex-sell-next-dest")).toBeEnabled();
});

test("Review round: external Pay blocks typed amounts above its mixing budget", async ({ page }) => {
  await openExternalPayWithMixing(page);
  await page.getByTestId("pay-from-core").click();
  await page.getByTestId("pay-amount").fill("2");
  await expect(page.getByTestId("pay-continue-dex")).toBeDisabled();
  await expect(page.getByTestId("pay-external-available")).toContainText("1.00 DASH");
  await expect(page.getByTestId("pay-from")).toContainText("1.00 DASH");
  await page.getByTestId("pay-amount").fill("0.5");
  await expect(page.getByTestId("pay-continue-dex")).toBeEnabled();
});

test("Review round: external Pay Max includes the deposit fee in its mixing budget", async ({ page }) => {
  await openExternalPayWithMixing(page);
  await page.getByTestId("pay-from-core").click();
  await page.getByTestId("pay-max").click();
  await expect(page.getByTestId("pay-amount")).toHaveValue("0.999774");
  await expect(page.getByTestId("pay-continue-dex")).toBeEnabled();
  await page.getByTestId("pay-continue-dex").click();
  await expect(page.getByTestId("dex-sell-summary-line")).toContainText("0.999774 DASH");
  await expect(page.getByTestId("dex-sell-confirm")).toBeEnabled();
});

test("Review round: a refused Swap Max leaves a valid typed quote usable", async ({ page }) => {
  await openSwap(page, 300_000_000, 0);
  const amount = page.getByTestId("dex-sell-amount");
  await amount.fill("1");
  const estimate = page.getByTestId("dex-sell-dry-quote");
  await expect(estimate).toContainText("USDC");
  await page.evaluate(() => window.__dwFixture!.fail("dex_sell_max", "none"));
  await page.getByRole("button", { name: "Max", exact: true }).click();
  await expect(page.getByTestId("dex-sell-step1").getByRole("alert")).toBeVisible();
  await expect(estimate).toContainText("USDC");
  await expect(amount).toHaveValue("1");
  const next = page.getByTestId("dex-sell-next-dest");
  await expect(next).toBeEnabled();
  await expect(amount).toHaveAttribute("aria-invalid", "false");
  await next.click();
  await expect(page.getByTestId("dex-sell-address")).toBeVisible();
});

test("Review round: Swap retires an empty Max result when funds confirm with Spend unconfirmed funds off", async ({ page }) => {
  await openSwap(page, 0, reportBalance, false);
  const max = page.getByRole("button", { name: "Max", exact: true });
  const step = page.getByTestId("dex-sell-step1");
  await max.click();
  await expect(step.getByRole("alert")).toContainText("is still confirming");
  await setFunds(page, reportBalance, 0);
  await expect(step.getByText(/Available: 1\.99 DASH/)).toBeVisible();
  await expect(step.getByRole("alert")).toHaveCount(0);
  await max.click();
  await expect(page.getByTestId("dex-sell-amount")).toHaveValue("1.9998061");
});

test("Swap Available excludes pending funds with Spend unconfirmed funds off", async ({ page }) => {
  await openSwap(page, 50_000_000, 149_999_810, false);
  const amount = page.getByTestId("dex-sell-step1");
  await expect(amount.getByText(/Available/)).toContainText("0.50 DASH");
  await expect(amount.getByText(/pending/i)).toContainText("1.49 DASH");
});

test("Swap Max explains why an all-pending balance cannot be spent with Spend unconfirmed funds off", async ({ page }) => {
  await openSwap(page, 0, reportBalance, false);
  await page.getByRole("button", { name: "Max", exact: true }).click();
  await expect(page.getByRole("alert")).toContainText("1.9999981 DASH is still confirming");
  await expect(page.getByTestId("dex-sell-amount")).toHaveValue("");
  await expect(page.getByTestId("dex-sell-next-dest")).toBeDisabled();
});

test("Swap Max uses only spendable coins and the exact deposit fee, then quotes", async ({ page }) => {
  await openSwap(page, 150_000_000, 49_999_810, false);
  await page.getByRole("button", { name: "Max", exact: true }).click();
  await expect(page.getByTestId("dex-sell-amount")).toHaveValue("1.499808");
  await expect(page.getByTestId("dex-sell-dry-quote")).toContainText("USDC");
  await page.getByTestId("dex-sell-next-dest").click();
  await page.getByTestId("dex-sell-address").fill(evm);
  await page.getByTestId("dex-sell-next-review").click();
  await expect(page.getByTestId("dex-sell-confirm")).toBeEnabled();
});

test("Swap Review explains a pending shortfall if coins change after the amount step with Spend unconfirmed funds off", async ({ page }) => {
  await openSwap(page, reportBalance, 0, false);
  await page.getByTestId("dex-sell-amount").fill("1");
  await expect(page.getByTestId("dex-sell-dry-quote")).toContainText("USDC");
  await page.getByTestId("dex-sell-next-dest").click();
  await page.getByTestId("dex-sell-address").fill(evm);
  await page.getByTestId("dex-sell-next-review").click();
  await expect(page.getByTestId("dex-sell-confirm")).toBeEnabled();
  await setFunds(page, 0, reportBalance);
  await expect(page.getByTestId("dex-sell-review").getByRole("alert")).toContainText("1.9999981 DASH is still confirming");
  await expect(page.getByTestId("dex-sell-confirm")).toBeDisabled();
  await setFunds(page, 0, 0);
  await expect(page.getByTestId("dex-sell-review").getByRole("alert")).toContainText("The amount exceeds your balance.");
});

test("Pay distinguishes a pending shortfall from exceeding the balance with Spend unconfirmed funds off", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light"));
  await spendUnconfirmed(page, false);
  await page.getByTestId("sidebar-pay").click();
  await setFunds(page, 50_000_000, 149_999_810);
  await page.getByTestId("pay-address").fill("yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf");
  await sendFromDash(page);
  const amount = page.getByTestId("pay-amount");
  await amount.fill("3");
  await expect(page.getByText("The amount exceeds your balance.", { exact: true }).first()).toBeVisible();
  await amount.fill("1");
  await expect(page.getByText(/1\.4999981 t?DASH is still confirming/).first()).toBeVisible();
});

// Owner ruling 2026-12-12: "core let's you spend unconfirmed; let the user spend unconfirmed".
// As in Dash Core, that is the wallet's own unconfirmed Dash (its change, its unshields).

test("Pay spends a balance that is all the wallet's own Dash still confirming", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("sidebar-pay").click();
  await setFunds(page, 0, reportBalance, true);
  await page.getByTestId("pay-address").fill("yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf");
  await sendFromDash(page);
  await expect(page.getByText(/Available: 1\.99 t?DASH/).first()).toBeVisible();
  const amount = page.getByTestId("pay-amount");
  await amount.fill("0.02");
  await expect(page.getByText(/still confirming/)).toHaveCount(0);
  await expect(page.getByTestId("pay-continue")).toBeEnabled();
  await amount.fill("");
  await page.getByRole("button", { name: "Max", exact: true }).click();
  await expect(amount).toHaveValue(/^1\.9999/);
  await expect(page.getByText(/still confirming/)).toHaveCount(0);
  await expect(page.getByTestId("pay-continue")).toBeEnabled();
});

test("Pay spends confirmed and its own confirming Dash together, and refuses past both", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("sidebar-pay").click();
  await setFunds(page, 50_000_000, 149_999_810, true);
  await page.getByTestId("pay-address").fill("yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf");
  await sendFromDash(page);
  await expect(page.getByText(/Available: 1\.99 t?DASH/).first()).toBeVisible();
  const amount = page.getByTestId("pay-amount");
  await amount.fill("1");
  await expect(page.getByTestId("pay-continue")).toBeEnabled();
  await amount.fill("3");
  await expect(page.getByText("The amount exceeds your balance.", { exact: true }).first()).toBeVisible();
  await expect(page.getByText(/still confirming/)).toHaveCount(0);
});

test("Swap Max spends the wallet's own Dash that is still confirming", async ({ page }) => {
  await openSwap(page, 0, reportBalance, true, true);
  const step = page.getByTestId("dex-sell-step1");
  await expect(step.getByText(/Available: 1\.99 DASH/)).toBeVisible();
  await page.getByRole("button", { name: "Max", exact: true }).click();
  await expect(page.getByTestId("dex-sell-amount")).toHaveValue(/^1\.9998/);
  await expect(step.getByRole("alert")).toHaveCount(0);
});

test("Turning Spend unconfirmed funds off in Settings takes confirming Dash out of Available", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("sidebar-pay").click();
  await setFunds(page, 50_000_000, 149_999_810, true);
  await page.getByTestId("pay-address").fill("yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf");
  await sendFromDash(page);
  await expect(page.getByText(/Available: 1\.99 t?DASH/).first()).toBeVisible();
  await page.getByTestId("sidebar-settings").click();
  const box = page.getByTestId("settings-spend-unconfirmed");
  await expect(box).toBeChecked();
  await expect(page.getByText("Spend unconfirmed funds", { exact: true })).toBeVisible();
  await box.uncheck();
  await expect(box).not.toBeChecked();
  await page.getByTestId("sidebar-pay").click();
  await page.getByTestId("pay-address").fill("yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf");
  await sendFromDash(page);
  await expect(page.getByText(/Available: 0\.50 t?DASH/).first()).toBeVisible();
  await page.getByTestId("pay-amount").fill("1");
  await expect(page.getByText(/1\.4999981 t?DASH is still confirming/).first()).toBeVisible();
});

test("Pay says someone else's payment is still confirming with Spend unconfirmed funds on", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("sidebar-pay").click();
  await setFunds(page, 50_000_000, 149_999_810);
  await page.getByTestId("pay-address").fill("yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf");
  await sendFromDash(page);
  await expect(page.getByText(/Available: 0\.50 t?DASH/).first()).toBeVisible();
  const amount = page.getByTestId("pay-amount");
  await amount.fill("3");
  await expect(page.getByText("The amount exceeds your balance.", { exact: true }).first()).toBeVisible();
  await amount.fill("1");
  await expect(page.getByText(/1\.4999981 t?DASH is still confirming/).first()).toBeVisible();
});

test("Pay Max says a balance that is all someone else's payment is still confirming with Spend unconfirmed funds on", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("sidebar-pay").click();
  await setFunds(page, 0, reportBalance);
  await page.getByTestId("pay-address").fill("yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf");
  await sendFromDash(page);
  await page.getByRole("button", { name: "Max", exact: true }).click();
  await expect(page.getByText(/1\.9999981 t?DASH is still confirming/).first()).toBeVisible();
  await expect(page.getByTestId("pay-amount")).toHaveValue("");
});

test("Swap Max says someone else's payment is still confirming with Spend unconfirmed funds on", async ({ page }) => {
  await openSwap(page, 0, reportBalance);
  await page.getByRole("button", { name: "Max", exact: true }).click();
  await expect(page.getByRole("alert")).toContainText("1.9999981 DASH is still confirming");
  await expect(page.getByTestId("dex-sell-amount")).toHaveValue("");
});

test("Swap Max reports a balance below the selected provider minimum", async ({ page }) => {
  await openSwap(page, 100_000, 0);
  await page.getByRole("button", { name: "Max", exact: true }).click();
  await expect(page.getByRole("alert")).toContainText("The swap minimum is");
  await expect(page.getByTestId("dex-sell-amount")).toHaveValue("");
});

test("an amount of Dash the route does not take names the least and the most it takes", async ({ page }) => {
  await openSwap(page, 20_000_000_000, 0);
  await page.getByTestId("dex-sell-amount").fill("0.001");
  await expect(page.getByRole("alert")).toContainText("The swap minimum is 0.002 DASH.");
  await page.getByTestId("dex-sell-amount").fill("150");
  await expect(page.getByRole("alert")).toContainText("The swap maximum is 100.00 DASH.");
});

for (const rejected of [false, true]) {
  test(`A retired Swap Max ${rejected ? "failure" : "reply"} cannot change a new Sell visit`, async ({ page }) => {
    await openSwap(page, 3_019_698_287, 0);
    const amount = page.getByTestId("dex-sell-amount");
    await expect(page.getByText(/Available: 30\.19 DASH/)).toBeVisible();
    const maxCalls = () => page.evaluate(() => window.__dwFixture!.calls.filter((call) => call === "max_spendable" || call === "dex_sell_max").length);
    const before = await maxCalls();
    const release = await page.evaluateHandle((rejectMax) => {
      const fixture = window.__dwFixture!;
      const commands = ["max_spendable", "dex_sell_max" as Parameters<typeof fixture.hold>[0]] as const;
      const replies = commands.map((command) => {
        if (rejectMax) fixture.fail(command, "none");
        return fixture.hold(command);
      });
      return async () => {
        for (const command of commands) fixture.fail(command, null);
        for (const reply of replies) reply();
        await new Promise<void>((resolve) => requestAnimationFrame(() => requestAnimationFrame(() => resolve())));
      };
    }, rejected);

    await page.getByRole("button", { name: "Max", exact: true }).click();
    await expect.poll(maxCalls).toBeGreaterThan(before);
    await page.getByRole("button", { name: "All swaps", exact: true }).click();
    await page.getByTestId("dex-start-sell").click();
    await amount.fill("1");
    await release.evaluate((reply) => reply());
    await expect(page.getByTestId("dex-sell-dry-quote")).toContainText("USDC");
    await expect(amount).toHaveValue("1");
    await expect(page.getByTestId("dex-sell-step1").getByRole("alert")).toHaveCount(0);
  });
}

test("Pay Max explains an empty spendable balance with Spend unconfirmed funds off", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light"));
  await spendUnconfirmed(page, false);
  await page.getByTestId("sidebar-pay").click();
  await setFunds(page, 0, reportBalance);
  await page.getByTestId("pay-address").fill("yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf");
  await sendFromDash(page);
  await page.getByRole("button", { name: "Max", exact: true }).click();
  await expect(page.getByText(/1\.9999981 t?DASH is still confirming/).first()).toBeVisible();
  await expect(page.getByTestId("pay-amount")).toHaveValue("");
});

test("Pay to an external address uses the same exact Max as Swap", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light", "&network=mainnet"));
  await spendUnconfirmed(page, false);
  await noShielded(page);
  await page.getByTestId("sidebar-pay").click();
  await setFunds(page, 150_000_000, 49_999_810);
  await page.getByTestId("pay-address").fill(evm);
  await expect(page.getByTestId("pay-recipient-note")).toBeVisible();
  await page.getByRole("button", { name: "Max", exact: true }).click();
  await expect(page.getByTestId("pay-amount")).toHaveValue("1.499808");
  await expect(page.getByTestId("pay-continue-dex")).toBeEnabled();
  const select = page.getByTestId("pay-external-evm-select");
  await select.click();
  await page.getByTestId("pay-external-evm-select-ARB.USDC-0XAF88D065E77C8CC2239327C5EDB3A432268E5831").click();
  await expect(page.getByTestId("pay-amount")).toHaveValue("");
  await expect(page.getByTestId("pay-continue-dex")).toBeDisabled();
});

test("Pay to an external address counts every coin, not the ones picked for a Dash address", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light", "&network=mainnet"));
  await page.getByTestId("sidebar-pay").waitFor();
  await noShielded(page);
  await page.getByTestId("sidebar-pay").click();
  await page.getByTestId("pay-address").fill("XNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf");
  await sendFromDash(page);
  const all = await page.getByTestId("pay-from-core-balance").innerText();
  await page.getByTestId("pay-more-options-toggle").click();
  await page.getByTestId("coin-choice-selected").check();
  await page.getByTestId("coin-table").locator("tbody tr").nth(0).locator("input").check();
  await page.getByTestId("coins-done").click();
  await expect(page.getByTestId("pay-from-core-balance")).not.toHaveText(all);
  await page.getByTestId("pay-address").fill(evm);
  await expect(page.getByTestId("pay-recipient-note")).toBeVisible();
  await expect(page.getByTestId("pay-from-core-balance")).toHaveText(all);
});

for (const route of ["coreToPlatform", "coreToShielded"] as const) {
  test(`Transfer ${route} explains a pending shortfall and Max only takes eligible coins`, async ({ page }) => {
    await page.goto(fixtureUrl("funded", "light"));
    await page.getByTestId("sidebar-pay").waitFor();
    await setFunds(page, 50_000_000, 149_999_810);
    await openTransfer(page, route);
    await page.getByTestId("transfer-amount").fill("1");
    await expect(page.getByTestId("transfer-fee")).toContainText("1.49");
    await expect(page.getByTestId("transfer-fee")).toContainText("is still confirming");
    await page.getByTestId("transfer-max").click();
    await expect(page.getByTestId("transfer-amount")).toHaveValue(/^0\.49/);
  });
}

test("Swap Max caps the amount at a provider maximum", async ({ page }) => {
  await openSwap(page, 150 * 100_000_000, 0);
  await page.getByRole("button", { name: "Max", exact: true }).click();
  await expect(page.getByTestId("dex-sell-amount")).toHaveValue("100");
  await expect(page.getByTestId("dex-sell-dry-quote")).toContainText("USDC");
  await expect(page.getByTestId("dex-sell-next-dest")).toBeEnabled();
});

test("Maya Max leaves the exact fee for a memo-bearing deposit", async ({ page }) => {
  await openSwap(page, reportBalance, 0);
  await chooseCoin(page, "dex-asset-MAYA.CACAO", "cacao");
  await page.getByRole("button", { name: "Max", exact: true }).click();
  await expect(page.getByTestId("dex-sell-dry-quote")).toContainText("Maya Protocol");
  const amount = Number(await page.getByTestId("dex-sell-amount").inputValue());
  await page.getByTestId("dex-sell-next-dest").click();
  await page.getByTestId("dex-sell-address").fill("maya1qqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqq4n8gyj");
  await page.getByTestId("dex-sell-next-review").click();
  const review = page.getByTestId("dex-sell-review");
  const memo = await review.locator(".dex-mono").filter({ hasText: /^=:/ }).innerText();
  expect(reportBalance - Math.round(amount * 100_000_000)).toBe(100 * (192 + memo.length + (memo.length > 75 ? 12 : 11)));
  await expect(page.getByTestId("dex-sell-confirm")).toBeEnabled();
});

test("A late Pay Max cannot replace an amount typed while it was loading", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("sidebar-pay").click();
  await page.getByTestId("pay-address").fill("yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf");
  await sendFromDash(page);
  await expect(page.getByText(/Available: 30/)).toBeVisible();
  const called = () => page.evaluate(() => window.__dwFixture!.calls.filter((call) => call === "max_spendable").length);
  const calls = await called();
  await page.evaluate(() => {
    (window as Window & { releaseMax?: () => void }).releaseMax = window.__dwFixture!.hold("max_spendable");
  });
  await page.getByTestId("pay-max").click();
  await expect.poll(called).toBeGreaterThan(calls);
  await page.getByTestId("pay-amount").fill("1");
  await page.evaluate(() => (window as Window & { releaseMax?: () => void }).releaseMax!());
  await expect(page.getByTestId("pay-continue")).toBeEnabled();
  await expect(page.getByTestId("pay-amount")).toHaveValue("1");
});

test("CoinJoin Max stays within the shared target while another wallet mixes", async ({ page }) => {
  await page.goto(fixtureUrl("two-wallets", "light"));
  await page.getByRole("button", { name: "CoinJoin", exact: true }).waitFor();
  await page.evaluate(() => {
    const { world, emit } = window.__dwFixture!;
    world.coinjoin.settings.enabled = true;
    world.coinjoin.settings.targetAmountDash = 2;
    emit({ kind: "coinJoin", network: world.launch.network.dirName, walletId: world.wallets[0].summary.walletId });
    const other = world.wallets[1]!;
    world.coinjoin.mixers[other.summary.walletId] = {
      state: "mixing",
      stopReason: null,
      status: { kind: "idle" },
      progress: { overallPercent: 0, denominatedPercent: 0, partiallyMixedPercent: 0, mixedPercent: 0, averageRounds: 0 },
      sessions: [],
      queueSize: 0,
    };
  });
  await page.getByRole("button", { name: "CoinJoin", exact: true }).click();
  const amount = page.getByTestId("mix-amount-amount");
  await amount.fill("3");
  await expect(page.getByTestId("mix-amount-line")).toContainText("Another wallet is mixing");
  await page.getByTestId("mix-amount-max").click();
  await expect(amount).toHaveValue("2.00");
  await expect(page.getByTestId("mix-amount-start")).toBeEnabled();
});

test("Transfer to Mixing Max explains when the balance is below the minimum", async ({ page }) => {
  await page.goto(fixtureUrl("coinjoin-enabled", "light"));
  await page.getByRole("button", { name: "CoinJoin", exact: true }).waitFor();
  await setFunds(page, 100_000, 0);
  await openTransfer(page, "coreToMixing");
  await page.getByTestId("mix-amount-max").click();
  await expect(page.getByTestId("mix-amount-line")).toContainText("You need at least");
  await expect(page.getByTestId("mix-amount-amount")).toHaveValue("");
});

test("Transfer to Mixing distinguishes pending funds from mixable funds", async ({ page }) => {
  await page.goto(fixtureUrl("coinjoin-enabled", "light"));
  await page.getByRole("button", { name: "CoinJoin", exact: true }).waitFor();
  await setFunds(page, 50_000_000, 199_999_810);
  await openTransfer(page, "coreToMixing");
  await page.getByTestId("mix-amount-amount").fill("2");
  await expect(page.getByTestId("mix-amount-line")).toContainText("1.99 tDASH is still confirming");
  await expect(page.getByTestId("mix-amount-start")).toBeDisabled();
});
