import { expect, test, type Page } from "@playwright/test";
import { FIXTURE_PASSPHRASE } from "../src/fixture/scenarios";
import { fixtureUrl, network, syncReading, trackPageErrors } from "./helpers";

// The network goes while the app is open (src/api/queryDefaults.ts): what dw-app answers by itself is still
// read, what it can't answer says so, and the network's return heals it without a restart.

const lock = (page: Page) => page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }));
async function unlock(page: Page) {
  await page.getByTestId("lock-field").fill(FIXTURE_PASSPHRASE);
  await page.getByTestId("lock-field").press("Enter");
}

for (const when of ["before the lock", "at the lock screen"] as const)
  test(`a wallet opens with no network, gone ${when}`, async ({ page }) => {
    const errors = trackPageErrors(page);
    await page.goto(fixtureUrl("locked", "light"));
    await unlock(page);
    await expect(page.getByTestId("hero")).toBeVisible();
    if (when === "before the lock") await network(page, false);
    await lock(page);
    await expect(page.getByTestId("lock-field")).toBeVisible();
    await network(page, false);
    await unlock(page);
    await expect(page.getByTestId("lock-screen")).toHaveCount(0);
    await expect(page.getByTestId("hero")).toContainText("32.04");
    expect(errors).toEqual([]);
  });

test("a page opened with no network reads what the app has", async ({ page }) => {
  await page.goto(fixtureUrl("dashpay-registered", "light"));
  await expect(page.getByTestId("hero")).toBeVisible();
  await network(page, false);
  await page.getByTestId("sidebar-contacts").click();
  await expect(page.getByTestId("contacts-list").locator("li, [role=option], button").first()).toBeVisible();
});

test("contacts that can't be read with no network say so, never that there are none, and come with the network", async ({ page }) => {
  await page.goto(fixtureUrl("dashpay-registered", "light"));
  await expect(page.getByTestId("hero")).toBeVisible();
  await network(page, false);
  await page.evaluate(() => window.__dwFixture!.fail("dashpay_contacts", "none"));
  await page.getByTestId("sidebar-contacts").click();
  await expect(page.getByRole("button", { name: "Try again" }).first()).toBeVisible();
  await expect(page.getByTestId("contacts-empty")).toHaveCount(0);
  await page.evaluate(() => window.__dwFixture!.fail("dashpay_contacts", null));
  await network(page, true);
  await expect(page.getByRole("button", { name: "Try again" })).toHaveCount(0);
});

for (const by of ["the system", "sync", "sync alone, both times", "sync, after one late block"] as const) test(`gift cards bought are never said to be none with no network, and are there once it is back: ${by} says so`, async ({ page }) => {
  await page.clock.install();
  // Linux, where NetworkManager doesn't manage the network: the web view is "offline" all the time.
  if (by === "sync alone, both times") await page.addInitScript(() => Object.defineProperty(navigator, "onLine", { configurable: true, value: false }));
  await page.goto(fixtureUrl("funded", "light", "&network=mainnet&giftCards=on"));
  await expect(page.getByTestId("hero")).toBeVisible();
  // dw-app answers "can sign in" while CTX can't renew the session, a success (gift_cards/ctx_commands.rs).
  const ctx = (kind: "signedIn" | "canSignIn") =>
    page.evaluate((k) => {
      const { world } = window.__dwFixture!;
      const { walletId } = world.wallets[0].summary;
      const createdAt = Math.floor(Date.now() / 1000);
      const card = {
        id: "ctx-order-1", merchantName: "Corner Roast Coffee", cents: 2_500, status: "fulfilled", invoice: null, request: null, txid: "7e".repeat(32),
        paymentUnknown: false, createdAt, expiresAt: createdAt + 120, walletId, paid: true, redeemHost: null,
      } as NonNullable<typeof world.ctxGiftCards>["orders"][number];
      const saved = (world.ctxGiftCards ??= { account: { kind: "signedOut" }, pendingEmail: null, orders: [card], nextOrderId: 2 });
      saved.orders = [card];
      saved.account = { kind: k, email: "ctx@example.invalid" };
    }, kind);
  // The app asked at its start. The fixture's stores ask each time.
  if (by === "sync alone, both times") await page.evaluate(() => Object.defineProperty(navigator, "onLine", { configurable: true, value: true }));
  await ctx("canSignIn");
  // Stores has its directory from before.
  await page.getByTestId("sidebar-explore").click();
  await expect(page.getByTestId("explore-my-cards")).toBeVisible();
  // Not Home: what it says of the network must not depend on its being open.
  await page.getByTestId("sidebar-settings").click();
  const { connectedPeers, tipHeight } = await syncReading(page);
  if (by !== "sync alone, both times") await network(page, false);
  if (by === "sync, after one late block") await syncReading(page, { tipHeight: tipHeight! + 1 });
  if (by !== "the system" && by !== "sync") {
    await syncReading(page, { connectedPeers: 0, secondsSinceProgress: 0 });
    await page.clock.runFor(16_000);
  }
  await page.getByTestId("sidebar-explore").click();
  await page.getByTestId("explore-my-cards").click();
  await expect(page.getByTestId("gift-orders-loading")).toBeVisible();
  await expect(page.getByTestId("gift-orders-empty")).toHaveCount(0);
  await ctx("signedIn");
  if (by === "the system") await network(page, true);
  else await syncReading(page, { connectedPeers: connectedPeers + 1, secondsSinceProgress: 0 });
  await expect(page.getByTestId("gift-order-ctx-order-1")).toBeVisible();
});

test("Bitrefill's cards alone are waited for too: stored ones only are not taken for all", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light", "&network=mainnet"));
  await page.getByTestId("sidebar-settings").click();
  await page.getByRole("checkbox", { name: "Bitrefill", exact: true }).check();
  await page.getByTestId("sidebar-explore").click();
  await expect(page.getByTestId("explore-my-cards")).toBeVisible();
  await page.getByTestId("sidebar-home").click();
  await network(page, false);
  const reads = () => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "bitrefill_gift_card_orders").length);
  const before = await reads();
  await page.getByTestId("sidebar-explore").click();
  await page.getByTestId("explore-my-cards").click();
  await expect(page.getByTestId("gift-orders-loading")).toBeVisible();
  expect(await reads()).toBe(before);
  await network(page, true);
  await expect(page.getByTestId("gift-orders-empty")).toBeVisible();
  expect(await reads()).toBeGreaterThan(before);
});
