import { expect, test, type Page } from "./base";
import { amountRowBoxes, expectAmountInTrack, expectSameAmountFrame } from "./moneyGeometry";
import { fromMore, openPhone, settle } from "./phone";
import { sendFromDash } from "../helpers";

// Each takes 20 to 30 s on a loaded runner: the slow budget, not the 30 s default.
test.slow();

// In a unit smaller than a whole Dash the amount fields write the unit out: the Dash mark stands for
// DASH alone, and a figure in mDASH or duffs beside it would read a thousand or a hundred million times
// too large. The written unit takes its room from the digits, never a digit from the amount.

const ADDRESS = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";
const os = (name: string) => (name.startsWith("android") ? "android" : "ios");
const UNITS = [
  { unit: "milliDash", name: "mtDASH", longest: "30196.98287", over: "90000", amount: "250", duffs: 25_000_000 },
  { unit: "duffs", name: "tduffs", longest: "3019698287", over: "9000000000", amount: "25000000", duffs: 25_000_000 },
] as const;
const SIZES = [[360, 740, "1"], [360, 740, "1.3"], [390, 844, "1"], [390, 844, "1.3"]] as const;

async function setUnit(page: Page, unit: string) {
  await fromMore(page, "settings-advanced");
  await page.getByTestId("settings-unit-row").tap();
  await page.getByTestId(`settings-unit-${unit}`).tap();
  await page.getByTestId("tab-home").tap();
}

const keys = async (page: Page, text: string) => {
  for (const k of text) await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
};

/** The field shows its whole text: nothing scrolled out of it, nothing cut. */
async function expectWhole(page: Page, testId: string, text: string) {
  const m = await page.getByTestId(testId).evaluate((input: HTMLInputElement) => ({ value: input.value || input.placeholder, scrollWidth: input.scrollWidth, clientWidth: input.clientWidth, scrollLeft: input.scrollLeft }));
  expect(m.value.replace(/[\s  ,]/g, ""), `${testId} shows ${text}`).toBe(text.replace(/[\s  ,]/g, ""));
  expect(m.scrollWidth, `${testId}: ${text} whole`).toBeLessThanOrEqual(m.clientWidth + 0.5);
  expect(m.scrollLeft, `${testId}: from its first digit`).toBe(0);
}

/** The unit after the amount is the unit's name, never the Dash mark. */
async function expectWrittenUnit(page: Page, row: string, name: string) {
  const unit = page.locator(`${row} .amount-unit`);
  await expect(unit).toHaveText(name);
  await expect(unit.locator(".glyph")).toHaveCount(0);
}

for (const u of UNITS)
  for (const [width, height, scale] of SIZES)
    test(`Send and Request in ${u.name} on a ${width}-wide phone at text size ${scale}: the unit written out, every figure whole, one frame`, async ({ page }, info) => {
      await page.setViewportSize({ width, height });
      await openPhone(page, "funded", "light", `&textScale=${scale}`, os(info.project.name));
      await setUnit(page, u.unit);
      await page.getByTestId("tab-money").tap();
      await page.getByTestId("money-send").tap();
      await page.getByTestId("pay-address").fill(ADDRESS);
      await page.getByTestId("compact-title").tap();
      await page.getByTestId("pay-amount").tap().catch(() => undefined);
      await page.getByTestId("amount-keypad").waitFor();
      await settle(page);
      const row = page.locator(".pay-amount-row");
      await expectWrittenUnit(page, ".pay-amount-row", u.name);
      const empty = await amountRowBoxes(row);
      expectAmountInTrack(empty);
      await expectWhole(page, "pay-amount", await page.getByTestId("pay-amount").getAttribute("placeholder") ?? "");
      // The longest amount this wallet can type in the unit, a refused one, and Max: whole, on one frame.
      for (const text of [u.longest, u.over]) {
        while ((await page.getByTestId("pay-amount").inputValue()) !== "") await page.getByTestId("amount-key-delete").tap();
        await keys(page, text);
        await settle(page);
        await expectWhole(page, "pay-amount", text);
        const typed = await amountRowBoxes(row);
        expectAmountInTrack(typed);
        expectSameAmountFrame(empty, typed);
      }
      await expect(page.locator(".pay-amount-row .field-error")).toBeVisible({ timeout: 15_000 });
      await page.getByTestId("pay-max").tap();
      await expect(page.locator(".pay-amount-row .field-error")).toHaveCount(0, { timeout: 15_000 });
      await settle(page);
      await expectWhole(page, "pay-amount", await page.getByTestId("pay-amount").inputValue());
      expectSameAmountFrame(empty, await amountRowBoxes(row));
      // Request: the same written unit and whole figures.
      await page.getByTestId("compact-back").tap();
      await page.getByTestId("tab-money").tap();
      await page.getByTestId("money-receive").tap();
      await page.getByTestId("request-fold").tap();
      await page.getByTestId("request-amount").tap();
      await page.getByTestId("amount-keypad").waitFor();
      await settle(page);
      await expectWrittenUnit(page, ".request-amount-row", u.name);
      await expectWhole(page, "request-amount", await page.getByTestId("request-amount").getAttribute("placeholder") ?? "");
      await keys(page, u.longest);
      await settle(page);
      await expectWhole(page, "request-amount", u.longest);
    });

