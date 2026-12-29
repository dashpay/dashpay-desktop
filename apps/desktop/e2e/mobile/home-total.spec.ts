import { expect, test, type Page } from "./base";
import { SCENARIO_NAMES } from "../../src/fixture/scenarios";
import { openPhone, settle } from "./phone";

// Home's rows add up to the total it shows, in every fixture scenario: each row rounded half up at
// the total's decimals, the largest remainders taking what the rounding still needs, and what is on
// its way to a balance counted in that balance's row. A row under the total's last decimal reads
// "<0.01" and counts as none.

/** The hero's figure and the figures of the rows that show one, as digits; null with no breakdown. */
function figures(page: Page) {
  return page.evaluate(() => {
    const hero = document.querySelector('[data-testid="hero-amount"]');
    const rows = [...document.querySelectorAll('[data-testid="hero-breakdown"] .breakdown-cell .breakdown-amount')].map((el) => el.textContent ?? "");
    if (!hero || hero.hasAttribute("data-settling") || rows.length === 0) return null;
    const digits = (text: string) => text.replace(/[^\d.]/g, "");
    return { total: digits(hero.textContent ?? ""), rows: rows.filter((text) => !text.includes("<")).map(digits).filter((d) => /\d/.test(d)), under: rows.filter((text) => text.includes("<")).length };
  });
}

/** `digits` as whole steps of `places` decimals (as many as the longest figure has). */
function steps(digits: string, places: number): bigint {
  const [whole, part = ""] = digits.split(".");
  return BigInt(whole + part.padEnd(places, "0"));
}

const CHUNK = 22;
for (let start = 0; start < SCENARIO_NAMES.length; start += CHUNK) {
  const chunk = SCENARIO_NAMES.slice(start, start + CHUNK);
  test(`Home's rows add up to its total: scenarios ${start + 1} to ${start + chunk.length}`, async ({ page }) => {
    test.setTimeout(chunk.length * 6_000);
    for (const scenario of chunk) {
      await openPhone(page, scenario);
      await settle(page);
      if ((await page.getByTestId("hero-breakdown").count()) === 0) continue;
      // The total waits a second at most; a breakdown may then fold away (Dash alone once a balance reads).
      await expect.poll(() => page.evaluate(() => !document.querySelector('[data-testid="hero-amount"]')?.hasAttribute("data-settling"))).toBe(true);
      const shown = await figures(page);
      if (!shown) continue;
      const places = Math.max(...[shown.total, ...shown.rows].map((d) => (d.split(".")[1] ?? "").length));
      const sum = shown.rows.reduce((a, row) => a + steps(row, places), 0n);
      expect(`${sum}`, `${scenario}: ${shown.rows.join(" + ")} against ${shown.total}`).toBe(`${steps(shown.total, places)}`);
    }
  });
}

test("a transfer to Shielded that goes late stays in Shielded's row, still said as pending, and the rows still add up", async ({ page }) => {
  await page.clock.install();
  await openPhone(page, "home-pending-shield-ask");
  await settle(page);
  const shielded = page.getByTestId("breakdown-shielded");
  // The page's timers run on the installed clock: move it on while Shielded is read.
  await expect
    .poll(async () => {
      await page.clock.runFor(250);
      return shielded.locator(".breakdown-subtitle").textContent();
    })
    .toBe("1.00 tDASH pending");
  await page.clock.runFor(20 * 60_000 + 1_000);
  await expect(shielded.locator(".breakdown-subtitle")).toHaveText("1.00 tDASH pending");
  await expect(page.getByTestId("hero")).not.toContainText(/not finished|unfinished/i);
  await expect(shielded.locator(".breakdown-amount")).toContainText("2.25");
  const shown = (await figures(page))!;
  const places = Math.max(...[shown.total, ...shown.rows].map((d) => (d.split(".")[1] ?? "").length));
  expect(`${shown.rows.reduce((a, row) => a + steps(row, places), 0n)}`).toBe(`${steps(shown.total, places)}`);
});

test("a stopped Shield the wallet can try again stays pending: its History row says Pending and Shielded's row says pending, never not finished", async ({ page }) => {
  await openPhone(page, "home-pending-failed");
  await settle(page);
  const row = page.locator(`.page-overview .tx-row[data-txid="${"c0ffee04".repeat(8)}"]`);
  await expect(row).toContainText("Shield");
  await expect(row).toContainText("Pending");
  await expect(row).not.toContainText(/not finished|unfinished|didn't go through/i);
  await expect(page.getByTestId("breakdown-shielded").locator(".breakdown-subtitle")).toHaveText("1.00 tDASH pending");
  await expect(page.getByTestId("breakdown-shielded").locator(".breakdown-subtitle .glyph")).toHaveCount(1);
});
