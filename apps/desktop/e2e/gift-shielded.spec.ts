import { expect, test, type Page } from "@playwright/test";
import { FIXTURE_PASSPHRASE } from "../src/fixture/scenarios";
import { seriousAxeViolations } from "./axe";
import { windowCheckout } from "./giftCheckout";
import { CHECKOUT_KINDS } from "./giftCheckoutUnit";
import { cardsrelayCard, cardsrelayOrder, dashWalletHolds, giftRow, openGift, pricesOn, reaches, toStores } from "./giftShielded";
import { fixtureUrl, FUNCTIONAL_THEMES, THEMES, type Theme } from "./helpers";
import { expectLanguagesFit } from "./languageFit";
import { hold, release } from "./transfer";

// A gift card bought by a wallet whose Dash wallet can't pay for it and whose Shielded balance can.
// To the buyer it is the same purchase: the same quote, the same review, one Send. Underneath, what
// is missing moves from Shielded to the wallet's own Dash wallet, and the card is paid from there
// as soon as that Dash is in, so the seller gets an ordinary Dash payment. No sheet of the move
// ever shows. Where the wallet knows a price for DASH and one send from Shielded pays the whole card,
// a CardsRelay order asks for a Shielded payment instead, and that one send pays it.

/** The change coins this wallet's payments made. */
const changeMade = (page: Page) =>
  page.evaluate(() => {
    const { coins } = window.__dwFixture!.world.wallets[0];
    const sent = Object.values(window.__dwFixture!.world.send.sent);
    return coins.filter((c) => sent.some((s) => s.change?.txid === c.outpoint.txid && s.change.vout === c.outpoint.vout)).map((c) => c.amount);
  });

const calls = (page: Page) => page.evaluate(() => window.__dwFixture!.calls);
const made = async (page: Page, of: string[]) => (await calls(page)).filter((c) => of.includes(c));

/** Mainnet, signed in to PiggyCards, on Stores. */
async function piggy(page: Page, theme: Theme) {
  await page.goto(fixtureUrl("funded", theme, "&network=mainnet"));
  await expect(page.getByTestId("sidebar-home")).toBeVisible();
  await page.getByTestId("sidebar-settings").click();
  await page.getByRole("checkbox", { name: "PiggyCards", exact: true }).check({ timeout: 3000 });
  await toStores(page);
  await page.getByTestId("explore-my-cards").click();
  await page.getByTestId("gift-accounts-toggle").click();
  await page.getByLabel("Email", { exact: true }).fill("fixture@example.invalid");
  await page.getByLabel("I accept the PiggyCards terms and conditions").check();
  await page.getByRole("button", { name: "Send email code" }).click();
  await page.getByLabel("Email code", { exact: true }).fill("123456");
  await page.getByRole("button", { name: "Verify email" }).click();
  await expect(page.getByTestId("piggy-account-panel").getByRole("button", { name: "Sign out" })).toBeVisible();
  await page.getByTestId("gift-accounts-drawer").getByRole("button", { name: "Close", exact: true }).click();
  await page.getByTestId("explore-my-cards-back").click();
  await page.getByTestId("explore-scope-all").click();
  await page.getByLabel("Search merchants").fill("Market");
}

/** Send on the review: one authorization, as for any payment. */
async function confirm(page: Page, amount = "0.12345678") {
  await expect(page.getByTestId("pay-confirm")).toBeVisible();
  await expect(page.getByTestId("pay-confirm-amount")).toContainText(amount);
  const passphrase = page.getByTestId("pay-confirm-passphrase");
  if (await passphrase.isVisible()) await passphrase.fill("demo");
  await page.getByTestId("pay-confirm-send").click();
}

/** No sheet of a move between balances is up: the purchase shows its own steps only. */
async function noMoveSheet(page: Page) {
  await expect(page.getByTestId("transfer-body")).toHaveCount(0);
  await expect(page.getByTestId("shielded-body")).toHaveCount(0);
  await expect(page.getByRole("dialog", { name: "Unshield" })).toHaveCount(0);
}

const AUTH = ["authorize", "authorize_set"];

/** The wallet's scan is `behind` blocks short of the tip. */
const scanBehind = (page: Page, behind: number) =>
  page.evaluate((behind) => {
    const { world, emit } = window.__dwFixture!;
    world.wallets[0].scanHeight = world.sync.tipHeight! - behind;
    emit({ kind: "sync", network: world.launch.network.dirName, status: world.sync });
  }, behind);

for (const theme of FUNCTIONAL_THEMES) {
  test(`a wallet with only a Shielded balance buys a CardsRelay card as any other: one review, one Send (${theme})`, async ({ page }) => {
    await cardsrelayOrder(page, theme, 0);

    // The checkout is the usual one: the quote, and Continue.
    const go = page.getByRole("button", { name: "Continue to Pay" });
    await expect(go).toBeEnabled();
    await expect(page.getByTestId("gift-order-pane").locator(".form-problem")).toHaveCount(0);
    await go.click();

    // The review is the usual one: the invoice's amount, and a fee that holds what the move costs
    // (the fixture's 0.00275192) and the 200,000 duffs moved for the payment's own fee.
    await expect(page.getByTestId("pay-confirm-amount")).toContainText("0.12345678");
    await expect(page.getByTestId("pay-confirm-fee")).toContainText("0.00475192");
    await expect(page.getByTestId("pay-confirm-total")).toContainText("0.1282087");
    await noMoveSheet(page);
    expect(await made(page, ["unshield_to_core", ...AUTH])).toEqual([]);
    await confirm(page);

    // One authorization for both, then the move, with the review saying the send takes a while.
    await expect.poll(() => made(page, ["unshield_to_core", ...AUTH])).toEqual(["authorize_set", "unshield_to_core"]);
    await expect(page.getByTestId("pay-sending-steps")).toContainText("Usually takes less than a minute.");
    await noMoveSheet(page);
    expect(await calls(page)).not.toContain("cardsrelay_gift_card_broadcast");

    // The Dash is in the Dash wallet: the card is paid at once, with nothing more asked.
    await reaches(page, 12_545_678);
    await expect(page.getByText("TEST-6A3A-36D8-F87E")).toBeVisible({ timeout: 15_000 });
    await noMoveSheet(page);
    expect(await made(page, ["cardsrelay_gift_card_purchase", ...AUTH, "unshield_to_core", "cardsrelay_gift_card_broadcast"])).toEqual([
      "cardsrelay_gift_card_purchase",
      "authorize_set",
      "unshield_to_core",
      "cardsrelay_gift_card_broadcast",
    ]);
    // All that was moved went to the seller or the fee: no small coin is left to link a later payment.
    expect(await changeMade(page)).toEqual([]);
  });
}

const shieldedOrder = (page: Page) => page.evaluate(() => window.__dwFixture!.world.pending.shielded!.activity[0]);

