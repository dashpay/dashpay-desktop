import { expect, test, type Page } from "./base";
import { openPhone, settle } from "./phone";

// Home's header on a phone: the action card laps over the band's foot and never covers the hero
// (the balance, its fiat line, the pending caption, the balances, the sync line), whatever pools
// show and however large the text; what follows the card starts one gap below it.

const SIZES = [
  { name: "390", os: "ios", project: "iphone-webkit", width: 390, height: 844, extra: "&safeTop=47&safeBottom=34" },
  { name: "SE", os: "ios", project: "iphone-webkit", width: 375, height: 667, extra: "&safeTop=20" },
  { name: "360", os: "android", project: "android-chromium", width: 360, height: 780, extra: "&safeTop=24" },
  { name: "390 large text", os: "ios", project: "iphone-webkit", width: 390, height: 844, extra: "&safeTop=47&safeBottom=34&textScale=1.3" },
] as const;

const POOLS = [
  { name: "no money, no history", scenario: "empty-activity" },
  { name: "Dash only", scenario: "fiat-testnet-dash-only" },
  { name: "Shielded and Platform", scenario: "empty" },
  { name: "all three", scenario: "fiat" },
] as const;

const HERO = '[data-testid="hero-amount"], [data-testid="hero-fiat-row"], [data-testid="hero-pending"], [data-testid="hero-breakdown"], [data-testid="hero-sync"]';
const NEXT = '[data-testid="home-notices"] > *, .page-overview .page-column > :not(.transfer-sheet):not(:empty)';

/** The header's geometry once it holds still: the History heading drawn, every font it waits for
 * in (a weight Inter loads only when text first uses it shifts the text when it lands), and two
 * frames apart measuring the same. */
async function header(page: Page) {
  await page.getByTestId("shortcut-card").waitFor();
  await expect(page.getByTestId("hero-amount")).toBeVisible();
  await page.locator(".page-overview .history-title").first().waitFor();
  let last = "";
  for (let i = 0; i < 20; i++) {
    await page.evaluate(async () => {
      await document.fonts.ready;
      await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
    });
    const now = JSON.stringify(await measure(page));
    if (now === last) break;
    last = now;
  }
  return measure(page);
}

function measure(page: Page) {
  return page.evaluate(
    ({ hero, next }) => {
      const box = (el: Element | Range) => {
        const r = el.getBoundingClientRect();
        return { top: r.top, bottom: r.bottom, height: r.height };
      };
      const card = box(document.querySelector('[data-testid="shortcut-card"]')!);
      const parts = [...document.querySelectorAll(hero)].filter((e) => (e as HTMLElement).offsetParent !== null).map((e) => ({ id: e.getAttribute("data-testid")!, ...box(e) }));
      // A heading counts from its text, which sits inside its box.
      const visible = (el: Element) => {
        const title = el.classList.contains("history-header") ? el.querySelector(".history-title") : null;
        if (!title) return box(el);
        const range = document.createRange();
        range.selectNodeContents(title);
        return box(range);
      };
      const after = [...document.querySelectorAll(next)].map(visible).filter((b) => b.height > 0 && b.top >= card.top).sort((a, b) => a.top - b.top)[0];
      return { card, parts, gap: after ? after.top - card.bottom : null };
    },
    { hero: HERO, next: NEXT },
  );
}

for (const size of SIZES)
  for (const pools of POOLS)
    test(`${size.name}, ${pools.name}: the action card covers nothing of the hero, and what follows it starts a gap below`, async ({ page }, info) => {
      test.skip(info.project.name !== size.project);
      await page.setViewportSize({ width: size.width, height: size.height });
      for (const theme of ["light", "dark"] as const) {
        await openPhone(page, pools.scenario, theme, size.extra, size.os);
        await settle(page);
        await expect(page.getByTestId("hero-amount")).not.toHaveAttribute("data-settling");
        const { card, parts, gap } = await header(page);
        expect(parts.map((p) => p.id)).toContain("hero-amount");
        for (const p of parts) expect(p.bottom, `${theme}: ${p.id} ends above the card`).toBeLessThanOrEqual(card.top + 0.5);
        expect(gap, `${theme}: the gap after the card`).not.toBeNull();
        expect(gap!, `${theme}: the gap after the card`).toBeGreaterThanOrEqual(12);
      }
    });

test("a pool that appears while Home is open moves nothing in the hero", async ({ page }, info) => {
  test.skip(info.project.name !== "iphone-webkit");
  await openPhone(page, "fiat-testnet-dash-only", "light", "&safeTop=47&safeBottom=34");
  await settle(page);
  const before = await header(page);
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    f.world.pending.shielded!.balance = "125000000000";
    f.emit({ kind: "platform", network: "testnet", walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } } as never);
  });
  await expect(page.getByTestId("breakdown-shielded")).toBeVisible();
  await settle(page);
  const after = await header(page);
  for (const id of ["hero-amount", "hero-fiat-row"]) expect(after.parts.find((p) => p.id === id)?.top, id).toBe(before.parts.find((p) => p.id === id)?.top);
  for (const p of after.parts) expect(p.bottom, p.id).toBeLessThanOrEqual(after.card.top + 0.5);
});

test("the first payment moves nothing under the balance: an empty wallet keeps the line its price and pending take", async ({ page }, info) => {
  test.skip(info.project.name === "iphone-chromium");
  const os = info.project.name === "android-chromium" ? "android" : "ios";
  await openPhone(page, "empty-activity", "light", "&safeTop=47&safeBottom=34", os);
  await settle(page);
  const empty = await header(page);
  // The same wallet once paid: a price and "0.20 pending" under the balance, Dash alone.
  await openPhone(page, "fiat-testnet-dash-only", "light", "&safeTop=47&safeBottom=34", os);
  await settle(page);
  await expect(page.getByTestId("hero-pending")).toBeVisible();
  await expect(page.getByTestId("hero-fiat-row")).toBeVisible();
  const paid = await header(page);
  expect(paid.card.top).toBe(empty.card.top);
});
