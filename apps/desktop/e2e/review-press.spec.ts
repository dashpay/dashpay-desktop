import { expect, test, type Page } from "@playwright/test";
import { seedEarlier } from "./earlierPayment";
import { fixtureUrl } from "./helpers";
import { AMOUNT, allMixed, answer, balanceNews, countReviews, filled, pressedAtLook, pressedInTheGap, review, reviews, shieldedHolds, TO, type To } from "./reviewPress";

const CHECKS = "Checking the payment…";
const footer = (page: Page) => page.getByTestId("pay-footer");

async function open(page: Page, to: To) {
  await page.goto(fixtureUrl("dashpay-registered", "light"));
  await page.getByTestId("hero-amount").waitFor();
  await filled(page, to, () => page.getByTestId("sidebar-pay").click());
}
async function over(page: Page) {
  const box = (await review(page).boundingBox())!;
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
}
const fee = async (page: Page) => (await page.getByTestId("pay-fee-line").textContent())!.match(/[\d.]+/)![0];

for (const to of ["a contact", "a username"] as const) {
  for (const when of ["starts before the news and ends after it", "comes after the news"] as const)
    test(`a press on Review that ${when} opens the review with the new fee: to ${to}`, async ({ page }) => {
      await open(page, to);
      const old = await fee(page);
      await over(page);
      await pressedInTheGap(page, { down: () => page.mouse.down(), up: () => page.mouse.up(), before: when.startsWith("starts") });
      const opened = await countReviews(page);
      await page.waitForTimeout(150);
      await expect(reviews(page)).toHaveCount(0);
      await answer(page);
      await expect(reviews(page)).toBeVisible();
      await expect.poll(() => fee(page)).not.toBe(old);
      await expect(reviews(page)).toContainText(await fee(page));
      await expect(reviews(page)).not.toContainText(old);
      await page.waitForTimeout(600);
      expect(await opened(), "one review").toBe(1);
    });

  test(`Review stays on, and the form goes on saying the fee and what pays, while the wallet's news is worked out at once: to ${to}`, async ({ page }) => {
    await open(page, to);
    await page.evaluate(() => {
      const w = window as unknown as { __said: string[] };
      w.__said = [];
      const look = () => {
        const said = `${document.querySelector<HTMLButtonElement>('[data-testid="pay-continue"]')!.disabled ? "off" : "on"} ${document.querySelector('[data-testid="pay-footer"]')!.textContent!.replace(/[\d.]+/g, "n")} ${document.querySelector('[data-testid="pay-from"]')!.textContent!.includes("Comes from your Shielded balance")}`;
        if (w.__said.at(-1) !== said) w.__said.push(said);
      };
      look();
      new MutationObserver(look).observe(document.body, { subtree: true, childList: true, characterData: true, attributes: true, attributeFilter: ["disabled"] });
    });
    await balanceNews(page);
    await page.waitForTimeout(120);
    await answer(page);
    await page.waitForTimeout(500);
    expect(await page.evaluate(() => (window as unknown as { __said: string[] }).__said)).toHaveLength(1);
  });

  test(`news that takes long: the form says that it checks, and the press still opens the review: to ${to}`, async ({ page }) => {
    await open(page, to);
    await over(page);
    await pressedInTheGap(page, { down: () => page.mouse.down(), up: () => page.mouse.up() });
    await expect(footer(page).getByText(CHECKS)).toBeInViewport({ ratio: 1 });
    await expect(review(page)).toBeDisabled();
    await page.waitForTimeout(1_500);
    await answer(page);
    await expect(reviews(page)).toBeVisible();
  });
}

test("a press doesn't wait for ever: after 15 seconds it ends, and the form says what it does", async ({ page }) => {
  test.setTimeout(60_000);
  await open(page, "a contact");
  await over(page);
  await pressedInTheGap(page, { down: () => page.mouse.down(), up: () => page.mouse.up() });
  await page.waitForTimeout(15_600);
  await expect(footer(page).getByText(CHECKS)).toBeInViewport({ ratio: 1 });
  await expect(review(page)).toBeDisabled();
  await answer(page);
  await expect(review(page)).toBeEnabled();
  await page.waitForTimeout(700);
  await expect(reviews(page)).toHaveCount(0);
  await review(page).click();
  await expect(reviews(page)).toBeVisible();
});

