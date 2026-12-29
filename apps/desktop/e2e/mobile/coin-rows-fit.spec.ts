import { expect, test, type Locator, type Page } from "./base";
import { FIXTURE_NOW } from "../../src/fixture/wallet";
import { fromMore, openPhone, settle } from "./phone";

// Every coin row stays inside its card, in every unit, language and text size a phone has: the row
// and its card never scroll sideways, the chevron and the date are inside the card, nothing reaches
// past the screen, and the figure is whole. Tools ▸ Coin selection in List and in Tree, and
// Send ▸ Coin control.

const UNITS = ["dash", "milliDash", "microDash", "duffs"] as const;
const LANGS = ["en", "ar", "de"] as const;
const SIZES = [
  { width: 360, height: 740, scale: 1 },
  { width: 360, height: 740, scale: 1.3 },
  { width: 390, height: 844, scale: 1.3 },
] as const;

/** What does not fit in `table` (the card): one line each, empty when every row fits. */
function misfits(table: Locator) {
  return table.evaluate((card) => {
    const out: string[] = [];
    const c = card.getBoundingClientRect();
    const screen = document.documentElement.clientWidth;
    const over = (e: Element) => e.scrollWidth > e.clientWidth + 0.5;
    const inside = (e: Element | null) => {
      if (!e) return true;
      const r = e.getBoundingClientRect();
      return r.left >= c.left - 0.5 && r.right <= c.right + 0.5;
    };
    if (over(card)) out.push(`card scrolls ${card.scrollWidth} > ${card.clientWidth}`);
    if (document.documentElement.scrollWidth > screen + 0.5) out.push("page scrolls");
    card.querySelectorAll(".coin-group-header").forEach((h, i) => {
      if (over(h) || !inside(h)) out.push(`group ${i} does not fit`);
    });
    card.querySelectorAll(".data-list-row").forEach((row, i) => {
      const text = row.querySelector(".coin-amount-exact")?.textContent ?? `row ${i}`;
      for (const e of [row, row.querySelector(".data-list-main"), row.querySelector(".data-list-title")]) if (e && over(e)) out.push(`${text}: ${e.className} scrolls`);
      if (!inside(row.querySelector(".data-list-chevron"))) out.push(`${text}: chevron off the card`);
      if (!inside(row.querySelector(".data-list-trailing"))) out.push(`${text}: date off the card`);
      for (const e of row.querySelectorAll("*")) {
        const r = e.getBoundingClientRect();
        if (r.width > 0 && (r.right > screen + 0.5 || r.left < -0.5)) {
          out.push(`${text}: past the screen`);
          break;
        }
      }
    });
    return out;
  });
}

async function open(page: Page, scenario: string, unit: string, lang: string, size: { width: number; height: number; scale: number }) {
  await page.setViewportSize({ width: size.width, height: size.height });
  await page.clock.setFixedTime(FIXTURE_NOW);
  await openPhone(page, scenario, "light", `&lang=${lang}` + (size.scale === 1 ? "" : `&textScale=${size.scale}`));
  await page.evaluate((unit) => {
    const f = window.__dwFixture!;
    f.world.settings.ui = { ...f.world.settings.ui, unit: unit as typeof f.world.settings.ui.unit };
    f.relaunch();
  }, unit);
  await page.locator('[data-testid="compact-topbar"]').first().waitFor();
}

/** Every row fits, once the table has decided (a frame after a change of width or text size). */
async function fits(page: Page, table: Locator, what: string) {
  await settle(page);
  expect(await table.locator(".data-list-row").count(), what).toBeGreaterThan(1);
  await expect.poll(() => misfits(table), { message: what, timeout: 3_000 }).toEqual([]);
}

/** Send ▸ Coin control's sheet, from Home. The Options tap is made again only where it did not open
 * Options (a tap on WebKit can land while the recipient field is still settling). */
async function coinControl(page: Page) {
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await page.getByTestId("pay-address").fill("yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf");
  await settle(page);
  const more = page.getByTestId("pay-more-options-toggle");
  await expect(async () => {
    if (!(await more.isVisible())) await page.getByTestId("pay-options-fold").tap();
    await expect(more).toBeVisible({ timeout: 2_000 });
  }).toPass({ timeout: 15_000 });
  await more.tap();
  await page.getByTestId("coin-choice-row").tap();
  await page.getByTestId("coin-choice-selected").tap();
  const table = page.getByTestId("coins-sheet").getByTestId("coin-table");
  await table.waitFor();
  return table;
}

for (const unit of UNITS)
  for (const lang of LANGS)
    test(`${unit}, ${lang}: every coin row stays inside its card (Coin selection in List and Tree, Coin control)`, async ({ page }) => {
      test.setTimeout(150_000);
      for (const size of SIZES) {
        const at = `${size.width} ×${size.scale}`;
        await open(page, "funded", unit, lang, size);
        await fromMore(page, "tools-coinSelection");
        const table = page.getByTestId("coin-table").first();
        await table.waitFor();
        await fits(page, table, `List, ${at}`);
        await page.getByTestId("coins-mode-tree").tap();
        await fits(page, table, `Tree, ${at}`);
        await page.getByTestId("coins-mode-list").tap();

        await open(page, "fiat-testnet-dashpay", unit, lang, size);
        await fits(page, await coinControl(page), `Coin control, ${at}`);
      }
    });

// The list's own width can change with the window's staying put (a sheet's padding, a scroll bar):
// its rows are decided again and still fit.
for (const unit of UNITS)
  test(`${unit}: the list narrowed 24 px at a time without a window resize keeps every row inside its card`, async ({ page }) => {
    await open(page, "funded", unit, "en", { width: 430, height: 932, scale: 1 });
    await fromMore(page, "tools-coinSelection");
    const table = page.getByTestId("coin-table").first();
    await table.waitFor();
    await fits(page, table, "430 ×1");
    for (const narrower of [24, 48, 72, 96, 120]) {
      await table.evaluate((t, px) => {
        const list = t.closest<HTMLElement>(".data-list")!;
        list.style.marginInlineEnd = `${px}px`;
      }, narrower);
      await fits(page, table, `${narrower} px narrower`);
    }
  });

// Coin control's sheet with the text size changed while it is open: no page error and no console
// error (a ResizeObserver whose callback resizes what it watches reports a loop).
test("Coin control: the text size changed live ten times, no page or console error, every row inside its card", async ({ page }) => {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  page.on("console", (m) => {
    if (m.type() === "error" && /ResizeObserver|window error/.test(m.text())) errors.push(m.text());
  });
  await page.addInitScript(() => window.addEventListener("error", (e) => console.error(`window error: ${e.message}`)));
  await open(page, "fiat-testnet-dashpay", "duffs", "en", SIZES[0]);
  const sheet = await coinControl(page);
  await fits(page, sheet, "×1");
  for (let i = 0; i < 10; i++) {
    const scale = i % 2 ? 1 : 1.3;
    await page.evaluate((s) => document.documentElement.style.setProperty("--compact-text-scale", String(s)), scale);
    await fits(page, sheet, `×${scale}, change ${i + 1}`);
  }
  expect(errors).toEqual([]);
});
