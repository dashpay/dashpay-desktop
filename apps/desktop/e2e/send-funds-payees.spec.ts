import { expect, test, type Page } from "@playwright/test";
import { IDENTITY } from "../src/fixture/dashpay";
import { authorize, fixtureUrl } from "./helpers";
import { dashWalletHolds, landed, made, pick, REACHED, sendTo } from "./sendFunds";

// Send with no balance picked, by who is paid (screens/pay/sendFunds.ts): a contact and a username that Shielded can
// pay are paid from it directly, nothing moves first; a Shielded address is paid from one balance, never both; and
// while CoinJoin runs or another two-step payment is open, one balance or the other pays.

const PAYEE = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";
const SHIELDED = "tdash1zq0k8yv6m2e3x9n4c5w7a8s0d2f4g6h8j0k2l4m6n8p0q2r4s6t8u0v2w4x6y8z0a2c4e6g8j0m2";
const PAID = ["contact_pay", "unshield_to_core", "draft_broadcast", "shielded_send", "shield_payment", "send_route_start"];
const BY = { shielded: "Comes from your Shielded balance.", core: "Comes from your Dash wallet.", both: "Comes from your Shielded balance and Dash wallet." } as const;

const review = (page: Page) => page.getByTestId("pay-continue");
const pays = (page: Page) => page.getByTestId("pay-from-auto-detail");

async function toBob(page: Page, amount: string, duffs: number) {
  await page.goto(fixtureUrl("dashpay-registered", "light"));
  await page.getByTestId("hero").waitFor();
  await dashWalletHolds(page, duffs);
  await page.getByTestId("shortcut-send").click();
  await page.getByTestId("pay-contacts").click();
  await page.getByTestId("pay-frequent-chip").first().click();
  await expect(page.getByTestId("pay-payee-name")).toHaveText("Bob Builder");
  await page.getByTestId("pay-amount").fill(amount);
}

async function toMallory(page: Page, amount: string, duffs: number, publishes: { core?: null; shielded?: null } = {}) {
  await page.goto(fixtureUrl("dashpay-registered", "light"));
  await page.getByTestId("hero").waitFor();
  await page.evaluate(([id, publishes]) => {
    const tips = window.__dwFixture!.world.dashpay.tips!;
    tips[id] = { ...tips[id], platform: null, ...publishes };
  }, [IDENTITY.mallory, publishes] as const);
  await dashWalletHolds(page, duffs);
  await page.getByTestId("shortcut-send").click();
  await page.getByRole("combobox", { name: "Send to" }).fill(`dashpay://user?id=${IDENTITY.mallory}&username=mallory`);
  await expect(page.getByTestId("pay-recipient-note")).toBeVisible();
  await page.getByTestId("pay-amount").fill(amount);
}

async function sign(page: Page) {
  await page.getByTestId("pay-confirm-passphrase").fill("demo");
  await page.getByTestId("pay-confirm-send").click();
}

test("a contact Shielded can pay is paid from it directly: nothing moves to the Dash wallet first", async ({ page }) => {
  await toBob(page, "0.5", 200_000_000);
  await expect(pays(page)).toHaveText(BY.shielded);
  await review(page).click();
  await authorize(page, page.getByTestId("pay-balance-go"));
  await expect.poll(() => made(page, PAID)).toEqual(["contact_pay"]);
});

test("a contact neither balance can pay alone is paid by both, in one payment", async ({ page }) => {
  await toBob(page, "2", 100_000_000);
  await expect(pays(page)).toHaveText(BY.both);
  await review(page).click();
  await expect(page.getByTestId("pay-confirm-from-shielded")).toBeVisible();
  await expect(page.getByTestId("pay-confirm-from-core")).toBeVisible();
  await sign(page);
  await expect.poll(() => made(page, PAID)).toEqual(["unshield_to_core"]);
  await landed(page);
  await expect(page.getByTestId("pay-result")).toBeVisible({ timeout: REACHED });
  expect(await made(page, PAID)).toEqual(["unshield_to_core", "draft_broadcast"]);
});

test("a username is paid privately from Shielded; an amount it can't pay goes to their Dash address, and a smaller one goes private again", async ({ page }) => {
  await toMallory(page, "0.5", 200_000_000);
  const note = page.getByTestId("pay-recipient-note");
  await expect(note).toContainText("privately in Shielded");
  await expect(pays(page)).toHaveText(BY.shielded);
  await page.getByTestId("pay-amount").fill("1.5");
  await expect(note).toContainText("at a public Dash address");
  await expect(pays(page)).toHaveText(BY.core);
  await expect(review(page)).toBeEnabled();
  await page.getByTestId("pay-amount").fill("0.4");
  await expect(note).toContainText("privately in Shielded");
  await expect(pays(page)).toHaveText(BY.shielded);
  await review(page).click();
  await authorize(page, page.getByTestId("shielded-go"));
  await expect.poll(() => made(page, PAID)).toEqual(["shielded_send"]);
});

