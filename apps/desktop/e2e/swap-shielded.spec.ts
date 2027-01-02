import { expect, test, type Page } from "@playwright/test";
import { FIXTURE_PASSPHRASE } from "../src/fixture/scenarios";
import { seriousAxeViolations } from "./axe";
import { fixtureUrl, FUNCTIONAL_THEMES, type Theme } from "./helpers";
import { expectLanguagesFit } from "./languageFit";

// A swap's deposit and a merchant's payment request paid by a wallet whose Dash wallet falls short and
// whose Shielded balance covers it, as a gift card is (gift-shielded.spec.ts): the usual review and one
// Send. Underneath, what is missing moves to the wallet's own Dash wallet first, so the provider or the
// merchant gets an ordinary Dash payment.

const BTC = "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4";
const AUTH = ["authorize", "authorize_set"];
/** The fixture's Shielded balance: 1.25 DASH. */
const SHIELDED = 125_000_000;

/** The Dash wallet holds `duffs` it can spend (none: nothing at all); the Shielded balance stays. */
async function dashWalletHolds(page: Page, duffs: number) {
  await page.evaluate((duffs) => {
    const f = window.__dwFixture!;
    const w = f.world.wallets[0];
    w.coins = w.coins.map((c, i) => (i === 0 && duffs > 0 ? { ...c, amount: duffs, spendable: true, reserved: false, userLocked: false } : { ...c, spendable: false }));
    f.emit({ kind: "balances", network: f.world.launch.network.dirName, walletId: w.summary.walletId, balances: null });
  }, duffs);
}

/** What the move brought reaches the Dash wallet, at the address it paid: the wallet's own coin, in no block yet. */
async function reaches(page: Page, duffs: number) {
  await page.evaluate((duffs) => {
    const f = window.__dwFixture!;
    const w = f.world.wallets[0];
    const address = f.world.pending.shielded!.activity[0].counterparty!;
    const txid = "5d".repeat(32);
    const unconfirmed = w.rows.find((r) => r.status.kind === "unconfirmed")!;
    w.coins = [
      ...w.coins,
      { ...w.coins[0], outpoint: { txid, vout: 0 }, address, amount: duffs, confirmations: 0, blockHeight: null, instantLocked: false, chainLocked: false, isChange: false, spendable: true, reserved: false, userLocked: false },
    ];
    w.rows.unshift({ ...unconfirmed, txid, txType: "platformTransfer", category: "platform", amount: duffs, label: null });
    for (const p of f.world.pending.shielded!.purchases ?? []) p.arrived = true;
    f.emit({ kind: "balances", network: f.world.launch.network.dirName, walletId: w.summary.walletId, balances: null });
  }, duffs);
}

const made = (page: Page, of: string[]) => page.evaluate((of) => window.__dwFixture!.calls.filter((c) => of.includes(c)), of);

/** The change coins this wallet's payments made. */
const changeMade = (page: Page) =>
  page.evaluate(() => {
    const { coins } = window.__dwFixture!.world.wallets[0];
    const sent = Object.values(window.__dwFixture!.world.send.sent);
    return coins.filter((c) => sent.some((s) => s.change?.txid === c.outpoint.txid && s.change.vout === c.outpoint.vout)).map((c) => c.amount);
  });

const withdrawn = (page: Page) => page.evaluate(() => window.__dwFixture!.world.pending.shielded!.activity[0]);

async function confirm(page: Page) {
  await expect(page.getByTestId("pay-confirm")).toBeVisible();
  const passphrase = page.getByTestId("pay-confirm-passphrase");
  if (await passphrase.isVisible()) await passphrase.fill("demo");
  await page.getByTestId("pay-confirm-send").click();
}

/** Mainnet, on Swap's amount step, the Dash wallet holding `duffs`. */
async function sell(page: Page, theme: Theme, duffs: number) {
  await page.goto(fixtureUrl("funded", theme, "&network=mainnet"));
  await expect(page.getByTestId("sidebar-home")).toBeVisible();
  await dashWalletHolds(page, duffs);
  await page.getByTestId("sidebar-swap").click();
  await page.getByTestId("dex-start-sell").click();
}

/** This wallet's scan of the chain is `behind` blocks short of the tip, or done (0). */
const scanBehind = (page: Page, behind: number) =>
  page.evaluate((behind) => {
    const { world, emit } = window.__dwFixture!;
    world.wallets[0].scanHeight = world.sync.tipHeight! - behind;
    emit({ kind: "sync", network: world.launch.network.dirName, status: world.sync });
  }, behind);

const SYNCING = "The wallet is still syncing. Try again once it has finished.";

const pick = (page: Page, source: "auto" | "shielded" | "core") => page.getByTestId(`pay-from-${source}`).click();

/** What the Dash wallet can still spend, coin by coin. */
const left = (page: Page) => page.evaluate(() => window.__dwFixture!.world.wallets[0].coins.filter((c) => c.spendable && !c.reserved).map((c) => c.amount));

async function toReview(page: Page) {
  await page.getByTestId("dex-sell-next-dest").click();
  await page.getByTestId("dex-sell-address").fill(BTC);
  await page.getByTestId("dex-sell-next-review").click();
  await expect(page.getByTestId("dex-sell-confirm")).toBeEnabled();
}

for (const theme of FUNCTIONAL_THEMES) {
  test(`a wallet with only a Shielded balance swaps as any other: one review, one Send (${theme})`, async ({ page }) => {
    await sell(page, theme, 0);
    await expect(page.getByTestId("dex-sell-external-available")).toContainText("1.24");
    await page.getByTestId("dex-sell-amount").fill("0.5");
    await expect(page.getByTestId("dex-sell-step1").locator(".form-problem")).toHaveCount(0);
    await toReview(page);
    await page.getByTestId("dex-sell-confirm").click();

    // The fee holds what the move costs and the 200,000 duffs moved for the deposit's own.
    await expect(page.getByTestId("pay-confirm-amount")).toContainText("0.5");
    await expect(page.getByTestId("pay-confirm-fee")).toContainText("0.0047");
    expect(await made(page, ["unshield_to_core", ...AUTH])).toEqual([]);
    await confirm(page);
    await expect.poll(() => made(page, ["unshield_to_core", ...AUTH])).toEqual(["authorize_set", "unshield_to_core"]);
    await expect(page.getByTestId("pay-sending-steps")).toContainText("Usually takes less than a minute.");
    expect(await withdrawn(page)).toMatchObject({ kind: "withdrawal", credits: "50200000000" });
    expect(await made(page, ["dex_sell_broadcast"])).toEqual([]);

    await reaches(page, 50_200_000);
    await expect.poll(() => made(page, [...AUTH, "unshield_to_core", "dex_sell_broadcast"]), { timeout: 15_000 }).toEqual(["authorize_set", "unshield_to_core", "dex_sell_broadcast"]);
    await expect(page.getByTestId("pay-confirm")).toHaveCount(0);
    expect(await changeMade(page)).toEqual([]);
  });
}

test("left to the wallet, Shielded pays before a Dash wallet that could, with none of its coins", async ({ page }) => {
  await sell(page, "light", 60_000_000);
  await page.getByTestId("dex-sell-amount").fill("0.5");
  await expect(page.getByTestId("pay-from-auto").locator("input")).toBeChecked();
  await expect(page.getByTestId("pay-from-auto-detail")).toHaveText("Comes from your Shielded balance.");
  await toReview(page);
  await expect(page.getByTestId("dex-sell-from")).toContainText("Shielded balance");
  await page.getByTestId("dex-sell-confirm").click();
  await expect(page.getByTestId("pay-confirm-using")).toContainText("Shielded balance");
  await confirm(page);
  await expect.poll(() => withdrawn(page)).toMatchObject({ kind: "withdrawal", credits: "50200000000" });
  await reaches(page, 50_200_000);
  await expect.poll(() => made(page, ["dex_sell_broadcast"]), { timeout: 15_000 }).toHaveLength(1);
  // What it brought went, and the Dash wallet's own coin is still there.
  expect(await left(page)).toEqual([60_000_000]);
  expect(await changeMade(page)).toEqual([]);
});

