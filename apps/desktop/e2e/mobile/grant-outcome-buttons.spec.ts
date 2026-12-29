import { expect, test, type Locator, type Page } from "./base";
import { TOKEN } from "../../src/fixture/tokens";
import { armed } from "../helpers";
import { fromMore, openPhone, tab } from "./phone";
import { enterPin, FIXTURE_PIN_DIGITS as PIN } from "./pin";

// A button on a money flow's outcome, result or refusal that asks for a grant again, on a PIN wallet:
// its step opens, nothing throws, and it says what the press acts on: the caller's words where its
// own screen marks nothing (a stopped payment's Finish, a refusal's Send anyway), else the review
// still on screen. The outcome Finish of a top-up and of an add to Platform are in
// grant-pin-step.spec.ts. Every other Retry, Again and Resend on an outcome quotes, broadcasts or
// navigates again and asks for no grant.

const ADDRESS = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";
const PIN_WALLET = "&unlock=pin-nobio";
const squash = (x: string) => x.replace(/\s+/g, " ").trim();

test.beforeEach(({}, info) => test.skip(info.project.name !== "iphone-webkit", "one phone"));

const summary = (page: Page) => page.getByTestId("grant-sheet-summary");
const pad = (page: Page) => page.getByTestId("grant-sheet-pin-keys");

function watchErrors(page: Page) {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  return errors;
}

async function pressWhenArmed(target: Locator) {
  await expect(target).toBeVisible({ timeout: 20_000 });
  await armed(target);
  await target.tap();
}

async function pinThrough(page: Page) {
  await expect(page.getByTestId("grant-sheet-pin-key-1")).toBeEnabled({ timeout: 20_000 });
  await enterPin(page, "grant-sheet-pin", PIN);
  await expect(pad(page)).toHaveCount(0, { timeout: 20_000 });
}

async function expectNoError(page: Page, errors: string[]) {
  await expect(page.locator("body")).not.toContainText("Something went wrong on this screen");
  expect(errors).toEqual([]);
}

/** The step's head, and its tail whole (a cut one keeps it as its title). */
async function stepSays(page: Page) {
  await expect(pad(page)).toBeVisible({ timeout: 20_000 });
  return { head: await summary(page).locator(".pin-step-summary-head").innerText(), tail: (await summary(page).locator(".middle-cut").getAttribute("title")) ?? "" };
}

async function keys(page: Page, amount: string) {
  await page.getByTestId("pay-amount").tap();
  for (const k of amount) await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
}

test("Send's two-step payment stopped for the user: Finish opens a step that names the payment, as Home's row does", async ({ page }) => {
  test.setTimeout(120_000);
  const errors = watchErrors(page);
  await openPhone(page, "funded", "light", PIN_WALLET);
  await page.getByTestId("shortcut-send").tap();
  await page.getByTestId("pay-address").fill(ADDRESS);
  await page.getByTestId("compact-title").tap();
  await expect(page.getByTestId("pay-recipient-chip")).toBeVisible();
  await page.getByTestId("pay-from-fold").tap();
  await page.getByTestId("pay-from-platform").tap();
  await keys(page, "0.1");
  await page.evaluate(() => {
    window.__dwFixture!.world.sendRoutePaysAfterMs = null;
  });
  await page.getByTestId("pay-continue").tap();
  await pressWhenArmed(page.getByTestId("pay-route-go"));
  await pinThrough(page);
  const progress = page.getByTestId("pay-route-progress");
  await expect(progress).toHaveAttribute("data-state", "sending", { timeout: 20_000 });
  // The funds arrived, but nothing sends them on its own any more (a lock took the authorization).
  await page.evaluate(() => {
    const fixture = window.__dwFixture!;
    const [walletId, routes] = Object.entries(fixture.world.sendRoutes!)[0];
    routes[0] = { ...routes[0], state: { kind: "ready" }, arrivedDuffs: routes[0].step1ExpectedDuffs, auto: { kind: "off" } };
    fixture.emit({ kind: "historyChanged", network: fixture.world.launch.network.dirName, walletId, txids: [] });
  });
  await expect(progress).toHaveAttribute("data-state", "stopped", { timeout: 20_000 });
  await pressWhenArmed(page.getByTestId("pay-route-resume"));
  const said = await stepSays(page);
  expect(said.head).toMatch(/^Send 0\.10* tDASH$/);
  expect(said.tail).toBe(`to ${ADDRESS}`);
  await expectNoError(page, errors);
  await pinThrough(page);
  await expect(progress).toHaveAttribute("data-state", "sent", { timeout: 20_000 });
  await expectNoError(page, errors);
});

