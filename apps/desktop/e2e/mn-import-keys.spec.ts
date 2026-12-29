import { expect, test, type Page } from "@playwright/test";
import { DEPOT, EVONODE_KEY_FILE, GUILD, KEY_DEPOT_OWNER, KEY_GUILD_OWNER, KEY_PAYOUT } from "../src/fixture/masternodes";
import { FIXTURE_PASSPHRASE } from "../src/fixture/scenarios";
import { seriousAxeViolations } from "./axe";
import { fixtureUrl, trackPageErrors } from "./helpers";
import { copyOutside, drawnRows, KEY_BOX } from "./keyBox";

// Import keys takes one key per line, in a box that shows dots only (#3136): every line must be seen as one.

test.use({ trace: "off" });

async function open(page: Page, clipboard?: string) {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl("mn-evonodes", "light"));
  await page.getByTestId("sidebar-masternodes").click();
  await page.getByTestId("mn-page-more").waitFor();
  if (clipboard !== undefined) await copyOutside(page, clipboard);
  await openSheet(page);
  return errors;
}

async function openSheet(page: Page) {
  await page.getByTestId("mn-page-more").click();
  await page.getByTestId("mn-page-more-import").click();
  await expect(page.getByTestId(KEY_BOX)).toBeFocused();
}

const paste = (page: Page) => page.keyboard.press("ControlOrMeta+V");
const box = (page: Page) => page.getByTestId(KEY_BOX);
const count = (page: Page) => page.getByTestId("mn-import-keys-count");

test("Enter starts a new line in the box", async ({ page }) => {
  await open(page);
  const keys = Array.from({ length: 8 }, (_, i) => `key${i}`);
  for (const [i, key] of keys.entries()) {
    if (i > 0) await page.keyboard.press("Enter");
    await page.keyboard.type(key);
  }
  await expect(box(page)).toHaveValue(keys.join("\n"));
  expect(await drawnRows(page)).toBe(8);
  await page.keyboard.press("Enter");
  expect(await drawnRows(page)).toBe(9);
  await page.keyboard.press("Backspace");
  await page.keyboard.press("ArrowUp");
  await page.keyboard.press("Home");
  await page.keyboard.press("Backspace");
  await expect(box(page)).toHaveValue(keys.join("\n").replace("key5\n", "key5"));
  expect(await drawnRows(page)).toBe(7);
  // It still shows dots.
  expect(await box(page).evaluate((el) => getComputedStyle(el).getPropertyValue("-webkit-text-security"))).toBe("disc");
});

test("the keys in the box are counted, and a screen reader gets the label, the count and the help", async ({ page }) => {
  const errors = await open(page);
  await expect(count(page)).toHaveText("");
  await expect(box(page)).toHaveAccessibleDescription(/^Compressed WIF or 64 hex characters\./);
  await page.keyboard.type("# mine");
  await page.keyboard.press("Enter");
  await expect(count(page)).toHaveText("");
  await page.keyboard.type("key");
  await expect(count(page)).toHaveText("1 key");
  await page.keyboard.press("Enter");
  await page.keyboard.type("key:hash");
  await expect(count(page)).toHaveText("2 keys");
  await expect(count(page)).toHaveRole("status");
  await expect(box(page)).toHaveAccessibleName("Private keys, one per line");
  await expect(box(page)).toHaveAccessibleDescription(/^2 keys Compressed WIF or 64 hex characters\./);
  expect(await seriousAxeViolations(page)).toEqual([]);
  await page.keyboard.press("ControlOrMeta+A");
  await page.keyboard.press("Delete");
  await expect(count(page)).toHaveText("");
  expect(errors).toEqual([]);
});

const PASTES: { name: string; text: string; keys: string; rows: number }[] = [
  { name: "one key", text: "k1", keys: "1 key", rows: 1 },
  { name: "several lines", text: "k1\nk2\nk3", keys: "3 keys", rows: 3 },
  { name: "Windows line ends and an empty last line", text: "k1\r\nk2\r\nk3\r\n", keys: "3 keys", rows: 4 },
  { name: "comments and blank lines", text: "# one\nk1\n\n\n# two\nk2:hash\n\nk3\n\n", keys: "3 keys", rows: 10 },
  { name: "a blank first line", text: "\r\n\r\nk1\r\nk2", keys: "2 keys", rows: 4 },
  { name: "a space on an empty line", text: "k1\n \nk2", keys: "2 keys", rows: 3 },
];

