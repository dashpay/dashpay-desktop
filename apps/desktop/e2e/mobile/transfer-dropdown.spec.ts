import { expect, test, type Page } from "./base";
import { openPhone, settle } from "./phone";

// Transfer's From and To on a phone are dropdowns drawn over the sheet: opening, closing, picking
// and swapping move nothing else (the amount, Max, Continue), and the keypad stays up throughout.

const IDS = ["transfer-amount", "transfer-max", "transfer-continue"];
const boxes = (page: Page) => Promise.all(IDS.map((id) => page.getByTestId(id).boundingBox()));

test("From and To open over the sheet and nothing moves: open, close, pick, swap", async ({ page }, info) => {
  const os = info.project.name.startsWith("android") ? "android" : "ios";
  await openPhone(page, "funded", "light", "", os);
  await page.getByTestId("shortcut-transfer").tap();
  const keypad = page.getByTestId("amount-keypad");
  await expect(keypad).toBeVisible();
  await settle(page);
  const before = await boxes(page);
  expect(before.every((b) => b !== null && b.height > 0)).toBe(true);
  const menu = page.getByTestId("transfer-picker");

  for (const end of ["from", "to"] as const) {
    const trigger = page.getByTestId(`transfer-${end}`);
    await trigger.tap();
    await expect(menu).toBeVisible();
    await expect(menu).toHaveAttribute("role", "listbox");
    await expect(trigger).toHaveAttribute("aria-expanded", "true");
    await expect(keypad).toBeVisible();
    expect(await boxes(page)).toEqual(before);
    // Drawn over what is under the row, not beside it: the list overlaps the amount's band.
    const list = (await menu.boundingBox())!;
    const continueBox = (await page.getByTestId("transfer-continue").boundingBox())!;
    expect(list.y + list.height).toBeGreaterThan(before[0]!.y);
    expect(list.y).toBeLessThan(continueBox.y);
    await trigger.tap();
    await expect(menu).toHaveCount(0);
    await expect(keypad).toBeVisible();
    expect(await boxes(page)).toEqual(before);
  }

  await page.getByTestId("transfer-swap").tap();
  await expect(page.getByTestId("transfer-from")).toHaveAttribute("data-pool", "shielded");
  await expect(page.getByTestId("transfer-to")).toHaveAttribute("data-pool", "core");
  expect(await boxes(page)).toEqual(before);

  await page.getByTestId("transfer-to").tap();
  await expect(page.getByTestId("transfer-picker-core")).toHaveAttribute("aria-selected", "true");
  await expect(page.getByTestId("transfer-picker-shielded")).toHaveCount(0);
  // #2266: a move to Platform never reads as an identity top-up: its option is its name and balance only.
  await expect(page.getByTestId("transfer-picker-platform")).not.toContainText(/top up|identity/i);
  await expect(page.getByTestId("transfer-picker-platform")).toHaveText(/^\s*Platform\s*[\d.,]+\s*(t?DASH)?\s*$/);
  await page.getByTestId("transfer-picker-platform").tap();
  await expect(menu).toHaveCount(0);
  await expect(page.getByTestId("transfer-to")).toHaveAttribute("data-pool", "platform");
  await expect(keypad).toBeVisible();
  expect(await boxes(page)).toEqual(before);
});

test("a tap outside closes the menu; the sheet stays", async ({ page }, info) => {
  const os = info.project.name.startsWith("android") ? "android" : "ios";
  await openPhone(page, "funded", "light", "", os);
  await page.getByTestId("shortcut-transfer").tap();
  await page.getByTestId("transfer-from").tap();
  await expect(page.getByTestId("transfer-picker")).toBeVisible();
  await page.getByTestId("transfer-sheet-header").tap();
  await expect(page.getByTestId("transfer-picker")).toHaveCount(0);
  await expect(page.getByTestId("transfer-sheet")).toBeVisible();
});

test("the swap is a round button centred on the line between From and To", async ({ page }, info) => {
  const os = info.project.name.startsWith("android") ? "android" : "ios";
  await openPhone(page, "funded", "light", "", os);
  await page.getByTestId("shortcut-transfer").tap();
  await expect(page.getByTestId("amount-keypad")).toBeVisible();
  await settle(page);
  const ends = (await page.locator(".transfer-ends").boundingBox())!;
  const to = (await page.getByTestId("transfer-to").boundingBox())!;
  const swap = (await page.getByTestId("transfer-swap").boundingBox())!;
  expect(Math.abs(swap.x + swap.width / 2 - (ends.x + ends.width / 2))).toBeLessThanOrEqual(1);
  expect(Math.abs(swap.y + swap.height / 2 - to.y)).toBeLessThanOrEqual(1.5);
});

// B2-23: an open menu shows nothing of the sheet past its edge (Max's "x" did), its check at each choice's end after
// the icon and the words, and no choice shorter than its name and balance (Mixing was: it has its balance now).
test("an open menu: nothing of the sheet beside it, the check at each choice's end, no short choice", async ({ page }, info) => {
  const os = info.project.name.startsWith("android") ? "android" : "ios";
  await openPhone(page, "funded", "light", "", os);
  await page.getByTestId("shortcut-transfer").tap();
  await expect(page.getByTestId("amount-keypad")).toBeVisible();
  await settle(page);
  await expect(page.getByTestId("transfer-max")).toBeVisible();
  for (const end of ["from", "to"] as const) {
    await page.getByTestId(`transfer-${end}`).tap();
    const menu = page.getByTestId("transfer-picker");
    await expect(menu).toBeVisible();
    await settle(page);
    await expect(page.getByTestId("transfer-max")).toBeHidden();
    const rows = await menu.locator(".dropdown-option").evaluateAll((options) =>
      options.map((o) => {
        const r = (e: Element | null) => e?.getBoundingClientRect() ?? null;
        const check = r(o.querySelector(".dropdown-check"))!;
        const icon = r(o.querySelector(".dropdown-option-icon"))!;
        const body = r(o.querySelector(".dropdown-option-body"))!;
        return { height: o.getBoundingClientRect().height, checkAfter: check.left >= body.right - 0.5 && check.left >= icon.right - 0.5 };
      }),
    );
    expect(rows.length).toBeGreaterThan(1);
    for (const row of rows) expect(row.checkAfter, "the check after the icon and the words").toBe(true);
    // To's choices are one height; From's Dash may say what of Home's Dash it leaves out on a third line.
    const heights = rows.map((r) => r.height);
    // (The hairline between choices is half a pixel, a whole one in Chromium.)
    if (end === "to") expect(Math.max(...heights) - Math.min(...heights), "every choice one height").toBeLessThanOrEqual(1);
    else expect(Math.min(...heights), "no choice shorter than a name and its balance").toBeGreaterThanOrEqual(heights.at(-1)! - 0.5);
    await page.getByTestId(`transfer-${end}`).tap();
    await expect(menu).toHaveCount(0);
    await expect(page.getByTestId("transfer-max")).toBeVisible();
  }
});
