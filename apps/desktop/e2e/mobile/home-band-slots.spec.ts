import { expect, test, type Page } from "./base";
import { openPhone, settle, tab } from "./phone";

// Home's band while a wallet's balances are read for the first time, at the OS text size and at 1.3:
// each balance has its own slot in the usual order (Dash, Shielded, Platform). One still awaiting its
// first figure has no row (no label, no skeleton bar), only empty room in its slot, and its row appears
// there: the card keeps its height and no row ever changes slot, on this view or the next. A zero
// answer is a zero row, a failed read a row with "—". (funded: Dash 30.39, Shielded 1.25, Platform 0.40.)

type Look = { total: number; card: number; history: number; band: number; strip: number; room: number; rows: { id: string; y: number; h: number }[] };

function look(page: Page): Promise<Look> {
  return page.evaluate(() => {
    const top = (sel: string) => Math.round((document.querySelector(sel)?.getBoundingClientRect().top ?? -1) * 10) / 10;
    const band = document.querySelector(".page-overview .hero-band")!.getBoundingClientRect();
    const strip = document.querySelector('[data-testid="hero-breakdown"]')?.getBoundingClientRect();
    return {
      total: top('[data-testid="hero-amount"]'),
      card: top('[data-testid="shortcut-card"]'),
      history: top(".page-overview .tx-row"),
      band: Math.round(band.height * 10) / 10,
      strip: strip ? Math.round(strip.height * 10) / 10 : 0,
      room: document.querySelectorAll('[data-testid="hero-breakdown"] .breakdown-room').length,
      rows: [...document.querySelectorAll<HTMLElement>('[data-testid="hero-breakdown"] .breakdown-cell:not(.breakdown-room)')].map((c) => {
        const r = c.getBoundingClientRect();
        return { id: c.dataset.testid ?? "", y: Math.round(r.top * 10) / 10, h: Math.round(r.height * 10) / 10 };
      }),
    };
  });
}

async function open(page: Page, scenario: string, scale: string, extra: string) {
  await openPhone(page, scenario, "light", `&textScale=${scale}${extra}`);
  await page.getByTestId("hero-amount").waitFor();
  await page.locator(".page-overview .tx-row").first().waitFor();
  await settle(page);
}

const release = (page: Page, hold: "shielded_status" | "platform_addresses") => page.evaluate((h) => window.__dwFixture!.release(h), hold);

/** Nothing moved between two looks: the total, the card, History's first row, the band, the strip's
 * height, and every row the first look already had. */
function still(a: Look, b: Look, what: string) {
  expect({ total: b.total, card: b.card, history: b.history, band: b.band, strip: b.strip }, what).toEqual({ total: a.total, card: a.card, history: a.history, band: a.band, strip: a.strip });
  const after = new Map(b.rows.map((r) => [r.id, [r.y, r.h]]));
  expect(a.rows.map((r) => [r.id, after.get(r.id)]), `${what}: every row already shown`).toEqual(a.rows.map((r) => [r.id, [r.y, r.h]]));
}

/** Nothing in the band is labelled with a balance that has no figure yet. */
async function noLabelWithoutFigure(page: Page, pools: string[]) {
  const strip = page.getByTestId("hero-breakdown");
  for (const pool of pools) {
    await expect(page.getByTestId(`breakdown-${pool}`)).toHaveCount(0);
    await expect(page.getByTestId(`breakdown-${pool}-pending`)).toHaveCount(0);
  }
  const names: Record<string, string> = { shielded: "Shielded", platform: "Platform" };
  for (const pool of pools) await expect(strip.getByText(names[pool]!, { exact: true })).toHaveCount(0);
  // Each held slot is a quiet loading row: its two still bars and no words, hidden from a screen reader.
  const held = await strip.locator(".breakdown-room[data-loading]").evaluateAll((els) =>
    els.map((el) => ({ bars: [...el.querySelectorAll(".breakdown-bar")].filter((b) => getComputedStyle(b).visibility === "visible" && b.getBoundingClientRect().width > 0).length, text: (el.textContent ?? "").replace(/\u00a0/g, "").trim(), hidden: el.getAttribute("aria-hidden"), focusable: el.matches("[tabindex], button, a") })),
  );
  expect(held.length).toBeGreaterThanOrEqual(pools.length);
  for (const slot of held) expect(slot).toEqual({ bars: 2, text: "", hidden: "true", focusable: false });
  // Its two bars share one centre line, the slot's own, and one height.
  const lines = await strip.locator(".breakdown-room[data-loading]").evaluateAll((els) =>
    els.map((el) => {
      const mid = (r: DOMRect) => r.top + r.height / 2;
      const [label, figure] = [el.querySelector(".breakdown-title .breakdown-bar")!, el.querySelector(".breakdown-amount .breakdown-bar:not(.breakdown-bar-centred)")!].map((b) => b.getBoundingClientRect());
      return { slot: mid(el.getBoundingClientRect()), label: mid(label!), figure: mid(figure!), heights: [label!.height, figure!.height] };
    }),
  );
  for (const l of lines) {
    expect(Math.abs(l.label - l.figure), JSON.stringify(l)).toBeLessThanOrEqual(0.5);
    expect(Math.abs(l.label - l.slot), JSON.stringify(l)).toBeLessThanOrEqual(1);
    expect(l.heights[0]).toBeCloseTo(l.heights[1], 1);
  }
}

