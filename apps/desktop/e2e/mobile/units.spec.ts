import { expect, test, type Locator, type Page } from "./base";
import { openActivity, openPhone, settle } from "./phone";
import { failOnResizeLoops, resizeLoops } from "../resizeLoops";

failOnResizeLoops();

// The Dash glyph stands for a whole Dash only: with a smaller unit chosen, every amount writes the
// unit's name, so 0.25 mDASH never reads as 0.25 Đ.

async function inUnit(page: Page, unit: "milliDash" | "microDash" | "duffs", extra = "") {
  await openPhone(page, "funded", "light", extra);
  await page.getByTestId("hero-amount").waitFor();
  // A mark on the page before the relaunch: the relaunched page has none, so nothing below reads the old one.
  await page.evaluate((u) => {
    const world = window.__dwFixture!.world;
    world.settings.ui = { ...world.settings.ui, unit: u };
    (window as unknown as { beforeRelaunch?: true }).beforeRelaunch = true;
    window.__dwFixture!.relaunch();
  }, unit);
  await page.waitForFunction(() => !(window as unknown as { beforeRelaunch?: true }).beforeRelaunch && !!document.querySelector('[data-testid="hero-amount"] .amount-unit'));
  await settle(page);
}

const inMilliDash = (page: Page, extra = "") => inUnit(page, "milliDash", extra);

test("with mDASH chosen, Home's total, its balances, History, Details' fee and the balances sheet write the unit, no glyph", async ({ page }) => {
  await inMilliDash(page);
  const hero = page.getByTestId("hero-amount");
  await expect(hero.locator(".amount-unit")).toHaveText(" mtDASH");
  await expect(hero.locator(".glyph")).toHaveCount(0);
  await expect(page.getByTestId("hero-breakdown").locator(".glyph")).toHaveCount(0);
  await expect(page.getByTestId("hero-breakdown").locator(".amount-unit").first()).toHaveText(" mtDASH");
  const row = page.locator(".page-overview .tx-row").first();
  await expect(row.locator(".tx-row-amount .amount-unit")).toHaveText(" mtDASH");
  await expect(row.locator(".glyph")).toHaveCount(0);

  await page.getByTestId("breakdown-core").tap();
  const sheet = page.getByTestId("balance-info-sheet");
  await expect(sheet.getByTestId("exact-total").locator(".amount-unit")).toHaveText(" mtDASH");
  await expect(sheet.locator(".glyph")).toHaveCount(0);
  await sheet.getByRole("button", { name: "Close" }).tap();
  await expect(sheet).toHaveCount(0);

  await openActivity(page);
  await page.locator("button.tx-row", { has: page.locator(".tx-row-amount", { hasText: /^\u2066?[-−]/ }) }).first().tap();
  await page.getByTestId("tx-detail-facts").waitFor();
  await page.getByTestId("tx-detail-technical").tap();
  const details = page.getByTestId("tx-detail-technical-sheet");
  await expect(details.locator(".detail-list .amount-unit").first()).toHaveText(" mtDASH");
  await expect(details.locator(".glyph")).toHaveCount(0);
});

for (const width of [360, 390])
  test(`at ${width} wide and text 1.3 in mDASH, Home's total stays on the screen and a caption's figure keeps its unit, never broken from it`, async ({ page }) => {
    await page.setViewportSize({ width, height: 800 });
    await inMilliDash(page, "&textScale=1.3");
    const total = await page.getByTestId("hero-amount").locator(".amount").boundingBox();
    expect(total!.x).toBeGreaterThanOrEqual(16);
    expect(total!.x + total!.width).toBeLessThanOrEqual(width - 16);
    const caption = page.getByTestId("breakdown-core").locator(".breakdown-subtitle");
    await expect(caption).toHaveText(/^[\d.,\s]+ mtDASH pending$/);
    const amount = caption.locator(".amount");
    await expect(amount).toHaveCount(1);
    await expect(amount.locator(".amount-unit")).toHaveText(" mtDASH");
    // The caption may wrap between its amount and "pending", never inside the amount.
    expect(await amount.evaluate((el) => new Set([...el.getClientRects()].map((r) => Math.round(r.top))).size)).toBe(1);
  });