for (const theme of FUNCTIONAL_THEMES) {
  test(`a CardsRelay card Shielded can pay whole is paid by one Shielded send (${theme})`, async ({ page }) => {
    // $25 less 0.7% at $200 is about 0.124 DASH; the Shielded balance holds 1.25.
    await cardsrelayOrder(page, theme, 0, "200");
    await expect(page.getByTestId("cardsrelay-refund-address")).toContainText("less the network fee");
    await expect(page.getByTestId("gift-order-pane").locator(".form-problem")).toHaveCount(0);
    await page.getByRole("button", { name: "Continue to Pay" }).click();

    // The usual review: the invoice's amount and address, the send's own fee, no fee target or coins.
    await expect(page.getByTestId("pay-confirm-address")).toContainText("tdash1z");
    await expect(page.getByTestId("pay-confirm-details")).toHaveCount(0);
    await expect(page.getByTestId("pay-confirm-unmixed")).toHaveCount(0);
    await confirm(page);

    // One authorization, one send: nothing goes through the Dash wallet.
    await expect(page.getByText("TEST-6A3A-36D8-F87E")).toBeVisible({ timeout: 15_000 });
    await noMoveSheet(page);
    const paid = ["cardsrelay_gift_card_purchase", ...AUTH, "unshield_to_core", "cardsrelay_gift_card_draft", "cardsrelay_gift_card_broadcast", "cardsrelay_gift_card_pay_shielded"];
    expect(await made(page, paid)).toEqual(["cardsrelay_gift_card_purchase", "authorize", "cardsrelay_gift_card_pay_shielded"]);
    expect(await shieldedOrder(page)).toMatchObject({ kind: "sent", credits: "12345678000", memo: null });
  });
}

const steps = (page: Page) => page.getByTestId("pay-sending-steps").getByRole("listitem").evaluateAll((all) => all.map((li) => `${li.dataset.step} ${li.dataset.state}`));

/** How far the bar is filled, from 0 to 1. */
const filled = (page: Page) => page.getByTestId("pay-sending-steps").locator(".sending-bar-fill").evaluate((el) => new DOMMatrix(getComputedStyle(el).transform).a);

for (const { at, says, price, stage, done, expected } of [
  { at: "its proof", says: "Preparing the payment", price: "200", stage: "shieldedProof", done: 2 / 19, expected: ["check done", "prepare current", "confirm upcoming"] },
  { at: "its confirmation", says: "Confirming on the network", price: "200", stage: "platformSubmission", done: 14 / 19, expected: ["check done", "prepare done", "confirm current"] },
  { at: "its Dash on the way", says: "Getting your DASH ready", price: null, stage: null, done: 14 / 29, expected: ["check done", "prepare done", "arrive current", "send upcoming"] },
] as const) {
  test(`a payment from Shielded shows how far it is, in the room its approval had: ${at}`, async ({ page }) => {
    test.setTimeout(60_000);
    await cardsrelayOrder(page, "light", 0, price);
    await page.getByRole("button", { name: "Continue to Pay" }).click();
    const sheet = page.getByTestId("pay-confirm");
    await expect(page.getByTestId("pay-confirm-passphrase")).toBeVisible();
    await expect(page.getByTestId("pay-confirm-send")).toBeEnabled();
    const before = (await sheet.boundingBox())!;
    if (stage) await hold(page, "cardsrelay_gift_card_pay_shielded", stage);
    await confirm(page);
    await expect.poll(() => steps(page)).toEqual(expected);
    await expect(page.getByTestId("pay-confirm-passphrase")).toHaveCount(0);
    await expect(sheet.getByRole("status").filter({ hasText: says })).toHaveCount(1);
    // One step more than the approval's room holds: the sheet may grow by it, and by no more.
    const grown = (await sheet.boundingBox())!.height - before.height;
    expect(Math.abs(grown)).toBeLessThanOrEqual(expected.length > 3 ? 24 : 0.5);
    // The bar shows the steps done, goes on by itself within one, and never says the payment is done.
    await expect.poll(() => filled(page)).toBeGreaterThan(done);
    const was = await filled(page);
    await expect.poll(() => filled(page)).toBeGreaterThan(was);
    await page.getByTestId("pay-sending-steps").locator(".sending-bar-fill").evaluate((el) => el.getAnimations().forEach((a) => a.finish()));
    expect(await filled(page)).toBeLessThan(1);
    expect(await seriousAxeViolations(page)).toEqual([]);
    // The last two hold every text between them.
    if (at !== "its proof") await expectLanguagesFit(page);
    await page.evaluate(() => window.__dwFixture!.setLanguage("en"));
    if (stage) await release(page);
    else await reaches(page, 12_545_678);
    await expect(page.getByText("TEST-6A3A-36D8-F87E")).toBeVisible({ timeout: 15_000 });
  });
}

test("a payment that takes over a minute says so", async ({ page }) => {
  await page.clock.install();
  await cardsrelayOrder(page, "light", 0, "200");
  await page.getByRole("button", { name: "Continue to Pay" }).click();
  await hold(page, "cardsrelay_gift_card_pay_shielded", "shieldedProof");
  await confirm(page);
  await expect(page.getByTestId("pay-sending-hint")).toHaveText("Usually takes less than a minute.");
  await page.clock.fastForward(61_000);
  await expect(page.getByTestId("pay-sending-hint")).toHaveText("This is taking longer than usual. Keep the app open.");
});

test("a Shielded payment not confirmed yet is never offered a second time", async ({ page }) => {
  await cardsrelayOrder(page, "light", 0, "200");
  await page.evaluate(() => void (window.__dwFixture!.world.pending.shielded!.next = "unknown"));
  await page.getByRole("button", { name: "Continue to Pay" }).click();
  await confirm(page);
  await expect(page.getByTestId("pay-confirm")).toHaveCount(0);
  await expect.poll(() => made(page, ["cardsrelay_gift_card_pay_shielded"])).toHaveLength(1);
  // Not "sent": Platform has not said so.
  const result = page.getByTestId("pay-result");
  await expect(result).toContainText("may have been sent");
  await expect(result.getByTestId("pay-result-retry")).toHaveCount(0);
  await result.getByTestId("pay-result-close").click();
  await expect(result).toHaveCount(0);
  await expect(page.getByTestId("gift-order-pane")).toContainText("may have been sent");
  await expect(page.getByRole("button", { name: "Continue to Pay" })).toHaveCount(0);
});

/** Shielded holds 0.016 DASH from the start. */
const littleShielded = (page: Page) =>
  page.addInitScript(() => {
    const at = setInterval(() => {
      const s = window.__dwFixture?.world.pending.shielded;
      if (!s) return;
      s.balance = "1600000000";
      clearInterval(at);
    }, 5);
  });

test("a card paid straight from Shielded needs no sync: no Dash is waited for", async ({ page }) => {
  await cardsrelayOrder(page, "light", 0, "200");
  await page.evaluate(() => void (window.__dwFixture!.world.paymentSync = "stopped"));
  await page.getByRole("button", { name: "Continue to Pay" }).click();
  await expect(page.getByTestId("pay-confirm-address")).toContainText("tdash1z");
  await expect(page.getByTestId("pay-sync-hold")).toHaveCount(0);
  await confirm(page);
  await expect(page.getByText("TEST-6A3A-36D8-F87E")).toBeVisible({ timeout: 15_000 });
  expect(await made(page, ["payment_sync", "cardsrelay_gift_card_pay_shielded"])).toEqual(["cardsrelay_gift_card_pay_shielded"]);
});

test("a small card one Shielded send pays is offered where Shielded could not move the Dash first", async ({ page }) => {
  // About 0.0124 DASH at $2,000. A move brings the payment's 0.002 for its fee too, so Shielded is short of that way alone.
  await littleShielded(page);
  await cardsrelayOrder(page, "light", 0, "2000");
  await expect(page.getByTestId("cardsrelay-refund-address")).toContainText("less the network fee");
});