for (const scale of ["1", "1.3"]) {
  test(`text ${scale}: Platform reads, then Shielded: no label before its figure, each row appears in its own slot, and nothing moves`, async ({ page }) => {
    await open(page, "funded", scale, "&hold=shielded_status&hold=platform_addresses");
    const pending = await look(page);
    expect(pending.rows.map((r) => r.id)).toEqual(["breakdown-core"]);
    expect(pending.room).toBe(2);
    await noLabelWithoutFigure(page, ["shielded", "platform"]);
    await release(page, "platform_addresses");
    await expect(page.getByTestId("breakdown-platform")).toContainText("0.40");
    await settle(page);
    const first = await look(page);
    expect(first.rows.map((r) => r.id)).toEqual(["breakdown-core", "breakdown-platform"]);
    expect(first.room).toBe(1);
    // Platform's row is in its own slot, the third: Shielded's room is above it.
    expect(first.rows[1].y).toBeGreaterThan(first.rows[0].y + first.rows[0].h * 1.5);
    await noLabelWithoutFigure(page, ["shielded"]);
    still(pending, first, "Platform read");
    await release(page, "shielded_status");
    await expect(page.getByTestId("breakdown-shielded")).toContainText("1.25");
    await settle(page);
    const all = await look(page);
    // Shielded arrives after Platform was shown: its row appears in its own room, and Platform stays where it was.
    expect(all.rows.map((r) => r.id)).toEqual(["breakdown-core", "breakdown-shielded", "breakdown-platform"]);
    expect(all.room).toBe(0);
    still(first, all, "Shielded read after Platform");
    still(pending, all, "both read");
  });

  test(`text ${scale}: a held read that answers zero is a zero row in the room it held; nothing moves`, async ({ page }) => {
    await open(page, "funded-shielded-zero", scale, "&hold=shielded_status&hold=platform_addresses");
    const pending = await look(page);
    await release(page, "platform_addresses");
    await expect(page.getByTestId("breakdown-platform")).toContainText("0.40");
    await release(page, "shielded_status");
    await expect(page.getByTestId("breakdown-shielded")).toContainText(/0\b/);
    await settle(page);
    const done = await look(page);
    expect(done.rows.map((r) => r.id)).toEqual(["breakdown-core", "breakdown-shielded", "breakdown-platform"]);
    still(pending, done, "Shielded read zero");
  });

  test(`text ${scale}: a first read that failed keeps its slot as a row with "—"; nothing moves`, async ({ page }) => {
    await open(page, "funded", scale, "&fail=platform_addresses:none&hold=shielded_status");
    await expect(page.getByTestId("breakdown-platform")).toContainText("—");
    await noLabelWithoutFigure(page, ["shielded"]);
    const before = await look(page);
    await release(page, "shielded_status");
    await expect(page.getByTestId("breakdown-shielded")).toContainText("1.25");
    await settle(page);
    still(before, await look(page), "Shielded read beside a failed Platform");
  });

  test(`text ${scale}: one balance holds its room on the view that read it, nothing moves, and none once Home is shown again`, async ({ page }) => {
    await open(page, "fiat-testnet-shielded-only", scale, "&hold=shielded_status&hold=platform_addresses");
    const pending = await look(page);
    await release(page, "shielded_status");
    await release(page, "platform_addresses");
    await expect(page.getByTestId("breakdown-shielded")).toContainText("17.04");
    await settle(page);
    const done = await look(page);
    expect(done.rows.map((r) => r.id).sort()).toEqual(["breakdown-core", "breakdown-platform", "breakdown-shielded"]);
    still(pending, done, "both read");
    await expect(page.getByTestId("hero-room")).toHaveCount(0);
    await tab(page, "activity");
    await page.getByTestId("page-activity").waitFor();
    await tab(page, "home");
    await page.getByTestId("hero-amount").waitFor();
    await settle(page);
    await expect(page.getByTestId("hero-breakdown")).toHaveCount(0);
    await expect(page.getByTestId("hero-room")).toHaveCount(0);
  });

  test(`text ${scale}: a row that arrived late keeps its slot the next time Home is shown: no row changes place`, async ({ page }) => {
    await open(page, "funded", scale, "&hold=shielded_status&hold=platform_addresses");
    await release(page, "platform_addresses");
    await expect(page.getByTestId("breakdown-platform")).toContainText("0.40");
    await release(page, "shielded_status");
    await expect(page.getByTestId("breakdown-shielded")).toContainText("1.25");
    await settle(page);
    const first = await look(page);
    await tab(page, "activity");
    await page.getByTestId("page-activity").waitFor();
    await tab(page, "home");
    await page.getByTestId("hero-amount").waitFor();
    await settle(page);
    const again = await look(page);
    expect(again.rows.map((r) => r.id)).toEqual(["breakdown-core", "breakdown-shielded", "breakdown-platform"]);
    expect(again.room).toBe(0);
    expect(again.rows).toEqual(first.rows);
  });
}

