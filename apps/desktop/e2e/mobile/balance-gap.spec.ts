import { expect, test, type Page } from "./base";
import { fromMore, openPhone } from "./phone";
import { sendFromDash } from "../helpers";

// Wherever the Dash wallet's balance offered for spending is lower than Home's Dash figure, the difference is
// named under it in Home's own amounts: what is still confirming, what is in CoinJoin (folded into Dash on a
// phone while mixing is idle; no move or asset lock takes a denomination). The parts add up to Home's figure.

const digits = (s: string) => Number((s.match(/[\d.]+/) ?? ["NaN"])[0]);

async function idleCoinJoin(page: Page) {
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    const id = f.world.wallets[0].summary.walletId;
    f.world.coinjoin.mixers[id] = { ...f.world.coinjoin.mixers[id], state: "idle", status: { kind: "idle" }, sessions: [] } as never;
    f.emit({ kind: "coinJoin", network: f.world.launch.network.dirName, walletId: id });
  });
}

async function homeDash(page: Page) {
  await page.getByTestId("hero").waitFor();
  const row = page.getByTestId("breakdown-core");
  await expect(row).toContainText(/\d/);
  return digits((await row.innerText()).split("\n").find((l) => /^\s*[\d.]+/.test(l) && !/pending|arriving/.test(l)) ?? "");
}

const parts = (text: string) => Object.fromEntries([...text.matchAll(/([\d.]+) (pending|in CoinJoin|reserved|not usable here)/g)].map((m) => [m[2], Number(m[1])]));

test("Transfer: From names what of Home's Dash it leaves out, and the parts add up to it", async ({ page }) => {
  await openPhone(page, "coinjoin-mixing");
  await idleCoinJoin(page);
  const home = await homeDash(page);
  await page.getByTestId("shortcut-transfer").tap();
  const from = page.getByTestId("transfer-from");
  const gap = page.getByTestId("transfer-from-gap");
  // What is confirming under the figure; what is in CoinJoin beside its action, under the card.
  await expect(gap).toHaveText("0.20 pending");
  const free = page.getByTestId("transfer-coinjoin-free");
  await expect(free).toContainText("0.30 in CoinJoin");
  const figure = digits(await from.locator(".transfer-end-balance").innerText());
  const named = { ...parts(await gap.innerText()), ...parts(await free.innerText()) };
  expect(Math.round((figure + named["pending"] + named["in CoinJoin"]) * 100)).toBe(Math.round(home * 100));
  // Max takes the figure shown.
  await page.getByTestId("transfer-max").tap();
  await expect(page.getByTestId("transfer-to")).toContainText(`+${figure.toFixed(2)}`);
});

test("Transfer: nothing is said where From is Home's whole Dash figure", async ({ page }) => {
  await openPhone(page, "funded");
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    const w = f.world.wallets[0];
    // Every coin locked and counted as confirmed: nothing pending, no CoinJoin.
    w.coins = w.coins.map((c) => ({ ...c, confirmations: Math.max(1, c.confirmations), instantLocked: true, spendable: true }));
    const b = w.summary.balances!;
    w.summary.balances = { ...b, confirmed: b.confirmed + b.unconfirmed, unconfirmed: 0 };
    const network = f.world.launch.network.dirName;
    const walletId = w.summary.walletId;
    f.emit({ kind: "balances", network, walletId, balances: w.summary.balances });
    f.emit({ kind: "historyChanged", network, walletId, txids: [] });
  });
  await page.getByTestId("shortcut-transfer").tap();
  await expect(page.getByTestId("transfer-from")).toContainText("30.39");
  await expect(page.getByTestId("transfer-from-gap")).toHaveCount(0);
});

