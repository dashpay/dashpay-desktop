import { expect, test, type Page } from "@playwright/test";
import { IDENTITY } from "../src/fixture/dashpay";
import { type EarlierWorld, seedEarlier } from "./earlierPayment";
import { fixtureUrl, openPaySection } from "./helpers";
import { dashWalletHolds, landed, made, pick, REACHED } from "./sendFunds";

// Send with nothing picked under From, to someone an earlier payment may still reach: whatever the amount, the wallet
// doesn't choose another address or balance of its own accord, so what that payment asks is asked before a new one
// (EarlierPayment.tsx). Shielded holds 1.25 DASH, the Dash wallet 5; mallory publishes a Shielded and a Dash address.

const MALLORY = `dashpay://user?id=${IDENTITY.mallory}&username=mallory`;
const PAID = ["contact_pay", "unshield_to_core", "draft_broadcast", "shielded_send", "shield_payment", "send_route_start"];
const review = (page: Page) => page.getByTestId("pay-continue");
const note = (page: Page) => page.getByTestId("pay-recipient-note");
const pays = (page: Page) => page.getByTestId("pay-from-auto-detail");
const amount = (page: Page, dash: string) => page.getByTestId("pay-amount").fill(dash);
const question = (page: Page) => page.getByTestId("earlier-text");
const PRIVATE = "privately in Shielded";
const PUBLIC = "at a public Dash address";

async function open(page: Page, duffs = 500_000_000, extra = "") {
  await page.goto(fixtureUrl("dashpay-registered", "light", extra));
  await page.getByTestId("hero").waitFor();
  await dashWalletHolds(page, duffs);
}

async function toMallory(page: Page) {
  await page.getByTestId("shortcut-send").click();
  await page.getByRole("combobox", { name: "Send to" }).fill(MALLORY);
  await expect(note(page)).toBeVisible();
}

for (const [name, world, says] of [
  ["asks whether it arrived", { used: true }, /^Did @mallory get your earlier payment/],
  ["is to be finished first", {}, /Finish it before you pay them again/],
] as [string, EarlierWorld, RegExp][])
  test(`an earlier payment ${name}: it still does for more than Shielded holds`, async ({ page }) => {
    await open(page);
    await seedEarlier(page, world);
    await toMallory(page);
    for (const dash of ["0.5", "1.5", "0.4", "2"]) {
      await amount(page, dash);
      await expect(question(page)).toHaveText(says);
      await page.waitForTimeout(700);
      await expect(question(page)).toHaveText(says);
      await expect(note(page)).toContainText(PRIVATE);
      await expect(review(page)).toBeDisabled();
    }
  });

test("an earlier payment that may still go through: Review warns of it for more than Shielded holds too", async ({ page }) => {
  await open(page);
  await seedEarlier(page, { as: "warn" });
  await toMallory(page);
  for (const dash of ["0.5", "1.5"]) {
    await amount(page, dash);
    await page.waitForTimeout(700);
    await expect(note(page)).toContainText(PRIVATE);
    await review(page).and(page.locator(":enabled")).click();
    await expect(page.getByTestId("earlier-warning-text")).toContainText("may still go through");
    await page.getByTestId("earlier-back").click();
  }
  expect(await made(page, PAID)).toEqual([]);
});

test("an earlier payment that becomes known after the wallet chose their Dash address: the choice ends and it is asked about", async ({ page }) => {
  await open(page);
  await toMallory(page);
  await amount(page, "1.5");
  await expect(note(page)).toContainText(PUBLIC);
  await expect(review(page)).toBeEnabled();
  await seedEarlier(page, { used: true });
  await expect(question(page)).toHaveText(/^Did @mallory get your earlier payment/);
  await expect(note(page)).toContainText(PRIVATE);
  await expect(review(page)).toBeDisabled();
});

