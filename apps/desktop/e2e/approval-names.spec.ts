import { expect, test } from "@playwright/test";
import { FIXTURE_PASSPHRASE } from "../src/fixture/scenarios";
import { LINK_NAME, LINK_PAYEE, NOT_SAVED, SAVED, askNameless, namesInDraft, openUri, reviewLink } from "./approvalNames";
import { seriousAxeViolations } from "./axe";
import { shortId } from "../src/contacts/model";
import { APP_ID, quoted } from "./connect";
import { authorize, fixtureUrl, fontsReady, openPaySection, trackPageErrors } from "./helpers";
import { toAdvanced } from "./identities";
import { PAYEE } from "./wallet";

test("a link's name for the payee says it is the link's, and the address stands in full; a name the user types says nothing", async ({ page }) => {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("hero").waitFor();
  await reviewLink(page);
  const row = page.getByTestId("pay-confirm-address");
  await expect(row).toContainText(LINK_NAME);
  await expect(row).toContainText(LINK_PAYEE);
  await expect(row.getByTestId("pay-confirm-label-source")).toHaveText("Name from the link, not verified");
  await fontsReady(page);
  expect(await seriousAxeViolations(page)).toEqual([]);
  // The payment itself goes without the name, so nothing saves it to the address book.
  expect(await namesInDraft(page)).toEqual([null]);
  await page.getByTestId("pay-confirm-cancel").click();
  const note = page.getByTestId("pay-add-note");
  await expect(note).toContainText(NOT_SAVED);
  await page.getByTestId("pay-label").fill("Zoé");
  await expect(note).toContainText(SAVED);
  await expect(note).not.toContainText(NOT_SAVED);
  await page.getByTestId("pay-continue").click();
  await expect(row).toContainText("Zoé");
  await expect(row.getByTestId("pay-confirm-label-source")).toHaveCount(0);
  expect(await namesInDraft(page)).toEqual(["Zoé"]);
  // Written by the user, the same words are the user's.
  await page.getByTestId("pay-confirm-cancel").click();
  await page.getByTestId("pay-label").fill(LINK_NAME);
  await page.getByTestId("pay-continue").click();
  await expect(row).toContainText(LINK_NAME);
  await expect(row.getByTestId("pay-confirm-label-source")).toHaveCount(0);
  expect(await namesInDraft(page)).toEqual([LINK_NAME]);
  expect(errors).toEqual([]);
});

test("a payment to several marks only the link's name, and the fee's note says the address", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("hero").waitFor();
  await page.getByTestId("sidebar-pay").click();
  // Pasted into the open form, not opened as a link.
  await page.getByTestId("pay-address").fill(`dash:${LINK_PAYEE}?amount=0.25&label=${encodeURIComponent(LINK_NAME)}`);
  await expect(page.getByTestId("pay-label")).toHaveValue(LINK_NAME);
  await openPaySection(page, "pay-add-note");
  await page.getByTestId("pay-add-recipient").click();
  await page.getByTestId("pay-more-2-address").fill(PAYEE);
  await page.getByTestId("pay-more-2-amount").fill("0.2");
  await page.getByTestId("pay-more-2-label").fill("Bob");
  await page.getByTestId("pay-subtract-fee").check();
  await page.getByTestId("pay-continue").click();
  await expect(page.getByTestId("pay-confirm-recipient-0").getByTestId("pay-confirm-label-source")).toBeVisible();
  await expect(page.getByTestId("pay-confirm-recipient-1")).toContainText("Bob");
  await expect(page.getByTestId("pay-confirm-label-source")).toHaveCount(1);
  expect(await namesInDraft(page)).toEqual([null, "Bob"]);
  const note = page.getByTestId("pay-confirm-subtract-many");
  await expect(note).toContainText(LINK_PAYEE);
  await expect(note).not.toContainText(LINK_NAME);
});

test("a name from the user's own address book is not marked", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("sidebar-pay").click();
  await page.getByTestId("pay-address-book").click();
  await page.getByTestId("address-book-picker").locator('[data-testid^="address-book-choose-"]').first().click();
  await expect(page.getByTestId("pay-label")).not.toHaveValue("");
  const name = await page.getByTestId("pay-label").inputValue();
  await page.getByTestId("pay-amount").fill("0.1");
  await page.getByTestId("pay-continue").click();
  await expect(page.getByTestId("pay-confirm-address")).toContainText(name);
  await expect(page.getByTestId("pay-confirm-label-source")).toHaveCount(0);
  expect(await namesInDraft(page)).toEqual([name]);
});