for (const scale of ["1", "1.3"])
  test(`at text ${scale} in mDASH, every unit written out is 11 px at the least and sits in its figure's box`, async ({ page }) => {
    await page.setViewportSize({ width: 360, height: 800 });
    await inMilliDash(page, `&textScale=${scale}`);
    const units = (where: string) =>
      page.evaluate((w) => {
        const out: string[] = [];
        for (const unit of document.querySelectorAll<HTMLElement>(".amount-unit")) {
          const r = unit.getBoundingClientRect();
          if (r.width === 0 || r.bottom < 0 || r.top > innerHeight) continue;
          const box = unit.closest(".amount")!.getBoundingClientRect();
          const size = parseFloat(getComputedStyle(unit).fontSize);
          const inside = r.left >= box.left - 0.5 && r.right <= box.right + 0.5 && r.top >= box.top - 0.5 && r.bottom <= box.bottom + 0.5;
          if (size < 11 || !inside) out.push(`${w} ${unit.closest(".amount")!.className}: ${size}px${inside ? "" : ", outside its amount"}`);
        }
        return out;
      }, where);
    expect(await units("Home")).toEqual([]);
    await page.getByTestId("breakdown-core").tap();
    await page.getByTestId("balance-info-sheet").waitFor();
    expect(await units("Balances")).toEqual([]);
    await page.getByTestId("balance-info-sheet").getByRole("button", { name: "Close" }).tap();
    await openActivity(page);
    await page.locator("button.tx-row").first().waitFor();
    expect(await units("Activity")).toEqual([]);
    await page.locator("button.tx-row").first().tap();
    await page.getByTestId("tx-detail-amount").waitFor();
    expect(await units("Details")).toEqual([]);
  });

/** Every History row of the page, each scrolled into view: its title's words split across two shown lines,
 * how far its figure stops from the row's and the card's edges, and where its unit sits. */
function rowsLook(page: Page) {
  return page.evaluate(async () => {
    const rows: { title: string; broken: string[]; toRow: number; toCard: number; under: boolean | null }[] = [];
    for (const row of document.querySelectorAll<HTMLElement>(".page-activity button.tx-row")) {
      row.scrollIntoView({ block: "center" });
      await new Promise((done) => requestAnimationFrame(() => done(null)));
      const title = row.querySelector<HTMLElement>(".tx-row-title")!;
      const box = title.getBoundingClientRect();
      const text = title.firstChild?.nodeType === Node.TEXT_NODE ? (title.firstChild as Text) : null;
      const broken: string[] = [];
      let at = 0;
      for (const word of text?.data.match(/\S+/g) ?? []) {
        const start = text!.data.indexOf(word, at);
        at = start + word.length;
        const range = document.createRange();
        range.setStart(text!, start);
        range.setEnd(text!, at);
        // A word the title's last shown line elides is cut, not broken: only the lines shown count.
        const shown = [...range.getClientRects()].filter((q) => q.bottom <= box.bottom + 1);
        if (new Set(shown.map((q) => Math.round(q.top))).size > 1) broken.push(word);
      }
      const figure = row.querySelector<HTMLElement>(".tx-row-amount .amount-number")!.getBoundingClientRect();
      const unit = row.querySelector<HTMLElement>(".tx-row-amount .amount-unit")?.getBoundingClientRect();
      const edge = row.getBoundingClientRect().right;
      const card = row.closest<HTMLElement>(".tx-group")!.getBoundingClientRect().right;
      const right = Math.max(figure.right, unit?.right ?? 0);
      rows.push({ title: text?.data ?? "", broken, toRow: Math.round((edge - right) * 10) / 10, toCard: Math.round((card - right) * 10) / 10, under: unit ? unit.top >= figure.bottom - 2 : null });
    }
    return { rows };
  });
}