// A held balance that turns out not to be this wallet's gives up its slot and the height it held:
// never blank room. The band then is the one a fresh view of Home draws. (The read is held here so
// the slot shows first, as on a slow engine.)
const gone: { what: string; scenario: string; holds: ("shielded_status" | "platform_addresses")[]; pools: string[] }[] = [
  { what: "a Shielded account found unreadable after Dash has read (watch-only)", scenario: "shielded-watch-only", holds: ["shielded_status"], pools: ["shielded"] },
  { what: "Shielded on a network that takes none", scenario: "shielded-inactive", holds: ["shielded_status"], pools: ["shielded"] },
  { what: "Shielded inactive and no Platform", scenario: "transfer-none", holds: ["shielded_status", "platform_addresses"], pools: ["shielded", "platform"] },
  { what: "a build without Shielded or Platform", scenario: "pools-absent", holds: ["shielded_status", "platform_addresses"], pools: ["shielded", "platform"] },
  { what: "an empty wallet still catching up, without Shielded or Platform", scenario: "wallet-behind-at-tip-empty", holds: ["shielded_status", "platform_addresses"], pools: ["shielded", "platform"] },
];
for (const scale of ["1", "1.3"])
  for (const g of gone)
    test(`text ${scale}: ${g.what}: its held slot goes, with no blank room`, async ({ page }) => {
      await openPhone(page, g.scenario, "light", `&textScale=${scale}${g.holds.map((h) => `&hold=${h}`).join("")}`);
      await page.getByTestId("hero-amount").waitFor();
      await expect(page.locator('[data-testid="hero-breakdown"] .breakdown-room')).toHaveCount(g.pools.length);
      await noLabelWithoutFigure(page, g.pools);
      for (const h of g.holds) await release(page, h);
      await expect(page.locator('[data-testid="hero-breakdown"] .breakdown-room')).toHaveCount(0);
      await settle(page);
      for (const pool of g.pools) await expect(page.getByTestId(`breakdown-${pool}`)).toHaveCount(0);
      await expect(page.getByTestId("hero-room")).toHaveCount(0);
      const held = await look(page);
      await tab(page, "activity");
      await page.getByTestId("page-activity").waitFor();
      await tab(page, "home");
      await page.getByTestId("hero-amount").waitFor();
      await settle(page);
      const fresh = await look(page);
      expect({ band: held.band, card: held.card, rows: held.rows.map((r) => r.id) }).toEqual({ band: fresh.band, card: fresh.card, rows: fresh.rows.map((r) => r.id) });
    });

