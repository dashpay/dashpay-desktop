import { expect, test } from "./base";
import { keyboardHeight, openPhone, raiseKeyboard, settle, tab } from "./phone";

// An amount whose significant digits come past the second decimal is drawn one size whole, never as a large
// "−0.00" with its digits small; the keypad's amount field draws no caret through its "0.00" placeholder; a note
// field the keyboard comes up for is in view once the keyboard is, and back where it was after.

test("a payment under 0.01 reads whole in its details: no large −0.00", async ({ page }) => {
  await openPhone(page, "funded");
  await tab(page, "activity");
  await page.locator("[data-txid]").filter({ hasText: "Sent to yourself" }).first().tap();
  const amount = page.getByTestId("tx-detail-amount");
  await expect(amount).toContainText("0.00000226");
  await expect(amount.locator(".amount-minor")).toHaveCount(0);
});

test("a large amount still draws its decimals past the second smaller", async ({ page }) => {
  await openPhone(page, "funded");
  await tab(page, "activity");
  await page.locator("[data-txid]").filter({ hasText: "Coffee refund" }).first().tap();
  await expect(page.getByTestId("tx-detail-amount")).toContainText("1.25");
});

test("the amount field draws no caret through its placeholder; a digit typed brings it", async ({ page }) => {
  await openPhone(page, "funded");
  await page.getByTestId("shortcut-send").tap();
  await page.getByTestId("pay-address").fill("yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf");
  await page.getByTestId("compact-title").tap();
  const field = page.getByTestId("pay-amount");
  await field.tap();
  await expect(page.getByTestId("amount-key-1")).toBeVisible();
  expect(await field.evaluate((el) => getComputedStyle(el).caretColor)).toBe("rgba(0, 0, 0, 0)");
  await page.getByTestId("amount-key-1").tap();
  expect(await field.evaluate((el) => getComputedStyle(el).caretColor)).not.toBe("rgba(0, 0, 0, 0)");
});

test("the note field is above the keyboard once it is up, with nothing guessed, and back where it was after", async ({ page }, info) => {
  const os = info.project.name.startsWith("android") ? "android" : "ios";
  const full = page.viewportSize()!;
  await openPhone(page, "funded", "light", "&safeTop=47&safeBottom=34", os);
  await tab(page, "activity");
  await page.locator("[data-txid]").first().tap();
  // The details sheet slides up: the note's place is read once it has stopped.
  await settle(page);
  const note = page.getByTestId("tx-label-input");
  await note.scrollIntoViewIfNeeded();
  await settle(page);
  const before = await note.boundingBox();
  await note.tap();
  // Tapped, no keyboard yet: the page makes no room of its own (the shell does, as the keyboard comes).
  expect(await page.evaluate(() => document.documentElement.style.getPropertyValue("--keyboard-inset"))).toBe("");
  await raiseKeyboard(page, os, keyboardHeight(os, full.height), full);
  const up = await note.boundingBox();
  expect(up!.y + up!.height).toBeLessThanOrEqual(page.viewportSize()!.height);
  await raiseKeyboard(page, os, 0, full);
  await page.waitForTimeout(100);
  await settle(page);
  const back = await note.boundingBox();
  expect(Math.abs(back!.y - before!.y)).toBeLessThanOrEqual(0.5);
});
