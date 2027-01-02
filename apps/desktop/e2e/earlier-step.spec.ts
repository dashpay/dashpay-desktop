import { expect, test } from "@playwright/test";
import { asksAgain, EARLIER, earlierStep, LOCKED, lockedStep, LOOK, SHIELDED_ADDRESS, went, type Earlier } from "./earlierStep";
import { armed, authorize, fixtureUrl, openPaySection, trackPageErrors } from "./helpers";
import { RECIPIENTS, stepThenPayment } from "./stepAndPayment";

// A payment from the Dash wallet to a Shielded address is refused while an earlier step into Shielded is open. That is
// said of the earlier one, never of this payment, of which nothing was sent; and it goes once that step is settled.


for (const picked of [true, false])
  for (const is of ["unknown", "sending"] as Earlier[])
    test(`${picked ? "picked coins" : "the wallet's choice"}: an earlier step that turns up at Send is named as such, and goes once it is settled (${is})`, async ({ page }) => {
      const errors = trackPageErrors(page);
      await page.clock.install();
      await page.goto(fixtureUrl("shielded-empty", "light"));
      await page.getByTestId("hero-amount").waitFor();
      await page.getByTestId("sidebar-pay").click();
      const coins = page.getByTestId("pay-route-coins").locator(".coin-choice-chosen");
      if (picked) {
        await openPaySection(page, "pay-more-options");
        await page.getByTestId("coin-choice-selected").check();
        await page.getByTestId("coin-table").locator("tbody tr").filter({ hasText: "2.50" }).locator("input").check();
        await page.getByTestId("coins-done").click();
        await expect(page.getByTestId("coins-sheet")).toHaveCount(0);
      }
      await page.getByTestId("pay-amount").fill("0.1");
      await page.getByTestId("pay-address").fill(SHIELDED_ADDRESS);
      // Picked coins are the Dash wallet's already.
      if (!picked) await page.getByTestId("pay-from-core").getByRole("radio").check();
      if (picked) await expect(coins).toContainText("1 coin");
      const review = page.getByTestId("pay-continue");
      await review.and(page.locator(":enabled")).click();
      const go = page.getByTestId("pay-route-go");
      await armed(go);
      const before = await went(page);
      await earlierStep(page, is);
      await authorize(page, go);
      const refused = page.getByTestId("pay-route-refused");
      await expect(refused).toHaveText(EARLIER[is]);
      await expect(page.getByTestId("pay-route-confirm")).toBeVisible();
      expect(await went(page)).toEqual({ asked: 1, payments: before.payments });

      // The form keeps the payment, and says why it can't be reviewed.
      await page.getByTestId("pay-route-back").click();
      await expect(page.getByTestId("pay-route-sheet")).toHaveCount(0);
      const problem = page.getByTestId("pay-problem");
      await expect(problem).toHaveText(EARLIER[is]);
      await expect(page.getByTestId("pay-address")).toHaveValue(SHIELDED_ADDRESS);
      await expect(page.getByTestId("pay-amount")).toHaveValue("0.1");
      if (picked) await expect(coins).toContainText("1 coin");
      await expect(review).toBeDisabled();

      // Still open: it stays. Settled: it goes by itself.
      await asksAgain(page);
      await expect(problem).toHaveText(EARLIER[is]);
      await earlierStep(page, null);
      await asksAgain(page, () => expect(problem).toHaveCount(0, LOOK));
      await expect(page.getByTestId("pay-amount")).toHaveValue("0.1");
      if (picked) await expect(coins).toContainText("1 coin");
      await review.and(page.locator(":enabled")).click();
      if (picked) await expect(page.getByTestId("pay-route-confirm-coins")).toHaveText("Only your selected coin");
      await authorize(page, go);
      await expect.poll(() => went(page)).toEqual({ asked: 2, payments: before.payments + 1 });
      expect(errors).toEqual([]);
    });

test("the review takes the sentence back itself once the earlier step is settled, and pays once", async ({ page }) => {
  await page.clock.install();
  await page.goto(fixtureUrl("shielded-empty", "light"));
  await page.getByTestId("hero-amount").waitFor();
  await page.getByTestId("sidebar-pay").click();
  await page.getByTestId("pay-address").fill(SHIELDED_ADDRESS);
  await page.getByTestId("pay-from-core").getByRole("radio").check();
  await page.getByTestId("pay-amount").fill("0.1");
  await page.getByTestId("pay-continue").and(page.locator(":enabled")).click();
  const go = page.getByTestId("pay-route-go");
  await armed(go);
  const { payments } = await went(page);
  await earlierStep(page, "unknown");
  await authorize(page, go);
  const refused = page.getByTestId("pay-route-refused");
  await expect(refused).toHaveText(EARLIER.unknown);
  await asksAgain(page);
  await expect(refused).toHaveText(EARLIER.unknown);
  await earlierStep(page, "sending");
  await asksAgain(page, () => expect(refused).toHaveText(EARLIER.sending, LOOK));
  await earlierStep(page, null);
  await asksAgain(page, () => expect(refused).toHaveCount(0, LOOK));
  await authorize(page, go);
  await expect.poll(() => went(page)).toEqual({ asked: 2, payments: payments + 1 });
});

