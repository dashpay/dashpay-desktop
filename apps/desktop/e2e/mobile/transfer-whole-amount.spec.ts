import { amountsInClear } from "../transfer";
import { openTransfer } from "../helpers";
import { expect, test, type Page } from "./base";
import { openPhone, settle } from "./phone";

// Transfer from Platform to the Dash wallet moves the whole balance: the phone shows that amount as the other routes
// show theirs, the same large figure, and only to be read.

const os = (name: string) => (name.startsWith("android") ? "android" : "ios");
const MASK = "••••";
/** A phone names the fee alone, or that it is under a fixed small amount: neither says what the balance is. */
const FEE = /^Fee (?:about|under) [^·\n]+$/gm;

/** The figure as drawn: its type, its box, and how much of its text is outside the box it is read in. */
const figure = (page: Page) =>
  page.getByTestId("transfer-amount").evaluate((el: HTMLInputElement) => {
    const display = el.closest(".amount-display")?.getBoundingClientRect() ?? null;
    const input = el.getBoundingClientRect();
    const max = document.querySelector('[data-testid="transfer-max"]')!.getBoundingClientRect();
    const style = getComputedStyle(el);
    return {
      value: el.value,
      type: parseFloat(style.fontSize),
      color: style.color,
      opacity: style.opacity,
      height: display?.height ?? 0,
      left: display?.left ?? 0,
      right: display?.right ?? 0,
      shown: input.width * input.height > 0 && getComputedStyle(el).clipPath === "none" && el.closest("label")!.getBoundingClientRect().width >= input.width,
      cut: Math.max(0, el.scrollWidth - el.clientWidth),
      max: max.left,
    };
  });

test("the whole Platform balance is drawn as the amount of the other routes is", async ({ page }, info) => {
  await openPhone(page, "funded", "light", "", os(info.project.name));
  await openTransfer(page, "platformToShielded");
  await page.getByTestId("transfer-amount").fill("0.40");
  await settle(page);
  const typed = await figure(page);
  await expect(page.getByTestId("amount-keypad")).toBeVisible();
  await page.getByTestId("transfer-to").tap();
  await page.getByTestId("transfer-picker-core").tap();
  await expect(page.getByTestId("transfer-body")).toHaveAttribute("data-route", "platformToCore");
  await expect(page.getByTestId("transfer-fee")).toHaveText(/^Fee /);
  await settle(page);
  const whole = await figure(page);
  await expect(page.getByTestId("amount-keypad")).toHaveCount(0);
  expect(whole.value).toBe("0.40");
  expect(whole.type).toBeGreaterThan(30);
  expect({ ...whole, left: Math.round(whole.left), right: Math.round(whole.right) }).toEqual({ ...typed, left: Math.round(typed.left), right: Math.round(typed.right) });
});

test("a tap on the whole balance opens no keypad, and no key changes it", async ({ page }, info) => {
  await openPhone(page, "funded", "light", "", os(info.project.name));
  await openTransfer(page, "platformToCore");
  const amount = page.getByTestId("transfer-amount");
  await expect(amount).toHaveValue("0.40");
  await settle(page);
  await expect(page.getByTestId("amount-keypad")).toHaveCount(0);
  await amount.tap();
  await expect(amount).toBeFocused();
  await page.keyboard.type("7");
  await page.keyboard.press("Backspace");
  await settle(page);
  await expect(page.getByTestId("amount-keypad")).toHaveCount(0);
  await expect(amount).toHaveValue("0.40");
  await expect(amount).toHaveAttribute("readonly", "");
});

test("with amounts hidden the whole balance is the mask", async ({ page }, info) => {
  await openPhone(page, "funded", "light", "", os(info.project.name));
  await page.getByTestId("compact-discreet").tap();
  await openTransfer(page, "platformToCore");
  await expect(page.getByTestId("transfer-fee")).toHaveText(/^Fee /);
  await settle(page);
  const hidden = await figure(page);
  expect(hidden).toMatchObject({ value: MASK, shown: true, cut: 0 });
  expect(hidden.type).toBeGreaterThan(30);
  await page.getByTestId("transfer-amount").tap();
  await page.keyboard.press("Backspace");
  await expect(page.getByTestId("transfer-amount")).toHaveValue(MASK);
  expect(await amountsInClear(page, FEE)).toEqual([]);
});

for (const unit of ["dash", "milliDash", "duffs"] as const)
  for (const scale of ["1", "1.3"] as const)
    test(`the longest balance is whole in ${unit} at text ×${scale}, 320 wide`, async ({ page }, info) => {
      await page.setViewportSize({ width: 320, height: 720 });
      await openPhone(page, "funded", "light", `&textScale=${scale}`, os(info.project.name));
      await page.evaluate((u) => {
        const f = window.__dwFixture!;
        const addresses = f.world.pending.platform!.addresses;
        addresses.forEach((a, i) => (a.credits = i === 0 ? "2099999999999999000" : "0"));
        f.world.settings.ui = { ...f.world.settings.ui, unit: u as typeof f.world.settings.ui.unit };
        f.relaunch();
      }, unit);
      await page.getByTestId("compact-topbar").first().waitFor();
      await openTransfer(page, "platformToCore");
      await expect(page.getByTestId("transfer-fee")).toHaveText(/^Fee /);
      await settle(page);
      const long = await figure(page);
      expect(long.value.replace(/\D/g, "")).toBe("2099999999999999");
      expect(long.shown).toBe(true);
      expect(long.cut).toBe(0);
      expect(long.left).toBeGreaterThanOrEqual(0);
      expect(long.right).toBeLessThanOrEqual(long.max);
    });
