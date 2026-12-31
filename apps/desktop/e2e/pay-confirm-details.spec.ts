import { expect, test, type Locator, type Page } from "@playwright/test";
import { createUnsignedFromDetails, fixtureUrl, fontsReady, openConfirmDetails, openPaySection, trackPageErrors, sendFromDash } from "./helpers";
import { PAYEE } from "./wallet";

// A window's payment review shows the payment alone: how the fee was set, the coins and Create unsigned open from
// Details as their own sheet, which moves nothing under it and changes no key.

const CHANGE = PAYEE.replace("Cd", "Ce");
const SIZES = [{ width: 920, height: 600 }, { width: 1280, height: 820 }] as const;
const PARTS = ["pay-confirm", "pay-confirm-amount", "pay-confirm-total", "pay-confirm-details", "pay-confirm-passphrase", "pay-confirm-cancel", "pay-confirm-send"];

async function form(page: Page, amount = "1.5", scenario = "funded") {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl(scenario, "light"));
  await page.getByTestId("toolbar").waitFor();
  await page.getByTestId("sidebar-pay").click();
  await page.getByTestId("pay-address").fill(PAYEE);
  await sendFromDash(page);
  await page.getByTestId("pay-amount").fill(amount);
  return errors;
}

async function review(page: Page, action = "pay-confirm-send") {
  await expect(page.getByTestId("pay-continue")).toBeEnabled();
  await page.getByTestId("pay-continue").click();
  await expect(page.getByTestId(action)).toBeEnabled();
  await fontsReady(page);
}

const places = (page: Page) =>
  page.evaluate((ids) => ids.map((id) => {
    const { x, y, width, height } = document.querySelector(`[data-testid="${id}"]`)!.getBoundingClientRect();
    return { id, x, y, width, height };
  }), PARTS);

for (const viewport of SIZES)
  test.describe(`${viewport.width} × ${viewport.height}`, () => {
    test.use({ viewport });

    test("Details opens and closes without moving the review, and Send stays in the window", async ({ page }) => {
      const errors = await form(page);
      await review(page);
      const field = page.getByTestId("pay-confirm-passphrase");
      await expect(field).toBeFocused();
      const before = await places(page);
      for (const p of before) expect(p.y + p.height, p.id).toBeLessThanOrEqual(viewport.height);
      await expect(page.getByTestId("pay-confirm-using")).toContainText("Dash wallet");
      for (const id of ["pay-confirm-fee-mode", "pay-confirm-unsigned"]) await expect(page.getByTestId(id)).toHaveCount(0);

      const details = await openConfirmDetails(page);
      await expect(details.getByTestId("pay-confirm-fee-mode")).toContainText("15 minutes (6 blocks)");
      await expect(details.getByTestId("pay-confirm-using")).toHaveCount(0);
      await expect(details.getByTestId("pay-confirm-unsigned")).toBeInViewport({ ratio: 1 });
      expect(await places(page)).toEqual(before);

      await page.keyboard.press("Escape");
      await expect(details).toHaveCount(0);
      await expect(page.getByTestId("pay-confirm-details")).toBeFocused();
      expect(await places(page)).toEqual(before);

      await field.fill("demo");
      await expect(page.getByTestId("pay-confirm-send")).toBeEnabled();
      await field.press("Enter");
      await expect(page.getByTestId("pay-result-sent")).toBeVisible();
      expect(errors).toEqual([]);
    });

    test("a fee, coins and change chosen by hand stay on the review with its warnings, Send in reach", async ({ page }) => {
      const errors = await form(page);
      await openPaySection(page, "pay-more-options");
      await page.getByTestId("coin-choice-selected").check();
      await page.getByTestId("coin-table").locator("tbody tr").filter({ hasText: "2.50" }).locator("input").check();
      await page.getByTestId("coins-done").click();
      await page.getByTestId("fee-custom").check();
      await page.getByTestId("fee-rate").fill("0.0001");
      await page.getByTestId("change-custom").check();
      await page.getByTestId("change-address").fill(CHANGE);
      await review(page);
      await expect(page.getByTestId("pay-confirm-fee-mode")).toContainText("0.0001");
      await expect(page.getByTestId("pay-confirm-using")).toHaveText(/1 selected coin/);
      await expect(page.getByTestId("pay-confirm-change")).toContainText(CHANGE);
      await expect(page.getByTestId("pay-confirm")).toContainText("the custom change address may not belong to this wallet");
      const details = await openConfirmDetails(page);
      await expect(details.locator(".detail-row")).toHaveCount(0);
      await expect(details.getByTestId("pay-confirm-unsigned")).toBeVisible();
      await page.keyboard.press("Escape");
      await page.getByTestId("pay-confirm-passphrase").fill("demo");
      await page.getByTestId("pay-confirm-send").click();
      await expect(page.getByTestId("pay-result-sent")).toBeVisible();
      expect(errors).toEqual([]);
    });
  });

test("Escape closes Details first, then the review", async ({ page }) => {
  await form(page);
  await review(page);
  const details = await openConfirmDetails(page);
  await page.keyboard.press("Escape");
  await expect(details).toHaveCount(0);
  await expect(page.getByTestId("pay-confirm-details")).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("pay-confirm")).toHaveCount(0);
});

