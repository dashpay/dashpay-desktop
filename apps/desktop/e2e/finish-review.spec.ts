import { expect, test, type Page } from "@playwright/test";
import { seriousAxeViolations } from "./axe";
import { seedEarlier, sendAgain } from "./earlierPayment";
import { FIRST, openReview, seedFinish, type FinishWorld } from "./finishReview";
import { authorize, fixtureUrl, fontsReady } from "./helpers";

// Finishing a payment whose recipient was paid again since can pay them twice: it is shown first, it always asks for an
// approval, and nothing but the review's own button finishes it.

const resumed = (page: Page) => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "resume_shield").length);
const lead = (page: Page) => page.getByTestId("finish-lead");

async function reviewed(page: Page, world: FinishWorld = {}) {
  await page.goto(fixtureUrl("dashpay-registered", "light"));
  await page.getByTestId("toolbar").waitFor();
  await seedFinish(page, world);
  await fontsReady(page);
  await openReview(page);
}

test("shows both payments with amount and time, and neither Enter, Escape nor Go back finishes it", async ({ page }) => {
  await reviewed(page);
  await expect(page.getByRole("dialog", { name: "Finish this payment?" })).toBeVisible();
  await expect(lead(page)).toHaveText("You paid @mallory again after this payment. If you finish it, they can get both.");
  await expect(page.getByTestId("finish-first")).toHaveText(/^This payment0\.50 tDASH, .+ \d+:\d\d/);
  await expect(page.getByTestId("finish-last")).toHaveText(/^Paid again0\.20 tDASH, .+ \d+:\d\d/);
  expect(await seriousAxeViolations(page)).toEqual([]);
  await expect(page.getByTestId("finish-back")).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(lead(page)).toHaveCount(0);
  await openReview(page);
  await page.keyboard.press("Escape");
  await expect(lead(page)).toHaveCount(0);
  expect(await resumed(page)).toBe(0);
  await openReview(page);
  await authorize(page, page.getByTestId("finish-go"));
  await expect.poll(() => resumed(page)).toBe(1);
  await expect(page.getByTestId("shielded-done")).toBeVisible();
});

test("asks for an approval also while payments need none", async ({ page }) => {
  await page.goto(fixtureUrl("dashpay-registered", "light"));
  await page.getByTestId("toolbar").waitFor();
  await page.evaluate(() => {
    const w = window.__dwFixture!.world;
    w.paymentAuth = false;
    w.signingUntil = Date.now() + 5 * 60_000;
  });
  await seedFinish(page);
  await openReview(page);
  await page.getByTestId("finish-go").click();
  await expect(page.locator("input[type=password]")).toBeVisible();
  expect(await resumed(page)).toBe(0);
  await page.locator("input[type=password]").fill("demo");
  await page.keyboard.press("Enter");
  await expect.poll(() => resumed(page)).toBe(1);
});

test("says how many came after it, and what is not known, by address and by username", async ({ page }) => {
  await reviewed(page, { count: 5 });
  await expect(lead(page)).toHaveText("You paid @mallory 5 more times after this payment. If you finish it, they can get all of them.");
  await expect(page.getByTestId("finish-last")).toHaveText(/^Last payment/);
  await page.keyboard.press("Escape");
  await seedFinish(page, { count: 2, user: false, unnamed: true });
  await openReview(page);
  await expect(lead(page)).toHaveText("You paid this address 2 more times after this payment. If you finish it, the recipient can get all of them.");
  await expect(page.getByTestId("finish-unnamed")).toHaveText("The details of another payment are missing. It may have gone to this address too.");
  await page.keyboard.press("Escape");
  // With no other known, nothing says that this address was paid again.
  await seedFinish(page, { count: 0, user: false, unnamed: true });
  await openReview(page);
  await expect(lead(page)).toHaveText("The details of another payment are missing. It may have gone to this address too.");
  await expect(page.getByTestId("finish-unnamed")).toHaveCount(0);
  await expect(page.getByTestId("finish-last")).toHaveCount(0);
  await expect(page.getByRole("dialog")).not.toContainText("again");
  await page.keyboard.press("Escape");
  // The same for a username, alone and beside a payment that is known.
  await seedFinish(page, { count: 0, unnamed: true });
  await openReview(page);
  await expect(lead(page)).toHaveText("The details of another payment are missing. It may have gone to @mallory too.");
  await expect(page.getByTestId("finish-unnamed")).toHaveCount(0);
  await page.keyboard.press("Escape");
  await seedFinish(page, { unnamed: true });
  await openReview(page);
  await expect(lead(page)).toHaveText("You paid @mallory again after this payment. If you finish it, they can get both.");
  await expect(page.getByTestId("finish-unnamed")).toHaveText("The details of another payment are missing. It may have gone to @mallory too.");
});

