import { expect, test, type Page } from "@playwright/test";
import { fixtureUrl } from "./helpers";

// Receive in a one-column window: while the Dash or Platform address loads, the card keeps the room its
// address line, button row and note take, so nothing in or under the card moves when the address and its
// code come. In two columns the card already stands as tall as the request beside it, and keeps no room.
const POOLS = {
  dash: { scenario: "fiat-testnet-dash-only", hold: "current_receive_address", card: "receive-card", loading: "receive-loading", qr: "receive-qr", address: "receive-address", toggle: null, formMoves: false },
  // The request form under Platform's card says why Create waits until the address is in, and drops that line
  // when it comes (on main too): blocks under the form move by that, and by nothing else.
  platform: { scenario: "funded", hold: "platform_receive_address", card: "platform-receive", loading: "platform-receive-loading", qr: "platform-receive-qr", address: "platform-receive-address", toggle: "platform-receive-toggle", formMoves: true },
} as const;
type Pool = (typeof POOLS)[keyof typeof POOLS];
const LANGS = ["en", "es", "pt-BR", "de", "fr", "it", "pl", "ru", "uk", "tr", "zh-Hans", "ja", "ko", "ar"];
const WIDTHS: number[] = [];
for (let w = 700; w <= 960; w += 20) WIDTHS.push(w);

/** From before Receive opens, every frame and every 8 ms: the card's height, and the top of the card's own blocks
 * and of every block in the page under the card's top; `held` until the address is let in. */
async function watch(page: Page, pool: Pool) {
  await page.evaluate(({ cardId, addressId }) => {
    const w = window as unknown as { __frames: { at: number; held: boolean; address: boolean; card: number; form: number; tops: Record<string, number> }[]; __released?: boolean };
    w.__frames = [];
    const read = () => {
      const card = document.querySelector(`[data-testid="${cardId}"]`);
      const page = document.querySelector('[data-testid="page-receive"]');
      if (!card || !page) return;
      const box = card.getBoundingClientRect();
      const tops: Record<string, number> = {};
      const at = (key: string, el: Element) => void (tops[key] = Math.round(el.getBoundingClientRect().top * 10) / 10);
      at("card-title", card.querySelector(".card-title")!);
      at("card-qr", card.querySelector(".receive-qr")!);
      for (const el of page.querySelectorAll("[data-testid]"))
        if (!card.contains(el) && el !== card && el.getBoundingClientRect().top > box.top) at(el.getAttribute("data-testid")!, el);
      const form = document.querySelector('[data-testid="request-form"]')?.getBoundingClientRect().height ?? 0;
      w.__frames.push({ at: performance.now(), held: !w.__released, address: !!card.querySelector(`[data-testid="${addressId}"]`), card: Math.round(box.height * 10) / 10, form: Math.round(form * 10) / 10, tops });
    };
    setInterval(read, 8);
    const loop = () => {
      read();
      requestAnimationFrame(loop);
    };
    requestAnimationFrame(loop);
  }, { cardId: pool.card, addressId: pool.address });
}
type Frame = { at: number; held: boolean; address: boolean; card: number; form: number; tops: Record<string, number> };
const frames = (page: Page) => page.evaluate(() => (window as unknown as { __frames: Frame[] }).__frames);

/** Opens Receive with the address held, from the card's first frame on, and lets the address and its code in. */
async function firstOpen(page: Page, pool: Pool, width: number, lang: string): Promise<Frame[]> {
  await page.setViewportSize({ width, height: 900 });
  await page.goto(fixtureUrl(pool.scenario, "light", `&lang=${lang}&hold=${pool.hold}`));
  await page.getByTestId("toolbar").waitFor();
  await watch(page, pool);
  await page.getByTestId("sidebar-receive").click();
  if (pool.toggle) await page.getByTestId(pool.toggle).click();
  await page.getByTestId(pool.loading).waitFor();
  // The request column under the card settles on its own as Receive opens (its Create reason, the empty list's
  // line), address or not: let the page stand still for 300 ms before the address comes.
  await expect
    .poll(() => frames(page).then((all) => {
      if (all.length === 0) return false;
      const last = all.at(-1)!;
      const recent = all.filter((f) => f.at >= last.at - 300);
      return all[0]!.at < last.at - 300 && new Set(recent.map((f) => JSON.stringify(f.tops))).size === 1;
    }), { timeout: 10_000 })
    .toBe(true);
  await page.evaluate((hold) => {
    (window as unknown as { __released: boolean }).__released = true;
    window.__dwFixture!.release(hold as never);
  }, pool.hold);
  await page.getByTestId(pool.qr).waitFor();
  await page.waitForTimeout(400);
  return frames(page);
}