test("an earlier payment the wallet's status doesn't list is asked about all the same", async ({ page }) => {
  await open(page);
  await seedEarlier(page, { used: true, unlisted: true });
  await toMallory(page);
  await amount(page, "1.5");
  await expect(question(page)).toHaveText(/^Did @mallory get your earlier payment/);
  await expect(review(page)).toBeDisabled();
});

test("no other address is chosen while the earlier payments are being read, or can't be", async ({ page }) => {
  await open(page);
  const release = await page.evaluateHandle(() => window.__dwFixture!.hold("earlier_payments", undefined, true));
  await toMallory(page);
  await amount(page, "1.5");
  await expect(pays(page)).toHaveText("Comes from your Dash wallet.");
  await page.waitForTimeout(700);
  await expect(note(page)).toContainText(PRIVATE);
  await release.evaluate((go) => go());
  await expect(note(page)).toContainText(PUBLIC);
  await page.getByRole("button", { name: "Clear recipient" }).click();
  await page.evaluate(() => window.__dwFixture!.fail("earlier_payments", "feature"));
  await page.getByRole("combobox", { name: "Send to" }).fill(MALLORY);
  await amount(page, "1.5");
  await expect(pays(page)).toHaveText("Comes from your Dash wallet.");
  await page.waitForTimeout(700);
  await expect(note(page)).toContainText(PRIVATE);
});

test("with an earlier payment open, an amount no balance pays alone is refused: both don't pay together", async ({ page }) => {
  await open(page, 100_000_000);
  await seedEarlier(page, { as: "warn" });
  await toMallory(page);
  await amount(page, "2");
  await expect(page.getByTestId("pay-problem")).not.toBeEmpty();
  await page.waitForTimeout(700);
  await expect(pays(page)).toHaveCount(0);
  await expect(note(page)).toContainText(PRIVATE);
  await expect(review(page)).toBeDisabled();
});

test("Max with an earlier payment open keeps their Shielded address and its question", async ({ page }) => {
  await open(page);
  await seedEarlier(page, { used: true });
  await toMallory(page);
  await page.getByTestId("pay-max").click();
  await expect(page.getByTestId("pay-amount")).toHaveValue(/^4\.9/);
  await page.waitForTimeout(700);
  await expect(question(page)).toBeVisible();
  await expect(note(page)).toContainText(PRIVATE);
  await expect(review(page)).toBeDisabled();
});

test("once the user said that it didn't arrive, the wallet chooses again", async ({ page }) => {
  await open(page);
  await seedEarlier(page, { used: true });
  await toMallory(page);
  await amount(page, "1.5");
  await page.getByTestId("earlier-not-arrived").click();
  await expect(question(page)).toHaveCount(0);
  await expect(note(page)).toContainText(PUBLIC);
  await expect(review(page)).toBeEnabled();
});

test("with nothing in Shielded, an earlier payment is asked about too, before it is known and after", async ({ page }) => {
  await open(page);
  await page.evaluate(() => void (window.__dwFixture!.world.pending.shielded!.balance = "0"));
  await seedEarlier(page, { used: true });
  await toMallory(page);
  await amount(page, "0.5");
  await expect(question(page)).toBeVisible();
  await expect(note(page)).toContainText(PRIVATE);
  await expect(review(page)).toBeDisabled();
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    f.world.pending.shielded!.pendingShields = [];
    f.emit({ kind: "platform", network: "testnet", walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } });
  });
  await page.getByTestId("sidebar-home").click();
  await toMallory(page);
  await expect(note(page)).toContainText(PUBLIC);
  await seedEarlier(page, { used: true });
  await expect(question(page)).toBeVisible();
  await expect(note(page)).toContainText(PRIVATE);
});

test("the Dash wallet picked before the recipient pays their Shielded address while an earlier payment is open", async ({ page }) => {
  await open(page);
  await seedEarlier(page, { used: true });
  await page.getByTestId("shortcut-send").click();
  await pick(page, "core");
  await page.getByRole("combobox", { name: "Send to" }).fill(MALLORY);
  await amount(page, "0.5");
  await expect(question(page)).toBeVisible();
  await expect(note(page)).toContainText(PRIVATE);
  await expect(page.getByTestId("pay-from-core").locator("input")).toBeChecked();
  await expect(review(page)).toBeDisabled();
});