test("a username whose Dash address is gone once the missing part moved is not paid", async ({ page }) => {
  await toMallory(page, "2", 100_000_000, { shielded: null });
  await expect(pays(page)).toHaveText(BY.both);
  await review(page).click();
  await sign(page);
  await expect.poll(() => made(page, PAID)).toEqual(["unshield_to_core"]);
  await page.evaluate((id) => void (window.__dwFixture!.world.dashpay.tips![id].core = null), IDENTITY.mallory);
  await landed(page);
  await expect(page.getByText(/Could not confirm where this username receives payments/)).toBeVisible({ timeout: REACHED });
  expect(await made(page, PAID)).toEqual(["unshield_to_core"]);
});

test("a Shielded address is paid from Shielded, else from the Dash wallet, never from both", async ({ page }) => {
  await sendTo(page, SHIELDED, "0.5", 200_000_000);
  await expect(pays(page)).toHaveText(BY.shielded);
  await page.getByTestId("pay-amount").fill("1.5");
  await expect(pays(page)).toHaveText(BY.core);
  await expect(review(page)).toBeEnabled();
  await page.getByTestId("pay-amount").fill("2.5");
  await expect(review(page)).toBeDisabled();
  await expect(pays(page)).toHaveCount(0);
  await page.getByTestId("pay-amount").fill("1.5");
  await review(page).click();
  await authorize(page, page.getByTestId("pay-route-go"));
  await expect.poll(() => made(page, PAID)).toEqual(["shield_payment"]);
});

test("a balance picked for a Dash address stays picked for the Shielded address pasted over it", async ({ page }) => {
  await sendTo(page, PAYEE, "0.5", 200_000_000);
  await pick(page, "core");
  await page.getByTestId("pay-address").fill(SHIELDED);
  await expect(page.getByTestId("pay-from-core").locator("input")).toBeChecked();
  await expect(review(page)).toBeEnabled();
  await review(page).click();
  await authorize(page, page.getByTestId("pay-route-go"));
  await expect.poll(() => made(page, PAID)).toEqual(["shield_payment"]);
});

/** The wallet's CoinJoin runs, from the engine's news on. */
const mix = (page: Page) =>
  page.evaluate(() => {
    const f = window.__dwFixture!;
    const walletId = f.world.wallets[0].summary.walletId;
    f.world.coinjoin.settings.enabled = true;
    f.world.coinjoin.settings.targetAmountDash = 1000;
    f.world.coinjoin.mixers[walletId] = {
      state: "mixing", stopReason: null, status: { kind: "mixingInProgress" }, sessions: [], queueSize: 0,
      progress: { overallPercent: 0, denominatedPercent: 0, partiallyMixedPercent: 0, mixedPercent: 0, averageRounds: 0 },
    } as never;
    f.emit({ kind: "coinJoin", network: f.world.launch.network.dirName, walletId } as never);
  });

test("while CoinJoin runs, one balance or the other pays, never both", async ({ page }) => {
  await sendTo(page, PAYEE, "2", 100_000_000);
  await expect(pays(page)).toHaveText(BY.both);
  await mix(page);
  await expect(review(page)).toBeDisabled();
  await expect(page.getByTestId("pay-problem")).toContainText("You can send up to 1.2");
  await page.getByTestId("pay-amount").fill("1.1");
  await expect(pays(page)).toHaveText(BY.shielded);
  await expect(review(page)).toBeEnabled();
});

test("while another two-step payment is open, both do not pay together: its Dash is not counted twice", async ({ page }) => {
  await page.goto(fixtureUrl("two-step-moving", "light"));
  await page.getByTestId("hero").waitFor();
  await dashWalletHolds(page, 100_000_000);
  await sendTo(page, "yTsGq4wV8WySdQTYgGqmiUKMxb8RBr6wc6", "2", null);
  await expect(page.getByTestId("pay-problem")).toHaveText("Another payment is pending. Wait for it to finish or cancel it first.");
  await expect(review(page)).toBeDisabled();
  await page.getByTestId("pay-amount").fill("0.5");
  await expect(pays(page)).toHaveText(BY.shielded);
  await expect(review(page)).toBeEnabled();
});

for (const [who, to] of [["a username", IDENTITY.mallory + "&username=mallory"], ["a contact", IDENTITY.bob + "&username=bob"]] as const)
  test(`while another two-step payment is open, ${who} is paid from Shielded`, async ({ page }) => {
    await page.goto(fixtureUrl("two-step-moving", "light"));
    await page.getByTestId("hero").waitFor();
    const open = await page.evaluate(() => Object.values(window.__dwFixture!.world.sendRoutes!)[0]);
    await page.goto(fixtureUrl("dashpay-registered", "light"));
    await page.getByTestId("hero").waitFor();
    await dashWalletHolds(page, 500_000_000);
    await page.evaluate((open) => {
      const { world, calls, emit } = window.__dwFixture!;
      const walletId = world.wallets[0].summary.walletId;
      world.sendRoutes = { [walletId]: open };
      calls.length = 0;
      emit({ kind: "historyChanged", network: world.launch.network.dirName, walletId, txids: [] });
    }, open);
    await expect.poll(() => page.evaluate(() => window.__dwFixture!.calls.includes("send_routes"))).toBe(true);
    await page.getByTestId("shortcut-send").click();
    await page.getByRole("combobox", { name: "Send to" }).fill(`dashpay://user?id=${to}`);
    await page.getByTestId("pay-amount").fill("0.5");
    await expect(pays(page)).toHaveText(BY.shielded);
    await expect(review(page)).toBeEnabled();
  });