for (const size of [{ width: 360, height: 740 }, { width: 390, height: 844 }])
  test(`at ${size.width} px and text 1.3, the not-final pill reads "Syncing", whole`, async ({ page }) => {
    await page.setViewportSize(size);
    await open(page, "funded", "1.3", "&hold=shielded_status");
    const pill = page.getByTestId("hero-sync");
    await expect(pill.locator(".hero-sync-text")).toHaveText("Syncing");
    const fit = await pill.evaluate((el) => {
      const text = el.querySelector<HTMLElement>(".hero-sync-text")!;
      const r = el.getBoundingClientRect();
      return { cut: text.scrollWidth > text.clientWidth + 0.5, inside: r.left >= 0 && r.right <= innerWidth };
    });
    expect(fit).toEqual({ cut: false, inside: true });
  });

test("a Dash-only wallet with nothing pending whose held Shielded and Platform read zero: its Dash row equals the total on every frame, never 0", async ({ page }) => {
  await page.addInitScript(() => {
    const w = window as unknown as { __dash: { dash: string; total: string | null }[] };
    w.__dash = [];
    const digits = (el: Element | null) => (el?.textContent ?? "").replace(/[^\d.]/g, "");
    const tick = () => {
      const a = document.querySelector('[data-testid="breakdown-core"] .breakdown-amount');
      const hero = document.querySelector('[data-testid="hero-amount"]');
      if (a) w.__dash.push({ dash: digits(a), total: hero && !hero.hasAttribute("data-settling") ? digits(hero.querySelector(".amount-number")) : null });
      requestAnimationFrame(tick);
    };
    requestAnimationFrame(tick);
  });
  await openPhone(page, "fiat-testnet-dash-settled", "light", "&hold=shielded_status&hold=platform_addresses");
  await page.getByTestId("hero-amount").waitFor();
  await expect(page.locator('[data-testid="hero-breakdown"] .breakdown-room')).toHaveCount(2);
  await release(page, "shielded_status");
  await release(page, "platform_addresses");
  await expect(page.getByTestId("breakdown-shielded")).toContainText(/0\b/);
  await expect(page.getByTestId("breakdown-platform")).toContainText(/0\b/);
  await settle(page);
  await expect(page.getByTestId("breakdown-core")).toContainText("30.19");
  // Its value is the total's value: one figure, one price.
  await expect(page.getByTestId("breakdown-core-fiat")).toHaveText((await page.getByTestId("hero-fiat").textContent()) ?? "");
  const seen = await page.evaluate(() => (window as unknown as { __dash: { dash: string; total: string | null }[] }).__dash);
  expect(seen.length).toBeGreaterThan(0);
  expect(seen.filter((f) => Number(f.dash) === 0), "a frame where Dash's row read zero").toEqual([]);
  expect(seen.filter((f) => f.total !== null && f.dash !== f.total), "a frame where Dash's row and the total differ").toEqual([]);
});

for (const c of [
  { what: "a zero row", scenario: "funded-shielded-zero", extra: "&hold=shielded_status", release: true, tap: "breakdown-shielded", pool: "shielded", says: /^0(\.0+)?/ },
  { what: "a \"—\" row", scenario: "funded", extra: "&fail=platform_addresses:none&hold=shielded_status", release: false, tap: "breakdown-platform", pool: "platform", says: /^—$/ },
])
  test(`tapping ${c.what} opens the balances sheet with that balance as its read says, and the total Home counts`, async ({ page }) => {
    await openPhone(page, c.scenario, "light", c.extra);
    await page.getByTestId("hero-amount").waitFor();
    if (c.release) {
      await expect(page.locator('[data-testid="hero-breakdown"] .breakdown-room')).toHaveCount(1);
      await release(page, "shielded_status");
    }
    await settle(page);
    const total = ((await page.getByTestId("hero-amount").textContent()) ?? "").replace(/[^\d.]/g, "");
    await page.getByTestId(c.tap).tap();
    const sheet = page.getByTestId("balance-info-sheet");
    await expect(sheet).toBeVisible();
    await expect(sheet.getByTestId(`exact-${c.pool}`).locator(".exact-amount")).toHaveText(c.says);
    await expect(sheet.getByTestId(`exact-${c.pool}`)).toHaveAttribute("aria-current", "true");
    const marks = await sheet.evaluate((el, pool) => {
      const look = (row: Element | null) => (row ? { weight: getComputedStyle(row.querySelector(".detail-label")!).fontWeight, colour: getComputedStyle(row.querySelector(".detail-label")!).color } : null);
      return {
        current: look(el.querySelector(`[data-testid="exact-${pool}"]`)),
        other: look(el.querySelector('.exact-balances > .detail-row:not([aria-current], [data-testid="exact-total"])')),
        total: look(el.querySelector('[data-testid="exact-total"]')),
      };
    }, c.pool);
    expect(Number(marks.total!.weight)).toBeGreaterThan(Number(marks.current!.weight));
    if (marks.other) {
      expect(marks.current!.weight).toBe(marks.other.weight);
      expect(marks.current!.colour).not.toBe(marks.other.colour);
    }
    expect(((await sheet.getByTestId("exact-total").locator(".exact-amount").textContent()) ?? "").replace(/[^\d.]/g, "")).toContain(total);
  });