test("a card only one Shielded send would pay waits for a restored wallet's first scan too", async ({ page }) => {
  await littleShielded(page);
  await cardsrelayCard(page, "light", 0, "2000");
  await expect(page.getByTestId("gift-quote-submit")).toBeEnabled();
  await scanBehind(page, 2_000);
  await expect(page.getByTestId("gift-syncing")).toHaveText("The wallet is still syncing. Try again once it has finished.");
  await expect(page.getByTestId("gift-quote-submit")).toBeDisabled();
  await scanBehind(page, 0);
  await expect(page.getByTestId("gift-syncing")).toHaveCount(0);
  await expect(page.getByTestId("gift-quote-submit")).toBeEnabled();
});

test("Refresh asks for a Shielded order's quote again", async ({ page }) => {
  await cardsrelayOrder(page, "light", 0, "200");
  await expect(page.getByRole("button", { name: "Continue to Pay" })).toBeEnabled();
  const quotes = (await made(page, ["shielded_send_quote"])).length;
  await page.getByTestId("gift-order-pane").getByRole("button", { name: "Refresh order" }).click();
  await expect.poll(async () => (await made(page, ["shielded_send_quote"])).length).toBeGreaterThan(quotes);
});

test("a Shielded payment refused before it left says so, and the card can be paid again", async ({ page }) => {
  await cardsrelayOrder(page, "light", 0, "200");
  await page.evaluate(() => void (window.__dwFixture!.world.pending.shielded!.next = "refused"));
  await page.getByRole("button", { name: "Continue to Pay" }).click();
  await expect(page.getByTestId("pay-confirm")).toBeVisible();
  const quotes = (await made(page, ["shielded_send_quote"])).length;
  await confirm(page);
  const result = page.getByTestId("pay-result");
  await expect(result).toContainText("Payment not sent");
  await page.evaluate(() => void (window.__dwFixture!.world.pending.shielded!.next = "done"));
  await result.getByRole("button", { name: "Back to payment" }).click();
  // Quoted again: the refusal may have been the old quote's.
  await expect.poll(async () => (await made(page, ["shielded_send_quote"])).length).toBeGreaterThan(quotes);
  await page.getByRole("button", { name: "Continue to Pay" }).click();
  await confirm(page);
  await expect(page.getByText("TEST-6A3A-36D8-F87E")).toBeVisible({ timeout: 15_000 });
});

for (const [at, when] of [["details", "before the approval"], ["pay", "after it"]] as const) {
  test(`a Shielded order that asks for another amount than the review showed is not paid (seen ${when}), and the new one is shown`, async ({ page }) => {
    await cardsrelayOrder(page, "light", 0, "200");
    await page.getByRole("button", { name: "Continue to Pay" }).click();
    await expect(page.getByTestId("pay-confirm")).toBeVisible();
    const before = await shieldedOrder(page);
    await page.evaluate((at) => void (window.__dwFixture!.world.cardsrelayRepriceAt = at), at);
    await confirm(page);
    const result = page.getByTestId("pay-result");
    await expect(result).toContainText("Payment not sent");
    expect(await made(page, [...AUTH, "cardsrelay_gift_card_pay_shielded"])).toEqual(at === "details" ? [] : ["authorize", "cardsrelay_gift_card_pay_shielded"]);
    expect(await shieldedOrder(page)).toEqual(before);

    // The order, and the next review, show what it asks for now.
    await result.getByRole("button", { name: "Back to payment" }).click();
    await expect(page.locator(".gift-quote")).toContainText("0.125");
    await page.getByRole("button", { name: "Continue to Pay" }).click();
    await expect(page.getByTestId("pay-confirm-amount")).toContainText("0.125");
    const passphrase = page.getByTestId("pay-confirm-passphrase");
    if (await passphrase.isVisible()) await passphrase.fill("demo");
    await page.getByTestId("pay-confirm-send").click();
    await expect(page.getByText("TEST-6A3A-36D8-F87E")).toBeVisible({ timeout: 15_000 });
    expect(await shieldedOrder(page)).toMatchObject({ kind: "sent", credits: "12500000000" });
  });
}

test("a Shielded order whose quote failed while Shielded synced can be paid once it has", async ({ page }) => {
  await cardsrelayOrder(page, "light", 0, "200");
  // As the engine tells it: the Shielded state changed, and nothing about the Dash wallet's coins.
  const setReady = (ready: boolean) =>
    page.evaluate((ready) => {
      const f = window.__dwFixture!;
      f.world.pending.shielded!.ready = ready;
      f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } });
    }, ready);
  const go = page.getByRole("button", { name: "Continue to Pay" });
  await expect(go).toBeEnabled();
  await setReady(false);
  await expect(go).toBeDisabled();
  await expect(page.getByTestId("gift-order-pane").locator(".form-problem")).toHaveText("Shielded is still syncing. Try again when it finishes.");
  await setReady(true);
  await expect(go).toBeEnabled({ timeout: 15_000 });
});

test("a Shielded payment that may have left without a record says so, with no Try again", async ({ page }) => {
  await cardsrelayOrder(page, "light", 0, "200");
  await page.getByRole("button", { name: "Continue to Pay" }).click();
  await expect(page.getByTestId("pay-confirm")).toBeVisible();
  await page.evaluate(() => (window.__dwFixture!.world.pending.shielded!.recordLost = true));
  await confirm(page);
  const result = page.getByTestId("pay-result");
  await expect(result).toContainText("Check Activity before you pay again.");
  await expect(result).not.toContainText("Payment not sent");
  await expect(result.getByTestId("pay-result-txid")).toHaveCount(0);
  await expect(result.getByTestId("pay-result-retry")).toHaveCount(0);
});

test("a card that takes both balances is still a Core order, funded from Shielded", async ({ page }) => {
  // About 1.24 DASH at $20: more than Shielded's 1.25 pays with the price room and its fee.
  await cardsrelayOrder(page, "light", 20_000_000, "20");
  await page.getByRole("button", { name: "Continue to Pay" }).click();
  await expect(page.getByTestId("pay-confirm-address")).not.toContainText("tdash1z");
  await page.getByTestId("pay-confirm-details").click();
  await expect(page.getByTestId("pay-confirm-fee-mode")).toBeVisible();
});

test("on mainnet a card Shielded can pay whole is paid by one Shielded send too", async ({ page }) => {
  await cardsrelayOrder(page, "light", 0, "200", { network: "mainnet" });
  await expect(page.getByTestId("cardsrelay-refund-address")).toContainText("less the network fee");
  await page.getByRole("button", { name: "Continue to Pay" }).click();
  await expect(page.getByTestId("pay-confirm-address")).toContainText(/(^|[^t])dash1z/);
  await confirm(page);
  await expect(page.getByText("TEST-6A3A-36D8-F87E")).toBeVisible({ timeout: 15_000 });
  expect(await made(page, [...AUTH, "unshield_to_core", "cardsrelay_gift_card_draft", "cardsrelay_gift_card_pay_shielded"])).toEqual(["authorize", "cardsrelay_gift_card_pay_shielded"]);
});

test("a card whose orders can't be paid from Shielded is a Core order, funded from Shielded", async ({ page }) => {
  await cardsrelayOrder(page, "light", 0, "200", { network: "mainnet", coreOnly: true });
  await expect(page.getByTestId("cardsrelay-refund-address")).not.toContainText("less the network fee");
  await page.getByRole("button", { name: "Continue to Pay" }).click();
  await expect(page.getByTestId("pay-confirm-address")).not.toContainText("dash1z");
  await confirm(page);
  await expect.poll(() => made(page, ["unshield_to_core", "cardsrelay_gift_card_pay_shielded"])).toEqual(["unshield_to_core"]);
  // The page asked for Core itself: the engine's own switch is not what stopped it.
  expect(await made(page, ["shielded_send_quote"])).toEqual([]);
  await reaches(page, 12_545_678);
  await expect(page.getByText("TEST-6A3A-36D8-F87E")).toBeVisible({ timeout: 15_000 });
});

