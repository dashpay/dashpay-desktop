import { expect, test, type Locator, type Page } from "@playwright/test";
import { authorize, fixtureUrl, trackPageErrors, sendFromDash } from "./helpers";
import { TRANSFER_STATES } from "./transfer";
import { PAYEE } from "./wallet";

// Details on every result dialog opens without moving anything: Done, the Details toggle and the title keep
// their boxes while it is open and after it closes. The panel is a region named Details, inside the dialog
// above the toggle; Escape closes it alone (the dialog stays) and gives focus back to the toggle, and a press
// or focus outside closes it too.

async function open(page: Page, scenario: string) {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl(scenario, "light"));
  await page.getByTestId("toolbar").waitFor();
  return errors;
}

async function detailsInPlace(page: Page, done: Locator, title: Locator) {
  const dialog = page.locator('[aria-modal="true"]').last();
  const details = dialog.locator(".transfer-summary-disclosure");
  await expect(details).toHaveCount(1);
  const toggle = details.locator(":scope > summary, :scope > .disclosure-toggle");
  const panel = details.locator(":scope > :not(summary):not(.disclosure-toggle)").first();
  const boxes = () => Promise.all([toggle, done, title].map((l) => l.boundingBox()));
  await expect(done).toBeVisible();
  await expect(title).toBeVisible();
  if (await panel.isVisible()) await toggle.click();
  await expect(panel).toBeHidden();
  const before = await boxes();
  for (const box of before) expect(box).not.toBeNull();

  await toggle.click();
  await expect(panel).toBeVisible();
  expect(await boxes(), "Done, the Details toggle and the title stay where they were").toEqual(before);
  await expect(toggle).toHaveAttribute("aria-expanded", "true");
  await expect(panel).toHaveRole("region");
  await expect(panel).toHaveAccessibleName("Details");
  const [shown, at, body] = await Promise.all([panel.boundingBox(), toggle.boundingBox(), dialog.locator(".sheet-body").boundingBox()]);
  expect(shown!.y + shown!.height, "the panel ends above the toggle").toBeLessThanOrEqual(at!.y);
  expect(shown!.y, "the panel stays inside the dialog").toBeGreaterThanOrEqual(body!.y - 0.5);

  await page.keyboard.press("Escape");
  await expect(panel).toBeHidden();
  await expect(toggle).toBeFocused();
  await expect(toggle).toHaveAttribute("aria-expanded", "false");
  await expect(done).toBeVisible();
  expect(await boxes(), "closing it moves nothing either").toEqual(before);

  await toggle.press("Enter");
  await expect(panel).toBeVisible();
  expect(await boxes()).toEqual(before);
  await toggle.press("Escape");
  await expect(panel).toBeHidden();
  await expect(toggle).toBeFocused();

  await toggle.click();
  await expect(panel).toBeVisible();
  await dialog.locator(".sheet-title").click();
  await expect(panel).toBeHidden();
  await expect(done).toBeVisible();
  expect(await boxes()).toEqual(before);

  await toggle.click();
  await expect(panel).toBeVisible();
  await done.focus();
  await expect(panel, "focus leaving it closes it").toBeHidden();
  expect(await boxes()).toEqual(before);
}

for (const state of TRANSFER_STATES.filter((s) => s.id.endsWith("-done"))) {
  test(`Transfer ${state.id}: Details opens without moving Done, the toggle or the title`, async ({ page }) => {
    const errors = await open(page, state.scenario);
    await state.go(page);
    const outcome = page.locator(".transfer-outcome");
    await detailsInPlace(page, outcome.locator(".transfer-outcome-actions button"), outcome.locator(".transfer-outcome-title"));
    expect(errors).toEqual([]);
  });
}

test("CoinJoin move to the Dash wallet: Details opens without moving Done, the toggle or the title", async ({ page }) => {
  const errors = await open(page, "coinjoin-move");
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "coinJoin" }));
  await page.getByTestId("coinjoin-move-open").click();
  await authorize(page, page.getByTestId("move-mixed-confirm"));
  await expect(page.getByTestId("move-mixed-body")).toHaveAttribute("data-outcome", "done");
  await detailsInPlace(page, page.getByTestId("move-mixed-close"), page.getByTestId("move-mixed-outcome-title"));
  expect(errors).toEqual([]);
});

test("Pay result: Details opens without moving Done, the toggle or the title", async ({ page }) => {
  const errors = await open(page, "funded");
  await page.getByTestId("sidebar-pay").click();
  await page.getByTestId("pay-address").fill(PAYEE);
  await sendFromDash(page);
  await page.getByTestId("pay-amount").fill("0.5");
  await expect(page.getByTestId("pay-continue")).toBeEnabled();
  await page.getByTestId("pay-continue").click();
  await page.getByTestId("pay-confirm-passphrase").fill("demo");
  await page.getByTestId("pay-confirm-send").click();
  await expect(page.getByTestId("pay-result-sent")).toBeVisible();
  await detailsInPlace(page, page.getByTestId("pay-result-close"), page.getByTestId("pay-result-sent").locator(".result-amount"));
  expect(errors).toEqual([]);
});

test("Pay from the Platform balance result: Details opens without moving Done, the toggle or the title", async ({ page }) => {
  const errors = await open(page, "dashpay-registered");
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "pay" }));
  await page.getByTestId("pay-contacts").click();
  await page.getByTestId("pay-frequent-chip").first().click();
  await page.getByTestId("pay-from-platform").locator("input").check();
  await page.getByTestId("pay-amount").fill("0.1");
  await page.getByTestId("pay-fee-line").waitFor();
  await page.getByTestId("pay-continue").click();
  await authorize(page, page.getByTestId("pay-balance-go"));
  await expect(page.getByTestId("pay-balance-outcome-title")).toHaveText("Payment sent");
  await detailsInPlace(page, page.getByTestId("pay-balance-done"), page.getByTestId("pay-balance-outcome-title"));
  expect(errors).toEqual([]);
});
