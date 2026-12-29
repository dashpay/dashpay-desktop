import { expect, test, type Page } from "./base";
import { FIXTURE_NOW } from "../../src/fixture/wallet";
import { fromMore, openPhone, settle } from "./phone";

// A coin table whose units are written out (mDASH, μDASH, duffs) decides once whether every unit
// sits beside its figure or under it (components/coins.tsx `useCrampedRows`). It decides as the table
// is drawn and again when the screen's width or the text size changes, and never at rest: no page
// error (a ResizeObserver that resizes what it watches reports one), no re-check while nothing
// changes, and no figure drawn over its date, its label or the next row after any of those changes.

const UNITS = [
  { unit: "milliDash", name: "mtDASH" },
  { unit: "microDash", name: "μtDASH" },
  { unit: "duffs", name: "tduffs" },
] as const;

/** Page errors and every decision the table makes (a decision clears and sets `data-cramped`). */
async function watch(page: Page) {
  await page.addInitScript(() => {
    const w = window as unknown as { __errors: string[]; __decided: number };
    w.__errors = [];
    w.__decided = 0;
    window.addEventListener("error", (e) => w.__errors.push(e.message));
    new MutationObserver((records) => {
      if (records.some((r) => r.attributeName === "data-cramped")) w.__decided += 1;
    }).observe(document, { attributes: true, attributeFilter: ["data-cramped"], subtree: true });
  });
}
const errors = (page: Page) => page.evaluate(() => (window as unknown as { __errors: string[] }).__errors);

/** No decision for a second while nothing changes (after half a second for the change just made to
 * arrive: a resize event may come a frame or two late). */
async function atRest(page: Page) {
  await settle(page);
  await page.waitForTimeout(500);
  await page.evaluate(() => void ((window as unknown as { __decided: number }).__decided = 0));
  await page.waitForTimeout(1_000);
  expect(await page.evaluate(() => (window as unknown as { __decided: number }).__decided), "decisions at rest").toBe(0);
}

/** Every coin row as drawn: its figure and unit meet neither its date, its label nor the next row. */
async function clear(page: Page, table = page.getByTestId("coin-table").first()) {
  const rows = await table.locator(".data-list-row").evaluateAll((rows) => {
    const boxes = (el: Element | null) => {
      if (!el) return [];
      const r = document.createRange();
      r.selectNodeContents(el);
      return [...r.getClientRects()].filter((b) => b.width > 0);
    };
    const drawn = (amount: Element | null) => (amount ? [...boxes(amount.querySelector(".amount-number")), ...boxes(amount.querySelector(".amount-unit"))] : []);
    const meet = (a: DOMRect[], b: DOMRect[]) => a.some((x) => b.some((y) => x.left < y.right - 0.5 && y.left < x.right - 0.5 && x.top < y.bottom - 0.5 && y.top < x.bottom - 0.5));
    return rows.map((row, i) => {
      const amount = row.querySelector(".coin-amount-exact");
      const next = rows[i + 1]?.getBoundingClientRect();
      return {
        text: amount?.textContent ?? "",
        overDate: meet(drawn(amount), boxes(row.querySelector(".data-list-trailing"))),
        overLabel: meet(drawn(amount), boxes(row.querySelector(".data-list-text > .data-list-subtitle"))),
        overNext: !!next && row.getBoundingClientRect().bottom > next.top + 0.5,
      };
    });
  });
  expect(rows.length).toBeGreaterThan(1);
  for (const r of rows) expect(r, r.text).toMatchObject({ overDate: false, overLabel: false, overNext: false });
  const ends = await table.locator(".data-list-title .amount-number").evaluateAll((els) => els.map((e) => Math.round(e.getBoundingClientRect().right)));
  expect(new Set(ends).size, `figures' ends ${ends.join(",")}`).toBe(1);
}

async function coinSelection(page: Page, unit: string, size: { width: number; height: number }, scale: number) {
  await watch(page);
  await page.setViewportSize(size);
  await page.clock.setFixedTime(FIXTURE_NOW);
  await openPhone(page, "funded", "light", scale === 1 ? "" : `&textScale=${scale}`);
  await page.evaluate((unit) => {
    const f = window.__dwFixture!;
    f.world.settings.ui = { ...f.world.settings.ui, unit: unit as typeof f.world.settings.ui.unit };
    f.relaunch();
  }, unit);
  await page.locator('[data-testid="compact-topbar"]').first().waitFor();
  await fromMore(page, "tools-coinSelection");
  await page.getByTestId("coin-table").first().waitFor();
}

const under = (page: Page) => page.locator(".coin-figure[data-cramped]").count();