test("a double click on Details only opens it", async ({ page }) => {
  await form(page);
  await review(page);
  await page.getByTestId("pay-confirm-details").dblclick();
  await expect(page.getByTestId("pay-confirm-details-sheet")).toBeVisible();
  await page.waitForTimeout(700);
  await expect(page.getByTestId("pay-confirm-details-sheet")).toBeVisible();
  expect(await page.evaluate(() => window.__dwFixture!.calls)).not.toContain("draft_create_unsigned");
});

test("a Create unsigned that fails says why on the review, which can still be sent", async ({ page }) => {
  await form(page);
  await review(page);
  await page.evaluate(() => window.__dwFixture!.fail("draft_create_unsigned", "rpc"));
  await createUnsignedFromDetails(page);
  await expect(page.getByTestId("pay-confirm-error")).not.toBeEmpty();
  await page.getByTestId("pay-confirm-passphrase").fill("demo");
  await page.getByTestId("pay-confirm-send").click();
  await expect(page.getByTestId("pay-result-sent")).toBeVisible();
});

const calls = (page: Page) => page.evaluate(() => window.__dwFixture!.calls);
const SENDS = ["authorize", "draft_prepare", "draft_broadcast", "draft_create_unsigned"];

/** The centre of `action`, where the dimming over the review takes the press while Details is open. */
async function dimmed(page: Page, action: Locator) {
  const box = (await action.boundingBox())!;
  const at = { x: box.x + box.width / 2, y: box.y + box.height / 2 };
  await openConfirmDetails(page);
  // The dimming takes no press for a moment after it shows.
  await page.waitForTimeout(700);
  expect(await page.evaluate(({ x, y }) => document.elementFromPoint(x, y)!.className, at)).toBe("sheet-scrim");
  return at;
}

for (const viewport of SIZES)
  for (const [scenario, id, made] of [["unencrypted", "pay-confirm-send", "draft_broadcast"], ["watch-only", "pay-confirm-unsigned", "draft_create_unsigned"]] as const)
    test(`a double click beside Details over ${id} only closes Details, and a click then works (${viewport.width} × ${viewport.height})`, async ({ page }) => {
      await page.setViewportSize(viewport);
      await form(page, "1.5", scenario);
      await review(page, id);
      const at = await dimmed(page, page.getByTestId(id));
      const before = (await calls(page)).filter((c) => SENDS.includes(c));
      await page.mouse.dblclick(at.x, at.y);
      await expect(page.getByTestId("pay-confirm-details-sheet")).toHaveCount(0);
      await page.waitForTimeout(700);
      expect((await calls(page)).filter((c) => SENDS.includes(c))).toEqual(before);
      await expect(page.getByTestId("pay-confirm")).toBeVisible();
      await page.mouse.click(at.x, at.y);
      await expect.poll(() => calls(page)).toContain(made);
    });

test("a double click on Create unsigned that fails at once sends nothing", async ({ page }) => {
  await form(page, "1.5", "unencrypted");
  await review(page);
  await page.evaluate(() => window.__dwFixture!.fail("draft_create_unsigned", "rpc"));
  const create = (await openConfirmDetails(page)).getByTestId("pay-confirm-unsigned");
  await expect(create).toBeEnabled();
  const box = (await create.boundingBox())!;
  await page.mouse.dblclick(box.x + box.width / 2, box.y + box.height / 2);
  await expect(page.getByTestId("pay-confirm-error")).not.toBeEmpty();
  await page.waitForTimeout(700);
  expect(await calls(page)).not.toContain("draft_prepare");
  await expect(page.getByTestId("pay-confirm-send")).toBeEnabled();
});

/** Focus is in Details, over the review, and Escape closes Details alone; then `target` has the focus. */
async function staysInDetails(page: Page, target: Locator) {
  const details = page.getByTestId("pay-confirm-details-sheet");
  await page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))));
  expect(await details.evaluate((d) => d.contains(document.activeElement)), "focus in Details").toBe(true);
  await page.keyboard.press("Escape");
  await expect(details).toHaveCount(0);
  await expect(page.getByTestId("pay-confirm")).toBeVisible();
  await expect(target).toBeFocused();
}

test("a wrong passphrase refused while Details is open leaves the focus there until it closes", async ({ page }) => {
  await form(page);
  await review(page);
  const field = page.getByTestId("pay-confirm-passphrase");
  await field.fill("not the passphrase");
  const release = await page.evaluateHandle(() => window.__dwFixture!.hold("authorize"));
  await page.getByTestId("pay-confirm-send").click();
  await expect.poll(() => calls(page)).toContain("authorize");
  await openConfirmDetails(page);
  await release.evaluate((go) => go());
  await expect(page.getByTestId("pay-confirm-error")).not.toBeEmpty();
  await staysInDetails(page, field);
});

for (const [scenario, id] of [["funded", "pay-confirm-passphrase"], ["unencrypted", "pay-confirm-cancel"]] as const)
  test(`the payment settings read while Details is open leave the focus there until it closes (${scenario})`, async ({ page }) => {
    await form(page, "1.5", scenario);
    await expect(page.getByTestId("pay-continue")).toBeEnabled();
    const release = await page.evaluateHandle(() => window.__dwFixture!.hold("payment_authentication", undefined, true));
    await page.getByTestId("pay-continue").click();
    await expect(page.getByTestId("pay-confirm-policy")).toBeVisible();
    await openConfirmDetails(page);
    await release.evaluate((go) => go());
    await expect(page.getByTestId("pay-confirm-policy")).toHaveCount(0);
    await staysInDetails(page, page.getByTestId(id));
  });