test("the Dash wallet, picked, pays alone and nothing leaves Shielded", async ({ page }) => {
  await sell(page, "light", 60_000_000);
  await page.getByTestId("dex-sell-amount").fill("0.5");
  await pick(page, "core");
  await expect(page.getByTestId("dex-sell-external-available")).toContainText("0.60 DASH");
  await toReview(page);
  await page.getByTestId("dex-sell-confirm").click();
  await expect(page.getByTestId("pay-confirm-fee")).toContainText("0.000226");
  await expect(page.getByTestId("pay-confirm-using")).toContainText("Dash wallet");
  await confirm(page);
  await expect.poll(() => made(page, ["dex_sell_broadcast"]), { timeout: 15_000 }).toHaveLength(1);
  expect(await made(page, ["unshield_to_core", ...AUTH])).toEqual(["authorize"]);
});

test("a balance picked refuses more than it holds, whatever the other one has", async ({ page }) => {
  await sell(page, "light", 60_000_000);
  await page.getByTestId("dex-sell-amount").fill("1.1");
  await expect(page.getByTestId("dex-sell-next-dest")).toBeEnabled();
  await pick(page, "core");
  await expect(page.getByTestId("dex-sell-next-dest")).toBeDisabled();
  await pick(page, "shielded");
  await expect(page.getByTestId("dex-sell-next-dest")).toBeEnabled();
  await page.getByTestId("dex-sell-amount").fill("1.4");
  await expect(page.getByTestId("dex-sell-next-dest")).toBeDisabled();
  await pick(page, "auto");
  await expect(page.getByTestId("dex-sell-next-dest")).toBeEnabled();
  await expect(page.getByTestId("pay-from-auto-detail")).toHaveText("Comes from your Shielded balance and Dash wallet.");
});

test("a swap neither balance pays alone takes both, only the rest from Shielded", async ({ page }) => {
  await sell(page, "light", 60_000_000);
  await page.getByTestId("dex-sell-amount").fill("1.5");
  await toReview(page);
  await page.getByTestId("dex-sell-confirm").click();
  await expect(page.getByTestId("pay-confirm-using")).toContainText("Dash wallet and Shielded balance");
  await confirm(page);
  await expect.poll(() => withdrawn(page)).toMatchObject({ kind: "withdrawal", credits: "90200000000" });
  await reaches(page, 90_200_000);
  await expect.poll(() => made(page, ["dex_sell_broadcast"]), { timeout: 15_000 }).toHaveLength(1);
  expect(await changeMade(page)).toEqual([]);
});

for (const source of ["shielded", "core"] as const) {
  test(`Max is the picked balance's, and pays (${source})`, async ({ page }) => {
    await sell(page, "light", 20_000_000);
    await pick(page, source);
    await page.getByTestId("dex-sell-max").click();
    await expect(page.getByTestId("dex-sell-amount")).not.toHaveValue("");
    const typed = Math.round(Number(await page.getByTestId("dex-sell-amount").inputValue()) * 1e8);
    if (source === "core") expect(typed).toBe(20_000_000 - 19_200);
    else expect(typed).toBeGreaterThan(SHIELDED - 1_000_000);
    expect(typed).toBeLessThan(source === "core" ? 20_000_000 : SHIELDED);
    await toReview(page);
    await page.getByTestId("dex-sell-confirm").click();
    await confirm(page);
    if (source === "shielded") {
      await expect.poll(() => made(page, ["unshield_to_core"])).toHaveLength(1);
      await reaches(page, typed + 200_000);
    }
    await expect.poll(() => made(page, ["dex_sell_broadcast"]), { timeout: 15_000 }).toHaveLength(1);
    expect(await left(page)).toEqual(source === "core" ? [] : [20_000_000]);
  });
}

test("Max swaps the Dash wallet and Shielded together, and pays", async ({ page }) => {
  await sell(page, "light", 20_000_000);
  await page.getByTestId("dex-sell-max").click();
  await expect(page.getByTestId("dex-sell-amount")).not.toHaveValue("");
  const typed = Math.round(Number(await page.getByTestId("dex-sell-amount").inputValue()) * 1e8);
  expect(typed).toBeGreaterThan(20_000_000 + SHIELDED - 1_000_000);
  expect(typed).toBeLessThan(20_000_000 + SHIELDED);
  await toReview(page);
  await page.getByTestId("dex-sell-confirm").click();
  await confirm(page);
  await expect.poll(() => made(page, ["unshield_to_core"])).toHaveLength(1);
  await reaches(page, typed - 20_000_000 + 200_000);
  await expect.poll(() => made(page, ["dex_sell_broadcast"]), { timeout: 15_000 }).toHaveLength(1);
});

test("Max pays from Shielded past a coin too small to send", async ({ page }) => {
  await sell(page, "light", 500);
  await page.getByTestId("dex-sell-max").click();
  await expect(page.getByTestId("dex-sell-amount")).toHaveValue(/^1\.24/);
  await toReview(page);
});

test("a payment request opened before Shielded was read can be paid once it is", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("hero").waitFor();
  await dashWalletHolds(page, 0);
  const shieldedHolds = (credits: string) =>
    page.evaluate((credits) => {
      const f = window.__dwFixture!;
      f.world.pending.shielded!.balance = credits;
      f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } } as never);
    }, credits);
  await shieldedHolds("0");
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "openUri" }));
  await page.getByTestId("open-uri-input").fill("dash:?r=https://shop.example/pr/1042");
  await page.getByTestId("open-uri-open").click();
  await expect(page.getByTestId("pay-request").locator(".form-problem")).toBeVisible();
  await expect(page.getByTestId("pay-request-review")).toBeDisabled();
  await shieldedHolds("125000000000");
  await expect(page.getByTestId("pay-request-review")).toBeEnabled();
  await expect(page.getByTestId("pay-request").locator(".form-problem")).toHaveCount(0);
});

test("a payment request neither balance can pay is refused once, not estimated over and over", async ({ page }) => {
  // An engine that takes a moment, so that the page draws while an estimate runs.
  await page.goto(fixtureUrl("funded", "light", "&delay=20"));
  await page.getByTestId("hero").waitFor();
  await dashWalletHolds(page, 0);
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    f.world.pending.shielded!.balance = "0";
    f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } } as never);
  });
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "openUri" }));
  await page.getByTestId("open-uri-input").fill("dash:?r=https://shop.example/pr/1042");
  await page.getByTestId("open-uri-open").click();
  await expect(page.getByTestId("pay-request").locator(".form-problem")).toBeVisible();
  await page.waitForTimeout(1_000);
  const settled = (await made(page, ["draft_estimate"])).length;
  expect(settled).toBeLessThanOrEqual(4);
  await page.waitForTimeout(1_500);
  expect(await made(page, ["draft_estimate"])).toHaveLength(settled);
  await expect(page.getByTestId("pay-request").locator(".form-problem")).toBeVisible();
});