for (const u of UNITS)
  test(`in ${u.name}, the amount Send shows is the amount it pays`, async ({ page }, info) => {
    await openPhone(page, "funded", "light", "&hold=draft_broadcast", os(info.project.name));
    await setUnit(page, u.unit);
    await page.getByTestId("tab-money").tap();
    await page.getByTestId("money-send").tap();
    await page.getByTestId("pay-address").fill(ADDRESS);
    await page.getByTestId("compact-title").tap();
    await sendFromDash(page);
    await page.getByTestId("pay-amount").tap().catch(() => undefined);
    await keys(page, u.amount);
    await page.getByTestId("pay-fee-line").waitFor();
    await page.getByTestId("pay-continue").tap();
    const send = page.getByTestId("pay-confirm-send");
    await expect(send).toBeEnabled({ timeout: 15_000 });
    await send.tap();
    // What the payment's draft pays and the spend it asks to authorise, in duffs.
    const paid = await page.waitForFunction(() => {
      const drafts = Object.values(window.__dwFixture!.world.send.drafts) as { recipients: { amount: number }[] }[];
      const spend = window.__dwFixture!.world.grants.map((g) => g.grant.purpose as { kind: string; maxDuffs?: number }).find((p) => p.kind === "payment");
      return drafts.length > 0 && spend ? { amount: drafts[drafts.length - 1].recipients[0].amount, cap: spend.maxDuffs } : null;
    });
    const { amount, cap } = (await paid.jsonValue())!;
    expect(amount, `${u.amount} ${u.name}`).toBe(u.duffs);
    expect(cap! - amount, "the cap is the amount and its fee").toBeLessThan(100_000);
  });

// Every valid amount is whole in every unit: the largest (21 million DASH less a duff) takes the smallest
// size and, beside a written unit, a smaller type for its digits (the unit keeps its size).
const LARGEST = [
  { unit: "dash", name: "tDASH", text: "20999999.99999999" },
  { unit: "milliDash", name: "mtDASH", text: "20999999999.99999" },
  { unit: "microDash", name: "μtDASH", text: "20999999999999.99" },
  { unit: "duffs", name: "tduffs", text: "2099999999999999" },
] as const;

for (const u of LARGEST)
  for (const [width, height, scale] of SIZES)
    test(`the largest valid amount in ${u.name} is whole on a ${width}-wide phone at text size ${scale}`, async ({ page }, info) => {
      await page.setViewportSize({ width, height });
      await openPhone(page, "funded", "light", `&textScale=${scale}`, os(info.project.name));
      if (u.unit !== "dash") await setUnit(page, u.unit);
      await page.getByTestId("tab-money").tap();
      await page.getByTestId("money-send").tap();
      await page.getByTestId("pay-address").fill(ADDRESS);
      await page.getByTestId("compact-title").tap();
      await page.getByTestId("pay-amount").tap().catch(() => undefined);
      await page.getByTestId("amount-keypad").waitFor();
      const row = page.locator(".pay-amount-row");
      const empty = await amountRowBoxes(row);
      await keys(page, u.text);
      await settle(page);
      await expectWhole(page, "pay-amount", u.text);
      // The row keeps its box; beside smaller digits the unit keeps the smallest size's type.
      const full = await amountRowBoxes(row);
      expect(full.row.height, "the row's height").toBeCloseTo(empty.row.height, 1);
      expect(full.display.height, "the amount's box").toBeCloseTo(empty.display.height, 1);
      const type = await page.locator(".pay-amount-row .amount-display").evaluate((d) => ({ display: parseFloat(getComputedStyle(d).fontSize), unit: parseFloat(getComputedStyle(d.querySelector(".amount-unit")!).fontSize), size: d.getAttribute("data-size") }));
      expect(type.size).toBe("xs");
      expect(type.unit, "the unit at the smallest size's own type").toBeCloseTo(type.display * 0.58, 1);
    });

