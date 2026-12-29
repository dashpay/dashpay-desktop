import { expect, test, type Page } from "./base";
import { openPhone, settle } from "./phone";

// A balance row whose figures take two lines (amount and its currency) has its label on the row's
// centre line, with its icon: a label alone centres; a label with a caption keeps the two lines
// together around that line.

/** Each balance row's centre, its icon's and its label block's (title, or title and caption). */
function centres(page: Page) {
  return page.evaluate(() =>
    [...document.querySelectorAll<HTMLElement>('[data-testid="hero-breakdown"] .breakdown-cell')].map((cell) => {
      const mid = (r: DOMRect) => r.top + r.height / 2;
      const visible = (el: Element | null) => (el && el.getBoundingClientRect().height > 0 ? el.getBoundingClientRect() : null);
      const title = cell.querySelector(".breakdown-title")!.getBoundingClientRect();
      const caption = visible(cell.querySelector(".breakdown-subtitle"));
      const label = caption ? (title.top + caption.bottom) / 2 : mid(title);
      return { row: cell.dataset.testid, cell: mid(cell.getBoundingClientRect()), icon: mid(cell.querySelector(".breakdown-icon")!.getBoundingClientRect()), label, figures: cell.querySelectorAll(".breakdown-amounts > *").length };
    }),
  );
}

for (const textScale of ["1", "1.3"])
  for (const [scenario, what] of [
    ["fiat-testnet", "three balances with fiat"],
    ["funded", "three balances without fiat"],
    ["paddr-fund-resume-ended", "two lines on the Dash row"],
  ] as const)
    test(`${what}, text size ${textScale}: each row's label and icon sit on the row's centre line`, async ({ page }) => {
      await openPhone(page, scenario, "light", `&textScale=${textScale}`);
      await page.getByTestId("hero-breakdown").waitFor();
      await settle(page);
      const rows = await centres(page);
      expect(rows.length).toBeGreaterThan(1);
      for (const r of rows) {
        expect(Math.abs(r.icon - r.cell), `${r.row}: icon`).toBeLessThanOrEqual(0.5);
        expect(Math.abs(r.label - r.cell), `${r.row}: label`).toBeLessThanOrEqual(0.5);
      }
    });

test("with the balances hidden every balance row's label still sits on its centre line (A-01)", async ({ page }) => {
  await openPhone(page, "fiat-testnet");
  await page.getByTestId("hero-breakdown").waitFor();
  await page.getByTestId("compact-discreet").tap();
  await expect(page.getByTestId("hero-amount")).toContainText("••••");
  await settle(page);
  const rows = await centres(page);
  expect(rows.length).toBe(3);
  for (const r of rows) {
    expect(Math.abs(r.icon - r.cell), `${r.row}: icon`).toBeLessThanOrEqual(0.5);
    expect(Math.abs(r.label - r.cell), `${r.row}: label`).toBeLessThanOrEqual(0.5);
  }
});