test("Send: the Dash wallet's figure says what is still confirming", async ({ page }) => {
  await openPhone(page, "funded");
  await homeDash(page);
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await page.getByTestId("pay-address").fill("yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf");
  await sendFromDash(page);
  await page.getByTestId("compact-title").tap();
  // Under the figure in From's own row: the line under the row stays empty, so From and Options stay one card.
  await expect(page.getByTestId("pay-from-fold").getByTestId("pay-from-core-detail")).toHaveText("0.20 pending");
  await expect(page.getByTestId("pay-from-said")).toBeEmpty();
  const fold = page.getByTestId("pay-from-fold");
  const options = page.getByTestId("pay-options-fold");
  const rest = () => page.evaluate(() => Promise.allSettled(document.getAnimations().filter((a) => a.effect?.getComputedTiming().endTime !== Infinity).map((a) => a.finished)));
  const box = async () => (await rest(), Object.values((await fold.boundingBox())!).map(Math.round));
  await rest();
  const shown = (await fold.boundingBox())!;
  const held = await box();
  expect(Math.abs((await options.boundingBox())!.y - (shown.y + shown.height))).toBeLessThanOrEqual(1);
  // The row keeps its height as the difference goes (every coin confirmed) and as the source changes.
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    const w = f.world.wallets[0];
    w.coins = w.coins.map((c) => ({ ...c, confirmations: Math.max(1, c.confirmations), instantLocked: true, spendable: true }));
    const b = w.summary.balances!;
    w.summary.balances = { ...b, confirmed: b.confirmed + b.unconfirmed, unconfirmed: 0 };
    const network = f.world.launch.network.dirName;
    const walletId = w.summary.walletId;
    f.emit({ kind: "balances", network, walletId, balances: w.summary.balances });
    f.emit({ kind: "historyChanged", network, walletId, txids: [] });
  });
  await expect(page.getByTestId("pay-from-core-detail")).toHaveCount(0);
  await expect(fold).toContainText("30.39");
  expect(await box()).toEqual(held);
  await fold.tap();
  await page.getByTestId("pay-from-shielded").tap();
  await expect(fold).toContainText("Shielded");
  expect(await box()).toEqual(held);
});

test("Top up: the Dash wallet source says what of Home's Dash it leaves out", async ({ page }) => {
  await openPhone(page, "dashpay-registered");
  await fromMore(page, "profile");
  await page.getByTestId("profile-balance-row").tap();
  await page.getByTestId("profile-top-up").tap();
  await expect(page.getByTestId("topup-source-core-detail")).toHaveText(/pending/);
});

test("the gap is masked with the balances in discreet mode", async ({ page }) => {
  await openPhone(page, "coinjoin-mixing");
  await idleCoinJoin(page);
  await homeDash(page);
  await page.getByTestId("compact-discreet").tap();
  await page.getByTestId("shortcut-transfer").tap();
  await expect(page.getByTestId("transfer-from-gap")).not.toContainText(/\d/);
});

