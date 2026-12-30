import { expect, test, type Page } from "@playwright/test";
import { seriousAxeViolations } from "./axe";
import { fixtureUrl, THEMES, trackPageErrors } from "./helpers";

// A move between the wallet's own balances shows the amount that arrived. Until the app has read it, or when no
// record says it, Home, Activity, its Table and the details say so, and never show the amount sent in its place.

const MOVES = [
  { name: "Shield", txid: "11".repeat(32), sent: "5.00", left: "5.00000226", arrived: "4.998" },
  { name: "Top Up", txid: "13".repeat(32), sent: "1.00", left: "1.00000226", arrived: "0.9994" },
] as const;

const row = (page: Page, txid: string) => page.locator(`button.tx-row[data-txid="${txid}"]`);
const cells = (page: Page, txid: string) => page.locator("tr", { has: page.locator(`[data-txid="${txid}"]`) }).locator("td.num");

/** Lists a move of 3 made just now, a Shield or a Top Up. The engine says that a transaction is in history, and
 * nothing about the balance it goes to. */
async function newMove(page: Page, name: "Shield" | "Top Up", status: "unconfirmed" | "confirming", onTheWay: boolean): Promise<string> {
  const txid = "2c".repeat(32);
  await page.evaluate(({ like, txid, name, kind, onTheWay }) => {
    const fixture = window.__dwFixture!;
    const wallet = fixture.world.wallets[0];
    const move = wallet.rows.find((r) => r.txid === like)!;
    const mined = kind === "confirming";
    const first = wallet.rows[0];
    wallet.rows.unshift({ ...move, txid, amount: -300_000_226, status: { kind, confirmations: mined ? 1 : 0, instantLocked: true, chainLocked: false, maturesIn: null }, blockHeight: mined ? first.blockHeight! + 1 : null, timestamp: first.timestamp! + 60 });
    const { shielded, platform } = fixture.world.pending;
    const lock = { txid, duffs: 300_000_000, proved: true, consumptionUnknown: false };
    // New lists: a read held since before answers with the old one.
    if (onTheWay && name === "Shield") shielded!.pendingShields = [...shielded!.pendingShields, { ...lock, used: false } as never];
    if (onTheWay && name === "Top Up") platform!.funds = [...platform!.funds, { ...lock, state: "ready" } as never];
    fixture.emit({ kind: "historyChanged", network: fixture.world.launch.network.dirName, walletId: wallet.summary.walletId, txids: [txid] });
  }, { like: MOVES.find((m) => m.name === name)!.txid, txid, name, kind: status, onTheWay });
  return txid;
}

for (const theme of THEMES) {
  test(`after a start, a move shows no amount until the app has read what arrived (${theme})`, async ({ page }) => {
    const errors = trackPageErrors(page);
    await page.goto(fixtureUrl("move-names", theme, "&hold=shielded_history&hold=platform_activity"));
    await page.getByTestId("toolbar").waitFor();
    for (const screen of ["home", "activity"]) {
      if (screen === "activity") await page.getByTestId("sidebar-activity").click();
      for (const move of MOVES) {
        await expect(row(page, move.txid).getByTestId("tx-amount-placeholder")).toBeVisible();
        await expect(row(page, move.txid).locator(".tx-row-amount")).toHaveCount(0);
        await expect(row(page, move.txid)).not.toContainText(move.sent);
      }
    }
    await page.getByTestId("tx-mode-table").click();
    for (const move of MOVES) await expect(cells(page, move.txid).first().getByTestId("tx-amount-placeholder")).toBeVisible();
    await page.getByTestId("tx-mode-list").click();
    const height = (await row(page, MOVES[0].txid).boundingBox())!.height;
    await page.evaluate(() => {
      window.__dwFixture!.release("shielded_history");
      window.__dwFixture!.release("platform_activity");
    });
    for (const move of MOVES) await expect(row(page, move.txid).locator(".tx-row-amount")).toHaveAttribute("title", new RegExp(`^\u2066?${move.arrived.replace(".", "\\.")}`));
    await expect(page.getByTestId("tx-amount-placeholder")).toHaveCount(0);
    expect((await row(page, MOVES[0].txid).boundingBox())!.height).toBe(height);
    expect(errors).toEqual([]);
  });

  test(`in a restored wallet without a record of what arrived, a move says its amount isn't known (${theme})`, async ({ page }) => {
    const errors = trackPageErrors(page);
    await page.goto(fixtureUrl("move-names-not-known", theme));
    await page.getByTestId("toolbar").waitFor();
    for (const screen of ["home", "activity"]) {
      if (screen === "activity") await page.getByTestId("sidebar-activity").click();
      for (const move of MOVES) {
        await expect(row(page, move.txid)).toContainText(move.name);
        await expect(row(page, move.txid)).toContainText("Amount not known");
        await expect(row(page, move.txid).locator(".tx-row-amount")).toHaveCount(0);
        await expect(row(page, move.txid)).not.toContainText(move.sent);
      }
    }
    for (const move of MOVES) {
      await row(page, move.txid).click();
      await expect(page.getByTestId("tx-detail-title")).toHaveText(move.name);
      await expect(page.getByTestId("tx-detail-no-amount")).toHaveText("Amount not known");
      await expect(page.getByTestId("tx-detail-amount")).toHaveCount(0);
      // What left the Dash wallet is known, and said as that.
      await expect(page.getByTestId("tx-detail-left-core")).toContainText("Dash");
      await expect(page.getByTestId("tx-detail-left-core")).toContainText(move.left);
      expect(await seriousAxeViolations(page)).toEqual([]);
      await page.keyboard.press("Escape");
      await expect(page.getByTestId("tx-detail-title")).toHaveCount(0);
    }
    await page.getByTestId("tx-mode-table").click();
    for (const move of MOVES) {
      await expect(cells(page, move.txid).first()).toHaveText("Amount not known");
      await expect(cells(page, move.txid).first()).not.toHaveAttribute("title");
    }
    expect(errors).toEqual([]);
  });
}