test("a link's payment is sent without the link's name, also on Try again", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("hero").waitFor();
  await reviewLink(page, LINK_NAME, true);
  await page.evaluate(() => void (window.__dwFixture!.world.send.broadcast = "unknown"));
  await page.getByTestId("pay-confirm-passphrase").fill(FIXTURE_PASSPHRASE);
  await page.getByTestId("pay-confirm-send").click();
  await expect(page.getByTestId("pay-result-unknown")).toBeVisible();
  expect(await namesInDraft(page)).toEqual([null]);
  await page.evaluate(() => void (window.__dwFixture!.world.send.broadcast = "ok"));
  await page.getByTestId("pay-result-retry").click();
  await expect(page.getByTestId("pay-result-sent")).toBeVisible();
  expect(await namesInDraft(page)).toEqual([null]);
});

test("a merchant's long message scrolls inside its own box, under the wallet's sentence", async ({ page }) => {
  await page.setViewportSize({ width: 920, height: 600 });
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("hero").waitFor();
  await openUri(page, "dash:?r=https://wordy.example/pr/1044");
  await page.getByTestId("pay-from-core").click();
  await page.getByTestId("pay-request-review").click();
  await page.getByTestId("pay-confirm-passphrase").fill(FIXTURE_PASSPHRASE);
  await page.getByTestId("pay-confirm-send").click();
  await page.getByTestId("pay-result-details-toggle").click();
  await expect(page.getByTestId("pay-result-note")).toHaveText("The merchant confirmed the payment.");
  await expect(page.getByTestId("pay-result-memo")).toContainText("Message from the merchant");
  const text = page.getByTestId("pay-result-memo-text");
  await expect(text).toContainText("Item 12 of your order");
  const box = await text.evaluate((e) => ({ shown: e.clientHeight, whole: e.scrollHeight }));
  expect(box.shown).toBeLessThan(120);
  expect(box.whole).toBeGreaterThan(box.shown);
  await text.focus();
  await page.keyboard.press("End");
  await expect.poll(() => text.evaluate((e) => Math.round(e.scrollHeight - e.clientHeight - e.scrollTop))).toBeLessThanOrEqual(1);
  expect(await seriousAxeViolations(page)).toEqual([]);
});

test("an app without a readable name is named by its ID, and each token its key can spend has a line of its own", async ({ page }) => {
  await page.goto(fixtureUrl("dashpay-registered", "light"));
  await page.getByTestId("hero").waitFor();
  await askNameless(page);
  await expect(page.getByTestId("connect-claim")).toHaveText("This app gives no readable name");
  await expect(page.getByTestId("connect-token-line")).toHaveText(["12.5 “Yappr Points”", "3 “Badges”"]);
  const [first, second] = await page.getByTestId("connect-token-line").evaluateAll((lines) => lines.map((l) => l.getBoundingClientRect().top));
  expect(second).toBeGreaterThan(first);
  expect(await seriousAxeViolations(page)).toEqual([]);
  const byId = `App ${shortId(APP_ID)}`;
  await expect(page.getByTestId("connect-sheet").locator("[data-step-summary-tail]")).toHaveAttribute("data-step-summary-tail", `to “${byId}”`);
  await quoted(page);
  await page.getByTestId("connect-approve").click();
  await expect(page.getByTestId("grant-sheet")).toBeVisible();
  await authorize(page, "pending");
  await expect(page.getByTestId("connect-done")).toHaveText(`You're signed in to “${byId}”.`);
});

test("Disconnect names an app without a readable name by its ID, in its step and after", async ({ page }) => {
  await page.goto(fixtureUrl("dashpay-connected-apps", "light"));
  await page.getByTestId("hero").waitFor();
  const appId = await page.evaluate(() => {
    const app = window.__dwFixture!.world.connectedApps![0];
    app.label = "";
    return app.appId;
  });
  await toAdvanced(page);
  await expect(page.getByTestId("connected-app-claim").first()).toHaveText("This app gives no readable name");
  await page.getByTestId("connected-app-disconnect").first().click();
  await expect(page.getByTestId("disconnect-sheet").locator("[data-step-summary-tail]")).toHaveAttribute("data-step-summary-tail", `“App ${shortId(appId)}”`);
});

test("a merchant's message stays with the payment when it goes through on Try again", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("hero").waitFor();
  await openUri(page, "dash:?r=https://shop.example/pr/1042");
  await page.getByTestId("pay-from-core").click();
  await page.getByTestId("pay-request-review").click();
  await page.evaluate(() => void (window.__dwFixture!.world.send.broadcast = "unknown"));
  await page.getByTestId("pay-confirm-passphrase").fill(FIXTURE_PASSPHRASE);
  await page.getByTestId("pay-confirm-send").click();
  await expect(page.getByTestId("pay-result-unknown")).toBeVisible();
  await expect(page.getByTestId("pay-result-memo")).toHaveCount(0);
  await page.evaluate(() => void (window.__dwFixture!.world.send.broadcast = "ok"));
  await page.getByTestId("pay-result-retry").click();
  await page.getByTestId("pay-result-details-toggle").click();
  await expect(page.getByTestId("pay-result-memo-text")).toHaveText("Thank you! Your order is confirmed.");
});
