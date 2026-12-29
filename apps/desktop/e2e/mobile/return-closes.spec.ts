import { expect, test, type Page } from "./base";
import { openActivity, openPhone, tab } from "./phone";

// iOS shows no Done bar above its keyboard: Return on a one-line field does the field's own thing (save, search,
// close its sheet) and then lets go of the focus, so the keyboard goes down. A field whose key moves on keeps it.

const os = (name: string) => (name.startsWith("android") ? "android" : "ios");
/** Once the page has run its next task: the Return's own blur (app/layout.ts `installReturnCloses`) is queued as a
 * task when the key goes down, so it has run by then, however late a busy page runs its timers. */
const afterReturn = (page: Page) => page.evaluate(() => new Promise<void>((done) => setTimeout(done)));
const focusedField = (page: Page) => page.evaluate(() => document.activeElement?.matches("input, textarea") ? (document.activeElement as HTMLElement).dataset.testid ?? "(unnamed)" : null);

test("Return on a transaction's note saves it and puts the keyboard away", async ({ page }, info) => {
  await openPhone(page, "funded", "light", "", os(info.project.name));
  await openActivity(page);
  await page.locator("[data-txid]").first().tap();
  const note = page.getByTestId("tx-label-input");
  await note.tap();
  await note.fill("Rent");
  await note.press("Enter");
  await expect.poll(() => focusedField(page)).toBeNull();
  await expect(page.locator("[data-txid]").first()).toContainText("Rent");
});

test("Return on Send's note closes its sheet with the keyboard; the note is kept", async ({ page }, info) => {
  await openPhone(page, "funded", "light", "", os(info.project.name));
  await page.getByTestId("shortcut-send").tap();
  await page.getByTestId("pay-address").fill("yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf");
  await page.getByTestId("compact-title").tap();
  await expect(page.getByTestId("pay-recipient-chip")).toBeVisible();
  await page.getByTestId("pay-options-fold").tap();
  await page.getByTestId("pay-add-note-toggle").tap();
  const field = page.getByTestId("pay-message");
  await field.fill("For the plumber");
  await field.press("Enter");
  await expect(page.getByTestId("pay-add-note")).toHaveCount(0);
  await expect.poll(() => focusedField(page)).toBeNull();
  await expect(page.getByTestId("pay-add-note-toggle")).toContainText("For the plumber");
});

test("Return on a search field keeps what it found and puts the keyboard away", async ({ page }, info) => {
  await openPhone(page, "funded", "light", "", os(info.project.name));
  await tab(page, "more");
  const search = page.getByTestId("more-search");
  await search.fill("secur");
  await search.press("Enter");
  await expect.poll(() => focusedField(page)).toBeNull();
  await expect(page.getByTestId("more-results").getByRole("button")).toHaveCount(1);
  await openActivity(page);
  const activity = page.getByTestId("tx-search");
  await activity.fill("Coffee");
  await activity.press("Enter");
  await expect.poll(() => focusedField(page)).toBeNull();
  await expect(activity).toHaveValue("Coffee");
});

test("Return keeps the focus in a field whose key moves on or sends, and on a window", async ({ page }, info) => {
  const probe = (hint: string) =>
    page.evaluate((h) => {
      const input = document.createElement("input");
      input.dataset.testid = `probe-${h}`;
      if (h !== "plain") input.enterKeyHint = h;
      document.body.append(input);
      input.focus();
      return `probe-${h}`;
    }, hint);
  await openPhone(page, "funded", "light", "", os(info.project.name));
  for (const [hint, kept] of [["next", true], ["send", true], ["done", false], ["plain", false]] as const) {
    const id = await probe(hint);
    await page.keyboard.press("Enter");
    await afterReturn(page);
    expect(await focusedField(page), hint).toBe(kept ? id : null);
  }
  // The Return that commits an IME composition (WebKit: keyCode 229 after compositionend) keeps typing going.
  const ime = await probe("done");
  await page.evaluate(() => {
    const e = new KeyboardEvent("keydown", { key: "Enter", bubbles: true });
    Object.defineProperty(e, "keyCode", { get: () => 229 });
    document.activeElement!.dispatchEvent(e);
  });
  await afterReturn(page);
  expect(await focusedField(page)).toBe(ime);
  // A window (no phone OS) keeps the focus where it is.
  await page.evaluate(() => delete document.documentElement.dataset.os);
  const id = await probe("done");
  await page.keyboard.press("Enter");
  await afterReturn(page);
  expect(await focusedField(page)).toBe(id);
});