test("a small coin an earlier purchase left is not spent with what the move brings", async ({ page }) => {
  await cardsrelayOrder(page, "light", 1_774);
  await page.getByRole("button", { name: "Continue to Pay" }).click();
  await expect(page.getByTestId("pay-confirm-fee")).toContainText("0.00475192");
  await confirm(page);
  await expect.poll(() => page.evaluate(() => window.__dwFixture!.world.pending.shielded!.activity[0])).toMatchObject({ kind: "withdrawal", credits: "12545678000" });
  await reaches(page, 12_545_678);
  await expect(page.getByText("TEST-6A3A-36D8-F87E")).toBeVisible({ timeout: 15_000 });
  expect(await changeMade(page)).toEqual([]);
  expect(await page.evaluate(() => window.__dwFixture!.world.wallets[0].coins.filter((c) => c.amount === 1_774).length)).toBe(1);
});

test("a PiggyCards card is quoted and paid from a Shielded-only wallet, with no shortfall said", async ({ page }) => {
  await piggy(page, "light");
  await dashWalletHolds(page, 0);
  await pricesOn(page, "190");
  await openGift(page, "hudson market");
  await page.getByTestId("gift-amount-2500").click();
  await expect(page.getByTestId("gift-insufficient")).toHaveCount(0);
  await page.getByTestId("gift-quote-submit").click();
  await expect(page.getByTestId("gift-order-pane")).toBeVisible();
  await page.getByRole("button", { name: "Continue to Pay" }).click();
  await confirm(page);
  await expect.poll(() => made(page, ["unshield_to_core"])).toEqual(["unshield_to_core"]);
  await reaches(page, 12_545_678);
  await expect.poll(async () => (await made(page, ["gift_card_broadcast"])).length, { timeout: 15_000 }).toBe(1);
  expect(await made(page, ["gift_card_create_order", "unshield_to_core", "gift_card_broadcast"])).toEqual(["gift_card_create_order", "unshield_to_core", "gift_card_broadcast"]);
  expect(await changeMade(page)).toEqual([]);
  await noMoveSheet(page);
});

for (const theme of THEMES) {
  test(`two PiggyCards cards in one order are one payment from a Shielded-only wallet (${theme})`, async ({ page }) => {
    await piggy(page, theme);
    await dashWalletHolds(page, 0);
    await pricesOn(page, "190");
    await openGift(page, "hudson market");
    await page.getByTestId("gift-amount-2500").click();
    await page.getByTestId("gift-quantity-more").click();
    await expect(page.getByTestId("gift-insufficient")).toHaveCount(0);
    await page.getByTestId("gift-quote-submit").click();
    await page.getByRole("button", { name: "Continue to Pay" }).click();
    await expect(page.getByTestId("pay-confirm-buys")).toContainText("2 × $25.00");
    await expect(page.getByTestId("pay-confirm-fee")).toBeVisible();
    await expect(page.getByTestId("pay-confirm-total")).toBeVisible();
    if (process.env.DW_SEVERAL_SHOTS) await page.screenshot({ path: `${process.env.DW_SEVERAL_SHOTS}/${theme}/window-12-shielded-review.png`, animations: "disabled" });
    await confirm(page, "0.24691356");
    await reaches(page, 24_891_356);
    await expect(page.getByTestId("gift-card-1")).toContainText("FIXTURE-GIFT-CODE-2", { timeout: 15_000 });
    expect(await made(page, ["gift_card_create_order", "unshield_to_core", "gift_card_broadcast"])).toEqual(["gift_card_create_order", "unshield_to_core", "gift_card_broadcast"]);
  });
}

test("a card Shielded would pay waits for a restored wallet's first scan, and says so", async ({ page }) => {
  await piggy(page, "light");
  await dashWalletHolds(page, 0);
  await scanBehind(page, 2_000);
  await pricesOn(page, "190");
  await openGift(page, "hudson market");
  await page.getByTestId("gift-amount-2500").click();
  await expect(page.getByTestId("gift-syncing")).toHaveText("The wallet is still syncing. Try again once it has finished.");
  await expect(page.getByTestId("gift-insufficient")).toHaveCount(0);
  await expect(page.getByTestId("gift-quote-submit")).toBeDisabled();
  await scanBehind(page, 0);
  await expect(page.getByTestId("gift-syncing")).toHaveCount(0);
  await expect(page.getByTestId("gift-quote-submit")).toBeEnabled();
});

test("a Dash wallet that holds part of the price takes only the rest from Shielded", async ({ page }) => {
  await cardsrelayOrder(page, "light", 5_000_000);
  await page.getByRole("button", { name: "Continue to Pay" }).click();
  await confirm(page);
  // 0.12345678 less the 0.05 held, and the 200,000 duffs moved for the payment's fee.
  await expect.poll(() => page.evaluate(() => window.__dwFixture!.world.pending.shielded!.activity[0])).toMatchObject({ kind: "withdrawal", credits: "7545678000" });
  await reaches(page, 7_545_678);
  await expect(page.getByText("TEST-6A3A-36D8-F87E")).toBeVisible({ timeout: 15_000 });
  expect(await changeMade(page)).toEqual([]);
});

test("a Dash wallet that can pay alone pays as before, and nothing leaves Shielded", async ({ page }) => {
  await cardsrelayOrder(page, "light", 50_000_000);
  await page.getByRole("button", { name: "Continue to Pay" }).click();
  await expect(page.getByTestId("pay-confirm-fee")).toContainText("0.000226");
  await confirm(page);
  await expect(page.getByText("TEST-6A3A-36D8-F87E")).toBeVisible();
  expect(await made(page, ["unshield_to_core", "shielded_move_quote", ...AUTH])).toEqual(["authorize"]);
});

test("a move Shielded refuses leaves the card unpaid and says so", async ({ page }) => {
  await cardsrelayOrder(page, "light", 0);
  await page.getByRole("button", { name: "Continue to Pay" }).click();
  await expect(page.getByTestId("pay-confirm")).toBeVisible();
  await page.evaluate(() => (window.__dwFixture!.world.pending.shielded!.poolTooSmall = true));
  await confirm(page);
  const result = page.getByTestId("pay-result");
  await expect(result).toBeVisible();
  await expect(result).toContainText("not sent");
  expect(await calls(page)).not.toContain("cardsrelay_gift_card_broadcast");
});

test("a card whose earlier moves can't be read moves and pays nothing, and says so", async ({ page }) => {
  await cardsrelayOrder(page, "light", 0);
  await page.getByRole("button", { name: "Continue to Pay" }).click();
  await expect(page.getByTestId("pay-confirm")).toBeVisible();
  await page.evaluate(() => (window.__dwFixture!.world.pending.shielded!.purchasesUnread = 1));
  await confirm(page);
  const result = page.getByTestId("pay-result");
  await expect(result).toContainText("Payment not sent");
  await expect(result).toContainText("The wallet couldn't check whether DASH already moved for this card, so nothing was moved or paid now. Try again.");
  await result.getByTestId("pay-result-error-toggle").click();
  await expect(page.getByTestId("pay-result-error-code")).toContainText("storage");
  expect(await made(page, ["unshield_to_core"])).toEqual([]);
  expect(await calls(page)).not.toContain("cardsrelay_gift_card_broadcast");

  await result.getByRole("button", { name: "Back to payment" }).click();
  await page.getByRole("button", { name: "Continue to Pay" }).click();
  await confirm(page);
  await expect.poll(() => made(page, ["unshield_to_core"])).toEqual(["unshield_to_core"]);
});