/** The strip a short screen draws (under 720 px tall): its height, the card under it, and each chip's
 * box with the bars it shows. */
function chips(page: Page) {
  return page.evaluate(() => {
    const strip = document.querySelector<HTMLElement>('[data-testid="hero-breakdown"]')!;
    const box = (r: DOMRect) => ({ left: r.left, right: r.right, top: r.top, bottom: r.bottom, mid: r.top + r.height / 2 });
    return {
      height: strip.getBoundingClientRect().height,
      overflow: strip.scrollWidth - strip.clientWidth,
      card: document.querySelector('[data-testid="shortcut-card"]')!.getBoundingClientRect().top,
      chips: [...strip.querySelectorAll<HTMLElement>(".breakdown-cell")].map((c) => ({
        id: c.dataset.testid ?? "held",
        box: box(c.getBoundingClientRect()),
        bars: [...c.querySelectorAll(".breakdown-bar")].filter((b) => getComputedStyle(b).visibility === "visible").map((b) => b.getBoundingClientRect()).filter((r) => r.width > 0 && r.height > 0).map(box),
      })),
    };
  });
}

for (const size of [{ name: "SE", width: 375, height: 667 }, { name: "360×640", width: 360, height: 640 }])
  for (const scale of ["1", "1.3"])
    for (const first of ["shielded_status", "platform_addresses"] as const)
      test(`${size.name}, text ${scale}: the strip with both reading, then ${first === "shielded_status" ? "Shielded" : "Platform"} first, then every balance: the strip's height and the card as they were, nothing past its edge, each held chip one bar inside it on its centre line`, async ({ page }) => {
        await page.setViewportSize(size);
        await open(page, "funded", scale, "&hold=shielded_status&hold=platform_addresses");
        const looks = [await chips(page)];
        await release(page, first);
        await expect(page.getByTestId(first === "shielded_status" ? "breakdown-shielded" : "breakdown-platform")).toBeVisible();
        await settle(page);
        looks.push(await chips(page));
        await release(page, first === "shielded_status" ? "platform_addresses" : "shielded_status");
        await expect(page.locator('[data-testid="hero-breakdown"] .breakdown-room')).toHaveCount(0);
        await settle(page);
        looks.push(await chips(page));
        expect(looks[0].chips.map((c) => c.id)).toEqual(["breakdown-core", "held", "held"]);
        expect(looks[1].chips.filter((c) => c.id === "held")).toHaveLength(1);
        // At text 1 the strip is one line in every state; at 1.3 a read chip's caption may take two, so
        // the strip with balances held is never the taller.
        if (scale === "1") for (const [i, l] of looks.entries()) expect({ height: l.height, card: l.card }, `look ${i}`).toEqual({ height: 44, card: looks[2].card });
        else expect(looks[0].height).toBeLessThanOrEqual(looks[2].height + 0.01);
        for (const [i, l] of looks.entries()) {
          expect(l.overflow, `look ${i}: nothing past the strip's edge`).toBe(0);
          for (const c of l.chips.filter((x) => x.id === "held")) {
            expect(c.bars, `look ${i}: one bar`).toHaveLength(1);
            const [bar] = c.bars;
            expect(bar.left >= c.box.left && bar.right <= c.box.right && bar.top >= c.box.top && bar.bottom <= c.box.bottom, `look ${i}: bar inside its chip`).toBe(true);
            expect(Math.abs(bar.mid - c.box.mid), `look ${i}: bar on the chip's centre line`).toBeLessThanOrEqual(1);
          }
        }
      });