/** The card, from its first loading frame; the blocks under it, from the settled loading frame before the address
 * comes: one height, and no top that moves (where the request form changes on its own, blocks under it move by
 * exactly that). */
function expectStill(all: Frame[], pool: Pool, label: string) {
  expect(all.some((f) => !f.address), `${label}: frames while loading`).toBe(true);
  expect(all.some((f) => f.address), `${label}: frames once in`).toBe(true);
  expect([...new Set(all.map((f) => f.card))], `${label}: card height`).toHaveLength(1);
  for (const key of ["card-title", "card-qr"]) expect([...new Set(all.map((f) => f.tops[key]))], `${label}: ${key} top`).toHaveLength(1);
  const fromSettled = all.slice(all.findLastIndex((f) => f.held));
  const settled = fromSettled[0]!;
  const formBottom = settled.tops["request-form"]! + settled.form;
  for (const key of Object.keys(settled.tops)) {
    const shift = (f: Frame) => (pool.formMoves && settled.tops[key]! >= formBottom ? f.form - settled.form : 0);
    const seen = [...new Set(fromSettled.filter((f) => key in f.tops).map((f) => Math.round((f.tops[key]! - shift(f)) * 10) / 10))];
    expect(seen, `${label}: ${key} top`).toHaveLength(1);
  }
}

/** The last window width (one px steps down from 1000) where Receive's columns stack into one. */
async function lastOneColumnWidth(page: Page) {
  await page.setViewportSize({ width: 1000, height: 900 });
  await page.goto(fixtureUrl("fiat-testnet-dash-only", "light"));
  await page.getByTestId("sidebar-receive").click();
  await page.getByTestId("receive-qr").waitFor();
  for (let w = 1000; w >= 900; w--) {
    await page.setViewportSize({ width: w, height: 900 });
    const cols = await page.locator(".receive-columns").evaluate((g) => getComputedStyle(g).gridTemplateColumns.split(" ").length);
    if (cols === 1) return w;
  }
  throw new Error("no one-column width above 900");
}

for (const [name, pool] of Object.entries(POOLS))
  for (const lang of LANGS)
    test(`${name}, one column (${lang}), 700–960 and the last one-column width: nothing in or under the card moves on the first open`, async ({ page }) => {
      test.setTimeout(5 * 60_000);
      const edge = await lastOneColumnWidth(page);
      for (const width of [...WIDTHS, edge]) expectStill(await firstOpen(page, pool, width, lang), pool, `${name} ${lang} ${width}`);
    });

test("two columns, from the first two-column width: a loading card keeps no room of its own", async ({ page }) => {
  test.setTimeout(120_000);
  const edge = await lastOneColumnWidth(page);
  for (const pool of Object.values(POOLS))
    for (const width of [edge + 1, 980, 1040, 1100, 1280]) {
      await page.setViewportSize({ width, height: 900 });
      await page.goto(fixtureUrl(pool.scenario, "light", `&hold=${pool.hold}`));
      await page.getByTestId("sidebar-receive").click();
      if (pool.toggle) await page.getByTestId(pool.toggle).click();
      await page.getByTestId(pool.loading).waitFor();
      expect(await page.locator(".receive-columns").evaluate((g) => getComputedStyle(g).gridTemplateColumns.split(" ").length), `${pool.card} ${width}`).toBe(2);
      expect(await page.getByTestId(pool.card).evaluate((el) => getComputedStyle(el, "::after").content), `${pool.card} ${width}`).toBe("none");
    }
});

test("an address that cannot be read: the card says so, and keeps no room for an address", async ({ page }) => {
  await page.setViewportSize({ width: 920, height: 900 });
  for (const pool of Object.values(POOLS)) {
    await page.goto(fixtureUrl(pool.scenario, "light", `&fail=${pool.hold}:none`));
    await page.getByTestId("sidebar-receive").click();
    if (pool.toggle) await page.getByTestId(pool.toggle).click();
    await expect(page.getByTestId(pool.card).getByRole("alert")).toBeVisible();
    expect(await page.getByTestId(pool.card).evaluate((el) => getComputedStyle(el, "::after").content), pool.card).toBe("none");
  }
});
