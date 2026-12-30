import { expect, test } from "@playwright/test";
import { FIXTURE_NOW } from "../src/fixture/wallet";
import { fixtureUrl, trackPageErrors } from "./helpers";

const LOCK = "ab".repeat(32);
const PENDING = "cd".repeat(32);
const PAYOUT = "ef".repeat(32);

test("Home and Activity show each Core ↔ Platform move once, with the credit on the lock's details", async ({ page }) => {
  const errors = trackPageErrors(page);
  await page.clock.setFixedTime(FIXTURE_NOW);
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("hero").waitFor();
  await page.evaluate(({ lock, pending, payout }) => {
    const fixture = window.__dwFixture!;
    const wallet = fixture.world.wallets[0];
    const platform = fixture.world.pending.platform!;
    const at = Math.floor(Date.now() / 1000) - 60;
    const address = "yPayoutFixtureAddress";
    const status = { kind: "confirmed", confirmations: 6, instantLocked: false, chainLocked: true, maturesIn: null } as const;
    const debit = { txType: "assetLock", category: "platform", recordIndex: 0, status, blockHeight: 1_352_000, fee: 254, address: null, label: null, countsTowardBalance: true, involvesWatchOnly: false } as const;
    wallet.rows.unshift(
      { ...debit, txid: lock, timestamp: at, amount: -2_000_000 },
      { ...debit, txid: pending, timestamp: at - 60, amount: -3_000_000 },
      { ...debit, txid: payout, timestamp: at - 120, txType: "platformTransfer", amount: 5_000_000, fee: null, address },
    );
    const credit = { kind: "fromCore", state: "done", address: platform.receive.address, to: null, expectedDuffs: null, feeCredits: null, mayLand: false, estimated: false } as const;
    platform.activity = [
      { ...credit, id: `fund-${lock}`, at: at + 5, credits: "1980000000" },
      { ...credit, id: `fund-${pending}`, at: at - 55, credits: "2980000000", state: "pending", pendingDispatch: "broadcast" },
      { ...credit, id: "return", at: at - 130, kind: "moveToCore", credits: "5020000000", address: null, to: address, expectedDuffs: 5_000_000 },
      ...platform.activity,
    ];
    const event = { network: fixture.world.launch.network.dirName, walletId: wallet.summary.walletId };
    fixture.emit({ ...event, kind: "historyChanged", txids: [lock, pending, payout] });
    fixture.emit({ ...event, kind: "platform", change: { domain: "platformAddresses" } });
  }, { lock: LOCK, pending: PENDING, payout: PAYOUT });

  const row = page.locator(`[data-txid="${LOCK}"]`);
  for (const screen of ["overview", "tx"]) {
    if (screen === "tx") await page.getByTestId("sidebar-activity").click();
    await page.getByTestId(`${screen}-group-0`).waitFor();
    await expect(row).toContainText("Top Up");
    // Add to Platform moves the wallet's own money: the transfer icon and, unsigned, the credit that
    // arrived (0.0198); the lock's fee is under Details, as in its details (A-25).
    await expect(row).toHaveAttribute("data-icon", "internalTransfer");
    await expect(row.locator(".tx-row-amount")).toHaveAttribute("title", /^\u2066?0\.0198/);
    await expect(page.locator(`[data-txid="${PENDING}"]`)).toContainText("Pending");
    await expect(page.locator(`[data-txid="${PAYOUT}"]`)).toBeVisible();
    await expect(page.locator('[data-txid^="platform:fromCore:"], [data-txid="platform:moveToCore:return"]')).toHaveCount(0);
  }
  await row.click();
  await expect(page.getByTestId("tx-detail-title")).toHaveText("Top Up");
  await expect(page.getByTestId("tx-detail-amount")).toHaveText(/^\u2066?0\.0198/);
  await expect(page.getByTestId("tx-detail-summary")).toHaveAttribute("data-icon", "internalTransfer");
  await expect(page.getByTestId("tx-detail-facts")).toContainText("0.0198");
  await expect(page.getByTestId("tx-detail-facts")).toContainText("Platform address");
  // The technical details open in their own sheet over the transaction's.
  await page.getByTestId("tx-detail-technical").click();
  await expect(page.getByTestId("tx-detail-technical-sheet").getByTestId("tx-detail-txid")).toContainText(LOCK);
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("tx-detail-technical-sheet")).toHaveCount(0);
  await page.keyboard.press("Escape");
  const pending = page.locator(`[data-txid="${PENDING}"]`);
  await pending.click();
  await expect(page.getByTestId("tx-detail-status")).toHaveText("Pending");
  await expect(page.getByTestId("tx-detail-facts")).toContainText("Confirmed");
  await expect(page.getByTestId("tx-detail-platform-credit")).toHaveCount(0);
  await page.evaluate((txid) => {
    const fixture = window.__dwFixture!;
    const platform = fixture.world.pending.platform!;
    platform.activity = platform.activity.map((record) => record.id === `fund-${txid}` ? { ...record, state: "done", credits: "2970000000", estimated: true } : record);
    fixture.emit({ kind: "platform", network: fixture.world.launch.network.dirName, walletId: fixture.world.wallets[0].summary.walletId, change: { domain: "platformAddresses" } });
  }, PENDING);
  await expect(page.getByTestId("tx-detail-platform-credit")).toContainText("≈ 0.0297");
  // An estimated credit reads as one in the heading and on the row too, the same figure.
  await expect(page.getByTestId("tx-detail-amount")).toHaveText(/^\u2066?≈ 0\.0297/);
  await expect(page.getByTestId("tx-detail-status")).toHaveText("Confirmed");
  await page.keyboard.press("Escape");
  await expect(pending).toContainText("Top Up");
  await expect(pending.locator(".tx-row-amount")).toHaveAttribute("title", /^\u2066?≈ 0\.0297/);
  await expect(pending).not.toContainText("Pending");
  await expect(page.locator('[data-txid^="platform:fromCore:"]')).toHaveCount(0);
  expect(errors).toEqual([]);
});

