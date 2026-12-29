import { expect, test, type Page } from "./base";
import { openPhone } from "./phone";

// A payment the payer can still take back (not InstantSend-locked, not confirmed) is only seen: Receive shows
// the spinner and the amount on the code, no check, and the app says "Received" once it locks (funds review S3).

async function openReceive(page: Page) {
  await openPhone(page, "fiat-testnet-dash-only", "light");
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-receive").tap();
  await page.getByTestId("receive-qr").waitFor();
}

const address = async (page: Page) => (await page.getByTestId("receive-address").textContent())!.replace(/\s/g, "");
const newestTxid = (page: Page) => page.evaluate(() => window.__dwFixture!.world.wallets[0].rows[0].txid);

test("an unlocked payment on the code is seen, then received once it locks, in the same place", async ({ page }) => {
  await openReceive(page);
  const to = await address(page);
  await page.evaluate((a) => window.__dwFixture!.receivePayment(150_000_000, undefined, a, "unlocked"), to);
  const moment = page.getByTestId("receive-moment");
  await expect(moment).toHaveAttribute("data-state", "seen");
  await expect(moment.locator(".spinner")).toBeVisible();
  await expect(moment).toContainText("1.50");
  await expect(moment.locator(".received-moment-check")).toHaveCount(0);
  await expect(page.getByRole("status").filter({ hasText: "Confirming" })).toHaveCount(1);
  await expect(moment.getByText("Payment received")).toBeHidden();
  await moment.evaluate((el) => Promise.all(el.getAnimations({ subtree: true }).filter((a) => a.effect?.getTiming().iterations !== Infinity).map((a) => a.finished)));
  const seenBox = await moment.boundingBox();
  const amountBox = await moment.locator(".received-moment-amount").boundingBox();
  await page.evaluate(async () => {
    const f = window.__dwFixture!;
    f.lockPayment(f.world.wallets[0].rows[0].txid);
  });
  await expect(moment).toHaveAttribute("data-state", "received");
  await expect(moment.getByText("Payment received")).toBeVisible();
  // No shift between the two states.
  expect(await moment.boundingBox()).toEqual(seenBox);
  expect(await moment.locator(".received-moment-amount").boundingBox()).toEqual(amountBox);
});

test("away from Receive, the Received toast waits for the lock", async ({ page }) => {
  await openPhone(page, "fiat-testnet-dash-only", "light");
  await page.evaluate(() => window.__dwFixture!.receivePayment(150_000_000, undefined, undefined, "unlocked"));
  await page.waitForTimeout(800);
  await expect(page.locator(".toast")).toHaveCount(0);
  const txid = await newestTxid(page);
  await page.evaluate((t) => window.__dwFixture!.lockPayment(t), txid);
  await expect(page.locator(".toast")).toContainText("Received 1.50");
});

test("a lock that comes after the hold: the code and its seen state stay until then; the bell says it is confirming", async ({ page }) => {
  await openReceive(page);
  const to = await address(page);
  await page.evaluate((a) => window.__dwFixture!.receivePayment(150_000_000, undefined, a, "unlocked"), to);
  const moment = page.getByTestId("receive-moment");
  await expect(moment).toHaveAttribute("data-state", "seen");
  // Longer than the 4 s a received payment holds its code: the payment, only seen, keeps it.
  await page.waitForTimeout(5_000);
  await expect(moment).toHaveAttribute("data-state", "seen");
  expect(await address(page)).toBe(to);
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    f.lockPayment(f.world.wallets[0].rows[0].txid);
  });
  await expect(moment).toHaveAttribute("data-state", "received");
  // Then the next address, as for a payment that came locked.
  await expect(moment).toHaveCount(0, { timeout: 15_000 });
  expect(await address(page)).not.toBe(to);
});

test("the bell says an unlocked payment is confirming, then received", async ({ page }) => {
  await openPhone(page, "fiat-testnet-dash-only", "light");
  await page.evaluate(() => window.__dwFixture!.receivePayment(150_000_000, undefined, undefined, "unlocked"));
  await page.getByTestId("compact-bell").tap();
  const row = page.getByTestId("bell-payment").first().locator(".bell-row-title");
  await expect(row).toHaveText(/^Confirming 1\.50/);
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    f.lockPayment(f.world.wallets[0].rows[0].txid);
  });
  await expect(row).toHaveText(/^Received 1\.50/);
});