test("pressed again while the form says that it checks, Review still waits, and opens once", async ({ page }) => {
  await open(page, "a contact");
  const opened = await countReviews(page);
  await over(page);
  await pressedInTheGap(page, { down: () => page.mouse.down(), up: () => page.mouse.up() });
  const before = await opened();
  await expect(review(page)).toBeDisabled();
  await page.mouse.down();
  await page.mouse.up();
  await answer(page);
  await expect(reviews(page)).toBeVisible();
  await page.waitForTimeout(600);
  expect((await opened()) - before).toBe(1);
});

test("two presses while it waits open one review, with Enter too", async ({ page }) => {
  await open(page, "a contact");
  const opened = await countReviews(page);
  await review(page).focus();
  await balanceNews(page);
  await page.keyboard.press("Enter");
  await page.keyboard.press("Enter");
  await page.waitForTimeout(100);
  await answer(page);
  await expect(reviews(page)).toBeVisible();
  await page.waitForTimeout(500);
  await page.getByTestId("pay-balance-cancel").click();
  await expect(reviews(page)).toHaveCount(0);
  await page.waitForTimeout(700);
  await expect(reviews(page)).toHaveCount(0);
  expect(await opened()).toBe(1);
});

const ENDS: Record<string, (page: Page) => Promise<unknown>> = {
  "the amount is changed": (page) => page.getByTestId("pay-amount").fill("0.4"),
  "another balance is picked": (page) => page.getByTestId("pay-from-core").getByRole("radio").check(),
  "Max is pressed with the keyboard": async (page) => {
    await page.evaluate(() => void ((window as unknown as { __most: () => void }).__most = window.__dwFixture!.hold("shielded_most", undefined, true)));
    await page.getByTestId("pay-max").focus();
    await page.keyboard.press("Space");
  },
  "the page is left": (page) => page.getByTestId("sidebar-activity").click(),
  "the wallet is locked": (page) => page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" })),
};
for (const [what, act] of Object.entries(ENDS))
  test(`the press ends without a word once ${what}`, async ({ page }) => {
    await open(page, "a contact");
    const opened = await countReviews(page);
    await review(page).focus();
    await pressedInTheGap(page, { down: async () => undefined, up: () => page.keyboard.press("Enter") });
    const before = await opened();
    await act(page);
    await page.waitForTimeout(200);
    await answer(page);
    await page.waitForTimeout(1_000);
    await expect(reviews(page)).toHaveCount(0);
    if (what === "the page is left") {
      await page.getByTestId("sidebar-pay").click();
      await expect(page.getByTestId("pay-amount")).toBeVisible();
      await page.waitForTimeout(700);
    }
    if (what === "the wallet is locked") {
      const field = page.locator('input[type="password"]').first();
      await field.fill("demo");
      await field.press("Enter");
      await expect(field).toHaveCount(0);
      await page.waitForTimeout(1_000);
    }
    expect(await opened()).toBe(before);
  });

for (const [to, left] of [["a contact", "30000000000"], ["a contact", "0"], ["a Dash address", "30000000000"], ["a Dash address", "0"]] as const)
  test(`a press that waits for the look at earlier payments goes on when the form picks the balance itself: to ${to}, ${left} credits left in Shielded`, async ({ page }) => {
    await open(page, to);
    await pressedAtLook(page);
    await shieldedHolds(page, left);
    await page.waitForTimeout(250);
    await answer(page);
    await expect(page.getByTestId("pay-confirm")).toBeVisible();
    await expect(page.getByTestId("pay-confirm")).toContainText("Dash wallet");
    await expect(page.getByTestId("pay-confirm")).toContainText(AMOUNT);
  });