test("a swap takes from Shielded only once a restored wallet's first scan is done", async ({ page }) => {
  await sell(page, "light", 20_000_000);
  await scanBehind(page, 2_000);
  await page.getByTestId("dex-sell-amount").fill("0.5");
  await expect(page.getByTestId("dex-sell-step1").locator(".field-error")).toHaveText(AT_START);
  await expect(page.getByTestId("dex-sell-next-dest")).toBeDisabled();
  await expect(page.getByTestId("pay-from-shielded")).toHaveAttribute("data-blocked");
  await expect(page.getByTestId("pay-from-shielded-reason")).toHaveText(SYNCING);
  // Picked, its tile alone says so.
  await pick(page, "shielded");
  await expect(page.getByTestId("dex-sell-step1").getByText(SYNCING)).toHaveCount(1);
  await expect(page.getByTestId("dex-sell-next-dest")).toBeDisabled();
  await expect(page.getByTestId("dex-sell-external-available")).toHaveCount(0);
  // Picked, the Dash wallet pays what it holds.
  await pick(page, "core");
  await page.getByTestId("dex-sell-amount").fill("0.1");
  await expect(page.getByTestId("dex-sell-next-dest")).toBeEnabled();
  await pick(page, "auto");
  await expect(page.getByTestId("dex-sell-step1").locator(".field-error")).toHaveText(AT_START);
  await expect(page.getByTestId("dex-sell-next-dest")).toBeDisabled();
  await page.getByTestId("dex-sell-amount").fill("0.5");
  await scanBehind(page, 0);
  await expect(page.getByTestId("dex-sell-next-dest")).toBeEnabled();
  await expect(page.getByTestId("dex-sell-step1").locator(".field-error")).toHaveCount(0);
  await expect(page.getByTestId("pay-from-shielded")).not.toHaveAttribute("data-blocked");
  await toReview(page);
});

test("with too little in Shielded, the Dash wallet pays a swap during a restored wallet's first scan", async ({ page }) => {
  await sell(page, "light", 60_000_000);
  await shieldedIs(page, { balance: "10000000000" });
  await scanBehind(page, 2_000);
  await page.getByTestId("dex-sell-amount").fill("0.5");
  await expect(page.getByTestId("pay-from-auto-detail")).toHaveText("Comes from your Dash wallet.");
  await toReview(page);
  await expect(page.getByTestId("dex-sell-from")).toContainText("Dash wallet");
});

test("Send says the same of an outside address while a restored wallet's first scan runs", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light", "&network=mainnet"));
  await expect(page.getByTestId("sidebar-home")).toBeVisible();
  await dashWalletHolds(page, 20_000_000);
  await scanBehind(page, 2_000);
  await page.getByTestId("sidebar-pay").click();
  await page.getByTestId("pay-address").fill(BTC);
  await page.getByTestId("pay-amount").fill("0.5");
  const next = page.getByTestId("pay-continue-dex");
  await expect(next).toBeDisabled();
  await expect(page.getByText(AT_START).first()).toBeVisible();
  await pick(page, "shielded");
  await expect(page.getByTestId("pay-from-shielded-reason")).toHaveText(SYNCING);
  await expect(page.getByText("Amount exceeds your spendable balance.")).toHaveCount(0);
  await expect(next).toBeDisabled();
  await scanBehind(page, 0);
  await expect(next).toBeEnabled();
  await expect(page.getByText(SYNCING)).toHaveCount(0);
});

test("a payment request waits for a restored wallet's first scan, then is paid from Shielded", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("hero").waitFor();
  await dashWalletHolds(page, 0);
  await scanBehind(page, 2_000);
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "openUri" }));
  await page.getByTestId("open-uri-input").fill("dash:?r=https://shop.example/pr/1042");
  await page.getByTestId("open-uri-open").click();
  await expect(page.getByTestId("pay-request").locator(".form-problem")).toHaveText(AT_START);
  await expect(page.getByTestId("pay-request-review")).toBeDisabled();
  await scanBehind(page, 0);
  await expect(page.getByTestId("pay-request-review")).toBeEnabled();
  await expect(page.getByTestId("pay-request").locator(".form-problem")).toHaveCount(0);
});

for (const source of ["shielded", "auto"] as const) {
  test(`the form takes what Max fills and refuses more, before Review (${source})`, async ({ page }) => {
    await sell(page, "light", 20_000_000);
    await pick(page, source);
    await page.getByTestId("dex-sell-max").click();
    await expect(page.getByTestId("dex-sell-amount")).not.toHaveValue("");
    const max = Math.round(Number(await page.getByTestId("dex-sell-amount").inputValue()) * 1e8);
    await page.getByTestId("dex-sell-amount").fill(((max + 50_000) / 1e8).toFixed(8));
    // What is still confirming in the Dash wallet can help a payment it takes part in, never one from Shielded alone.
    await expect(page.getByTestId("dex-sell-step1").locator(".field-error")).toHaveText(source === "shielded" ? "More than your available balance." : "0.20 DASH is still confirming. Try again in a few minutes.");
    await expect(page.getByTestId("dex-sell-next-dest")).toBeDisabled();
    await page.getByTestId("dex-sell-amount").fill((max / 1e8).toFixed(8));
    await expect(page.getByTestId("dex-sell-next-dest")).toBeEnabled();
    await toReview(page);
  });
}

test("an amount neither balance covers is refused where it is typed", async ({ page }) => {
  await sell(page, "light", 20_000_000);
  await page.getByTestId("dex-sell-amount").fill("3");
  await expect(page.getByTestId("dex-sell-step1")).toContainText("More than your available balance.");
  await expect(page.getByTestId("dex-sell-next-dest")).toBeDisabled();
});

test("Send hands an outside address over to Swap with an amount only Shielded covers", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light", "&network=mainnet"));
  await expect(page.getByTestId("sidebar-home")).toBeVisible();
  await dashWalletHolds(page, 0);
  await page.getByTestId("sidebar-pay").click();
  await page.getByTestId("pay-address").fill(BTC);
  // From offers each balance with what it holds, and the wallet's own choice says which it takes.
  await expect(page.getByTestId("pay-external-available")).toContainText("1.24 DASH");
  await expect(page.getByTestId("pay-from-auto-balance")).toHaveText("1.24 DASH");
  await expect(page.getByTestId("pay-from-shielded-balance")).toHaveText("1.24 DASH");
  await expect(page.getByTestId("pay-from-core-balance")).toHaveText("0.00 DASH");
  await page.getByTestId("pay-amount").fill("0.5");
  await expect(page.getByTestId("pay-from-auto-detail")).toHaveText("Comes from your Shielded balance.");
  await pick(page, "core");
  await expect(page.getByTestId("pay-continue-dex")).toBeDisabled();
  await pick(page, "shielded");
  await page.getByTestId("pay-continue-dex").click();
  await expect(page.getByTestId("dex-sell-flow")).toBeVisible();
  await expect(page.getByTestId("dex-sell-confirm")).toBeEnabled();
  // The pick goes along.
  await expect(page.getByTestId("dex-sell-from")).toContainText("Shielded balance");
  await page.getByRole("button", { name: "Amount", exact: true }).click();
  await expect(page.getByTestId("pay-from-shielded").locator("input")).toBeChecked();
});

test("a swap whose Dash came too late says so in a swap's words", async ({ page }) => {
  await page.clock.install();
  await sell(page, "light", 0);
  await page.getByTestId("dex-sell-amount").fill("0.5");
  await page.clock.fastForward(1_000);
  await toReview(page);
  await page.getByTestId("dex-sell-confirm").click();
  await page.clock.fastForward(1_000);
  await confirm(page);
  await expect.poll(() => made(page, ["unshield_to_core"])).toEqual(["unshield_to_core"]);
  await page.clock.fastForward(11 * 60_000);
  await expect(page.getByTestId("pay-result")).toContainText("The payment could not be sent in time. Nothing was swapped. What moved from your Shielded balance is in your Dash wallet now, or on its way there. Review the swap again to send it.");
  expect(await made(page, ["dex_sell_broadcast"])).toEqual([]);
});