const UNREAD = "The wallet couldn't check whether DASH already moved for this card, so nothing was moved or paid now. Try again.";

/** An order at its checkout whose next `reads` of the Dash moved for it fail, and when it was estimated since, in ms
 * from the first of them. */
async function unreadOrder(page: Page, reads: number) {
  await page.clock.install();
  await cardsrelayOrder(page, "light", 0);
  const pay = page.getByRole("button", { name: "Continue to Pay" });
  await expect(pay).toBeEnabled();
  await page.evaluate((n) => {
    const f = window.__dwFixture!;
    const w = window as unknown as { __estimatedAt: number[] };
    w.__estimatedAt = [];
    const push = f.calls.push.bind(f.calls);
    f.calls.push = (...calls) => {
      if (calls.includes("draft_estimate")) w.__estimatedAt.push(Date.now());
      return push(...calls);
    };
    f.world.pending.shielded!.purchasesUnread = n;
  }, reads);
  await dashWalletHolds(page, 0);
  const said = page.getByTestId("gift-estimate-issue");
  await expect(said).toHaveText(UNREAD);
  await expect(pay).toBeDisabled();
  const estimates = () =>
    page.evaluate(() => {
      const { __estimatedAt: at } = window as unknown as { __estimatedAt: number[] };
      return at.map((t) => t - at[0]);
    });
  return { pay, said, estimates };
}

test("an order whose earlier moves can't be read once asks again by itself, and its button comes back in its place", async ({ page }) => {
  const { pay, said } = await unreadOrder(page, 1);
  const at = await pay.boundingBox();
  await page.clock.runFor(2_500);
  await expect(pay).toBeEnabled();
  await expect(said).toHaveCount(0);
  expect(await pay.boundingBox()).toEqual(at);
  await pay.click();
  await confirm(page);
  await expect.poll(() => made(page, ["unshield_to_core"])).toEqual(["unshield_to_core"]);
});

for (const kind of CHECKOUT_KINDS)
  test(`a ${kind} order whose earlier moves can't be read says so, and its button comes back in its place`, async ({ page }) => {
    await page.clock.install();
    await windowCheckout(page, kind, "dash");
    await dashWalletHolds(page, 0);
    const pay = page.getByRole("button", { name: "Continue to Pay" });
    await expect(pay).toBeEnabled();
    await page.evaluate(() => (window.__dwFixture!.world.pending.shielded!.purchasesUnread = 1));
    await dashWalletHolds(page, 0);
    const said = page.getByTestId("gift-estimate-issue");
    await expect(said).toHaveText(UNREAD);
    await expect(pay).toBeDisabled();
    const at = await pay.boundingBox();
    await page.clock.runFor(2_500);
    await expect(pay).toBeEnabled();
    await expect(said).toHaveCount(0);
    expect(await pay.boundingBox()).toEqual(at);
  });

test("an order whose earlier moves stay unread keeps its button off and asks at growing pauses, until one read goes through", async ({ page }) => {
  const { pay, said, estimates } = await unreadOrder(page, 5);
  const at = await pay.boundingBox();
  // Each read fails: the words stay, and nothing is quoted, moved or signed on a guess.
  for (const failed of [2, 3, 4, 5]) {
    while ((await estimates()).length < failed) await page.clock.runFor(500);
    await expect(said).toHaveText(UNREAD);
    await expect(pay).toBeDisabled();
    expect(await pay.boundingBox()).toEqual(at);
  }
  expect(await made(page, ["unshield_to_core", "authorize", "draft_prepare", "stop_purchase_moves"])).toEqual([]);
  await page.clock.runFor(33_000);
  await expect(pay).toBeEnabled();
  expect(await pay.boundingBox()).toEqual(at);
  // 2, 4, 8, 16 and 32 seconds after the read before.
  const times = await estimates();
  expect(times.slice(1, 6).map((t, i) => Math.round((t - times[i]) / 1_000))).toEqual([2, 4, 8, 16, 32]);
});

test("no order is asked about again while the wallet is locked, on another page, or once it expired", async ({ page }) => {
  test.slow();
  const { said, pay, estimates } = await unreadOrder(page, 1_000);
  const quiet = async () => {
    const before = await estimates();
    await page.clock.runFor(3 * 60_000);
    expect(await estimates()).toEqual(before);
  };
  const backToOrder = async () => {
    await page.getByTestId("sidebar-explore").click();
    await page.getByTestId("explore-my-cards").click();
    await page.getByTestId("gift-order-cr-order-1").click();
    await expect(said).toHaveText(UNREAD);
    await expect(pay).toBeDisabled();
  };
  await page.getByTestId("sidebar-home").click();
  await expect(said).toBeHidden();
  await quiet();
  await backToOrder();

  await page.getByRole("button", { name: "Lock wallet" }).click();
  await page.getByTestId("lock-field").waitFor();
  await quiet();
  await page.getByTestId("lock-field").fill(FIXTURE_PASSPHRASE);
  await page.getByTestId("lock-field").press("Enter");
  await expect(page.getByTestId("lock-screen")).toHaveCount(0);
  await backToOrder();

  await page.clock.fastForward(31 * 60_000);
  await expect(page.getByText("This price expired.")).toBeVisible();
  await quiet();
});

test("a balance that is still confirming is said as before where the earlier moves can be read", async ({ page }) => {
  await cardsrelayOrder(page, "light", 0);
  const pay = page.getByRole("button", { name: "Continue to Pay" });
  await expect(pay).toBeEnabled();
  await page.evaluate(() => (window.__dwFixture!.world.pending.shielded!.balance = "0"));
  await dashWalletHolds(page, 0);
  await expect(page.getByTestId("gift-estimate-issue")).toHaveText("0.20 tDASH is still confirming. Try again in a few minutes.");
  await expect(pay).toBeDisabled();
});

test("paying again after the Dash came too late asks the seller first: an order paid elsewhere meanwhile is not paid twice", async ({ page }) => {
  await page.clock.install();
  await cardsrelayOrder(page, "light", 0);
  await page.getByRole("button", { name: "Continue to Pay" }).click();
  await confirm(page);
  await expect.poll(() => made(page, ["unshield_to_core"])).toEqual(["unshield_to_core"]);
  await page.clock.fastForward(11 * 60_000);
  const result = page.getByTestId("pay-result");
  await expect(result).toContainText("Nothing was paid from this wallet.");

  await page.evaluate(() => void (window.__dwFixture!.world.giftOrderRefusal = { at: "prepare", code: "invalid_argument", message: "This CardsRelay order is no longer awaiting payment. Refresh its status." }));
  await result.getByRole("button", { name: "Back to payment" }).click();
  await reaches(page, 12_545_678);
  await page.getByRole("button", { name: "Continue to Pay" }).click();
  await confirm(page);
  await expect(result).toContainText("Check the order before you pay again.", { timeout: 15_000 });
  await expect(result).not.toContainText("Nothing was paid");
  expect(await made(page, ["unshield_to_core"])).toEqual(["unshield_to_core"]);
  expect(await calls(page)).not.toContain("cardsrelay_gift_card_broadcast");
});