for (const { name, text, keys, rows } of PASTES)
  test(`pasted: ${name}`, async ({ page }) => {
    const errors = await open(page, text);
    await paste(page);
    const value = text.replaceAll("\r\n", "\n");
    // WebKit gives a space that would collapse as a no-break one; both are trimmed (mn_import_keys).
    await expect.poll(async () => (await box(page).inputValue()).replaceAll("\u00a0", " ")).toBe(value);
    expect(await drawnRows(page)).toBe(rows);
    await expect(count(page)).toHaveText(keys);
    // The cursor is at the end, and typing goes on there.
    await page.keyboard.type("z");
    await expect.poll(async () => (await box(page).inputValue()).replaceAll("\u00a0", " ")).toBe(`${value}z`);
    // The paste can be taken back.
    for (let i = 0; i < 3 && (await box(page).inputValue()) !== ""; i++) await page.keyboard.press("ControlOrMeta+Z");
    await expect(box(page)).toHaveValue("");
    await expect(count(page)).toHaveText("");
    expect(errors).toEqual([]);
  });

test("a list pasted between two typed keys keeps every line, and its keys are imported by their line", async ({ page }) => {
  const errors = await open(page, `${KEY_DEPOT_OWNER}:${DEPOT}\r\n\r\n# Guild\r\n${KEY_GUILD_OWNER}:${GUILD}`);
  await page.keyboard.type(KEY_PAYOUT);
  await page.keyboard.press("Enter");
  await page.keyboard.press("Enter");
  await page.keyboard.type("not-a-key");
  await page.keyboard.press("ArrowUp");
  await paste(page);
  await expect(box(page)).toHaveValue(`${KEY_PAYOUT}\n${KEY_DEPOT_OWNER}:${DEPOT}\n\n# Guild\n${KEY_GUILD_OWNER}:${GUILD}\nnot-a-key`);
  await expect(count(page)).toHaveText("4 keys");
  await page.getByTestId("mn-import-keys-submit").click();
  await expect(page.getByTestId("mn-import-result")).toHaveText("Keys added for 3 masternodes.");
  await expect(page.getByTestId("mn-import-problems").getByRole("listitem")).toHaveText(["Line 6: not a private key for this network."]);
  expect(errors).toEqual([]);
});

test("500 keys are taken and 501 are refused, with blank lines or without", async ({ page }) => {
  const list = (n: number, between: string) => Array.from({ length: n }, (_, i) => `k${i}`).join(between);
  const errors = await open(page, list(500, "\n\n"));
  await paste(page);
  await expect(count(page)).toHaveText("500 keys");
  await expect(box(page)).toHaveValue(list(500, "\n\n"));
  await page.keyboard.press("Enter");
  await page.keyboard.type("one more");
  await expect(count(page)).toHaveText("501 keys");
  await page.getByTestId("mn-import-keys-submit").click();
  await expect(page.getByTestId("mn-import-keys-error")).toHaveText("One import takes up to 500 keys. Import a longer list in parts.");
  await page.getByTestId("mn-import-keys-sheet").locator(".sheet-close").click();
  await copyOutside(page, list(500, "\r\n"));
  await openSheet(page);
  await expect(box(page)).toHaveValue("");
  await paste(page);
  await expect(count(page)).toHaveText("500 keys");
  expect(await drawnRows(page)).toBe(500);
  await page.getByTestId("mn-import-keys-submit").click();
  await expect(page.getByTestId("mn-import-problems").getByRole("listitem")).toHaveCount(500);
  expect(errors).toEqual([]);
});

test("what is copied out of the box is dots", async ({ page }) => {
  await open(page, EVONODE_KEY_FILE);
  await paste(page);
  await expect(count(page)).toHaveText("5 keys");
  await page.keyboard.press("ControlOrMeta+A");
  await page.keyboard.press("ControlOrMeta+C");
  await page.keyboard.press("ArrowRight");
  await page.keyboard.press("Enter");
  await paste(page);
  await expect.poll(() => box(page).inputValue()).toContain("•");
  expect((await box(page).inputValue()).split(KEY_PAYOUT)).toHaveLength(2);
});

test("a lock empties the box, and the same list is imported after the unlock", async ({ page }) => {
  const errors = await open(page, EVONODE_KEY_FILE);
  await paste(page);
  await expect(count(page)).toHaveText("5 keys");
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }));
  await page.getByTestId("lock-screen").waitFor();
  await expect(page.getByTestId("mn-import-keys-count")).toHaveCount(0);
  await page.getByTestId("lock-field").fill(FIXTURE_PASSPHRASE);
  await page.getByTestId("lock-field").press("Enter");
  await page.getByTestId("lock-screen").waitFor({ state: "detached" });
  if (await page.getByTestId("mn-import-keys-sheet").count()) await box(page).focus();
  else await openSheet(page);
  await expect(box(page)).toHaveValue("");
  await expect(count(page)).toHaveText("");
  await paste(page);
  await expect(count(page)).toHaveText("5 keys");
  await page.getByTestId("mn-import-keys-submit").click();
  await expect(page.getByTestId("mn-import-result")).toHaveText("Keys added for 3 masternodes.");
  expect(errors).toEqual([]);
});