for (const unit of ["milliDash", "microDash", "duffs"] as const)
  for (const width of [360, 390])
    for (const scale of ["1", "1.3"])
      test(`${unit} at ${width} wide and text ${scale}: titles break only between words, every figure keeps the row's and the card's margins, one unit placement per list, and the widest figure's heading fits`, async ({ page }) => {
        test.slow();
        await page.setViewportSize({ width, height: 800 });
        await inUnit(page, unit, scale === "1" ? "" : `&textScale=${scale}`);
        await openActivity(page);
        await page.locator("button.tx-row").first().waitFor();
        const look = await rowsLook(page);
        expect(look.rows.length).toBeGreaterThan(20);
        expect(look.rows.filter((r) => r.broken.length > 0).map((r) => `${r.title}: ${r.broken.join(" ")}`)).toEqual([]);
        expect(look.rows.filter((r) => r.toRow < 10 || r.toCard < 16).map((r) => `${r.title}: ${r.toRow}/${r.toCard}`)).toEqual([]);
        // One placement for the whole list: under its figure in a list narrower than 22.5em (360 wide, or
        // text 1.3), beside it in a wider one (390 wide at text 1).
        expect([...new Set(look.rows.map((r) => r.under))]).toEqual([!(width === 390 && scale === "1")]);

        // The widest figure's heading: one line inside the sheet's 16 px gutters, its unit 11 px at the least.
        const fit = await headingFit(await openWidest(page));
        expect({ inside: fit.inside, oneLine: fit.oneLine, unitAtLeast11: fit.unitAtLeast11 }, JSON.stringify(fit)).toEqual({ inside: true, oneLine: true, unitAtLeast11: true });
      });

/** Opens the details of the Activity row with the widest figure. */
async function openWidest(page: Page) {
  const widest = await page.locator(".page-activity button.tx-row").evaluateAll((els) =>
    els.reduce((best, el, i, all) => (el.querySelector(".amount-number")!.getBoundingClientRect().width > all[best].querySelector(".amount-number")!.getBoundingClientRect().width ? i : best), 0),
  );
  const row = page.locator(".page-activity button.tx-row").nth(widest);
  await row.scrollIntoViewIfNeeded();
  await row.tap();
  const heading = page.getByTestId("tx-detail-amount");
  await heading.waitFor();
  await settle(page);
  return heading;
}

/** The heading against the sheet's 16 px gutters, to the drawn fraction of a pixel. */
function headingFit(heading: Locator) {
  return heading.evaluate((el) => {
    const box = el.getBoundingClientRect();
    const sheet = (el.closest<HTMLElement>(".sheet-body") ?? document.body).getBoundingClientRect();
    const unit = el.querySelector<HTMLElement>(".amount-unit")!;
    const rects = [...el.getClientRects()];
    return {
      inside: box.left >= sheet.left + 16 - 0.01 && box.right <= sheet.right - 16 + 0.01,
      // One line: every part of the amount shares the line's band (a smaller unit sits lower in it).
      oneLine: !el.hasAttribute("data-unit-under") && Math.max(...rects.map((r) => r.top)) < Math.min(...rects.map((r) => r.bottom)),
      unitAtLeast11: parseFloat(getComputedStyle(unit).fontSize) >= 11,
      size: getComputedStyle(el).fontSize,
      edges: [box.left - sheet.left, sheet.right - box.right, box.width],
    };
  });
}

test("the ResizeObserver guard sees a loop: from a page that forces one", async ({ page }) => {
  await openPhone(page, "funded", "light");
  await page.getByTestId("hero-amount").waitFor();
  await page.evaluate(async () => {
    const box = document.createElement("div");
    document.body.append(box);
    let n = 0;
    const loop = new ResizeObserver(() => {
      box.style.width = `${++n}px`;
    });
    loop.observe(box);
    await new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(() => requestAnimationFrame(done))));
    loop.disconnect();
    box.remove();
  });
  expect((await resizeLoops(page)).length).toBeGreaterThan(0);
});