test("a payment whose Dash came too late is not sent, and the next one waits for that Dash: nothing leaves Shielded twice", async ({ page }) => {
  await page.clock.install();
  await cardsrelayOrder(page, "light", 0);
  await page.getByRole("button", { name: "Continue to Pay" }).click();
  await confirm(page);
  await expect.poll(() => made(page, ["unshield_to_core"])).toEqual(["unshield_to_core"]);

  // Ten minutes on, the Dash is still not in the Dash wallet: the payment gives up and says where the Dash is.
  await page.clock.fastForward(11 * 60_000);
  const result = page.getByTestId("pay-result");
  await expect(result).toContainText("Payment not sent");
  await expect(result).toContainText("The payment could not be sent in time. Nothing was paid from this wallet. The DASH for this card is in your Dash wallet now, or on its way there. Pay again to buy the card.");
  expect(await calls(page)).not.toContain("cardsrelay_gift_card_broadcast");

  // Paying again is the usual review, now without the move's cost, and one authorization of a payment alone.
  await result.getByRole("button", { name: "Back to payment" }).click();
  await page.getByRole("button", { name: "Continue to Pay" }).click();
  await expect(page.getByTestId("pay-confirm-fee")).toContainText("0.002");
  await confirm(page);
  await expect(page.getByTestId("pay-sending-steps")).toContainText("Usually takes less than a minute.");
  await reaches(page, 12_545_678);
  await page.clock.fastForward(3_000);
  await expect(page.getByText("TEST-6A3A-36D8-F87E")).toBeVisible({ timeout: 15_000 });
  expect(await made(page, [...AUTH, "unshield_to_core", "cardsrelay_gift_card_broadcast"])).toEqual(["authorize_set", "unshield_to_core", "authorize", "cardsrelay_gift_card_broadcast"]);
  await noMoveSheet(page);
});

test("a payment whose Dash took longer than its authorization lasts is confirmed again, and pays from the Dash wallet", async ({ page }) => {
  await page.clock.install();
  await cardsrelayOrder(page, "light", 0);
  await page.getByRole("button", { name: "Continue to Pay" }).click();
  await confirm(page);
  await expect.poll(() => made(page, ["unshield_to_core"])).toEqual(["unshield_to_core"]);

  // The Dash is in after 110 s: the payment's two-minute authorization is taken as used up. The vault of
  // this wallet gives none without its passphrase, and the passphrase of the press was not kept.
  await page.clock.fastForward(110_000);
  await reaches(page, 12_545_678);
  await page.clock.fastForward(3_000);
  const result = page.getByTestId("pay-result");
  await expect(result).toContainText("The DASH for this payment is in your Dash wallet now, and the payment needs to be confirmed again.");
  expect(await calls(page)).not.toContain("cardsrelay_gift_card_broadcast");
  expect(await made(page, AUTH)).toEqual(["authorize_set", "authorize"]);

  // Confirming again is an ordinary payment from the Dash wallet: nothing from Shielded, and the fee all
  // that was moved for it.
  await result.getByRole("button", { name: "Back to payment" }).click();
  await page.getByRole("button", { name: "Continue to Pay" }).click();
  await expect(page.getByTestId("pay-confirm-fee")).toContainText("0.002");
  await confirm(page);
  await expect(page.getByText("TEST-6A3A-36D8-F87E")).toBeVisible({ timeout: 15_000 });
  expect(await made(page, ["unshield_to_core", "cardsrelay_gift_card_broadcast"])).toEqual(["unshield_to_core", "cardsrelay_gift_card_broadcast"]);
  expect(await changeMade(page)).toEqual([]);
});

for (const theme of FUNCTIONAL_THEMES) {
  test(`two cards become three after their Dash moved: the new price is paid, and only what is missing moves (${theme})`, async ({ page }) => {
    test.slow();
    await page.clock.install();
    const review = async (cards: number) => {
      await page.getByTestId("gift-amount-2500").click();
      for (let i = 1; i < cards; i++) await page.getByTestId("gift-quantity-more").click();
      await page.getByTestId("gift-quote-submit").click();
      await page.getByRole("button", { name: "Continue to Pay" }).click();
      await expect(page.getByTestId("pay-confirm-buys")).toContainText(`${cards} × $25.00`);
    };
    const moved = () => page.evaluate(() => window.__dwFixture!.world.pending.shielded!.activity.filter((a) => a.kind === "withdrawal").map((a) => Number(a.credits) / 1000));
    await piggy(page, theme);
    await dashWalletHolds(page, 0);
    await pricesOn(page, "190");
    await openGift(page, "hudson market");
    await review(2);
    await confirm(page, "0.24691356");
    await expect.poll(moved).toEqual([24_891_356]);
    await page.clock.fastForward(11 * 60_000);
    await page.getByTestId("pay-result").getByRole("button", { name: "Back to payment" }).click();
    await reaches(page, 24_891_356);

    await toStores(page);
    await openGift(page, "hudson market");
    await review(3);
    await confirm(page, "0.37037034");
    // 0.37037034 and the 200,000 duffs for the payment's fee, less the 0.24891356 that is there.
    await expect.poll(moved).toEqual([12_345_678, 24_891_356]);
    await reaches(page, 12_345_678);
    await page.clock.fastForward(3_000);
    await expect(page.getByTestId("gift-card-2")).toContainText("FIXTURE-GIFT-CODE-3", { timeout: 15_000 });
    expect(await moved()).toEqual([12_345_678, 24_891_356]);
    expect(await made(page, ["gift_card_create_order", "unshield_to_core", "gift_card_broadcast"])).toEqual([
      "gift_card_create_order",
      "unshield_to_core",
      "gift_card_create_order",
      "unshield_to_core",
      "gift_card_broadcast",
    ]);
    expect(await changeMade(page)).toEqual([]);
  });
}

test("a card neither balance can pay says what the Dash wallet lacks, as before", async ({ page }) => {
  await piggy(page, "light");
  await dashWalletHolds(page, 5_000_000);
  // $100 less 3.5% at $30: 3.21666667 DASH, more than the Dash wallet and the 1.25 DASH in Shielded hold.
  await pricesOn(page, "30");
  await openGift(page, "hudson market");
  await page.getByTestId("gift-amount-10000").click();
  await expect(page.getByTestId("gift-insufficient")).toContainText("Add about 3.16666667 DASH");
  await expect(page.getByTestId("gift-quote-submit")).toBeDisabled();
});

/** Mainnet with CTX on and an unpaid $25 order at its checkout, the Dash wallet holding `duffs`. The fixture
 * keeps CTX's orders across a relaunch. `notes`: the Shielded balance's, one of it all unless given. */