for (const from of ["Home's shortcut", "the money menu"] as const)
test(`at text size 1.6 on a 360-wide Android with the keypad up, the amount and Continue stay in view; From's caption is drawn (from ${from})`, async ({ page }, info) => {
  test.skip(info.project.name !== "android-chromium");
  await openPhone(page, "funded", "light", "&safeTop=24&safeBottom=24&textScale=1.6", "android");
  if (from === "the money menu") {
    await page.getByTestId("tab-money").tap();
    await page.getByTestId("money-transfer").tap();
  } else await page.getByTestId("shortcut-transfer").tap();
  // It opens with the sheet: a tap on the amount here would first be scrolled to by Playwright itself.
  await expect(page.getByTestId("amount-key-1")).toBeVisible();
  await page.evaluate(() => Promise.allSettled(document.getAnimations().filter((a) => a.effect?.getComputedTiming().endTime !== Infinity).map((a) => a.finished)));
  const seen = await page.evaluate(() => {
    const body = document.querySelector('[data-testid="transfer-sheet"] .sheet-body')!.getBoundingClientRect();
    const amount = document.querySelector('[data-testid="transfer-sheet"] .ph-amount-row')!.getBoundingClientRect();
    const go = document.querySelector('[data-testid="transfer-continue"]')!.getBoundingClientRect();
    const fee = document.querySelector('[data-testid="transfer-fee"]')!.getBoundingClientRect();
    return { amount: amount.top >= body.top - 0.5 && amount.bottom <= go.top + 0.5, fee: fee.bottom <= go.top + 0.5, go: go.bottom <= body.bottom + 0.5 };
  });
  // The rows hold their lines (no shift while typing), so at this size the fields scroll under a pinned
  // Continue: the whole amount row (its value line too) and the fee line under it are scrolled above it; From
  // is a swipe up.
  expect(seen).toEqual({ amount: true, fee: true, go: true });
  // Nothing is cut off where no scroll reaches it: every part lies across the body's width and inside what the
  // body scrolls through; and From comes back with a swipe up, whole.
  const reach = await page.evaluate(() => {
    const body = document.querySelector<HTMLElement>('[data-testid="transfer-sheet"] .sheet-body')!;
    const b = body.getBoundingClientRect();
    const parts = ["transfer-from", "transfer-to", "transfer-amount", "transfer-fee", "transfer-continue"].map((id) => [id, document.querySelector(`[data-testid="${id}"]`)!.getBoundingClientRect()] as const);
    const unreachable = parts
      .filter(([, r]) => r.left < b.left - 0.5 || r.right > b.right + 0.5 || r.top - b.top + body.scrollTop < -0.5 || r.bottom - b.top + body.scrollTop > body.scrollHeight + 0.5)
      .map(([id]) => id);
    return { unreachable, scrolls: /(auto|scroll)/.test(getComputedStyle(body).overflowY) };
  });
  expect(reach).toEqual({ unreachable: [], scrolls: true });
  await page.locator('[data-testid="transfer-sheet"] .sheet-body').evaluate((el) => el.scrollTo({ top: 0 }));
  const fromWhole = await page.evaluate(() => {
    const b = document.querySelector('[data-testid="transfer-sheet"] .sheet-body')!.getBoundingClientRect();
    const r = document.querySelector('[data-testid="transfer-from"]')!.getBoundingClientRect();
    return r.top >= b.top - 0.5 && r.bottom <= b.bottom + 0.5;
  });
  expect(fromWhole, "From whole once scrolled back").toBe(true);
  // The caption has its own line in From's row, which holds it at any text size: never tucked away.
  await expect(page.getByTestId("transfer-from-gap")).toHaveText("0.20 pending");
  await expect(page.getByTestId("transfer-from-gap")).toBeVisible();
  await expect(page.getByTestId("transfer-from-gap")).not.toHaveClass(/sr-only/);
  await page.getByTestId("transfer-from").tap();
  await expect(page.getByTestId("transfer-picker-core-gap")).toHaveText("0.20 pending");
});

test("at text size 1.6, From says what is confirming and the CoinJoin row stays beside the card", async ({ page }, info) => {
  test.skip(info.project.name !== "android-chromium");
  await openPhone(page, "coinjoin-mixing", "light", "&safeTop=24&safeBottom=24&textScale=1.6", "android");
  await idleCoinJoin(page);
  await homeDash(page);
  await page.getByTestId("shortcut-transfer").tap();
  await expect(page.getByTestId("amount-key-1")).toBeVisible();
  await expect(page.getByTestId("transfer-from-gap")).toHaveText("0.20 pending");
  await expect(page.getByTestId("transfer-coinjoin-free")).toContainText("in CoinJoin");
});

test("a coin locked in coin control is said as locked under Send's and Transfer's From, never left unexplained", async ({ page }) => {
  await openPhone(page, "funded");
  const locked = await page.evaluate(() => {
    const w = window.__dwFixture!.world.wallets[0];
    const coin = w.coins.filter((c) => c.confirmations > 0 && !c.coinjoinDenominated && c.coinjoinRounds === null && !c.reserved).sort((a, b) => b.amount - a.amount)[0];
    Object.assign(coin, { userLocked: true, spendable: false });
    return coin.amount;
  });
  await homeDash(page);
  const said = `${(locked / 1e8).toFixed(2)} locked`;
  await page.getByTestId("shortcut-transfer").tap();
  await expect(page.getByTestId("transfer-from-gap")).toHaveText(`0.20 pending · ${said}`);
  await page.getByTestId("transfer-sheet").getByRole("button", { name: "Close" }).first().tap();
  await page.getByTestId("shortcut-send").tap();
  await page.getByTestId("pay-address").fill("yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf");
  await sendFromDash(page);
  await page.getByTestId("compact-title").tap();
  await expect(page.getByTestId("pay-from-core-detail")).toHaveText(`0.20 pending · ${said}`);
});