for (const unit of ["milliDash", "microDash"] as const)
  test(`${unit} at text 1.3: its heading through 390 → 320 → 360 → 390 three times with the sheet open has a fresh sheet's size at each width, no frame with a cut figure, and no ResizeObserver loop`, async ({ page }) => {
    test.slow();
    const widths = [390, 320, 360, 390];
    const fresh = new Map<number, string>();
    for (const width of [320, 360, 390]) {
      await page.setViewportSize({ width, height: 800 });
      await inUnit(page, unit, "&textScale=1.3");
      await openActivity(page);
      await page.locator("button.tx-row").first().waitFor();
      const fit = await headingFit(await openWidest(page));
      expect({ width, inside: fit.inside, unitAtLeast11: fit.unitAtLeast11 }).toEqual({ width, inside: true, unitAtLeast11: true });
      fresh.set(width, fit.size);
    }
    const heading = page.getByTestId("tx-detail-amount");
    // After each painted frame: the heading against its room (half a pixel over at most, a frame scaled
    // by its type before the fit), while the width it was drawn at holds.
    await page.evaluate(() => {
      const w = window as unknown as { __cut?: number[]; __watch?: boolean };
      w.__cut = [];
      w.__watch = true;
      const frame = () => {
        if (!w.__watch) return;
        const at = innerWidth;
        setTimeout(() => {
          const amount = document.querySelector<HTMLElement>('[data-testid="tx-detail-amount"]');
          const room = document.querySelector<HTMLElement>(".tx-detail-room");
          if (amount && room && innerWidth === at && !amount.hasAttribute("data-unit-under")) {
            const over = amount.getBoundingClientRect().width - room.getBoundingClientRect().width;
            if (over > 0.5) w.__cut!.push(over);
          }
        });
        requestAnimationFrame(frame);
      };
      requestAnimationFrame(frame);
    });
    for (let cycle = 0; cycle < 3; cycle++)
      for (const width of widths) {
        await page.setViewportSize({ width, height: 800 });
        await page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))));
        const fit = await headingFit(heading);
        expect({ cycle, width, size: fit.size, inside: fit.inside }, JSON.stringify(fit)).toEqual({ cycle, width, size: fresh.get(width), inside: true });
      }
    const cut = await page.evaluate(() => {
      const w = window as unknown as { __cut?: number[]; __watch?: boolean };
      w.__watch = false;
      return w.__cut ?? [];
    });
    expect(cut).toEqual([]);
  });

for (const unit of ["dash", "milliDash"] as const)
  for (const [width, scale] of [[390, "1"], [360, "1.3"]] as const)
    test(`${unit} at ${width} wide and text ${scale}: the Mined row is its list's height, its Locked chip beside the time`, async ({ page }) => {
      await page.setViewportSize({ width, height: 800 });
      if (unit === "dash") {
        await openPhone(page, "funded", "light", scale === "1" ? "" : `&textScale=${scale}`);
        await page.getByTestId("hero-amount").waitFor();
      } else await inUnit(page, unit, scale === "1" ? "" : `&textScale=${scale}`);
      await openActivity(page);
      await page.locator("button.tx-row").first().waitFor();
      const look = await page.locator(".page-activity button.tx-row").evaluateAll((els) => {
        const heights = els.filter((el) => el.querySelector(".tx-row-title")!.getClientRects().length === 1).map((el) => Math.round(el.getBoundingClientRect().height * 10) / 10);
        const count = new Map<number, number>();
        for (const h of heights) count.set(h, (count.get(h) ?? 0) + 1);
        const usual = [...count.entries()].sort((a, b) => b[1] - a[1])[0][0];
        const mined = els.find((el) => el.querySelector(".tx-row-title")!.textContent === "Mined")!;
        const time = mined.querySelector(".tx-row-time")!.getBoundingClientRect();
        const chip = [...mined.querySelectorAll(".tx-row-subtitle .chip")].find((c) => c.textContent === "Locked")?.getBoundingClientRect();
        return {
          height: Math.round(mined.getBoundingClientRect().height * 10) / 10,
          usual,
          trailingLines: mined.querySelector(".tx-row-status") !== null,
          beside: !!chip && chip.left >= time.right && Math.abs(chip.top + chip.height / 2 - (time.top + time.height / 2)) <= 2,
        };
      });
      expect({ height: look.height, trailingLines: look.trailingLines, beside: look.beside }).toEqual({ height: look.usual, trailingLines: false, beside: true });
    });