// While a payment from Shielded may still go through, the same one from the Dash wallet could pay them twice: the
// wallet doesn't change over by itself. The user may still pick it.
for (const [who, to] of [["a Shielded address", SHIELDED], ["a username that also publishes a Dash address", `dashpay://user?id=${IDENTITY.mallory}&username=mallory`]] as const)
  test(`an earlier payment from Shielded may still go through: ${who} is not paid from the Dash wallet instead`, async ({ page }) => {
    await page.goto(fixtureUrl("dashpay-registered", "light"));
    await page.getByTestId("hero").waitFor();
    await dashWalletHolds(page, 500_000_000);
    await page.evaluate(() => {
      const f = window.__dwFixture!;
      f.world.pending.shielded!.unresolved.push({ activityId: "earlier", transition: "a".repeat(64), attempts: 1 });
      f.emit({ kind: "platform", network: "testnet", walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } });
    });
    await page.getByTestId("shortcut-send").click();
    await page.getByRole("combobox", { name: "Send to" }).fill(to);
    await page.getByTestId("pay-amount").fill("1.5");
    await expect(page.getByTestId("pay-problem")).toBeVisible();
    await expect(review(page)).toBeDisabled();
    await expect(pays(page)).toHaveCount(0);
    if (to !== SHIELDED) await expect(page.getByTestId("pay-recipient-note")).toContainText("privately in Shielded");
    // What Shielded still can pay, it pays.
    await page.getByTestId("pay-amount").fill("0.5");
    await expect(pays(page)).toHaveText(BY.shielded);
  });

test("a Shielded quote that didn't answer sends no username's payment to their public address", async ({ page }) => {
  await toMallory(page, "", 200_000_000);
  await page.evaluate(() => window.__dwFixture!.fail("shielded_send_quote", "feature"));
  await page.getByTestId("pay-amount").fill("0.5");
  await expect(page.getByTestId("pay-problem")).toBeVisible();
  await expect(page.getByTestId("pay-recipient-note")).toContainText("privately in Shielded");
  await expect(review(page)).toBeDisabled();
});

test("a contact refused after the missing part moved: the result says where that Dash is", async ({ page }) => {
  await page.goto(fixtureUrl("dashpay-contact-unchecked", "light"));
  await page.getByTestId("hero").waitFor();
  await dashWalletHolds(page, 100_000_000);
  await page.getByTestId("shortcut-send").click();
  await page.getByTestId("pay-contacts").click();
  await page.getByTestId("pay-picker-row").filter({ has: page.locator(".contact-row-name", { hasText: "Erin" }) }).click();
  await page.getByTestId("pay-amount").fill("2");
  await expect(pays(page)).toHaveText(BY.both);
  await review(page).click();
  await sign(page);
  await expect.poll(() => made(page, PAID)).toEqual(["unshield_to_core"]);
  await landed(page);
  await expect(page.getByTestId("pay-result")).toContainText("What moved from your Shielded balance is in your Dash wallet now", { timeout: REACHED });
  expect(await made(page, PAID)).toEqual(["unshield_to_core"]);
});

for (const [who, to] of [["a Shielded address", SHIELDED], ["a username that also publishes a Dash address", `dashpay://user?id=${IDENTITY.mallory}&username=mallory`]] as const)
  test(`the earlier payment took all that Shielded held: ${who} is still not paid from the Dash wallet by itself`, async ({ page }) => {
    await page.goto(fixtureUrl("dashpay-registered", "light"));
    await page.getByTestId("hero").waitFor();
    await dashWalletHolds(page, 500_000_000);
    await page.evaluate(() => {
      const f = window.__dwFixture!;
      f.world.pending.shielded!.balance = "0";
      f.world.pending.shielded!.unresolved.push({ activityId: "earlier", transition: "a".repeat(64), attempts: 1 });
      f.emit({ kind: "platform", network: "testnet", walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } });
    });
    await page.getByTestId("shortcut-send").click();
    await expect(page.getByTestId("pay-from-shielded-balance")).toHaveText("0.00 tDASH");
    await page.getByRole("combobox", { name: "Send to" }).fill(to);
    await page.getByTestId("pay-amount").fill("0.5");
    await expect(page.getByTestId("pay-problem")).toBeVisible();
    await expect(review(page)).toBeDisabled();
    if (to !== SHIELDED) await expect(page.getByTestId("pay-recipient-note")).toContainText("privately in Shielded");
  });