test("a contact's Shielded payment refused for an unrecorded spend: Send anyway opens a step that names the payment as its review did", async ({ page }) => {
  test.setTimeout(120_000);
  const errors = watchErrors(page);
  await openPhone(page, "dashpay-registered", "light", PIN_WALLET);
  await page.evaluate(() => {
    window.__dwFixture!.world.pending.shielded!.unrecorded = [{ activityId: "sh-9", since: 1_700_000_000 }];
  });
  await tab(page, "contacts");
  await page.getByTestId("contacts-group-contacts").getByTestId("contact-row").first().tap();
  await page.getByTestId("contact-pay").tap();
  await page.getByTestId("pay-from-fold").tap();
  await page.getByTestId("pay-from-shielded").tap();
  await keys(page, "0.1");
  await page.getByTestId("pay-continue").tap();
  await pressWhenArmed(page.getByTestId("pay-balance-go"));
  await pinThrough(page);
  const refusal = page.getByTestId("pay-balance-refusal");
  const said = "A shielded payment from before the restart may still go through. Confirm to send anyway.";
  await expect(refusal).toHaveText(said, { timeout: 20_000 });
  await pressWhenArmed(page.getByTestId("pay-balance-anyway"));
  const step = await stepSays(page);
  expect(step.head).toMatch(/^Send 0\.10* tDASH$/);
  expect(step.tail).toMatch(/^to \S/);
  await expectNoError(page, errors);
});

test("a name's purchase refused, then Buy again: the step names the purchase and the name, as the sheet marks them", async ({ page }) => {
  test.setTimeout(120_000);
  const errors = watchErrors(page);
  await openPhone(page, "dashpay-registered", "light", PIN_WALLET);
  await fromMore(page, "marketplace");
  await expect(page.getByTestId("marketplace-check")).toHaveText(/All \d+ names checked\./, { timeout: 20_000 });
  const name = page.getByTestId("marketplace-name-bob-shop");
  if (!(await name.isVisible())) await page.getByTestId("marketplace-view-all").tap();
  await name.tap();
  await page.getByTestId("marketplace-buy").tap();
  await page.evaluate(() => window.__dwFixture!.fail("marketplace_purchase", "credits"));
  const buy = page.getByTestId("marketplace-buy-confirm");
  await pressWhenArmed(buy);
  await pinThrough(page);
  await expect(page.getByTestId("marketplace-trade-problem")).toBeVisible({ timeout: 20_000 });
  await page.evaluate(() => window.__dwFixture!.fail("marketplace_purchase", null));
  const mark = page.getByTestId("marketplace-buy-sheet").locator("[data-step-summary]");
  const head = (await mark.getAttribute("data-step-summary"))!;
  expect(head).toMatch(/^Buy for \d[\d.]* tDASH$/);
  expect(squash(await page.getByTestId("marketplace-buy-sheet").innerText())).toContain(head.slice("Buy for ".length));
  await pressWhenArmed(buy);
  await expect(pad(page)).toBeVisible({ timeout: 20_000 });
  await expect(summary(page).locator(".pin-step-summary-head")).toHaveText(head);
  expect(await summary(page).locator(".middle-cut").getAttribute("title")).toBe("bob-shop");
  await expectNoError(page, errors);
});

test("a token send refused, then Send again: the step names the amount and the recipient the review shows", async ({ page }) => {
  test.setTimeout(120_000);
  const errors = watchErrors(page);
  const to = "tdash1" + "q9".repeat(36);
  await openPhone(page, "dashpay-tokens", "light", PIN_WALLET);
  await fromMore(page, "profile");
  await page.getByTestId("profile-tokens-row").tap();
  await page.locator(`[data-testid=tokens-row][data-token="${TOKEN.gem}"]`).tap();
  await page.getByTestId("token-send").tap();
  await page.getByTestId("token-send-recipient").fill(to);
  await page.getByTestId("token-send-amount").tap();
  for (const key of ["1", "0", "0"]) await page.getByTestId(`amount-key-${key}`).tap();
  await page.getByTestId("token-send-review").tap();
  await expect(page.getByTestId("token-send-fee")).not.toContainText("…");
  await page.evaluate(() => window.__dwFixture!.fail("token_transfer", "credits"));
  const send = page.getByTestId("token-send-confirm");
  await pressWhenArmed(send);
  await pinThrough(page);
  await expect(page.getByTestId("token-send-error")).toBeVisible({ timeout: 20_000 });
  await page.evaluate(() => window.__dwFixture!.fail("token_transfer", null));
  await pressWhenArmed(send);
  await expect(pad(page)).toBeVisible({ timeout: 20_000 });
  await expect(summary(page)).toContainText(/^Send 100 /);
  expect(await summary(page).locator(".middle-cut").getAttribute("title")).toBe(`to ${to}`);
  await expectNoError(page, errors);
});
