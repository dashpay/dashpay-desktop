import { expect, test, type Page } from "./base";
import { openPhone, settle } from "./phone";

// Receive ▸ Request an amount on a phone: the amount on the app's keypad, up as the sheet opens; one
// optional Note row (and the username choice only for a wallet with a username) in its own sheet;
// Create above the keypad; nothing moves as the amount is typed.

const key = async (page: Page, keys: string) => {
  for (const k of keys) await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
};

async function openRequest(page: Page, scenario: string) {
  await openPhone(page, scenario, "light");
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-receive").tap();
  await page.getByTestId("request-fold").tap();
  await expect(page.getByTestId("amount-keypad")).toBeVisible();
  await settle(page);
}

const boxes = (page: Page, ids: string[]) => Promise.all(ids.map((id) => page.getByTestId(id).boundingBox()));

test("the keypad is up as the sheet opens, Create sits above it, and typing moves nothing", async ({ page }) => {
  await openRequest(page, "fiat-testnet-dashpay");
  const sheet = page.getByTestId("request-fold-sheet");
  await expect(sheet.getByTestId("request-label")).toHaveCount(0);
  await expect(sheet.getByTestId("request-message")).toHaveCount(0);
  await expect(page.getByTestId("request-amount")).toHaveAttribute("placeholder", "0.00");
  // One way of saying "no amount": the empty field. No "Any amount", no "$0.00" under it, no Clear.
  await expect(sheet).not.toContainText(/any amount|clear/i);
  await expect(page.getByTestId("request-amount-other")).toBeHidden();
  await expect(page.getByTestId("request-create")).toHaveText("Create");
  const create = (await page.getByTestId("request-create").boundingBox())!;
  const keypad = (await page.getByTestId("amount-keypad").boundingBox())!;
  expect(create.y + create.height).toBeLessThanOrEqual(keypad.y);
  const ids = ["request-note", "request-create"];
  const before = await boxes(page, ids);
  // The other currency's line holds its line while its words change (the switch, then the figure).
  const line = async () => (({ y, height }) => ({ y, height }))((await page.getByTestId("request-amount-line").boundingBox())!);
  const lineBefore = await line();
  await key(page, "0.5");
  await expect(page.getByTestId("request-amount-other")).toBeVisible();
  expect(await boxes(page, ids)).toEqual(before);
  expect(await line()).toEqual(lineBefore);
});

test("the note is one row and its own sheet, and the request carries it", async ({ page }) => {
  // A wallet with no username: nothing to include.
  await openRequest(page, "fiat-testnet");
  await key(page, "1");
  await page.getByTestId("request-note").tap();
  const note = page.getByTestId("request-note-sheet");
  await expect(note.getByTestId("request-message")).toBeFocused();
  await expect(note.getByTestId("request-message")).toHaveAccessibleDescription("The payer sees this.");
  await expect(note.getByTestId("request-include-username")).toHaveCount(0);
  await note.getByTestId("request-message").fill("Coffee");
  await note.getByTestId("request-note-done").tap();
  await expect(note).toHaveCount(0);
  await expect(page.getByTestId("request-note")).toContainText("Coffee");
  await page.getByTestId("request-create").tap();
  await expect(page.getByTestId("request-sheet")).toContainText("Coffee");
});

test("a wallet with a username offers the choice, as the app's switch, in the note's sheet", async ({ page }) => {
  await openRequest(page, "dashpay-registered");
  await page.getByTestId("request-note").tap();
  const choice = page.getByTestId("request-note-sheet").getByTestId("request-include-username");
  await expect(choice).toBeVisible();
  // Its default is the wallet's setting (off here); the switch follows a tap.
  await expect(choice).not.toBeChecked();
  await choice.tap();
  await expect(choice).toBeChecked();
});

test("every receive code carries the Dash mark: Dash, Shielded and Platform (Android b27)", async ({ page }) => {
  await openPhone(page, "funded", "light");
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-receive").tap();
  for (const [tab, qr] of [["receive-select-dash", "receive-qr"], ["shielded-receive-open", "shielded-receive-qr"], ["platform-receive-toggle", "platform-receive-qr"]] as const) {
    await page.getByTestId(tab).tap();
    const code = page.getByTestId(qr);
    await expect(code).toBeVisible();
    await expect(code.locator(".qr-mark")).not.toHaveAttribute("display", "none");
  }
});