test("a payment refused after its Dash moved says where the Dash is, and the next one spends it", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("hero").waitFor();
  await dashWalletHolds(page, 0);
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "openUri" }));
  await page.getByTestId("open-uri-input").fill("dash:?r=https://shop.example/pr/1042");
  await page.getByTestId("open-uri-open").click();
  await page.getByTestId("pay-request-review").click();
  await page.evaluate(() => window.__dwFixture!.fail("draft_prepare", "none"));
  await confirm(page);
  await expect.poll(() => made(page, ["unshield_to_core"])).toHaveLength(1);
  await reaches(page, 15_200_000);
  await expect(page.getByTestId("pay-result")).toContainText("Nothing was paid. What moved from your Shielded balance is in your Dash wallet now, or on its way there. Review the payment again to send it.", { timeout: 15_000 });
  await page.evaluate(() => window.__dwFixture!.fail("draft_prepare", null));
  await page.getByTestId("pay-result").getByRole("button", { name: "Back to payment" }).click();
  await page.getByTestId("pay-request-review").click();
  await expect(page.getByTestId("pay-confirm-fee")).toContainText("0.002");
  await confirm(page);
  await expect(page.getByTestId("pay-result-sent")).toBeVisible({ timeout: 15_000 });
  expect(await made(page, ["unshield_to_core"])).toHaveLength(1);
});

/** Send, a Bitcoin address entered, with nothing in the Dash wallet. */
async function sendOutside(page: Page) {
  await page.goto(fixtureUrl("funded", "light", "&network=mainnet"));
  await expect(page.getByTestId("sidebar-home")).toBeVisible();
  await dashWalletHolds(page, 0);
  await page.getByTestId("sidebar-pay").click();
  await page.getByTestId("pay-address").fill(BTC);
  await expect(page.getByTestId("pay-continue-dex")).toBeVisible();
  await expect(page.getByTestId("pay-from-auto-balance")).toHaveText("1.24 DASH");
}

test("on Send, a refused Max goes with the balance it was asked of", async ({ page }) => {
  await sendOutside(page);
  await page.getByTestId("pay-amount").fill("0.5");
  await pick(page, "core");
  await page.getByTestId("pay-max").click();
  await expect(page.locator("main")).toContainText("is still confirming");
  await pick(page, "shielded");
  await expect(page.getByTestId("pay-continue-dex")).toBeEnabled();
});

test("on Send, a balance picked before the address of another chain is entered stays picked", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light", "&network=mainnet"));
  await expect(page.getByTestId("sidebar-home")).toBeVisible();
  await page.getByTestId("sidebar-pay").click();
  await pick(page, "core");
  await page.getByTestId("pay-address").fill(BTC);
  await page.getByTestId("pay-amount").fill("0.5");
  await expect(page.getByTestId("pay-continue-dex")).toBeEnabled();
  await expect(page.getByTestId("pay-from-core").locator("input")).toBeChecked();
});

test("on Send, the payment after one handed to Swap starts on any balance again", async ({ page }) => {
  await sendOutside(page);
  await page.getByTestId("pay-amount").fill("0.5");
  await pick(page, "shielded");
  await page.getByTestId("pay-continue-dex").click();
  await expect(page.getByTestId("dex-sell-confirm")).toBeEnabled();
  await page.getByTestId("sidebar-pay").click();
  await page.getByTestId("pay-address").fill(BTC);
  await expect(page.getByTestId("pay-from-auto").locator("input")).toBeChecked();
});

test("a merchant's payment request is paid from a wallet with only a Shielded balance", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("hero").waitFor();
  await dashWalletHolds(page, 0);
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "openUri" }));
  await page.getByTestId("open-uri-input").fill("dash:?r=https://shop.example/pr/1042");
  await page.getByTestId("open-uri-open").click();
  await expect(page.getByTestId("pay-request-total")).toContainText("0.15");
  await page.getByTestId("pay-request-review").click();
  await confirm(page);
  await expect.poll(() => withdrawn(page)).toMatchObject({ kind: "withdrawal", credits: "15200000000" });
  expect(await made(page, ["bip70_broadcast"])).toEqual([]);
  await reaches(page, 15_200_000);
  await expect(page.getByTestId("pay-result-sent")).toBeVisible({ timeout: 15_000 });
  expect(await made(page, [...AUTH, "unshield_to_core", "bip70_broadcast"])).toEqual(["authorize_set", "unshield_to_core", "bip70_broadcast"]);
  expect(await changeMade(page)).toEqual([]);
});

test("a payment request is paid from the balance picked", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("hero").waitFor();
  await dashWalletHolds(page, 60_000_000);
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "openUri" }));
  await page.getByTestId("open-uri-input").fill("dash:?r=https://shop.example/pr/1042");
  await page.getByTestId("open-uri-open").click();
  await expect(page.getByTestId("pay-from-auto-detail")).toHaveText("Comes from your Shielded balance.");
  await pick(page, "core");
  await page.getByTestId("pay-request-review").click();
  await expect(page.getByTestId("pay-confirm-using")).toContainText("Dash wallet");
  await expect(page.getByTestId("pay-confirm-fee")).toContainText("0.000226");
  await confirm(page);
  await expect(page.getByTestId("pay-result-sent")).toBeVisible({ timeout: 15_000 });
  expect(await made(page, ["unshield_to_core", ...AUTH])).toEqual(["authorize"]);
});

/** The wallet locks by itself, and is unlocked again. */
async function lockAndUnlock(page: Page) {
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    f.world.lock = { ...f.world.lock, encrypted: true, state: "locked" };
    f.emit({ kind: "vaultLockState", network: f.world.launch.network.dirName, state: "locked" });
  });
  await expect(page.getByTestId("lock-field")).toBeVisible();
  await expect(page.getByTestId("pay-result")).toHaveCount(0);
  await page.getByTestId("lock-field").fill(FIXTURE_PASSPHRASE);
  await page.getByTestId("lock-field").press("Enter");
  await expect(page.getByTestId("lock-screen")).toHaveCount(0);
}

const SWAP_UNSENT = "Nothing was swapped. What moved from your Shielded balance is in your Dash wallet now, or on its way there. Review the swap again to send it.";
const REQUEST_UNSENT = "Nothing was paid. What moved from your Shielded balance is in your Dash wallet now, or on its way there. Review the payment again to send it.";

for (const theme of FUNCTIONAL_THEMES) {
  test(`a swap a lock cut short says so after the unlock, and the next one spends the Dash that moved (${theme})`, async ({ page }) => {
    await sell(page, theme, 0);
    await page.getByTestId("dex-sell-amount").fill("0.5");
    await toReview(page);
    await page.getByTestId("dex-sell-confirm").click();
    await confirm(page);
    await expect.poll(() => made(page, ["unshield_to_core"])).toHaveLength(1);
    await expect(page.getByTestId("pay-confirm")).toContainText("Sending…");
    await lockAndUnlock(page);
    const result = page.getByTestId("pay-result");
    await expect(result).toContainText("Payment not sent");
    await expect(page.getByTestId("pay-result-text")).toHaveText(SWAP_UNSENT);
    await expect(page.getByTestId("pay-result-back")).toHaveText("Close");
    await page.getByTestId("pay-result-back").click();
    await expect(result).toHaveCount(0);
    await reaches(page, 50_200_000);

    await page.getByTestId("sidebar-swap").click();
    await page.getByTestId("dex-start-sell").click();
    await page.getByTestId("dex-sell-amount").fill("0.5");
    await toReview(page);
    await page.getByTestId("dex-sell-confirm").click();
    // The deposit's own fee, and no move's.
    await expect(page.getByTestId("pay-confirm-fee")).toContainText("0.002");
    await confirm(page);
    await expect.poll(() => made(page, ["dex_sell_broadcast"]), { timeout: 15_000 }).toHaveLength(1);
    expect(await made(page, ["unshield_to_core"])).toHaveLength(1);
    await expect(result).toHaveCount(0);
  });
}

