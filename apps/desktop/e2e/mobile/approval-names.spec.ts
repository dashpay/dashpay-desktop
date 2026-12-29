import { expect, test } from "./base";
import { LINK_NAME, LINK_PAYEE, NOT_SAVED, SAVED, askNameless, linkNote, openUri, reviewLink } from "../approvalNames";
import { LANGS } from "../languageFit";
import { sheetOverruns } from "../sheetFits";
import { PAYEE } from "../wallet";
import { confirmSend, openPhone, settle } from "./phone";

// The sheets that show a name from outside the wallet, on a narrow phone at the largest text: whose words they are, and
// everything inside the sheet.

const os = (name: string) => (name.startsWith("android") ? "android" : "ios");
const SMALL = { width: 320, height: 568 };

test("the review of a link's payment says the name is the link's", async ({ page }, info) => {
  await page.setViewportSize(SMALL);
  await openPhone(page, "funded", "light", "&textScale=1.35", os(info.project.name));
  await reviewLink(page);
  await settle(page);
  const row = page.getByTestId("pay-confirm-address");
  await expect(row).toContainText(LINK_NAME);
  await expect(row.getByTestId("pay-confirm-label-source")).toHaveText("Name from the link, not verified");
  expect(await sheetOverruns(page)).toEqual([]);
});

test("the fee's note breaks the first payee's address inside the sheet, in every language", async ({ page }, info) => {
  test.setTimeout(120_000);
  await page.setViewportSize(SMALL);
  await openPhone(page, "funded", "light", "&textScale=1.5", os(info.project.name));
  await openUri(page, `dash:${LINK_PAYEE}?amount=0.25`);
  await page.getByTestId("pay-options-fold").tap();
  await page.getByTestId("pay-options-subtract-fee").check();
  await page.getByTestId("pay-add-recipient").tap();
  await page.getByTestId("pay-more-2-address").fill(PAYEE);
  await page.getByTestId("pay-more-2-amount").tap();
  await page.getByTestId("amount-key-1").tap();
  await page.getByTestId("compact-title").tap();
  await page.getByTestId("pay-fee-line").waitFor();
  await page.getByTestId("pay-continue").tap();
  await expect(page.getByTestId("pay-confirm-subtract-many")).toContainText(LINK_PAYEE);
  for (const tag of LANGS) {
    await page.evaluate((lang) => window.__dwFixture!.setLanguage(lang), tag);
    await expect(page.locator("html")).toHaveAttribute("lang", tag);
    await settle(page);
    expect(await sheetOverruns(page), tag).toEqual([]);
  }
});

test("the note's sheet says that a link's name isn't saved, until the user writes one", async ({ page }, info) => {
  await page.setViewportSize(SMALL);
  await openPhone(page, "funded", "light", "&textScale=1.35", os(info.project.name));
  await linkNote(page);
  await settle(page);
  const sheet = page.getByTestId("pay-add-note");
  await expect(sheet).toContainText(NOT_SAVED);
  expect(await sheetOverruns(page)).toEqual([]);
  await page.getByTestId("pay-label").fill("Zoé");
  await expect(sheet).toContainText(SAVED);
  await expect(sheet).not.toContainText(NOT_SAVED);
});

test("a merchant's long message scrolls inside its box, the wallet's words and Done on the screen", async ({ page }, info) => {
  await page.setViewportSize(SMALL);
  await openPhone(page, "funded", "light", "&textScale=1.35", os(info.project.name));
  await openUri(page, "dash:?r=https://wordy.example/pr/1044");
  await page.getByTestId("pay-from-fold").tap();
  await page.getByTestId("pay-from-core").tap();
  await expect(page.getByTestId("pay-from-fold-sheet")).toHaveCount(0);
  await page.getByTestId("pay-request-review").tap();
  await confirmSend(page);
  const text = page.getByTestId("pay-result-memo-text");
  await expect(text).toContainText("Item 12 of your order", { timeout: 15_000 });
  await settle(page);
  expect(await text.evaluate((e) => e.scrollHeight > e.clientHeight)).toBe(true);
  await expect(page.getByTestId("pay-result-note")).toBeInViewport({ ratio: 1 });
  await expect(page.getByTestId("pay-result-close")).toBeInViewport({ ratio: 1 });
  expect(await sheetOverruns(page)).toEqual([]);
});

test("an app without a readable name, with each token on its line", async ({ page }, info) => {
  await page.setViewportSize(SMALL);
  await openPhone(page, "dashpay-registered", "light", "&textScale=1.35", os(info.project.name));
  await askNameless(page);
  await settle(page);
  await expect(page.getByTestId("connect-claim")).toHaveText("This app gives no readable name");
  await expect(page.getByTestId("connect-token-line")).toHaveCount(2);
  expect(await sheetOverruns(page)).toEqual([]);
});
