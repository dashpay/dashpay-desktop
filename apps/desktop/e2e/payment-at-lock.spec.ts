import { expect, test, type Page } from "@playwright/test";
import { FIXTURE_PASSPHRASE } from "../src/fixture/scenarios";
import { fixtureUrl, trackPageErrors } from "./helpers";
import { calls, expectNotShown, expectSaidOnce, holdLock, keepToasts, lockReported, paymentArrives, paymentArrivesAsItLocks, SHOWN, toastsWith } from "./paymentAtLock";

// A payment that arrives while the app is locking is shown after the unlock, once.

async function unlock(page: Page) {
  await page.getByTestId("lock-field").fill(FIXTURE_PASSPHRASE);
  await page.getByTestId("lock-field").press("Enter");
  await page.getByTestId("lock-screen").waitFor({ state: "detached" });
  await page.getByTestId("hero").waitFor();
}

async function openWallet(page: Page) {
  const errors = trackPageErrors(page);
  await keepToasts(page);
  await page.goto(fixtureUrl("locked", "light"));
  await unlock(page);
  return errors;
}

test("a payment that arrives while Lock is under way is in the bell after the unlock, without a toast", async ({ page }) => {
  const errors = await openWallet(page);
  const lock = await holdLock(page);
  const asked = (await calls(page)).length;
  await page.getByTestId("toolbar-lock").click();
  await lock.asked();
  await paymentArrives(page);
  await expectNotShown(page);
  const meanwhile = (await calls(page)).slice(asked);
  for (const read of ["tx_notices", "balance", "history_page"]) expect(meanwhile).not.toContain(read);
  await lock.release();
  await page.getByTestId("lock-field").waitFor();
  await expectNotShown(page);
  await unlock(page);
  await expectSaidOnce(page, "toolbar-bell", 0);
  expect(errors).toEqual([]);
});

test("a payment that arrives as the app locks by itself is in the bell after the unlock, without a toast", async ({ page }) => {
  const errors = await openWallet(page);
  await paymentArrivesAsItLocks(page);
  await expectNotShown(page);
  await lockReported(page);
  await page.getByTestId("lock-field").waitFor();
  await expectNotShown(page);
  await unlock(page);
  await expectSaidOnce(page, "toolbar-bell", 0);
  expect(errors).toEqual([]);
});

test("a payment that arrives during a lock that fails is said at once, and the balance is read again", async ({ page }) => {
  await openWallet(page);
  await page.evaluate(() => window.__dwFixture!.fail("lock", "none"));
  const lock = await holdLock(page);
  await page.getByTestId("toolbar-lock").click();
  await lock.asked();
  await paymentArrives(page);
  await expectNotShown(page);
  const asked = (await calls(page)).length;
  await lock.release();
  await expect.poll(async () => (await calls(page)).slice(asked)).toEqual(expect.arrayContaining(["tx_notices", "balance", "history_page"]));
  await expect(page.getByTestId("lock-field")).toHaveCount(0);
  const failed = "Could not lock the wallet";
  await expect(page.getByTestId("toast")).toContainText(failed);
  // The payment's toast waits for the failure's.
  await expect.poll(() => toastsWith(page, failed), { timeout: 10_000 }).toEqual([failed, SHOWN]);
  await expectSaidOnce(page, "toolbar-bell", 1);
});

test("a payment seen before Lock that is confirmed while the lock is under way gets no toast, and is in the bell after the unlock", async ({ page }) => {
  const errors = await openWallet(page);
  await paymentArrives(page, "unlocked");
  await expect.poll(async () => (await calls(page)).includes("tx_notices")).toBe(true);
  const lock = await holdLock(page);
  await page.getByTestId("toolbar-lock").click();
  await lock.asked();
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    f.lockPayment(f.world.wallets[0].rows[0].txid);
  });
  await page.evaluate(() => new Promise((r) => setTimeout(r, 300)));
  expect(await toastsWith(page, SHOWN)).toEqual([]);
  await lock.release();
  await page.getByTestId("lock-field").waitFor();
  await unlock(page);
  await expectSaidOnce(page, "toolbar-bell", 0);
  expect(errors).toEqual([]);
});

test("the lock screen's Receive offers the next address when a payment came in while the app was locking", async ({ page }) => {
  const errors = await openWallet(page);
  await page.getByTestId("sidebar-receive").click();
  const current = () => page.evaluate(() => window.__dwFixture!.world.wallets[0].receive.firstUnused);
  await expect.poll(async () => (await calls(page)).includes("current_receive_address")).toBe(true);
  const before = await current();
  const lock = await holdLock(page);
  await page.getByTestId("toolbar-lock").click();
  await lock.asked();
  const paid = await page.evaluate(() => window.__dwFixture!.receivePayment(123_456_789));
  expect(await current()).toBeGreaterThan(before);
  // The addresses the lock screen makes a code for.
  const offered = await page.evaluateHandle(() => {
    const tauri = (window as unknown as { __TAURI_INTERNALS__: { invoke: (cmd: string, ...rest: unknown[]) => Promise<unknown> } }).__TAURI_INTERNALS__;
    const invoke = tauri.invoke;
    const seen: string[] = [];
    tauri.invoke = (cmd, ...rest) => {
      if (cmd === "build_payment_uri") seen.push(JSON.stringify(rest));
      return invoke(cmd, ...rest);
    };
    return seen;
  });
  await lock.release();
  await page.getByTestId("lock-field").waitFor();
  await page.getByTestId("lock-quick-receive").click();
  await page.getByTestId("quick-receive-qr").waitFor();
  const codes = await offered.jsonValue();
  expect(codes.length).toBeGreaterThan(0);
  expect(codes.join()).not.toContain(paid);
  expect(errors).toEqual([]);
});