test("a payment request a lock cut short says so after the unlock, once", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("hero").waitFor();
  await dashWalletHolds(page, 0);
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "openUri" }));
  await page.getByTestId("open-uri-input").fill("dash:?r=https://shop.example/pr/1042");
  await page.getByTestId("open-uri-open").click();
  await page.getByTestId("pay-request-review").click();
  await confirm(page);
  await expect.poll(() => made(page, ["unshield_to_core"])).toHaveLength(1);
  await lockAndUnlock(page);
  await expect(page.getByTestId("pay-result-text")).toHaveText(REQUEST_UNSENT);
  // Locked again with it unread: said again, not lost.
  await lockAndUnlock(page);
  await expect(page.getByTestId("pay-result-text")).toHaveText(REQUEST_UNSENT);
  await page.getByTestId("pay-result-back").click();
  await expect(page.getByTestId("pay-result")).toHaveCount(0);
  await reaches(page, 15_200_000);
  await page.getByTestId("pay-request-review").click();
  await expect(page.getByTestId("pay-confirm-fee")).toContainText("0.002");
  await confirm(page);
  await expect(page.getByTestId("pay-result-sent")).toBeVisible({ timeout: 15_000 });
  expect(await made(page, ["unshield_to_core"])).toHaveLength(1);
});

test("a swap left while its Dash moves says on another page that it was not sent", async ({ page }) => {
  await page.clock.install();
  await sell(page, "light", 0);
  await page.getByTestId("dex-sell-amount").fill("0.5");
  await page.clock.fastForward(1_000);
  await toReview(page);
  await page.getByTestId("dex-sell-confirm").click();
  await page.clock.fastForward(1_000);
  await confirm(page);
  await expect.poll(() => made(page, ["unshield_to_core"])).toHaveLength(1);
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("pay-confirm")).toHaveCount(0);
  await page.getByTestId("sidebar-home").click();
  await expect(page.getByTestId("hero")).toBeVisible();
  await page.clock.fastForward(11 * 60_000);
  await expect(page.getByTestId("pay-result-text")).toHaveText(`The payment could not be sent in time. ${SWAP_UNSENT}`);
  await page.getByTestId("pay-result-back").click();
  await expect(page.getByTestId("pay-result")).toHaveCount(0);
  await expect(page.getByTestId("hero")).toBeVisible();
  expect(await made(page, ["dex_sell_broadcast"])).toEqual([]);
});

test("a swap whose page a link took while its Dash moves says at once that it was not sent", async ({ page }) => {
  await sell(page, "light", 0);
  await page.getByTestId("dex-sell-amount").fill("0.5");
  await toReview(page);
  await page.getByTestId("dex-sell-confirm").click();
  await confirm(page);
  await expect.poll(() => made(page, ["unshield_to_core"])).toHaveLength(1);
  await page.evaluate(() => window.__dwFixture!.deliverLinks([{ kind: "pay", uri: { address: "XNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf", amount: null, label: null, message: null, memo: null }, username: null }]));
  await expect(page.getByTestId("pay-address")).toHaveCount(1);
  await expect(page.getByTestId("pay-result-text")).toHaveText(SWAP_UNSENT);
  await page.getByTestId("pay-result-back").click();
  await expect(page.getByTestId("pay-result")).toHaveCount(0);
  await expect(page.getByTestId("pay-address")).toBeVisible();
});

/** The app is closed as it is, and opened again. A Shielded pass has found the move's change by then, so Shielded could
 * pay for another. */
async function relaunch(page: Page) {
  // A payment, a relaunch and the payment again: more than one test's time on a slow machine.
  test.slow();
  await page.evaluate(() => {
    window.__dwFixture!.world.pending.shielded!.refreshUntil = undefined;
    window.__dwFixture!.relaunch();
  });
  await page.getByTestId("lock-field").fill(FIXTURE_PASSPHRASE);
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("lock-screen")).toHaveCount(0);
  await expect(page.getByTestId("hero")).toBeVisible();
}

/** How many moves left Shielded for the Dash wallet, by the engine's record of them. */
const movesMade = (page: Page) => page.evaluate(() => window.__dwFixture!.world.pending.shielded!.activity.filter((a) => a.kind === "withdrawal").length);

async function toSwapReview(page: Page, amount: string) {
  await page.getByTestId("sidebar-swap").click();
  await page.getByTestId("dex-start-sell").click();
  await page.getByTestId("dex-sell-amount").fill(amount);
  await toReview(page);
  await page.getByTestId("dex-sell-confirm").click();
}

async function openRequest(page: Page) {
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "openUri" }));
  await page.getByTestId("open-uri-input").fill("dash:?r=https://shop.example/pr/1042");
  await page.getByTestId("open-uri-open").click();
  await page.getByTestId("pay-request-review").click();
}

const COMING = "The Dash moved from your Shielded balance is on its way to your Dash wallet. Your next payment can use it.";
const WAITS = "Waits for Dash still on its way";
const ARRIVED = "The Dash moved from your Shielded balance is in your Dash wallet. Your next payment can use it.";
const SENT = ["dex_sell_broadcast", "bip70_broadcast", "draft_broadcast"];

for (const theme of FUNCTIONAL_THEMES) {
  test(`the app closed while a swap's Dash moved: Home says it was not sent, and the next swap spends that Dash (${theme})`, async ({ page }) => {
    await sell(page, theme, 0);
    await page.getByTestId("dex-sell-amount").fill("0.5");
    await toReview(page);
    await page.getByTestId("dex-sell-confirm").click();
    await confirm(page);
    await expect.poll(() => movesMade(page)).toBe(1);

    await relaunch(page);
    const notice = page.getByTestId("unsent-payment-notice");
    await expect(notice).toContainText("A payment wasn't sent");
    await expect(page.getByTestId("unsent-payment-text")).toHaveText(COMING);
    expect(await seriousAxeViolations(page)).toEqual([]);
    await expectLanguagesFit(page);
    await page.evaluate(() => window.__dwFixture!.setLanguage("en"));
    await reaches(page, 50_200_000);
    await expect(page.getByTestId("unsent-payment-text")).toHaveText(ARRIVED);
    // A restart sends and moves nothing by itself.
    expect(await made(page, [...AUTH, "shielded_move", ...SENT])).toEqual([]);

    await toSwapReview(page, "0.5");
    // Its Dash is in: nothing is waited for.
    await expect(page.getByTestId("pay-confirm-using-waits")).toHaveCount(0);
    // The deposit's own fee, and no move's.
    await expect(page.getByTestId("pay-confirm-fee")).toContainText(/0\.002\s*DASH/);
    await confirm(page);
    await expect.poll(() => made(page, ["dex_sell_broadcast"]), { timeout: 15_000 }).toHaveLength(1);
    expect(await movesMade(page)).toBe(1);
    await page.getByTestId("sidebar-home").click();
    await expect(page.getByTestId("hero")).toBeVisible();
    await expect(notice).toHaveCount(0);
  });
}