test("says two amounts whole that would read alike, and only a time where the amount is not known", async ({ page }) => {
  const at = Math.floor(Date.now() / 1000) - 3600;
  await reviewed(page, { duffs: 50_011_234, last: { duffs: 50_004_321, at } });
  await expect(page.getByTestId("finish-first")).toContainText("0.50001234 tDASH");
  await expect(page.getByTestId("finish-last")).toContainText("0.50004321 tDASH");
  await page.keyboard.press("Escape");
  await seedFinish(page, { last: { duffs: null, at } });
  await openReview(page);
  await expect(page.getByTestId("finish-last")).not.toContainText("tDASH");
  await expect(page.getByTestId("finish-last")).toHaveText(/^Paid again.+ \d+:\d\d/);
});

test("another payment after the review is refused, and shown in the review again", async ({ page }) => {
  await reviewed(page);
  await page.evaluate(() => {
    const s = window.__dwFixture!.world.pending.shielded!;
    s.pendingShields = s.pendingShields.map((p) => ({ ...p, paymentPlan: `${p.paymentPlan}:again`, paidSince: { ...p.paidSince!, count: 2 } }));
  });
  await authorize(page, page.getByTestId("finish-go"));
  await expect(page.getByTestId("finish-changed")).toHaveText("You paid them again since you opened this payment. Check it before finishing.");
  await expect(lead(page)).toContainText("2 more times");
  await expect(page.getByTestId("finish-back")).toBeFocused();
  await authorize(page, page.getByTestId("finish-go"));
  await expect(page.getByTestId("shielded-done")).toBeVisible();
});

for (const [finish, says] of [
  ["arrived", /Your earlier payment of 0\.50* tDASH arrived\./],
  ["used", /Can't confirm @mallory got your 0\.50* tDASH\. The Dash was used, so don't pay again before asking @mallory if it arrived\./],
] as const)
  test(`its Dash ${finish === "arrived" ? "arrived" : "was used"} meanwhile: it says so and sends nothing`, async ({ page }) => {
    await reviewed(page);
    await page.evaluate((f) => { window.__dwFixture!.world.pending.shielded!.finish = f; }, finish);
    await authorize(page, page.getByTestId("finish-go"));
    await expect(page.getByTestId("transfer-sheet")).toContainText(says);
  });

test("a payment that listed nothing paid since is refused with the review it needs", async ({ page }) => {
  await page.goto(fixtureUrl("dashpay-registered", "light"));
  await page.getByTestId("toolbar").waitFor();
  await seedFinish(page, { alone: true });
  await expect(page.getByTestId("pending-checking-action").first()).toBeVisible();
  await page.evaluate(() => {
    const s = window.__dwFixture!.world.pending.shielded!;
    const since = { madeAt: 1, count: 1, last: null, unnamed: false };
    s.pendingShields = s.pendingShields.map((p) => ({ ...p, paidSince: since, paymentPlan: `${p.paymentPlan}:since` }));
  });
  await authorize(page, page.getByTestId("pending-checking-action").first());
  await expect(lead(page)).toHaveText("You paid @mallory again after this payment. If you finish it, they can get both.");
  await expect(page.getByTestId("finish-changed")).toHaveCount(0);
  expect(await resumed(page)).toBe(1);
  await authorize(page, page.getByTestId("finish-go"));
  await expect(page.getByTestId("shielded-done")).toBeVisible();
});