for (const { unit, name } of UNITS) {
  test(`${name}: drawn cramped, and on a 390-wide phone, no page error, no decision at rest, nothing drawn over`, async ({ page }) => {
    test.setTimeout(120_000);
    for (const [size, scale] of [
      [{ width: 360, height: 740 }, 1.3],
      [{ width: 390, height: 844 }, 1],
    ] as const) {
      await coinSelection(page, unit, size, scale);
      await atRest(page);
      await clear(page);
    }
    expect(await errors(page)).toEqual([]);
  });

  test(`${name}: narrowed and widened across the threshold ten times, the text size changed ten times`, async ({ page }) => {
    test.setTimeout(180_000);
    await coinSelection(page, unit, { width: 430, height: 900 }, 1);
    await atRest(page);
    await clear(page);
    for (let i = 0; i < 10; i++) {
      await page.setViewportSize(i % 2 ? { width: 430, height: 900 } : { width: 320, height: 640 });
      await atRest(page);
      await clear(page);
    }
    for (let i = 0; i < 10; i++) {
      await page.evaluate((scale) => document.documentElement.style.setProperty("--compact-text-scale", String(scale)), i % 2 ? 1 : 1.4);
      await atRest(page);
      await clear(page);
    }
    expect(await errors(page)).toEqual([]);
  });

  test(`${name}: ticking coins ten times decides nothing again`, async ({ page }) => {
    test.setTimeout(120_000);
    await coinSelection(page, unit, { width: 360, height: 740 }, 1.3);
    await atRest(page);
    const before = await under(page);
    for (let i = 0; i < 10; i++) {
      await page.evaluate(() => void ((window as unknown as { __decided: number }).__decided = 0));
      await page.getByTestId("coin-table").first().locator(".data-list-row input[type=checkbox]").nth(i % 3).click({ force: true });
      await settle(page);
      expect(await page.evaluate(() => (window as unknown as { __decided: number }).__decided), `tick ${i + 1}`).toBe(0);
      expect(await under(page)).toBe(before);
      await clear(page);
    }
    expect(await errors(page)).toEqual([]);
  });
  test(`${name}: List, Tree and List again decide for the figures each draws, as a table drawn anew would`, async ({ page }) => {
    test.setTimeout(120_000);
    await coinSelection(page, unit, { width: 360, height: 740 }, 1.3);
    await atRest(page);
    const decided = () => page.locator(".coin-figure").evaluateAll((els) => ({ figures: els.length, under: els.filter((e) => e.hasAttribute("data-cramped")).length }));
    const list = await decided();
    expect(list.under).toBe(list.figures);
    await page.getByTestId("coins-mode-tree").tap();
    await atRest(page);
    const tree = await decided();
    await clear(page);
    await page.getByTestId("coins-mode-list").tap();
    await atRest(page);
    expect(await decided()).toEqual(list);
    await clear(page);
    // Tree drawn anew (the view is kept): what the switch decided.
    await page.getByTestId("coins-mode-tree").tap();
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "home" }));
    await fromMore(page, "tools-coinSelection");
    await expect(page.getByTestId("coins-mode-tree")).toHaveAttribute("aria-pressed", "true");
    await atRest(page);
    expect(await decided()).toEqual(tree);
    expect(await errors(page)).toEqual([]);
  });
}

for (const size of [
  { width: 390, height: 844 },
  { width: 360, height: 740 },
])
  test(`Send ▸ Coin control in mtDASH, ${size.width} wide: nothing drawn over, no decision at rest`, async ({ page }) => {
    await watch(page);
    await page.setViewportSize(size);
    await page.clock.setFixedTime(FIXTURE_NOW);
    await openPhone(page, "fiat-testnet-dashpay", "light", "&textScale=1.3");
    await page.evaluate(() => {
      const f = window.__dwFixture!;
      f.world.settings.ui = { ...f.world.settings.ui, unit: "milliDash" };
      f.relaunch();
    });
    await page.locator('[data-testid="compact-topbar"]').first().waitFor();
    await page.getByTestId("tab-money").tap();
    await page.getByTestId("money-send").tap();
    await page.getByTestId("pay-address").fill("yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf");
    await page.getByTestId("pay-options-fold").tap();
    await page.getByTestId("pay-more-options-toggle").tap();
    await page.getByTestId("coin-choice-row").tap();
    await page.getByTestId("coin-choice-selected").tap();
    await page.getByTestId("coins-sheet").waitFor();
    await atRest(page);
    await clear(page, page.getByTestId("coins-sheet").getByTestId("coin-table"));
    expect(await errors(page)).toEqual([]);
  });
