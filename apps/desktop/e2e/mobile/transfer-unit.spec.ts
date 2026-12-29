import { expect, test, type Page } from "./base";
import { openPhone, settle } from "./phone";

// Transfer in a unit smaller than a whole Dash (mDASH, duffs): the field writes the unit's name, never the Đ glyph that
// stands for a whole Dash; the longest amount the unit takes, Max and the placeholder stay whole in the amount's box,
// and the box, From and To do not move for them; To's "+X", the fee line and the review say the same figures in the
// same unit, the review's "receive" To's figure.

const os = (name: string) => (name.startsWith("android") ? "android" : "ios");

// A ResizeObserver loop (a fit that resizes what it watches, against the sheet's own holds) fails the test it shows in:
// as the console reports it, as an uncaught error, or as the window's error event.
const loops = new WeakMap<Page, string[]>();
test.beforeEach(async ({ page }) => {
  const seen: string[] = [];
  loops.set(page, seen);
  const note = (text: string) => /ResizeObserver loop/i.test(text) && seen.push(text);
  page.on("console", (m) => m.type() === "error" && note(m.text()));
  page.on("pageerror", (e) => note(e.message));
  await page.exposeFunction("__dwResizeLoop", (text: string) => note(text));
  await page.addInitScript(() => window.addEventListener("error", (e) => (window as unknown as { __dwResizeLoop: (t: string) => void }).__dwResizeLoop(String(e.message))));
});
test.afterEach(async ({ page }) => {
  expect(loops.get(page) ?? [], "no ResizeObserver loop").toEqual([]);
});

const UNITS = [
  { unit: "milliDash", name: "mtDASH", longest: "12345.67891", typed: "100" },
  { unit: "duffs", name: "tduffs", longest: "1234567890", typed: "10000000" },
] as const;

const PHONES = [
  [360, 740, "android", "&safeTop=24&safeBottom=16"],
  [390, 844, "ios", "&safeTop=47&safeBottom=34"],
] as const;

async function key(page: Page, text: string) {
  for (const k of text) await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
  await settle(page);
}

/** The amount's field and the rows round it: the field's text against its box, and where the rows stand. */
function measure(page: Page) {
  return page.evaluate(() => {
    const box = (sel: string) => {
      const r = document.querySelector(sel)!.getBoundingClientRect();
      return { top: r.top, bottom: r.bottom, left: r.left, right: r.right };
    };
    const field = document.querySelector<HTMLInputElement>('[data-testid="transfer-amount"]')!;
    return {
      whole: field.scrollWidth <= field.clientWidth,
      widths: `${field.scrollWidth} in ${field.clientWidth}`,
      row: box(".ph-amount-row"),
      ends: box(".transfer-ends"),
    };
  });
}

for (const { unit, name, longest } of UNITS)
  for (const [width, height, system, insets] of PHONES)
    for (const scale of ["1", "1.3"])
      test(`in ${name}, ${width}×${height} at text size ${scale}: the unit written, the longest amount and Max whole, nothing moves`, async ({ page }) => {
        test.skip(os(test.info().project.name) !== system);
        await page.setViewportSize({ width, height });
        await openPhone(page, "funded", "light", `&unit=${unit}&textScale=${scale}${insets}`, system);
        await page.getByTestId("shortcut-transfer").tap();
        await page.getByTestId("amount-keypad").waitFor();
        await settle(page);
        const unitShown = page.locator(".ph-amount-row .amount-unit");
        await expect(unitShown).toHaveText(name);
        await expect(unitShown.locator("svg, .glyph")).toHaveCount(0);
        await expect(page.getByTestId("transfer-body")).not.toContainText("Đ");
        const empty = await measure(page);
        expect(empty.whole, `the placeholder whole (${empty.widths})`).toBe(true);
        const still = (now: Awaited<ReturnType<typeof measure>>, when: string) => {
          expect(now.whole, `${when}: the amount whole (${now.widths})`).toBe(true);
          for (const part of ["row", "ends"] as const)
            for (const edge of ["top", "bottom", "left", "right"] as const)
              expect(Math.abs(now[part][edge] - empty[part][edge]), `${when}: ${part} ${edge}`).toBeLessThanOrEqual(0.5);
        };
        await key(page, longest);
        await expect(page.getByTestId("transfer-amount")).toHaveValue(longest);
        still(await measure(page), "the longest amount");
        await page.getByTestId("transfer-amount").fill("");
        await settle(page);
        await page.getByTestId("transfer-max").tap();
        await expect(page.getByTestId("transfer-max")).toHaveAttribute("aria-pressed", "true");
        await expect(page.getByTestId("transfer-fee")).toHaveText(/\S/);
        await settle(page);
        still(await measure(page), "Max");
        await expect(page.getByTestId("transfer-to").locator(".transfer-end-balance")).toHaveText(new RegExp(`^\\+\\d[\\d\\s.,]*\\s${name}$`));
      });

// The figures, in each unit: To's "+X", the fee line and the review say them in the unit's name, and what the review
// says arrives is To's figure.
for (const { unit, name, typed } of UNITS)
  test(`in ${name}: To, the fee line and the review say one figure in ${name}`, async ({ page }) => {
    await openPhone(page, "funded", "light", `&unit=${unit}`, os(test.info().project.name));
    await page.getByTestId("shortcut-transfer").tap();
    await page.getByTestId("amount-keypad").waitFor();
    await key(page, typed);
    const to = page.getByTestId("transfer-to").locator(".transfer-end-balance");
    await expect(to).toHaveText(new RegExp(`^\\+\\d[\\d\\s.,]*\\s${name}$`));
    await expect(page.getByTestId("transfer-fee")).toHaveText(new RegExp(`^Fee .*\\s${name}$`));
    const arrives = (await to.innerText()).slice(1);
    await page.getByTestId("transfer-continue").tap();
    await expect(page.locator(".review-summary-total")).toBeVisible();
    await expect(page.getByTestId("shielded-quote-gain")).toHaveText(arrives);
    const review = await page.locator(".review-summary").innerText();
    expect(review).not.toContain("Đ");
    for (const line of review.split("\n").filter((l) => /\d/.test(l))) expect(line, "every figure in the unit").toMatch(new RegExp(`^\\d[\\d\\s.,]*\\s${name}$`));
  });