test("an earlier step that is locked by now waits to be finished, on the review and on the form, and then the payment goes", async ({ page }) => {
  await page.clock.install();
  await page.goto(fixtureUrl("shielded-empty", "light"));
  await page.getByTestId("hero-amount").waitFor();
  await page.getByTestId("sidebar-pay").click();
  await page.getByTestId("pay-address").fill(SHIELDED_ADDRESS);
  await page.getByTestId("pay-from-core").getByRole("radio").check();
  await page.getByTestId("pay-amount").fill("0.1");
  await page.getByTestId("pay-continue").and(page.locator(":enabled")).click();
  const go = page.getByTestId("pay-route-go");
  await armed(go);
  await earlierStep(page, "unknown");
  await authorize(page, go);
  const refused = page.getByTestId("pay-route-refused");
  await expect(refused).toHaveText(EARLIER.unknown);
  await earlierStep(page, null);
  await lockedStep(page, true);
  await asksAgain(page, () => expect(refused).toHaveText(LOCKED, LOOK));
  await page.getByTestId("pay-route-back").click();
  const problem = page.getByTestId("pay-problem");
  await expect(problem).toHaveText(LOCKED);
  await asksAgain(page);
  await expect(problem).toHaveText(LOCKED);
  await lockedStep(page, false);
  await asksAgain(page, () => expect(problem).toHaveCount(0, LOOK));
  await page.getByTestId("pay-continue").and(page.locator(":enabled")).click();
  await armed(go);
});

test("the review asks for no approval once the earlier step took a picked coin", async ({ page }) => {
  await page.clock.install();
  await page.goto(fixtureUrl("shielded-empty", "light"));
  await page.getByTestId("hero-amount").waitFor();
  await page.getByTestId("sidebar-pay").click();
  await openPaySection(page, "pay-more-options");
  await page.getByTestId("coin-choice-selected").check();
  await page.getByTestId("coin-table").locator("tbody tr").filter({ hasText: "2.50" }).locator("input").check();
  await page.getByTestId("coins-done").click();
  await expect(page.getByTestId("coins-sheet")).toHaveCount(0);
  await page.getByTestId("pay-amount").fill("0.1");
  await page.getByTestId("pay-address").fill(SHIELDED_ADDRESS);
  await page.getByTestId("pay-continue").and(page.locator(":enabled")).click();
  const go = page.getByTestId("pay-route-go");
  await armed(go);
  await earlierStep(page, "unknown");
  await authorize(page, go);
  const refused = page.getByTestId("pay-route-refused");
  await expect(refused).toHaveText(EARLIER.unknown);
  await earlierStep(page, null);
  await page.evaluate(() => {
    for (const w of window.__dwFixture!.world.wallets) for (const c of w.coins) if (c.amount === 250_000_000) c.reserved = true;
  });
  await asksAgain(page, () => expect(refused).toHaveText("A selected coin can't pay a Shielded address. Choose confirmed coins that aren't locked, mixed or in use.", LOOK));
  await expect(go).toHaveCount(0);
  await page.getByTestId("pay-route-review-again").click();
  await expect(page.getByTestId("pay-route-sheet")).toHaveCount(0);
  await expect(page.getByTestId("pay-problem")).toHaveText("A selected coin can't pay a Shielded address. Choose confirmed coins that aren't locked, mixed or in use.");
  expect((await went(page)).asked).toBe(1);
});