test("one to an address shows it whole, above what was paid to it since", async ({ page }) => {
  await reviewed(page, { user: false });
  const address = await page.evaluate(() => window.__dwFixture!.world.pending.shielded!.pendingShields[0].recipient!);
  const shown = page.getByTestId("finish-address");
  await expect(shown).toHaveText(address);
  expect(await shown.evaluate((e) => !!(e.compareDocumentPosition(document.querySelector('[data-testid="finish-lead"]')!) & Node.DOCUMENT_POSITION_FOLLOWING))).toBe(true);
  await page.keyboard.press("Escape");
  await seedFinish(page);
  await openReview(page);
  await expect(shown).toHaveCount(0);
});

test("later payments that can't be read refuse it", async ({ page }) => {
  await reviewed(page);
  await page.evaluate(() => { window.__dwFixture!.world.pending.shielded!.finish = "unread"; });
  await authorize(page, page.getByTestId("finish-go"));
  await expect(page.getByTestId("shielded-refusal")).toHaveText("Couldn't check whether you paid them again. Try again.");
});

test("Send's warning offers the Finish of the one payment to a username, behind its review", async ({ page }) => {
  await page.goto(fixtureUrl("dashpay-registered", "light"));
  await page.getByTestId("toolbar").waitFor();
  await seedFinish(page);
  await sendAgain(page, "shielded", null);
  await page.getByTestId("pay-continue").click();
  await expect(page.getByTestId("earlier-back")).toBeFocused();
  await expect(page.getByTestId("earlier-warning").getByRole("button")).toHaveText(["", "Go back", "Finish payment", "Send anyway"]);
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("earlier-warning")).toHaveCount(0);
  expect(await page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "resume_shield" || c === "shielded_send"))).toEqual([]);
  await page.getByTestId("pay-continue").click();
  await page.getByTestId("earlier-warning-finish").click();
  await expect(lead(page)).toContainText("You paid @mallory again after this payment.");
  expect(await resumed(page)).toBe(0);
  await authorize(page, page.getByTestId("finish-go"));
  await expect.poll(() => resumed(page)).toBe(1);
});

test("Send's warning offers no Finish of several payments, nor of one to an address", async ({ page }) => {
  await page.goto(fixtureUrl("dashpay-registered", "light"));
  await page.getByTestId("toolbar").waitFor();
  const address = await seedEarlier(page, { as: "warn", more: 1 });
  await page.evaluate(() => {
    const s = window.__dwFixture!.world.pending.shielded!;
    s.pendingShields = s.pendingShields.map((p) => ({ ...p, paidSince: { madeAt: 1, count: 1, last: null, unnamed: false } }));
  });
  await sendAgain(page, "shielded", null);
  await page.getByTestId("pay-continue").click();
  await expect(page.getByTestId("earlier-warning-text")).toContainText("Your 2 earlier payments");
  await expect(page.getByTestId("earlier-warning-finish")).toHaveCount(0);
  await page.getByTestId("earlier-back").click();
  await page.evaluate((x) => {
    const s = window.__dwFixture!.world.pending.shielded!;
    s.pendingShields = s.pendingShields.filter((p) => p.txid === x);
  }, FIRST);
  await page.getByRole("button", { name: "Clear recipient" }).click();
  await page.getByTestId("sidebar-home").click();
  await sendAgain(page, "shielded", address);
  await page.getByTestId("pay-continue").click();
  await expect(page.getByTestId("earlier-warning-text")).toContainText("to this address");
  await expect(page.getByTestId("earlier-warning-finish")).toHaveCount(0);
});

test("Send's warning offers no Finish of a payment to the username's former address", async ({ page }) => {
  await page.goto(fixtureUrl("dashpay-registered", "light"));
  await page.getByTestId("toolbar").waitFor();
  await seedFinish(page, { moved: true });
  await sendAgain(page, "shielded", null);
  await page.getByTestId("pay-continue").click();
  await expect(page.getByTestId("earlier-warning-text")).toContainText("Your earlier payment of 0.50 tDASH to @mallory may still go through.");
  await expect(page.getByTestId("earlier-warning-finish")).toHaveCount(0);
});