/** Adds an Add to Platform to the funded wallet: a Core lock (`purpose`, as the engine names it, or none) with its
 * done Platform credit. */
async function addFunding(page: import("@playwright/test").Page, named: boolean, estimated: boolean) {
  await page.evaluate(({ lock, named, estimated }) => {
    const fixture = window.__dwFixture!;
    const wallet = fixture.world.wallets[0];
    const platform = fixture.world.pending.platform!;
    const at = Math.floor(Date.now() / 1000) - 60;
    const status = { kind: "confirmed", confirmations: 6, instantLocked: false, chainLocked: true, maturesIn: null } as const;
    wallet.rows.unshift({ txid: lock, txType: "assetLock", category: "platform", recordIndex: 0, status, blockHeight: 1_352_000, fee: 254, address: null, label: null, countsTowardBalance: true, involvesWatchOnly: false, timestamp: at, amount: -2_000_000, ...(named ? { purpose: { kind: "platformTopUp" } as const } : {}) });
    platform.activity = [
      { kind: "fromCore", state: "done", address: platform.receive.address, to: null, expectedDuffs: null, feeCredits: null, mayLand: false, estimated, id: `fund-${lock}`, at: at + 5, credits: "1980000000" },
      ...platform.activity,
    ];
    const event = { network: fixture.world.launch.network.dirName, walletId: wallet.summary.walletId };
    fixture.emit({ ...event, kind: "historyChanged", txids: [lock] });
    fixture.emit({ ...event, kind: "platform", change: { domain: "platformAddresses" } });
  }, { lock: LOCK, named, estimated });
}

test("an Add to Platform the engine names reads as one row with the credit and its estimate, in the list and its details", async ({ page }) => {
  const errors = trackPageErrors(page);
  await page.clock.setFixedTime(FIXTURE_NOW);
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("hero").waitFor();
  await addFunding(page, true, true);
  await page.getByTestId("sidebar-activity").click();
  const row = page.locator(`[data-txid="${LOCK}"]`);
  await expect(row.locator(".tx-row-amount")).toHaveAttribute("title", /^\u2066?≈ 0\.0198/);
  await expect(row).toHaveAttribute("data-icon", "internalTransfer");
  await expect(page.locator('[data-txid^="platform:fromCore:"]')).toHaveCount(0);
  await row.click();
  await expect(page.getByTestId("tx-detail-amount")).toHaveText(/^\u2066?≈ 0\.0198/);
  expect(errors).toEqual([]);
});

test("an Add to Platform keeps its figure in the Table and in a search, as the list shows it", async ({ page }) => {
  const errors = trackPageErrors(page);
  await page.clock.setFixedTime(FIXTURE_NOW);
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("hero").waitFor();
  await addFunding(page, false, false);
  await page.getByTestId("sidebar-activity").click();
  const row = page.locator(`[data-txid="${LOCK}"]`);
  await expect(row.locator(".tx-row-amount")).toHaveAttribute("title", /^\u2066?0\.0198/);
  await page.getByTestId("tx-mode-table").click();
  const cell = page.locator("tr", { has: page.locator(`[data-txid="${LOCK}"]`) }).locator("td.num").first();
  await expect(cell).toHaveAttribute("title", /^\u2066?0\.0198/);
  await page.getByTestId("tx-mode-list").click();
  await page.getByTestId("tx-search").locator("input").fill(LOCK.slice(0, 12));
  await expect(page.locator(`[data-txid="${LOCK}"] .tx-row-amount`)).toHaveAttribute("title", /^\u2066?0\.0198/);
  expect(errors).toEqual([]);
});

const TIE_L2 = "b2".repeat(32);
const TIE_L1 = "b1".repeat(32);

