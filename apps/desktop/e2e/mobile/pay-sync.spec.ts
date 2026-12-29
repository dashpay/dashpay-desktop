import { expect, test, type Page } from "./base";
import { authorize } from "../helpers";
import { fromMore, horizontalOverflow, openGiftOnPhone, openPhone, settle, tapPin } from "./phone";

// A payment that first moves Dash to the Dash wallet, on a phone: its review waits for the sync, the words fit beside
// the PIN pad or the field, and nothing is approved meanwhile.

const DASH_ADDRESS = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";
const STARTING = "The wallet is still starting. You can send this payment in a moment.";
const STOPPED = "Syncing has stopped, so this payment can't be sent. Nothing was paid. To start the sync again, restart the app.";

const os = (name: string) => (name.startsWith("android") ? "android" : "ios");
const sync = (page: Page, state: "ready" | "starting" | "checking" | "stopped" | "rescanning" | "rescanFirst" | "onHold") => page.evaluate((state) => void (window.__dwFixture!.world.paymentSync = state), state);
const hold = (page: Page) => page.getByTestId("pay-sync-hold");
const asked = (page: Page) => page.evaluate(() => window.__dwFixture!.calls.filter((c) => ["authorize", "authorize_set", "unshield_to_core", "send_route_start"].includes(c)));

/** The whole of `testId` is on screen and nothing lies over its middle. */
async function onScreen(page: Page, testId: string) {
  const seen = await page.getByTestId(testId).evaluate((el) => {
    const b = el.getBoundingClientRect();
    const hit = document.elementFromPoint(b.left + b.width / 2, b.top + b.height / 2);
    return b.top >= 0 && b.bottom <= innerHeight && b.left >= 0 && b.right <= innerWidth && !!hit && (hit === el || el.contains(hit));
  });
  expect(seen, `${testId} is seen whole`).toBe(true);
}

async function toSendReview(page: Page, project: string, extra = "") {
  await openPhone(page, "funded", "light", `&paymentSync=starting${extra}`, os(project));
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await page.getByTestId("pay-from-fold").tap();
  await page.getByTestId("pay-from-fold-sheet").waitFor();
  await page.getByText("Shielded balance", { exact: true }).first().tap();
  await page.getByTestId("pay-address").fill(DASH_ADDRESS);
  await page.getByTestId("pay-amount").tap();
  for (const k of "0.1") await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
  await expect(page.getByTestId("pay-continue")).toBeEnabled({ timeout: 15_000 });
  await page.getByTestId("pay-continue").tap();
  await expect(page.getByTestId("pay-route-sheet")).toBeVisible();
}

test("Send from Shielded on a phone waits for the sync, and goes once it runs", async ({ page }, info) => {
  await toSendReview(page, info.project.name);
  const go = page.getByTestId("pay-route-go");
  await expect(hold(page)).toHaveText(STARTING);
  await expect(go).toBeDisabled();
  await sync(page, "stopped");
  await expect(hold(page)).toHaveText(STOPPED);
  await expect(go).toBeDisabled();
  await settle(page);
  await onScreen(page, "pay-sync-hold");
  expect(await horizontalOverflow(page)).toEqual([]);
  for (const [state, text] of [["onHold", "Syncing waits for Wi-Fi, so this payment can't be sent. Nothing was paid. To sync again, connect to Wi-Fi, or choose Download now on Home."], ["rescanning", "The wallet is still syncing. Try again once it has finished."], ["rescanFirst", "Your Dash is held until a check finishes. Run Rescan from the wallet's birth in Repair."]] as const) {
    await sync(page, state);
    await expect(hold(page)).toHaveText(text);
    await expect(go).toBeDisabled();
    await settle(page);
    await onScreen(page, "pay-sync-hold");
    expect(await horizontalOverflow(page)).toEqual([]);
  }
  expect(await asked(page)).toEqual([]);
  await sync(page, "ready");
  await expect(hold(page)).toHaveCount(0);
  await authorize(page, go);
  await expect(page.getByTestId("pay-route-sheet")).toContainText("Payment sent", { timeout: 15_000 });
});