async function ctxOrder(page: Page, theme: Theme, duffs: number, notes?: string[]) {
  await page.goto(fixtureUrl("funded", theme, "&network=mainnet"));
  await expect(page.getByTestId("sidebar-home")).toBeVisible();
  await page.getByTestId("sidebar-settings").click();
  await page.getByRole("checkbox", { name: "CTX", exact: true }).check({ timeout: 3000 });
  await toStores(page);
  await expect(giftRow(page, "hudson market")).toBeVisible();
  if (notes)
    await page.evaluate((notes) => {
      Object.assign(window.__dwFixture!.world.pending.shielded!, { notes, balance: String(notes.reduce((sum, n) => sum + BigInt(n), 0n)) });
    }, notes);
  await dashWalletHolds(page, duffs);
  await openGift(page, "hudson market");
  await page.getByTestId("gift-custom-input").fill("25");
  await page.getByTestId("gift-quote-submit").click();
  const panel = page.getByTestId("ctx-account-panel");
  await panel.getByLabel("Email", { exact: true }).fill("ctx@example.invalid");
  await page.getByRole("button", { name: "Send login code" }).click();
  await page.getByLabel("Verification code", { exact: true }).fill("123456");
  await page.getByRole("button", { name: "Verify" }).click();
  await expect(panel).toHaveCount(0);
  await page.getByTestId("gift-quote-submit").click();
  await expect(page.getByTestId("gift-order-pane")).toBeVisible();
}

/** The app quits and opens again, and the CTX order is opened from My gift cards. A Shielded pass has found
 * the move's change by then, so Shielded could pay for another. */
async function reopenOrder(page: Page) {
  // A purchase, a relaunch and the purchase again: more than one test's time on a slow machine.
  test.slow();
  await page.evaluate(() => {
    window.__dwFixture!.world.pending.shielded!.refreshUntil = undefined;
    window.__dwFixture!.relaunch();
  });
  await page.getByTestId("lock-field").fill(FIXTURE_PASSPHRASE);
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("lock-screen")).toHaveCount(0);
  await toStores(page);
  await page.getByTestId("explore-my-cards").click();
  await page.getByTestId("gift-order-ctx-order-1").click();
  await expect(page.getByTestId("gift-order-pane")).toBeVisible();
}

/** How many moves left Shielded for the Dash wallet, by the engine's record of them. */
const movesMade = (page: Page) => page.evaluate(() => window.__dwFixture!.world.pending.shielded!.activity.filter((a) => a.kind === "withdrawal").length);

for (const theme of FUNCTIONAL_THEMES) {
  test(`the app closed while the Dash moved: the order goes on with that move, and nothing leaves Shielded twice (${theme})`, async ({ page }) => {
    await ctxOrder(page, theme, 0);
    await page.getByRole("button", { name: "Continue to Pay" }).click();
    await confirm(page);
    await expect.poll(() => movesMade(page)).toBe(1);

    await reopenOrder(page);
    await page.getByRole("button", { name: "Continue to Pay" }).click();
    // The payment's own fee alone: the move is made and paid for.
    await expect(page.getByTestId("pay-confirm-fee")).toContainText(/0\.002\s*DASH/);
    await confirm(page);
    await expect(page.getByTestId("pay-sending-steps")).toContainText("Usually takes less than a minute.");
    await reaches(page, 12_545_678);
    await expect.poll(async () => (await made(page, ["ctx_gift_card_broadcast"])).length, { timeout: 15_000 }).toBe(1);
    expect(await movesMade(page)).toBe(1);
    expect(await made(page, [...AUTH, "shielded_move", "ctx_gift_card_broadcast"])).toEqual(["authorize", "ctx_gift_card_broadcast"]);
    await noMoveSheet(page);
  });

  test(`an order that expired after its Dash moved is not payable, and says where the Dash is (${theme})`, async ({ page }) => {
    await page.clock.install();
    await ctxOrder(page, theme, 0);
    await page.getByRole("button", { name: "Continue to Pay" }).click();
    await confirm(page);
    await expect.poll(() => movesMade(page)).toBe(1);
    await reopenOrder(page);
    await expect(page.getByTestId("gift-moved-note")).toHaveCount(0);

    await page.clock.fastForward(3 * 60_000);
    await expect(page.getByText("This price expired.")).toBeVisible();
    await expect(page.getByRole("button", { name: "Continue to Pay" })).toHaveCount(0);
    const note = page.getByTestId("gift-moved-note");
    await expect(note).toHaveText("The DASH moved for this card is on its way to your Dash wallet.");
    expect(await seriousAxeViolations(page)).toEqual([]);
    await expectLanguagesFit(page);
    await page.evaluate(() => window.__dwFixture!.setLanguage("en"));
    await reaches(page, 12_545_678);
    await expect(note).toHaveText("The DASH moved for this card went to your Dash wallet.");
    expect(await calls(page)).not.toContain("ctx_gift_card_broadcast");
    expect(await movesMade(page)).toBe(1);
    await expectLanguagesFit(page);
  });
}

test("the app closed after the Dash arrived: the order is paid from the Dash wallet alone", async ({ page }) => {
  await page.clock.install();
  await ctxOrder(page, "light", 0);
  await page.getByRole("button", { name: "Continue to Pay" }).click();
  await confirm(page);
  await expect.poll(() => movesMade(page)).toBe(1);
  await reaches(page, 12_545_678);
  await reopenOrder(page);
  await page.getByRole("button", { name: "Continue to Pay" }).click();
  await confirm(page);
  await expect.poll(async () => (await made(page, ["ctx_gift_card_broadcast"])).length, { timeout: 15_000 }).toBe(1);
  expect(await movesMade(page)).toBe(1);
  expect(await made(page, [...AUTH, "ctx_gift_card_broadcast"])).toEqual(["authorize", "ctx_gift_card_broadcast"]);
});

test("the app closed between the parts of a move: the payment moves the rest, and the cut off move is given up", async ({ page }) => {
  // Notes of 0.02: the 0.12545678 moved takes two transitions, and the app closes after the first.
  await ctxOrder(page, "light", 0, Array.from({ length: 9 }, () => "2000000000"));
  await page.evaluate(() => (window.__dwFixture!.world.pending.shielded!.moveStopsAt = 1));
  await page.getByRole("button", { name: "Continue to Pay" }).click();
  await confirm(page);
  await expect.poll(() => movesMade(page)).toBe(1);
  await reopenOrder(page);
  await page.getByRole("button", { name: "Continue to Pay" }).click();
  await confirm(page);
  await expect.poll(() => movesMade(page)).toBe(2);
  const moved = await page.evaluate(() => {
    const s = window.__dwFixture!.world.pending.shielded!;
    const credits = s.activity.filter((a) => a.kind === "withdrawal").reduce((n, a) => n + Number(a.credits), 0);
    return { duffs: Math.floor(credits / 1000), givenUp: s.moves!.map((m) => m.dismissed) };
  });
  expect(moved.givenUp).toEqual([true]);
  expect(moved.duffs).toBe(12_545_678);
});

/** A card an earlier version funded at the old network fee: its Dash is in the Dash wallet, 2,000 duffs above
 * the price, and nothing says what it was moved for. A payment costs more than that now. */
for (const theme of FUNCTIONAL_THEMES) {
  test(`a card funded before the update asks before anything more moves, and does not repeat that when the app closes on it (${theme})`, async ({ page }) => {
    await ctxOrder(page, theme, 12_347_678);
    await page.getByRole("button", { name: "Continue to Pay" }).click();
    // The second move's cost, the payment's fee and the room for it.
    await expect(page.getByTestId("pay-confirm-fee")).toContainText("0.00494392");
    expect(await movesMade(page)).toBe(0);
    await confirm(page);
    await expect.poll(() => movesMade(page)).toBe(1);
    const more = await page.evaluate(() => Math.floor(Number(window.__dwFixture!.world.pending.shielded!.activity.find((a) => a.kind === "withdrawal")!.credits) / 1000));
    expect(more).toBeLessThan(1_000_000);

    await reopenOrder(page);
    await page.getByRole("button", { name: "Continue to Pay" }).click();
    await expect(page.getByTestId("pay-confirm-fee")).toContainText("0.002192");
    await confirm(page);
    await expect(page.getByTestId("pay-sending-steps")).toContainText("Usually takes less than a minute.");
    expect(await movesMade(page)).toBe(1);
    await reaches(page, more);
    await expect.poll(async () => (await made(page, ["ctx_gift_card_broadcast"])).length, { timeout: 15_000 }).toBe(1);
    expect(await movesMade(page)).toBe(1);
  });
}