test("a Shield's details hold its figure, a moment at most, until Shielded's history and every Shield lock are read, then show the add its row shows in every view", async ({ page }) => {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl("shield-pair-tie", "light", "&hold=shielded_history"));
  await page.getByTestId("toolbar").waitFor();
  await page.getByTestId("sidebar-activity").click();
  const row = (txid: string) => page.locator(`button.tx-row[data-txid="${txid}"]`);
  await expect(row(TIE_L2).getByTestId("tx-amount-placeholder")).toBeVisible();
  await expect(row(TIE_L2).locator(".tx-row-amount")).toHaveCount(0);
  await row(TIE_L2).click();
  const summary = page.getByTestId("tx-detail-summary");
  await expect(summary).toHaveAttribute("data-figure-held", "true");
  await expect(page.getByTestId("tx-detail-amount")).toBeHidden();
  await page.evaluate(() => window.__dwFixture!.release("shielded_history"));
  await expect(summary).not.toHaveAttribute("data-figure-held");
  await expect(page.getByTestId("tx-detail-amount")).toHaveText(/^\u2066?1\.99935/);
  await page.keyboard.press("Escape");
  await expect(row(TIE_L2).locator(".tx-row-amount")).toHaveAttribute("title", /^\u2066?1\.99935/);
  await expect(row(TIE_L1).locator(".tx-row-amount")).toHaveAttribute("title", /^\u2066?1\.99835/);
  await expect(page.locator('button.tx-row[data-txid^="shielded:"]')).toHaveCount(0);
  await page.getByTestId("tx-mode-table").click();
  await expect(page.locator("tr", { has: page.locator(`[data-txid="${TIE_L2}"]`) }).locator("td.num").first()).toHaveAttribute("title", /^\u2066?1\.99935/);
  await page.getByTestId("tx-mode-list").click();
  await page.getByTestId("tx-search").locator("input").fill(TIE_L2.slice(0, 12));
  await expect(page.locator(`[data-txid="${TIE_L2}"] .tx-row-amount`)).toHaveAttribute("title", /^\u2066?1\.99935/);
  expect(errors).toEqual([]);
});

test("a Shield's details say its amount isn't known once the hold ends, while Shielded's history never answers", async ({ page }) => {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl("shield-pair-tie", "light", "&hold=shielded_history"));
  await page.getByTestId("toolbar").waitFor();
  await page.getByTestId("sidebar-activity").click();
  await page.locator(`button.tx-row[data-txid="${TIE_L2}"]`).click();
  const summary = page.getByTestId("tx-detail-summary");
  await expect(summary).toHaveAttribute("data-figure-held", "true");
  await expect(summary).not.toHaveAttribute("data-figure-held", { timeout: 4_000 });
  await expect(page.getByTestId("tx-detail-no-amount")).toHaveText("Amount not known");
  await expect(page.getByTestId("tx-detail-amount")).toHaveCount(0);
  await expect(page.getByTestId("tx-detail-left-core")).toContainText("2.00100263");
  expect(errors).toEqual([]);
});

test("while the Shield locks are still being read, each Shield is one row without an amount, in the list and its details, and has the add the whole set gives it once they answer", async ({ page }) => {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl("shield-pair-tie", "light", "&hold=shielded_history"));
  await page.getByTestId("toolbar").waitFor();
  await page.getByTestId("sidebar-activity").click();
  const row = (txid: string) => page.locator(`button.tx-row[data-txid="${txid}"]`);
  const adds = page.locator('button.tx-row[data-txid^="shielded:"]');
  await expect(row(TIE_L2).getByTestId("tx-amount-placeholder")).toBeVisible();
  const reads = () => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "history_page").length);
  const before = await reads();
  await page.evaluate(() => {
    (window as unknown as { releaseLocks: () => void }).releaseLocks = window.__dwFixture!.hold("history_page");
    window.__dwFixture!.release("shielded_history");
  });
  await expect.poll(reads).toBeGreaterThan(before);
  for (const lock of [TIE_L2, TIE_L1]) {
    await expect(row(lock).getByTestId("tx-amount-placeholder")).toBeVisible();
    await expect(row(lock).locator(".tx-row-amount")).toHaveCount(0);
  }
  await expect(adds).toHaveCount(0);
  await row(TIE_L2).click();
  const summary = page.getByTestId("tx-detail-summary");
  await expect(summary).toHaveAttribute("data-figure-held", "true");
  await expect(summary).not.toHaveAttribute("data-figure-held", { timeout: 4_000 });
  await expect(page.getByTestId("tx-detail-no-amount")).toHaveText("Amount not known");
  await expect(page.getByTestId("tx-detail-amount")).toHaveCount(0);
  await expect(page.getByTestId("tx-detail-left-core")).toContainText("2.00100263");
  await page.keyboard.press("Escape");
  await page.evaluate(() => (window as unknown as { releaseLocks: () => void }).releaseLocks());
  await expect(row(TIE_L2).locator(".tx-row-amount")).toHaveAttribute("title", /^\u2066?1\.99935/);
  await expect(row(TIE_L1).locator(".tx-row-amount")).toHaveAttribute("title", /^\u2066?1\.99835/);
  await expect(adds).toHaveCount(0);
  await row(TIE_L2).click();
  await expect(page.getByTestId("tx-detail-amount")).toHaveText(/^\u2066?1\.99935/);
  expect(errors).toEqual([]);
});