test("the review after the warning of an earlier payment names the balance too, where the form had said another one", async ({ page }) => {
  await open(page, "a Dash address");
  await expect(page.getByTestId("pay-from")).toContainText("Comes from your Shielded balance");
  await page.evaluate((to) => void (window.__dwFixture!.world.send.abandoned = [{ txid: "ab".repeat(32), duffs: 50_000_000, to }]), TO["a Dash address"]);
  await pressedAtLook(page);
  await shieldedHolds(page, "0");
  await page.waitForTimeout(250);
  await answer(page);
  await expect(page.getByTestId("earlier-warning-text")).toBeVisible();
  await page.getByTestId("earlier-warning").getByRole("button", { name: "Send anyway" }).click();
  await expect(page.getByTestId("pay-confirm")).toContainText("Dash wallet");
});

test("a press that waits goes on when the form picks Mixed by itself, and the review names it", async ({ page }) => {
  await page.goto(fixtureUrl("coins-all-mixed", "light"));
  await page.getByTestId("hero-amount").waitFor();
  await allMixed(page);
  await filled(page, "a Dash address", () => page.getByTestId("sidebar-pay").click());
  await expect(page.getByTestId("pay-from")).toContainText("Comes from your Shielded balance");
  await pressedAtLook(page);
  await shieldedHolds(page, "0");
  await expect(page.getByTestId("pay-from-mixed").getByRole("radio")).toBeChecked();
  await answer(page);
  await expect(page.getByTestId("pay-confirm-from-mixed")).toHaveText("Mixed");
});

test("Mixed picked by hand ends a press that waits", async ({ page }) => {
  await page.goto(fixtureUrl("coins-all-mixed", "light"));
  await page.getByTestId("hero-amount").waitFor();
  await allMixed(page);
  await filled(page, "a Dash address", () => page.getByTestId("sidebar-pay").click());
  const opened = await countReviews(page);
  await pressedAtLook(page);
  await page.getByTestId("pay-from-mixed").getByRole("radio").check();
  await answer(page);
  await page.waitForTimeout(1_000);
  expect(await opened()).toBe(0);
  await review(page).click();
  await expect(reviews(page)).toBeVisible();
});

test("a press meant for a username's Shielded address opens no review of a payment to their public one", async ({ page }) => {
  await open(page, "a username");
  const note = page.getByTestId("pay-recipient-note");
  await expect(note).toContainText("privately in Shielded");
  const opened = await countReviews(page);
  await over(page);
  await pressedInTheGap(page, { down: () => page.mouse.down(), up: () => page.mouse.up() });
  const before = await opened();
  await shieldedHolds(page, "30000000000");
  await answer(page);
  await expect(note).toContainText("at a public Dash address");
  await expect(review(page)).toBeEnabled();
  await page.waitForTimeout(1_000);
  expect(await opened()).toBe(before);
  await review(page).click();
  await expect(page.getByTestId("pay-confirm")).toContainText("Dash wallet");
});

test("what an earlier payment asks comes first, with Review pressed before the look at it answered", async ({ page }) => {
  await open(page, "a username");
  const opened = await countReviews(page);
  await over(page);
  await pressedInTheGap(page, { down: () => page.mouse.down(), up: () => page.mouse.up() });
  const before = await opened();
  await seedEarlier(page, { used: true });
  await page.waitForTimeout(150);
  await answer(page);
  await expect(page.getByTestId("earlier-text")).toBeVisible();
  await expect(review(page)).toBeDisabled();
  await page.waitForTimeout(700);
  expect(await opened()).toBe(before);
});

test("news that takes the balance below the amount is said on the form, and the press ends", async ({ page }) => {
  await open(page, "a username");
  await page.getByTestId("pay-from-shielded").getByRole("radio").check();
  await expect(review(page)).toBeEnabled();
  const opened = await countReviews(page);
  await over(page);
  await pressedInTheGap(page, { down: () => page.mouse.down(), up: () => page.mouse.up() });
  const before = await opened();
  await shieldedHolds(page, "30000000000");
  await answer(page);
  await expect(page.getByTestId("pay-problem")).toBeVisible();
  await page.waitForTimeout(500);
  expect(await opened()).toBe(before);
});