test("a move made just now is asked about again, and reads Pending with what was sent, then what arrived", async ({ page }) => {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl("move-names", "light"));
  await page.getByTestId("toolbar").waitFor();
  await page.getByTestId("sidebar-activity").click();
  await row(page, MOVES[0].txid).waitFor();
  const txid = await newMove(page, "Shield", "unconfirmed", true);
  await expect(row(page, txid)).toContainText("Pending");
  await expect(row(page, txid).locator(".tx-row-amount")).toContainText("3.00");
  await page.evaluate((txid) => {
    const fixture = window.__dwFixture!;
    const shielded = fixture.world.pending.shielded!;
    shielded.pendingShields = [];
    shielded.activity = [{ id: "sh-new-add", kind: "shieldFromCore", direction: "selfTransfer", credits: "299800000000", feeCredits: null, counterparty: null, memo: null, blockHeight: null, status: "confirmed", createdAt: Math.floor(Date.now() / 1000), coreTxid: txid }, ...shielded.activity];
    fixture.emit({ kind: "platform", network: fixture.world.launch.network.dirName, walletId: fixture.world.wallets[0].summary.walletId, change: { domain: "shielded" } });
  }, txid);
  await expect(row(page, txid).locator(".tx-row-amount")).toHaveAttribute("title", /^\u2066?2\.998/);
  await expect(row(page, txid)).not.toContainText("Pending");
  expect(errors).toEqual([]);
});

for (const { name } of MOVES) {
  test(`a move listed while the first read is still out is asked about again once it answers (${name})`, async ({ page }) => {
    const read = name === "Shield" ? "shielded_status" : "pending_platform_funds";
    await page.goto(fixtureUrl("move-names", "light", `&hold=${read}`));
    await page.getByTestId("toolbar").waitFor();
    await page.getByTestId("sidebar-activity").click();
    await expect.poll(() => page.evaluate((read) => window.__dwFixture!.calls.includes(read), read)).toBe(true);
    const txid = await newMove(page, name, "unconfirmed", true);
    await expect(row(page, txid).getByTestId("tx-amount-placeholder")).toBeVisible();
    await page.evaluate((read) => window.__dwFixture!.release(read as "shielded_status"), read);
    await expect(row(page, txid).locator(".tx-row-amount")).toContainText("3.00");
    await expect(row(page, txid)).toContainText("Pending");
  });

  test(`a move still confirming that no record names says its amount isn't known (${name})`, async ({ page }) => {
    await page.goto(fixtureUrl("move-names-not-known", "light"));
    await page.getByTestId("toolbar").waitFor();
    await page.getByTestId("sidebar-activity").click();
    await row(page, MOVES[0].txid).waitFor();
    const txid = await newMove(page, name, "confirming", false);
    await expect(row(page, txid)).toContainText("Amount not known");
    await expect(page.getByTestId("tx-amount-placeholder")).toHaveCount(0);
    await row(page, txid).click();
    await expect(page.getByTestId("tx-detail-no-amount")).toHaveText("Amount not known");
    await page.keyboard.press("Escape");
    // Home keeps what Activity learned of it.
    await page.getByTestId("sidebar-home").click();
    await expect(row(page, txid)).toContainText("Amount not known");
  });
}