for (const theme of ["light", "dark"] as const) {
  test(`the app closed while a payment request's Dash moved: the request waits for that Dash and moves none (${theme})`, async ({ page }) => {
    await page.goto(fixtureUrl("funded", theme));
    await page.getByTestId("hero").waitFor();
    await dashWalletHolds(page, 0);
    await openRequest(page);
    await confirm(page);
    await expect.poll(() => movesMade(page)).toBe(1);
    await relaunch(page);
    await openRequest(page);
    await expect(page.getByTestId("pay-confirm-fee")).toContainText("0.002");
    await expect(page.getByTestId("pay-confirm-using-waits")).toHaveText(WAITS);
    // The review with the most rows: the passphrase has the focus, and the amount is still all in view.
    await expect(page.getByTestId("pay-confirm-passphrase")).toBeFocused();
    await page.waitForTimeout(300);
    await expect(page.getByTestId("pay-confirm-amount").locator(".confirm-amount")).toBeInViewport({ ratio: 1 });
    await expect(page.getByTestId("pay-confirm").locator(".sheet-body[data-above]")).toHaveCount(0);
    await expectLanguagesFit(page);
    await page.evaluate(() => window.__dwFixture!.setLanguage("en"));
    await confirm(page);
    await expect(page.getByTestId("pay-sending-steps")).toContainText("Usually takes less than a minute.");
    expect(await made(page, ["bip70_broadcast"])).toEqual([]);
    await reaches(page, 15_200_000);
    await expect(page.getByTestId("pay-result-sent")).toBeVisible({ timeout: 15_000 });
    expect(await movesMade(page)).toBe(1);
    expect(await made(page, [...AUTH, "shielded_move", "bip70_broadcast"])).toEqual(["authorize", "bip70_broadcast"]);
  });
}

test("the app closed while the Dash of a swap both balances pay moved: the next one moves none", async ({ page }) => {
  await sell(page, "light", 100_000_000);
  await page.getByTestId("dex-sell-amount").fill("1.5");
  await toReview(page);
  await page.getByTestId("dex-sell-confirm").click();
  await confirm(page);
  await expect.poll(() => movesMade(page)).toBe(1);
  await relaunch(page);
  await expect(page.getByTestId("unsent-payment-text")).toHaveText(COMING);
  await toSwapReview(page, "1.5");
  await expect(page.getByTestId("pay-confirm-fee")).toContainText("0.002");
  await expect(page.getByTestId("pay-confirm-using-waits")).toHaveText(WAITS);
  await confirm(page);
  await reaches(page, 50_200_000);
  await expect.poll(() => made(page, ["dex_sell_broadcast"]), { timeout: 15_000 }).toHaveLength(1);
  expect(await movesMade(page)).toBe(1);
});

test("the app closed between the parts of a payment's move: the next one moves only the rest", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("hero").waitFor();
  await dashWalletHolds(page, 0);
  await openRequest(page);
  await confirm(page);
  await expect.poll(() => movesMade(page)).toBe(1);
  // Of the 0.152 that moved only 0.1 went before the app was closed.
  await page.evaluate(() => {
    const { shielded } = window.__dwFixture!.world.pending;
    shielded!.purchases = shielded!.purchases!.map((p) => ({ ...p, brings: 10_000_000 }));
  });
  await reaches(page, 10_000_000);
  await relaunch(page);
  await expect(page.getByTestId("unsent-payment-text")).toHaveText(ARRIVED);
  await openRequest(page);
  await confirm(page);
  await expect.poll(() => movesMade(page)).toBe(2);
  expect(await withdrawn(page)).toMatchObject({ credits: "5200000000" });
});

test("Home says that a payment was not sent once the wallet has caught up, not before", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("hero").waitFor();
  await dashWalletHolds(page, 0);
  await openRequest(page);
  await confirm(page);
  await expect.poll(() => movesMade(page)).toBe(1);
  await reaches(page, 15_200_000);
  // As every start: the wallet has blocks to look through first.
  await page.evaluate(() => {
    const { world } = window.__dwFixture!;
    world.wallets[0].scanHeight = world.sync.tipHeight! - 50;
  });
  await relaunch(page);
  await expect(page.getByTestId("home-notices")).toBeAttached();
  await page.waitForTimeout(1_500);
  await expect(page.getByTestId("unsent-payment-notice")).toHaveCount(0);
  await scanBehind(page, 0);
  await expect(page.getByTestId("unsent-payment-text")).toHaveText(ARRIVED);
});

/** The chain is a block longer, and the wallet has yet to look through it. */
const newBlock = (page: Page) =>
  page.evaluate(() => {
    const { world, emit } = window.__dwFixture!;
    const tip = world.sync.tipHeight!;
    world.wallets[0].scanHeight = tip;
    world.sync = { ...world.sync, tipHeight: tip + 1, caughtUp: false, activePhase: "filters" };
    emit({ kind: "sync", network: world.launch.network.dirName, status: world.sync });
  });

/** It has looked through every block. */
const caughtUp = (page: Page) =>
  page.evaluate(() => {
    const { world, emit } = window.__dwFixture!;
    world.wallets[0].scanHeight = world.sync.tipHeight!;
    world.sync = { ...world.sync, caughtUp: true, activePhase: null };
    emit({ kind: "sync", network: world.launch.network.dirName, status: world.sync });
  });

/** Whether the payment may have gone, by what the wallet holds since. */
const maybePaid = (page: Page, maybe: boolean) =>
  page.evaluate((maybe) => {
    const { world, emit } = window.__dwFixture!;
    for (const p of world.pending.shielded!.purchases!) p.maybePaid = maybe;
    emit({ kind: "balances", network: world.launch.network.dirName, walletId: world.wallets[0].summary.walletId, balances: null });
  }, maybe);

test("Home does not say that a payment was not sent before this start's first word on the sync", async ({ page }) => {
  const release = () => page.evaluate(() => window.__dwFixture!.release("sync_status"));
  await page.goto(fixtureUrl("funded", "light", "&hold=sync_status"));
  await page.getByTestId("status-bar").waitFor();
  await release();
  await page.getByTestId("hero").waitFor();
  await dashWalletHolds(page, 0);
  await openRequest(page);
  await confirm(page);
  await expect.poll(() => movesMade(page)).toBe(1);
  await reaches(page, 15_200_000);
  // A relaunch holds the read again.
  await relaunch(page);
  await expect.poll(() => made(page, ["sync_status"])).not.toHaveLength(0);
  await page.waitForTimeout(1_000);
  await expect(page.getByTestId("unsent-payment-notice")).toHaveCount(0);
  await release();
  await expect(page.getByTestId("unsent-payment-text")).toHaveText(ARRIVED);
});

test("Home stops saying that a payment was not sent once it can't be read again, and says it when it can", async ({ page }) => {
  const readAgain = (unread: number) =>
    page.evaluate((unread) => {
      const { world, emit } = window.__dwFixture!;
      world.pending.shielded!.purchasesUnread = unread;
      emit({ kind: "balances", network: world.launch.network.dirName, walletId: world.wallets[0].summary.walletId, balances: null });
    }, unread);
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("hero").waitFor();
  await dashWalletHolds(page, 0);
  await openRequest(page);
  await confirm(page);
  await expect.poll(() => movesMade(page)).toBe(1);
  await reaches(page, 15_200_000);
  await relaunch(page);
  await expect(page.getByTestId("unsent-payment-text")).toHaveText(ARRIVED);
  await readAgain(100);
  await expect(page.getByTestId("unsent-payment-notice")).toHaveCount(0);
  await readAgain(0);
  await expect(page.getByTestId("unsent-payment-text")).toHaveText(ARRIVED);

  // Gone, it does not come back while the engine has yet to look through a new block.
  await readAgain(100);
  await expect(page.getByTestId("unsent-payment-notice")).toHaveCount(0);
  await newBlock(page);
  await readAgain(0);
  await page.waitForTimeout(1_000);
  await expect(page.getByTestId("status-bar")).toContainText("Synced");
  await expect(page.getByTestId("unsent-payment-notice")).toHaveCount(0);
  await caughtUp(page);
  await expect(page.getByTestId("unsent-payment-text")).toHaveText(ARRIVED);
});

