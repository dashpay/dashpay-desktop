import { expect, test, type Page } from "./base";
import { fromMore, openPhone, settle } from "./phone";
import { sendFromDash } from "../helpers";

// Each takes 20 to 30 s on a loaded runner: the slow budget, not the 30 s default.
test.slow();

// Send's Max on a phone, followed into every place its figure is shown or used: the amount it fills, the
// amount in the field, the review's Total (Max subtracts the fee from the amount, so the amount is the
// Total) and what the payment's draft pays and its spend binds. One number, in every unit, after the
// source changes while Max is on, after the balance changes while Max is on, and after the unit changes.

const ADDRESS = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";
const os = (name: string) => (name.startsWith("android") ? "android" : "ios");
const UNITS = [
  { unit: "dash", per: 100_000_000 },
  { unit: "milliDash", per: 100_000 },
  { unit: "microDash", per: 100 },
  { unit: "duffs", per: 1 },
] as const;
type UnitName = (typeof UNITS)[number]["unit"];
const PER: Record<UnitName, number> = Object.fromEntries(UNITS.map((u) => [u.unit, u.per])) as Record<UnitName, number>;

/** A figure as the app writes it, in duffs: its digits and decimal point only. */
const duffsOf = (text: string, unit: UnitName) => Math.round(Number(text.replace(/[^0-9.]/g, "")) * PER[unit]);

async function setUnit(page: Page, unit: UnitName) {
  await fromMore(page, "settings-advanced");
  await page.getByTestId("settings-unit-row").tap();
  await page.getByTestId(`settings-unit-${unit}`).tap();
  await page.getByTestId("tab-home").tap();
}

async function openSend(page: Page) {
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await page.getByTestId("pay-address").fill(ADDRESS);
  await sendFromDash(page);
  await page.getByTestId("compact-title").tap();
  await page.getByTestId("pay-max").waitFor();
}

/** Max, then the amount it filled, once the form's estimate of it is in. */
async function max(page: Page) {
  await page.getByTestId("pay-max").tap();
  await expect(page.getByTestId("pay-amount")).not.toHaveValue("");
  await page.getByTestId("pay-fee-line").waitFor();
  await settle(page);
  return page.getByTestId("pay-amount").inputValue();
}

/** Review, then Send: the review's Total, and what the draft pays and the spend it binds, in duffs. */
async function reviewAndSend(page: Page, unit: UnitName) {
  await page.getByTestId("pay-continue").tap();
  const send = page.getByTestId("pay-confirm-send");
  await expect(send).toBeEnabled({ timeout: 15_000 });
  const total = duffsOf(await page.getByTestId("pay-confirm-total").locator("dd").innerText(), unit);
  await send.tap();
  const paid = await page.waitForFunction(() => {
    const drafts = Object.values(window.__dwFixture!.world.send.drafts) as { recipients: { amount: number }[] }[];
    const spend = window.__dwFixture!.world.grants.map((g) => g.grant.purpose as { kind: string; maxDuffs?: number }).find((p) => p.kind === "payment");
    return drafts.length > 0 && spend ? { amount: drafts[drafts.length - 1].recipients[0].amount, cap: spend.maxDuffs! } : null;
  });
  return { total, ...(await paid.jsonValue())! };
}

/** Max's figure in the field, the review's Total, the draft's amount and the spend's cap: one number. */
async function expectOneNumber(page: Page, unit: UnitName, field: string) {
  const filled = duffsOf(field, unit);
  const { total, amount, cap } = await reviewAndSend(page, unit);
  expect({ total, amount, cap }, `Max filled ${field} (${filled} duffs)`).toEqual({ total: filled, amount: filled, cap: filled });
}

/** One coin of 0.5 not mixed and four fully mixed, with CoinJoin on and done. */
async function mixedCoins(page: Page) {
  await page.evaluate(`(() => {
    const f = window.__dwFixture;
    const wallet = f.world.wallets[0];
    const c = wallet.coins[0];
    const coin = (vout, amount, extra) => ({ ...c, outpoint: { ...c.outpoint, vout }, amount, spendable: true, confirmations: 10, ...extra });
    wallet.coins = [coin(1, 50_000_000, { coinjoinDenominated: false, coinjoinRounds: null })];
    for (let i = 0; i < 4; i++) wallet.coins.push(coin(10 + i, 10_000_100, { coinjoinDenominated: true, coinjoinRounds: 4 }));
    f.world.coinjoin.settings.enabled = true;
    f.world.coinjoin.settings.targetAmountDash = 1000;
    f.world.coinjoin.mixers[wallet.summary.walletId] = {
      state: "idle", stopReason: null, status: { kind: "idle" },
      progress: { overallPercent: 100, denominatedPercent: 100, partiallyMixedPercent: 100, mixedPercent: 100, averageRounds: 4 },
      sessions: [], queueSize: 0,
    };
    f.emit({ kind: "coinJoin", network: f.world.launch.network.dirName, walletId: wallet.summary.walletId });
  })()`);
}

/** Options ▸ More options ▸ Coins: `choice`, then back to the form. */
async function choose(page: Page, choice: "mixed" | "any") {
  await page.getByTestId("pay-options-fold").tap();
  await page.getByTestId("pay-more-options-toggle").tap();
  await page.getByTestId("coin-choice-row").tap();
  await page.getByTestId(`coin-choice-${choice}`).tap();
  await settle(page);
  for (let i = 0; i < 2; i++) {
    const close = page.locator('.sheet:not(:has([data-testid="pay-amount"])) .sheet-close').last();
    if (await close.count()) await close.tap().catch(() => undefined);
    await settle(page);
  }
}