test("an order never moved for says nothing of a move once it expired", async ({ page }) => {
  await page.clock.install();
  await ctxOrder(page, "light", 50_000_000);
  await page.clock.fastForward(3 * 60_000);
  await expect(page.getByText("This price expired.")).toBeVisible();
  await expect(page.getByTestId("gift-moved-note")).toHaveCount(0);
});

// An order's refusal can come after it was paid, by an earlier try or from another wallet. Whatever it says, whichever
// company's order it is and whatever pays for it, the result never says that nothing was paid, nor to pay again.
for (const kind of [...CHECKOUT_KINDS, "cardsrelay"] as const)
  for (const from of ["the Dash wallet", "Shielded"] as const)
    test(`a ${kind} order that refuses its payment from ${from} is to be checked before it is paid again`, async ({ page }) => {
      if (kind === "cardsrelay") await cardsrelayOrder(page, "light", 50_000_000);
      else await windowCheckout(page, kind, "dash");
      const result = page.getByTestId("pay-result");
      const pay = async (at: "prepare" | "broadcast", code: "invalid_argument" | "uri.payment_request_changed") => {
        await page.evaluate(([at, code]) => void (window.__dwFixture!.world.giftOrderRefusal = { at, code, message: "This order is no longer awaiting payment. Refresh its status." }), [at, code] as const);
        await page.getByRole("button", { name: "Continue to Pay" }).click();
        await confirm(page);
      };
      const refused = async () => {
        await expect(result).toContainText("Check the order before you pay again.", { timeout: 15_000 });
        await expect(result).not.toContainText("Nothing was paid");
        await expect(result).not.toContainText("Pay again");
      };
      if (from === "Shielded") {
        await dashWalletHolds(page, 0);
        await pay("prepare", "invalid_argument");
        await expect.poll(() => made(page, ["unshield_to_core"])).toEqual(["unshield_to_core"]);
        await reaches(page, 12_545_678);
      } else await pay("prepare", "invalid_argument");
      await refused();
      expect(await made(page, ["draft_prepare"])).toHaveLength(1);

      if (from === "Shielded") return;
      await result.getByRole("button", { name: "Back to payment" }).click();
      await pay("broadcast", kind === "ctx-request" ? "uri.payment_request_changed" : "invalid_argument");
      await refused();
      expect(await made(page, ["draft_prepare"])).toHaveLength(2);
    });

for (const kind of [...CHECKOUT_KINDS, "cardsrelay"] as const)
  test(`a ${kind} order that refuses the signed payment Shielded funded is to be checked before it is paid again`, async ({ page }) => {
    if (kind === "cardsrelay") await cardsrelayOrder(page, "light", 0);
    else {
      await windowCheckout(page, kind, "dash");
      await dashWalletHolds(page, 0);
    }
    await page.evaluate((code) => void (window.__dwFixture!.world.giftOrderRefusal = { at: "broadcast", code, message: "The gift card quote expired. Get a new quote before paying." }), kind === "ctx-request" ? "uri.payment_request_expired" as const : "invalid_argument" as const);
    await page.getByRole("button", { name: "Continue to Pay" }).click();
    await confirm(page);
    await expect.poll(() => made(page, ["unshield_to_core"])).toEqual(["unshield_to_core"]);
    await reaches(page, 12_545_678);
    const result = page.getByTestId("pay-result");
    await expect(result).toContainText("Check the order before you pay again.", { timeout: 15_000 });
    await expect(result).not.toContainText("Nothing was paid");
    await expect(result).not.toContainText("Pay again");
  });

for (const [message, says] of [
  ["This CardsRelay order is no longer awaiting payment. Refresh its status.", "Check the order before you pay again."],
  ["CardsRelay asks for far more DASH than this card is worth. Get a new price.", "This price is far more than the card is worth. Get a new price. Check the order before you pay again."],
])
  test(`a CardsRelay order that refuses one Shielded send is to be checked before it is paid again (${message.split(" ").slice(0, 4).join(" ")}…)`, async ({ page }) => {
    await cardsrelayOrder(page, "light", 0, "200");
    const before = await shieldedOrder(page);
    await page.evaluate((message) => void (window.__dwFixture!.world.giftOrderRefusal = { at: "prepare", code: "invalid_argument", message }), message);
    await page.getByRole("button", { name: "Continue to Pay" }).click();
    await confirm(page);
    const result = page.getByTestId("pay-result");
    await expect(result).toContainText(says, { timeout: 15_000 });
    await expect(result).not.toContainText("Nothing was paid");
    expect(await made(page, ["cardsrelay_gift_card_pay_shielded", "unshield_to_core"])).toEqual(["cardsrelay_gift_card_pay_shielded"]);
    expect(await shieldedOrder(page)).toEqual(before);
  });

// An order paid by its address is read once more before anything is signed.
for (const kind of ["piggy", "ctx", "bitrefill", "cardsrelay", "cardsrelay-shielded"] as const)
  test(`a ${kind} order that can't be read as its payment starts is to be checked before it is paid again`, async ({ page }) => {
    if (kind === "cardsrelay") await cardsrelayOrder(page, "light", 50_000_000);
    else if (kind === "cardsrelay-shielded") await cardsrelayOrder(page, "light", 0, "200");
    else await windowCheckout(page, kind, "dash");
    await page.getByRole("button", { name: "Continue to Pay" }).click();
    await expect(page.getByTestId("pay-confirm")).toBeVisible();
    await page.evaluate(() => void (window.__dwFixture!.world.giftOrderRefusal = { at: "check", code: "invalid_argument", message: "CTX declined the request." }));
    await confirm(page);
    const result = page.getByTestId("pay-result");
    await expect(result).toContainText("Check the order before you pay again.", { timeout: 15_000 });
    await expect(result).not.toContainText("declined");
    expect(await made(page, AUTH)).toEqual([]);
  });

for (const kind of [...CHECKOUT_KINDS, "cardsrelay"] as const)
  test(`a ${kind} order that costs far more than its card says so, and to check it before it is paid again`, async ({ page }) => {
    if (kind === "cardsrelay") await cardsrelayOrder(page, "light", 0);
    else {
      await windowCheckout(page, kind, "dash");
      await dashWalletHolds(page, 0);
    }
    await page.evaluate(() => void (window.__dwFixture!.world.giftOrderRefusal = { at: "prepare", code: "invalid_argument", message: "CTX asks for far more DASH than this card is worth. Get a new price." }));
    await page.getByRole("button", { name: "Continue to Pay" }).click();
    await confirm(page);
    await expect.poll(() => made(page, ["unshield_to_core"])).toEqual(["unshield_to_core"]);
    await reaches(page, 12_545_678);
    const result = page.getByTestId("pay-result");
    await expect(result).toContainText("This price is far more than the card is worth. Get a new price. Check the order before you pay again.", { timeout: 15_000 });
    await expect(result).not.toContainText("Nothing was paid");
  });