test("an answer that a new block overtook does not make Home say that a payment was not sent", async ({ page }) => {
  test.slow();
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("hero").waitFor();
  await dashWalletHolds(page, 0);
  await openRequest(page);
  await confirm(page);
  await expect.poll(() => movesMade(page)).toBe(1);
  await reaches(page, 15_200_000);
  await page.evaluate(() => {
    window.__dwFixture!.world.pending.shielded!.refreshUntil = undefined;
    window.__dwFixture!.relaunch();
  });
  await page.getByTestId("lock-field").waitFor();
  const release = await page.evaluateHandle(() => window.__dwFixture!.hold("purchase_moves"));
  await page.getByTestId("lock-field").fill(FIXTURE_PASSPHRASE);
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("hero")).toBeVisible();
  await expect.poll(() => made(page, ["purchase_moves"])).not.toHaveLength(0);
  await newBlock(page);
  await release.evaluate((go) => go());
  await page.waitForTimeout(1_000);
  await expect(page.getByTestId("status-bar")).toContainText("Synced");
  await expect(page.getByTestId("unsent-payment-notice")).toHaveCount(0);

  // The block changed what the wallet holds: the wallet has caught up, and the answer is read again first.
  const releaseAgain = await page.evaluateHandle(() => window.__dwFixture!.hold("purchase_moves"));
  await page.evaluate(() => {
    const { world, emit } = window.__dwFixture!;
    emit({ kind: "balances", network: world.launch.network.dirName, walletId: world.wallets[0].summary.walletId, balances: null });
  });
  const before = (await made(page, ["purchase_moves"])).length;
  await caughtUp(page);
  await expect.poll(async () => (await made(page, ["purchase_moves"])).length).toBeGreaterThan(before);
  await page.waitForTimeout(500);
  await expect(page.getByTestId("unsent-payment-notice")).toHaveCount(0);
  await releaseAgain.evaluate((go) => go());
  await expect(page.getByTestId("unsent-payment-text")).toHaveText(ARRIVED);
});

test("an answer from before the wallet's Dash changed does not make Home say that a payment was not sent", async ({ page }) => {
  test.slow();
  const notice = page.getByTestId("unsent-payment-notice");
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("hero").waitFor();
  await dashWalletHolds(page, 0);
  await openRequest(page);
  await confirm(page);
  await expect.poll(() => movesMade(page)).toBe(1);
  await reaches(page, 15_200_000);
  await page.evaluate(() => {
    window.__dwFixture!.world.pending.shielded!.refreshUntil = undefined;
    window.__dwFixture!.relaunch();
  });
  // The first read of this start is out while the payment turns out to be gone.
  await page.getByTestId("lock-field").waitFor();
  const release = await page.evaluateHandle(() => window.__dwFixture!.hold("purchase_moves"));
  await page.getByTestId("lock-field").fill(FIXTURE_PASSPHRASE);
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("hero")).toBeVisible();
  await expect.poll(() => made(page, ["purchase_moves"])).not.toHaveLength(0);
  await maybePaid(page, true);
  await release.evaluate((go) => go());
  await page.waitForTimeout(1_000);
  await expect(notice).toHaveCount(0);

  // It shows, and changes behind another page: back on Home it is read again first.
  await maybePaid(page, false);
  await expect(notice).toHaveCount(1);
  await page.getByTestId("sidebar-swap").click();
  await expect(notice).toHaveCount(0);
  // The hidden Home is drawn once more by then.
  await page.waitForTimeout(1_000);
  await maybePaid(page, true);
  const releaseAgain = await page.evaluateHandle(() => window.__dwFixture!.hold("purchase_moves"));
  await page.getByTestId("sidebar-home").click();
  await expect(page.getByTestId("hero")).toBeVisible();
  await page.waitForTimeout(500);
  await expect(notice).toHaveCount(0);
  await releaseAgain.evaluate((go) => go());
  await page.waitForTimeout(500);
  await expect(notice).toHaveCount(0);

  // Nothing changed behind it: it is there at once, with no new read.
  await maybePaid(page, false);
  await expect(notice).toHaveCount(1);
  await page.getByTestId("sidebar-swap").click();
  await expect(notice).toHaveCount(0);
  await page.evaluate(() => void window.__dwFixture!.hold("purchase_moves"));
  await page.getByTestId("sidebar-home").click();
  await expect(notice).toHaveCount(1);
});

test("while a new block comes, Home does not start to say that a payment was not sent, nor stops", async ({ page }) => {
  const notice = page.getByTestId("unsent-payment-notice");
  const bar = page.getByTestId("status-bar");
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("hero").waitFor();
  await dashWalletHolds(page, 0);
  await openRequest(page);
  await confirm(page);
  await expect.poll(() => movesMade(page)).toBe(1);
  await reaches(page, 15_200_000);
  await maybePaid(page, true);
  await relaunch(page);
  await expect.poll(() => made(page, ["purchase_moves"])).not.toHaveLength(0);
  await expect(bar).toContainText("Synced");
  await expect(notice).toHaveCount(0);

  await page.evaluate(() => void window.__dwFixture!.hold("sync_status"));
  await newBlock(page);
  await maybePaid(page, false);
  await page.waitForTimeout(1_000);
  // The bar still says Synced for that block; the engine does not.
  await expect(bar).toContainText("Synced");
  await expect(notice).toHaveCount(0);

  await caughtUp(page);
  await expect(page.getByTestId("unsent-payment-text")).toHaveText(ARRIVED);
  await notice.evaluate((shown) => void ((window as unknown as { shown: Element }).shown = shown));
  await newBlock(page);
  await page.waitForTimeout(1_000);
  await expect(bar).toContainText("Synced");
  await caughtUp(page);
  await page.waitForTimeout(500);
  // The same notice all along: it did not go and come back.
  expect(await page.evaluate(() => (window as unknown as { shown: Element }).shown.isConnected)).toBe(true);

  // The wallet looks through its blocks again: it no longer knows all it sent.
  await scanBehind(page, 50);
  await expect(notice).toHaveCount(0);
});

test("the app closed between a payment's signature and its answer: nothing says it was not sent", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("hero").waitFor();
  await dashWalletHolds(page, 0);
  await openRequest(page);
  await confirm(page);
  await expect.poll(() => movesMade(page)).toBe(1);
  await reaches(page, 15_200_000);
  // The engine marked the payment as sent before it went: it holds the coin, and says that the payment may have gone.
  await page.evaluate(() => {
    const { world } = window.__dwFixture!;
    const moved = world.pending.shielded!.purchases!;
    for (const p of moved) p.maybePaid = true;
    world.wallets[0].coins = world.wallets[0].coins.map((c) => (moved.some((p) => p.address === c.address) ? { ...c, spendable: false } : c));
  });
  await relaunch(page);
  await expect(page.getByTestId("home-notices")).toBeAttached();
  await expect.poll(() => made(page, ["purchase_moves"])).not.toHaveLength(0);
  await expect(page.getByTestId("unsent-payment-notice")).toHaveCount(0);
});

test("the notice of a payment that was not sent stays away once dismissed, and the Dash is still the next payment's", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("hero").waitFor();
  await dashWalletHolds(page, 0);
  await openRequest(page);
  await confirm(page);
  await expect.poll(() => movesMade(page)).toBe(1);
  await reaches(page, 15_200_000);
  await relaunch(page);
  await expect(page.getByTestId("unsent-payment-text")).toHaveText(ARRIVED);
  await page.getByTestId("unsent-payment-dismiss").click();
  await expect(page.getByTestId("unsent-payment-notice")).toHaveCount(0);
  await relaunch(page);
  await expect.poll(() => made(page, ["purchase_moves"])).not.toHaveLength(0);
  await expect(page.getByTestId("unsent-payment-notice")).toHaveCount(0);
  await openRequest(page);
  await expect(page.getByTestId("pay-confirm-fee")).toContainText("0.002");
});

/** The draft whose payment waits for its Dash: a sync that is to wait for Wi-Fi stops only once none does. */
const waits = (page: Page) => page.evaluate(() => window.__dwFixture!.world.paymentWaits);
const WAIT_CALLS = ["draft_waits", "unshield_to_core", "shielded_move"];