for (const [who, dash, duffs] of [["the Dash wallet", "1.5", 500_000_000], ["both balances", "2", 100_000_000]] as const)
  test(`an earlier payment that turns up behind the open review of ${who} stops it before anything moves, and is asked about`, async ({ page }) => {
    await open(page, duffs);
    await toMallory(page);
    await amount(page, dash);
    await expect(note(page)).toContainText(PUBLIC);
    await review(page).and(page.locator(":enabled")).click();
    await page.getByTestId("pay-confirm-passphrase").fill("demo");
    // No event tells the form: only what is read as the payment is authorized shows it.
    await page.evaluate((identity) => {
      const f = window.__dwFixture!;
      const recipient = f.world.dashpay.tips![identity].shielded!;
      f.world.pending.shielded!.pendingShields.push({ txid: "c0ffee05".repeat(8), duffs: 50_010_000, proved: true, consumptionUnknown: true, used: true, recipient, recipientUser: { identity, username: "mallory", displayName: null, avatarUrl: null } });
    }, IDENTITY.mallory);
    await page.getByTestId("pay-confirm-send").click();
    await expect(page.getByTestId("pay-result")).toContainText("The payment changed. Review it again.");
    expect(await made(page, PAID)).toEqual([]);
    await page.getByTestId("pay-result").getByRole("button").last().click();
    await expect(question(page)).toBeVisible();
    await expect(review(page)).toBeDisabled();
  });

test("an earlier payment that turns up while the missing part moves stops the payment, and the result says where that Dash is", async ({ page }) => {
  await open(page, 100_000_000);
  await toMallory(page);
  await amount(page, "2");
  await review(page).and(page.locator(":enabled")).click();
  await page.getByTestId("pay-confirm-passphrase").fill("demo");
  await page.getByTestId("pay-confirm-send").click();
  await expect.poll(() => made(page, PAID)).toEqual(["unshield_to_core"]);
  await seedEarlier(page, { used: true });
  await landed(page);
  await expect(page.getByTestId("pay-result")).toContainText("What moved from your Shielded balance is in your Dash wallet now", { timeout: REACHED });
  expect(await made(page, PAID)).toEqual(["unshield_to_core"]);
});

const PAYEE = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";
test("a two-step payment under way to the same address: no other balance pays it again by itself, with a note neither", async ({ page }) => {
  await page.goto(fixtureUrl("two-step-moving", "light"));
  await page.getByTestId("hero").waitFor();
  await page.getByTestId("shortcut-send").click();
  await page.getByTestId("pay-address").fill(PAYEE);
  for (const dash of ["0.5", "1.5"]) {
    await amount(page, dash);
    await expect(page.getByTestId("pay-problem")).toHaveText("Another payment is pending. Wait for it to finish or cancel it first.");
    await expect(review(page)).toBeDisabled();
  }
  await openPaySection(page, "pay-add-note");
  await page.getByTestId("pay-message").fill("Rent");
  await page.waitForTimeout(700);
  await expect(review(page)).toBeDisabled();
  // The user's own choice stands.
  await pick(page, "core");
  await expect(review(page)).toBeEnabled();
});

test("while the two-step payments can't be read, the Dash wallet doesn't step in for Shielded", async ({ page }) => {
  test.slow();
  await page.goto(fixtureUrl("funded", "light", "&fail=send_routes:feature"));
  await page.getByTestId("hero").waitFor();
  await page.getByTestId("shortcut-send").click();
  await page.getByTestId("pay-address").fill(PAYEE);
  await amount(page, "1.5");
  await expect(page.getByTestId("pay-problem")).toContainText("couldn't check");
  await expect(review(page)).toBeDisabled();
  await page.evaluate(() => window.__dwFixture!.fail("send_routes", null));
  await expect(review(page)).toBeEnabled({ timeout: 40_000 });
});