test("a sync that stops after the move shows on a phone, in Send's sheet and on the payment", async ({ page }, info) => {
  await toSendReview(page, info.project.name);
  await sync(page, "ready");
  await expect(hold(page)).toHaveCount(0);
  await page.evaluate(() => void (window.__dwFixture!.world.sendRoutePaysAfterMs = null));
  await authorize(page, page.getByTestId("pay-route-go"));
  await sync(page, "stopped");
  const said = "Not paid yet. The Dash for this payment may be on its way to your Dash wallet. If it is, it shows once the sync runs, and the payment goes on by itself or when you choose Resume. To start the sync again, restart the app.";
  const sheet = page.getByTestId("pay-route-sheet");
  await expect(sheet).toContainText(said);
  await settle(page);
  expect(await horizontalOverflow(page)).toEqual([]);
});

for (const [width, height] of [[390, 844], [360, 740], [320, 568]] as const)
  for (const scale of ["1", "1.3"])
    test(`a card paid from Shielded holds its PIN pad while the sync is off, at ${width} × ${height}, text ${scale}`, async ({ page }, info) => {
      test.slow();
      await page.setViewportSize({ width, height });
      await openPhone(page, "funded", "light", `&network=mainnet&unlock=pin-nobio&giftCards=on&textScale=${scale}`, os(info.project.name));
      await fromMore(page, "explore-spend");
      await page.evaluate(() => {
        const f = window.__dwFixture!;
        const w = f.world.wallets[0];
        w.coins = w.coins.map((c) => ({ ...c, spendable: false }));
        f.world.ctxPaymentRequest = "acknowledged";
        f.emit({ kind: "balances", network: f.world.launch.network.dirName, walletId: w.summary.walletId, balances: null });
      });
      await page.getByTestId("explore-scope-all").tap();
      await openGiftOnPhone(page, "hudson market");
      await page.getByRole("button", { name: "$25" }).tap();
      await page.getByTestId("gift-quote-submit").tap();
      await page.getByTestId("ctx-account-panel").getByLabel("Email", { exact: true }).fill("ctx@example.invalid");
      await page.getByRole("button", { name: "Send login code" }).tap();
      await page.getByLabel("Verification code", { exact: true }).fill("123456");
      await page.getByRole("button", { name: "Verify" }).tap();
      await expect(page.getByTestId("ctx-account-panel")).toHaveCount(0);
      await page.getByTestId("gift-quote-submit").tap();
      await sync(page, "stopped");
      await page.getByTestId("ctx-request-checkout").getByRole("button", { name: "Continue to Pay" }).tap();
      await expect(hold(page)).toHaveText(STOPPED);
      // Said in the pad's place: no key to press, and the review is as high as it is with the pad.
      const key = page.getByTestId("pay-confirm-pin-key-1");
      await expect(key).toHaveCount(0);
      await settle(page);
      // The smallest phone shows the facts first and scrolls to its pad.
      if (height < 600) await hold(page).evaluate((el) => el.scrollIntoView({ block: "center" }));
      await onScreen(page, "pay-sync-hold");
      const held = (await page.getByTestId("pay-confirm-credential").boundingBox())!;
      expect(await horizontalOverflow(page)).toEqual([]);
      expect(await asked(page)).toEqual([]);
      await sync(page, "ready");
      await expect(hold(page)).toHaveCount(0);
      await expect(key).toBeEnabled({ timeout: 15_000 });
      const pad = (await page.getByTestId("pay-confirm-credential").boundingBox())!;
      if (height >= 600) expect(Math.abs(pad.y - held.y), "the pad comes in the place kept for it").toBeLessThanOrEqual(1);
      expect(Math.abs(pad.height - held.height), "and is as high").toBeLessThanOrEqual(1);
      await tapPin(page, "pay-confirm-pin");
      await expect.poll(() => asked(page)).toEqual(["authorize_set", "unshield_to_core"]);
    });