test("a swap says that it waits before its Dash moves", async ({ page }) => {
  await sell(page, "light", 0);
  await page.getByTestId("dex-sell-amount").fill("0.5");
  await toReview(page);
  await page.getByTestId("dex-sell-confirm").click();
  await confirm(page);
  await expect.poll(() => made(page, WAIT_CALLS)).toEqual(["draft_waits", "unshield_to_core"]);
  expect(await waits(page)).toEqual(expect.any(Number));
});

test("a payment request says that it waits before its Dash moves, and after a restart while it counts on that Dash", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("hero").waitFor();
  await dashWalletHolds(page, 0);
  await openRequest(page);
  await confirm(page);
  await expect.poll(() => made(page, WAIT_CALLS)).toEqual(["draft_waits", "unshield_to_core"]);
  await relaunch(page);
  await openRequest(page);
  await confirm(page);
  await expect.poll(() => made(page, WAIT_CALLS)).toEqual(["draft_waits"]);
  expect(await waits(page)).toEqual(expect.any(Number));
});

/** Changes the Shielded balance's state and says so, as the engine does. */
const shieldedIs = (page: Page, over: Record<string, string | number | boolean | null>) =>
  page.evaluate((over) => {
    const f = window.__dwFixture!;
    const s = f.world.pending.shielded! as unknown as Record<string, unknown>;
    for (const [key, value] of Object.entries(over)) s[key] = value ?? undefined;
    f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } } as never);
  }, over);
const AFTER_PAYMENT = "Your Shielded balance is still updating after your last payment. To pay without it, choose Dash wallet under From.";
const AT_START = "Your Shielded balance is still syncing. To pay without it, choose Dash wallet under From.";
const COMES = {
  "for the change of the last payment": { is: { balance: "0", refreshUntil: 8.64e15, unseenCredits: "125000000000" }, then: { balance: "125000000000", refreshUntil: null }, says: AFTER_PAYMENT },
  "for the first look at the balance": { is: { ready: false, used: true }, then: { ready: true }, says: AT_START },
};

for (const [what, { is, then, says }] of Object.entries(COMES)) {
  test(`a swap waits ${what}, goes on by itself, and the Dash wallet picked pays at once`, async ({ page }) => {
    await sell(page, "light", 60_000_000);
    await shieldedIs(page, is);
    await page.getByTestId("dex-sell-amount").fill("0.5");
    if (says === AT_START) {
      await expect(page.getByTestId("dex-sell-step1").locator(".field-error")).toHaveText(says);
      await expect(page.getByTestId("dex-sell-next-dest")).toBeDisabled();
      await shieldedIs(page, then);
    }
    await page.getByTestId("dex-sell-next-dest").click();
    await page.getByTestId("dex-sell-address").fill(BTC);
    if (says === AT_START) await shieldedIs(page, is);
    await page.getByTestId("dex-sell-next-review").click();
    await expect(page.getByTestId("dex-sell-flow")).toContainText(says);
    await expect(page.getByTestId("dex-sell-confirm")).toBeDisabled();
    await shieldedIs(page, then);
    await expect(page.getByTestId("dex-sell-confirm")).toBeEnabled();
    await expect(page.getByTestId("dex-sell-flow")).not.toContainText(says);
    await expect(page.getByTestId("dex-sell-from")).toContainText("Shielded balance");

    await shieldedIs(page, is);
    await expect(page.getByTestId("dex-sell-confirm")).toBeDisabled();
    await page.getByRole("button", { name: "Amount", exact: true }).click();
    await pick(page, "core");
    await toReview(page);
    await expect(page.getByTestId("dex-sell-from")).toContainText("Dash wallet");
  });

  test(`a payment request waits ${what}, goes on by itself, and the Dash wallet picked pays at once`, async ({ page }) => {
    await page.goto(fixtureUrl("funded", "light"));
    await page.getByTestId("hero").waitFor();
    await dashWalletHolds(page, 60_000_000);
    await shieldedIs(page, is);
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "openUri" }));
    await page.getByTestId("open-uri-input").fill("dash:?r=https://shop.example/pr/1042");
    await page.getByTestId("open-uri-open").click();
    const request = page.getByTestId("pay-request");
    const review = page.getByTestId("pay-request-review");
    await expect(request).toContainText(says);
    await expect(review).toBeDisabled();
    await shieldedIs(page, then);
    await expect(review).toBeEnabled();
    await expect(request).not.toContainText(says);
    await expect(page.getByTestId("pay-from-auto-detail")).toHaveText("Comes from your Shielded balance.");

    await shieldedIs(page, is);
    await expect(review).toBeDisabled();
    await pick(page, "core");
    await expect(review).toBeEnabled();
    await review.click();
    await expect(page.getByTestId("pay-confirm-using")).toContainText("Dash wallet");
  });
}

for (const source of ["auto", "shielded"] as const)
  test(`a swap that needs the change of the last payment waits at its amount, and more than all of it is too much (${source})`, async ({ page }) => {
    await sell(page, "light", 20_000_000);
    await shieldedIs(page, COMES["for the change of the last payment"].is);
    await pick(page, source);
    const error = page.getByTestId("dex-sell-step1").locator(".field-error");
    await page.getByTestId("dex-sell-amount").fill("0.5");
    await expect(error).toHaveText(AFTER_PAYMENT);
    await expect(page.getByTestId("dex-sell-next-dest")).toBeDisabled();
    await page.getByTestId("dex-sell-amount").fill("5");
    await expect(error).not.toHaveText(AFTER_PAYMENT);
    await expect(error).toHaveCount(1);
    await page.getByTestId("dex-sell-amount").fill("0.5");
    await shieldedIs(page, COMES["for the change of the last payment"].then);
    await expect(error).toHaveCount(0);
    await toReview(page);
  });

/** The quote of a move out of Shielded fails, or answers again: of one transition, it is an unshield in the fixture. */
const quotesFail = (page: Page, fail: boolean) =>
  page.evaluate((fail) => window.__dwFixture!.fail("unshield_quote", fail ? { code: "platform.unavailable", message: "", data: null } : null), fail);
const UNREAD = "Your Shielded balance couldn't be checked. To pay without it, choose Dash wallet under From.";

test("a swap and a payment request whose Shielded quote fails wait and say so", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("hero").waitFor();
  await dashWalletHolds(page, 60_000_000);
  await shieldedIs(page, { used: true });
  await quotesFail(page, true);
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "openUri" }));
  await page.getByTestId("open-uri-input").fill("dash:?r=https://shop.example/pr/1042");
  await page.getByTestId("open-uri-open").click();
  await expect(page.getByTestId("pay-request")).toContainText(UNREAD);
  await expect(page.getByTestId("pay-request-review")).toBeDisabled();
  await quotesFail(page, false);
  await expect(page.getByTestId("pay-request-review")).toBeEnabled({ timeout: 20_000 });

  await sell(page, "light", 60_000_000);
  await shieldedIs(page, { used: true });
  await quotesFail(page, true);
  await page.getByTestId("dex-sell-amount").fill("0.5");
  await page.getByTestId("dex-sell-next-dest").click();
  await page.getByTestId("dex-sell-address").fill(BTC);
  await page.getByTestId("dex-sell-next-review").click();
  await expect(page.getByTestId("dex-sell-flow")).toContainText(UNREAD);
  await expect(page.getByTestId("dex-sell-confirm")).toBeDisabled();
  await quotesFail(page, false);
  await expect(page.getByTestId("dex-sell-confirm")).toBeEnabled({ timeout: 20_000 });
  await expect(page.getByTestId("dex-sell-from")).toContainText("Shielded balance");
});