const pressed = (page: Page) => page.getByTestId("pay-max").getAttribute("aria-pressed");

for (const u of UNITS)
  test(`Max in ${u.unit}: the amount it fills, the field, the review's Total and what is sent are one number`, async ({ page }, info) => {
    await openPhone(page, "funded", "light", "&hold=draft_broadcast", os(info.project.name));
    if (u.unit !== "dash") await setUnit(page, u.unit);
    await openSend(page);
    const field = await max(page);
    expect(await pressed(page)).toBe("true");
    await expectOneNumber(page, u.unit, field);
  });

test("Max, then the balance grows while Max is on: the field keeps Max's figure and Max is off; Max again fills the new maximum, and that is what the review and the send carry", async ({ page }, info) => {
  await openPhone(page, "funded", "light", "&hold=draft_broadcast", os(info.project.name));
  await openSend(page);
  const field = await max(page);
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    const wallet = f.world.wallets[0];
    const c = wallet.coins[0];
    wallet.coins.push({ ...c, outpoint: { ...c.outpoint, vout: 77 }, amount: 50_000_000, spendable: true, confirmations: 10 });
    f.emit({ kind: "balances", network: f.world.launch.network.dirName, walletId: wallet.summary.walletId, balances: null });
  });
  await expect(page.getByTestId("pay-max")).toHaveAttribute("aria-pressed", "false");
  await expect(page.getByTestId("pay-amount")).toHaveValue(field);
  const again = await max(page);
  expect(duffsOf(again, "dash"), `Max again (${again}) against ${field}`).toBeGreaterThan(duffsOf(field, "dash"));
  expect(await pressed(page)).toBe("true");
  await expectOneNumber(page, "dash", again);
});

test("Max in mDASH, then the unit changes to duffs: Send starts over, so no figure is read in another unit", async ({ page }, info) => {
  await openPhone(page, "funded", "light", "", os(info.project.name));
  await setUnit(page, "milliDash");
  await openSend(page);
  await max(page);
  // On a phone the unit is changed in Settings: Send is left for it, and opened again.
  await page.getByTestId("compact-back").tap();
  await setUnit(page, "duffs");
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await expect(page.getByTestId("pay-amount")).toHaveValue("");
  await page.getByTestId("pay-address").fill(ADDRESS);
  await sendFromDash(page);
  await page.getByTestId("compact-title").tap();
  await expect(page.getByTestId("pay-max")).toHaveAttribute("aria-pressed", "false");
});

test("Max from mixed coins, then the source changes to any coins while Max is on: the field keeps its figure and Max is off, and that figure is what the review and the send carry", async ({ page }, info) => {
  await openPhone(page, "funded", "light", "&hold=draft_broadcast", os(info.project.name));
  await mixedCoins(page);
  await openSend(page);
  await choose(page, "mixed");
  const field = await max(page);
  await choose(page, "any");
  await expect(page.getByTestId("pay-amount")).toHaveValue(field);
  await page.getByTestId("pay-fee-line").waitFor();
  await expect(page.getByTestId("pay-max")).toHaveAttribute("aria-pressed", "false");
  await expectOneNumber(page, "dash", field);
});

test("Max from mixed coins, then any coins: Max again fills the new source's maximum and is on", async ({ page }, info) => {
  await openPhone(page, "funded", "light", "&hold=draft_broadcast", os(info.project.name));
  await mixedCoins(page);
  await openSend(page);
  await choose(page, "mixed");
  const field = await max(page);
  await choose(page, "any");
  await expect(page.getByTestId("pay-max")).toHaveAttribute("aria-pressed", "false");
  const again = await max(page);
  expect(duffsOf(again, "dash"), `Max from any coins (${again}) against mixed (${field})`).toBeGreaterThan(duffsOf(field, "dash"));
  expect(await pressed(page)).toBe("true");
  await expectOneNumber(page, "dash", again);
});

// Max is pressed only while the field holds the current maximum: anything its fill depends on, changed, turns it
// off, and the field keeps its figure.
test("Max, then Subtract fee turned off: Max is off and the field keeps its figure", async ({ page }, info) => {
  await openPhone(page, "funded", "light", "", os(info.project.name));
  await openSend(page);
  const field = await max(page);
  expect(await pressed(page)).toBe("true");
  await page.getByTestId("pay-options-fold").tap();
  await page.getByTestId("pay-options-fold-sheet").getByTestId("pay-options-subtract-fee").uncheck();
  await page.goBack();
  await expect(page.getByTestId("pay-options-fold-sheet")).toHaveCount(0);
  await expect(page.getByTestId("pay-amount")).toHaveValue(field);
  await expect(page.getByTestId("pay-max")).toHaveAttribute("aria-pressed", "false");
});

test("Max, then a second recipient added: Max is off and the field keeps its figure", async ({ page }, info) => {
  await openPhone(page, "funded", "light", "", os(info.project.name));
  await openSend(page);
  const field = await max(page);
  expect(await pressed(page)).toBe("true");
  await page.getByTestId("pay-options-fold").tap();
  await page.getByTestId("pay-add-recipient").tap();
  await page.getByTestId("pay-more-2-address").fill("yXdjeVZqmWp4ZcVJ2Hh8hcFhUzFE8wD1Cd");
  await page.getByTestId("pay-more-2-amount").tap();
  for (const k of "0.1") await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
  await page.getByTestId("compact-title").tap();
  await settle(page);
  await expect(page.getByTestId("pay-amount")).toHaveValue(field);
  await expect(page.getByTestId("pay-max")).toHaveAttribute("aria-pressed", "false");
});