test("a seen payment that is double-spent leaves the code, and the bell says it was not received", async ({ page }) => {
  await openReceive(page);
  const to = await address(page);
  await page.evaluate((a) => window.__dwFixture!.receivePayment(150_000_000, undefined, a, "unlocked"), to);
  const moment = page.getByTestId("receive-moment");
  await expect(moment).toHaveAttribute("data-state", "seen");
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    const w = f.world.wallets[0];
    const txid = w.rows[0].txid;
    w.rows = w.rows.map((r) => (r.txid === txid ? { ...r, status: { ...r.status, kind: "conflicted" } } : r));
    f.emit({ kind: "historyChanged", network: f.world.launch.network.dirName, walletId: w.summary.walletId, txids: [txid] });
  });
  await expect(moment).toHaveCount(0);
  await page.goBack();
  await page.getByTestId("compact-bell").tap();
  await expect(page.getByTestId("bell-payment").first().locator(".bell-row-title")).toHaveText(/^1\.50 tDASH not received$/);
});

test("a payment seen past the hold taps once when it locks, not before", async ({ page }) => {
  await page.addInitScript(() => {
    const w = window as unknown as { __vibrated: unknown[] };
    w.__vibrated = [];
    Object.defineProperty(navigator, "vibrate", { configurable: true, value: (p: unknown) => (w.__vibrated.push(p), true) });
  });
  await openReceive(page);
  const to = await address(page);
  await page.evaluate((a) => window.__dwFixture!.receivePayment(150_000_000, undefined, a, "unlocked"), to);
  const moment = page.getByTestId("receive-moment");
  await expect(moment).toHaveAttribute("data-state", "seen");
  await page.waitForTimeout(5_000);
  // The success pattern; a tap on a button is a single short one.
  const successes = () => page.evaluate(() => (window as unknown as { __vibrated: unknown[] }).__vibrated.filter((p) => JSON.stringify(p) === "[10,40,10]").length);
  expect(await successes()).toBe(0);
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    f.lockPayment(f.world.wallets[0].rows[0].txid);
  });
  await expect(moment).toHaveAttribute("data-state", "received");
  await expect.poll(successes).toBe(1);
  await expect(page.getByTestId("receive-moment")).toHaveCount(0, { timeout: 15_000 });
  expect(await successes()).toBe(1);
});

test("a batch with one payment double-spent: the toast says the other once it locks", async ({ page }) => {
  await openPhone(page, "fiat-testnet-dash-only", "light");
  const [dead, kept] = await page.evaluate(() => {
    const f = window.__dwFixture!;
    const w = f.world.wallets[0];
    const network = f.world.launch.network.dirName;
    const walletId = w.summary.walletId;
    const ids = ["feedbad1", "feedbad2"].map((s) => s.padStart(64, "0"));
    const row = (txid: string, amount: number) => ({
      ...w.rows[0],
      txid,
      amount,
      category: "received" as const,
      txType: "recvWithAddress" as const,
      fee: null,
      blockHeight: null,
      status: { kind: "unconfirmed" as const, confirmations: 0, instantLocked: false, chainLocked: false, maturesIn: null },
    });
    w.rows = [row(ids[0], 100_000_000), row(ids[1], 50_000_000), ...w.rows];
    f.emit({ kind: "historyChanged", network, walletId, txids: ids });
    f.emit({ kind: "newTransactions", network, walletId, txids: ids, live: [true, true], count: 2, catchUp: false });
    return ids;
  });
  await page.waitForTimeout(800);
  await expect(page.locator(".toast")).toHaveCount(0);
  await page.evaluate((txid) => {
    const f = window.__dwFixture!;
    const w = f.world.wallets[0];
    w.rows = w.rows.map((r) => (r.txid === txid ? { ...r, status: { ...r.status, kind: "conflicted" } } : r));
    f.emit({ kind: "historyChanged", network: f.world.launch.network.dirName, walletId: w.summary.walletId, txids: [txid] });
  }, dead);
  await page.waitForTimeout(500);
  await expect(page.locator(".toast")).toHaveCount(0);
  await page.evaluate((txid) => window.__dwFixture!.lockPayment(txid), kept);
  await expect(page.locator(".toast")).toHaveText(/Received 0\.50/);
  await expect(page.locator(".toast")).toHaveCount(1);
});