test("the tenth digit in duffs never paints a frame with a digit cut", async ({ page }, info) => {
  await page.setViewportSize({ width: 360, height: 740 });
  await openPhone(page, "funded", "light", "&textScale=1.3", os(info.project.name));
  await setUnit(page, "duffs");
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await page.getByTestId("pay-address").fill(ADDRESS);
  await page.getByTestId("compact-title").tap();
  await page.getByTestId("pay-amount").tap().catch(() => undefined);
  await page.getByTestId("amount-keypad").waitFor();
  await keys(page, "301969828");
  await settle(page);
  // Every frame from here on: the field's text and the sizer's copy against their room.
  await page.evaluate(() => {
    const w = window as unknown as { __frames: { text: string; field: number; sizer: number }[]; __log: boolean };
    w.__frames = [];
    w.__log = true;
    const tick = () => {
      const input = document.querySelector<HTMLInputElement>('[data-testid="pay-amount"]')!;
      const sizer = input.parentElement!;
      w.__frames.push({ text: input.value, field: input.scrollWidth - input.clientWidth, sizer: sizer.scrollWidth - sizer.clientWidth });
      if (w.__log) requestAnimationFrame(tick);
    };
    requestAnimationFrame(tick);
  });
  await keys(page, "7");
  await expect(page.getByTestId("pay-amount")).toHaveValue("3019698287");
  await page.waitForTimeout(500);
  const frames = await page.evaluate(() => {
    const w = window as unknown as { __frames: { text: string; field: number; sizer: number }[]; __log: boolean };
    w.__log = false;
    return w.__frames;
  });
  const tenth = frames.filter((f) => f.text === "3019698287");
  expect(tenth.length, "frames painted with the tenth digit").toBeGreaterThan(0);
  expect(tenth.filter((f) => f.field > 0 || f.sizer > 0.5), "no frame with a digit cut").toEqual([]);
});

// The empty field and its first digit are drawn at one size, so typing never moves the figure: the placeholder
// takes no smaller step than a digit would (C4). The longest amount steps down on the same baseline.
const EVERY_UNIT = [
  { unit: "dash", longest: "30.19698287" },
  { unit: "milliDash", longest: "30196.98287" },
  { unit: "microDash", longest: "30196982.87" },
  { unit: "duffs", longest: "3019698287" },
] as const;

const fieldBox = (page: Page) =>
  page.getByTestId("pay-amount").evaluate((input: HTMLInputElement) => {
    const r = input.getBoundingClientRect();
    return { top: Math.round(r.top * 2) / 2, height: Math.round(r.height * 2) / 2, size: input.closest<HTMLElement>(".amount-display")?.dataset.size ?? null, font: getComputedStyle(input).fontSize };
  });

for (const u of EVERY_UNIT)
  for (const [width, height, scale] of SIZES)
    test(`Send in ${u.unit} on a ${width}-wide phone at text size ${scale}: the empty field and one digit are one size and place; the longest amount keeps the row`, async ({ page }, info) => {
      test.slow();
      await page.setViewportSize({ width, height });
      await openPhone(page, "funded", "light", `&textScale=${scale}`, os(info.project.name));
      if (u.unit !== "dash") await setUnit(page, u.unit);
      await page.getByTestId("tab-money").tap();
      await page.getByTestId("money-send").tap();
      await page.getByTestId("pay-address").fill(ADDRESS);
      await page.getByTestId("compact-title").tap();
      await page.getByTestId("pay-amount").tap().catch(() => undefined);
      await page.getByTestId("amount-keypad").waitFor();
      await settle(page);
      const row = page.locator(".pay-amount-row");
      const empty = await fieldBox(page);
      const emptyRow = await amountRowBoxes(row);
      await keys(page, "1");
      await settle(page);
      expect(await fieldBox(page), "one digit: the empty field's size and place").toEqual(empty);
      await page.getByTestId("amount-key-delete").tap();
      await keys(page, u.longest);
      await settle(page);
      await expectWhole(page, "pay-amount", u.longest);
      const longest = await amountRowBoxes(row);
      expectAmountInTrack(longest);
      expectSameAmountFrame(emptyRow, longest);
    });