test("a payment whose own result is unknown still says so, also with an earlier step open", async ({ page }) => {
  await page.goto(fixtureUrl("shielded-empty", "light"));
  await page.getByTestId("hero-amount").waitFor();
  await page.getByTestId("sidebar-pay").click();
  await page.getByTestId("pay-address").fill(SHIELDED_ADDRESS);
  await page.getByTestId("pay-from-core").getByRole("radio").check();
  await page.getByTestId("pay-amount").fill("0.1");
  await page.getByTestId("pay-continue").and(page.locator(":enabled")).click();
  const go = page.getByTestId("pay-route-go");
  await armed(go);
  await earlierStep(page, "unknown");
  await page.evaluate(() => window.__dwFixture!.fail("shield_payment", { code: "platform.broadcast_unknown", message: "no answer", data: { kind: "artifact", artifact: `shield/pay-${"ab".repeat(32)}/funding` } }));
  await authorize(page, go);
  const sheet = page.getByTestId("pay-route-sheet");
  await expect(sheet).toContainText("Payment status unknown");
  await expect(sheet).not.toContainText(EARLIER.unknown);
  await expect(go).toHaveText("Dismiss");
  expect((await went(page)).asked).toBe(1);
});

test("Max is refused for the earlier step by name, and the sentence goes once it is settled", async ({ page }) => {
  await page.clock.install();
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("hero-amount").waitFor();
  await earlierStep(page, "unknown");
  await page.getByTestId("sidebar-pay").click();
  await page.getByTestId("pay-address").fill(SHIELDED_ADDRESS);
  const form = page.getByTestId("page-pay");
  await expect(form).toContainText("This is a Shielded address.");
  const max = page.getByTestId("pay-max");
  await max.and(page.locator(":enabled")).click();
  await expect(form).toContainText(EARLIER.unknown);
  await expect(page.getByTestId("pay-amount")).toHaveValue("");
  await asksAgain(page);
  await expect(form).toContainText(EARLIER.unknown);
  await earlierStep(page, "sending");
  await asksAgain(page, () => expect(form).toContainText(EARLIER.sending, LOOK));
  await earlierStep(page, null);
  await asksAgain(page, () => expect(form).not.toContainText(EARLIER.sending, LOOK));
  await max.click();
  await expect(page.getByTestId("pay-continue")).toBeEnabled();
});

test("Max of picked coins, refused for the earlier step, asks again for those coins alone", async ({ page }) => {
  await page.clock.install();
  await page.goto(fixtureUrl("shielded-empty", "light"));
  await page.getByTestId("hero-amount").waitFor();
  await earlierStep(page, "unknown");
  await page.getByTestId("sidebar-pay").click();
  await openPaySection(page, "pay-more-options");
  await page.getByTestId("coin-choice-selected").check();
  await page.getByTestId("coin-table").locator("tbody tr").filter({ hasText: "2.50" }).locator("input").check();
  await page.getByTestId("coins-done").click();
  await expect(page.getByTestId("coins-sheet")).toHaveCount(0);
  await page.getByTestId("pay-address").fill(SHIELDED_ADDRESS);
  await expect(page.getByTestId("pay-route-coins")).toBeVisible();
  const form = page.getByTestId("page-pay");
  await page.getByTestId("pay-max").and(page.locator(":enabled")).click();
  await expect(form).toContainText(EARLIER.unknown);
  const picked = await page.evaluate(() => {
    const tauri = (window as unknown as { __TAURI_INTERNALS__: { invoke: (cmd: string, args?: { coins?: unknown }, options?: unknown) => Promise<unknown> } }).__TAURI_INTERNALS__;
    const invoke = tauri.invoke;
    const asked: unknown[] = ((window as unknown as { asked: unknown[] }).asked = []);
    tauri.invoke = (cmd, args, options) => {
      if (cmd === "shield_payment_quote") asked.push(args?.coins);
      return invoke(cmd, args, options);
    };
    return window.__dwFixture!.world.wallets[0].coins.filter((c) => c.amount === 250_000_000).map((c) => c.outpoint);
  });
  await asksAgain(page);
  await expect(form).toContainText(EARLIER.unknown);
  const asked = await page.evaluate(() => (window as unknown as { asked: unknown[] }).asked);
  expect(asked.length).toBeGreaterThan(0);
  expect(asked).toEqual(asked.map(() => picked));
  await earlierStep(page, null);
  await asksAgain(page, () => expect(form).not.toContainText(EARLIER.unknown, LOOK));
  await page.getByTestId("pay-max").click();
  await expect(page.getByTestId("pay-continue")).toBeEnabled();
});

for (const to of RECIPIENTS)
  test(`beside a payment to ${to} without an answer, the earlier step is said first and alone, then Review asks`, async ({ page }) => {
    const errors = trackPageErrors(page);
    await page.clock.install();
    await page.goto(fixtureUrl("dashpay-registered", "light"));
    await page.getByTestId("hero").waitFor();
    await stepThenPayment(page, to, (id) => page.getByTestId(id).click(), () => page.getByTestId("pay-route-back").click());
    expect(errors).toEqual([]);
  });
