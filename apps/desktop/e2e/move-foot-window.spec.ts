import { expect, test, type Page } from "@playwright/test";
import { SHIPPED_LOCALES } from "../src/i18n/locales";
import { fixtureUrl, openTransfer, type TransferRoute } from "./helpers";

// A move between balances in the smallest window, and in the lowest one zooming leaves (#3409): its passphrase step stands whole in view under a review of any length
// (the slow-move line and the fee warning at once are the longest), in one place from its first frame on.

// A WebKit just started takes most of 30 s to get to the step.
test.slow();

const STEP = ["grant-sheet-submit", "grant-sheet-cancel"];
type Frame = { field: boolean; hidden: string[]; places: string };

/** Every frame that shows the passphrase step: whether its field and its buttons are whole on screen, nothing over them. */
const record = (page: Page) =>
  page.evaluate((ids) => {
    const w = window as unknown as { __step: Frame[]; __read: () => void };
    w.__step = [];
    w.__read = () => {
      const step = document.querySelector('[data-testid="grant-sheet"]');
      const field = step?.querySelector('input[type="password"]');
      if (step && field) {
        const view = step.closest(".sheet-body")!.getBoundingClientRect();
        const parts = [field, ...ids.map((id) => step.querySelector(`[data-testid="${id}"]`))];
        const hidden: string[] = [];
        const places = parts.map((el, i) => {
          const r = el?.getBoundingClientRect();
          const over = r && document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
          if (!el || !r || r.top < view.top - 0.5 || r.bottom > Math.min(view.bottom, innerHeight) + 0.5 || !over || !el.contains(over)) hidden.push(i === 0 ? "the field" : ids[i - 1]);
          return r ? Math.round(r.top) : null;
        });
        w.__step.push({ field: document.activeElement === field, hidden, places: places.join() });
      }
    };
    const frame = () => (w.__read(), requestAnimationFrame(frame));
    requestAnimationFrame(frame);
  }, STEP);
/** The frames so far, and last the step as it stands now: a busy WebKit may draw no frame for seconds. */
const frames = (page: Page) =>
  page.evaluate(() => {
    const w = window as unknown as { __step: Frame[]; __read: () => void };
    w.__read();
    return w.__step;
  });

const MOVES: [string, TransferRoute, string, string][] = [
  ["Dash to Shielded, with a fee warning", "coreToShielded", "0.001", "shielded-go"],
  ["Shielded to Dash, with the slow line and a fee warning", "shieldedToCore", "0.002", "shielded-go"],
  ["Dash to Platform", "coreToPlatform", "0.5", "platform-fund-go"],
  ["Platform to Dash", "platformToCore", "", "platform-move-go"],
];

async function review(page: Page, route: TransferRoute, amount: string, go: string) {
  await page.getByTestId("hero").waitFor();
  await openTransfer(page, route);
  if (amount) await page.getByTestId("transfer-amount").fill(amount);
  await page.getByTestId("transfer-continue").click();
  await expect(page.getByTestId(go)).toBeEnabled({ timeout: 15_000 });
}

for (const height of [600, 450]) for (const [name, route, amount, go] of MOVES) {
  test(`${name}, ${height} high: the passphrase, Authorize and Cancel stand in view, and never move`, async ({ page }) => {
    await page.setViewportSize({ width: 920, height });
    await page.goto(fixtureUrl("funded", "light"));
    await review(page, route, amount, go);
    if (route === "shieldedToCore") await expect(page.getByTestId("shielded-slow")).toBeVisible();
    if (route.includes("hielded")) await expect(page.getByTestId("shielded-fee-warning")).toBeVisible();
    await record(page);
    await page.getByTestId(go).click();
    await expect(page.getByTestId("grant-sheet").locator('input[type="password"]')).toBeFocused();
    // WebKit scrolls to a focused field some time later.
    await page.waitForTimeout(1200);
    const seen = await frames(page);
    expect(seen.length, "the step was read").toBeGreaterThan(0);
    expect([...new Set(seen.flatMap((f) => f.hidden))], "in some frame not whole on screen").toEqual([]);
    expect([...new Set(seen.map((f) => f.places))], "one place").toHaveLength(1);
    if (height === 450) await expect(page.locator(".sheet-body[data-above]"), "longer than its window").toHaveCount(1);
    // Cancel gives the review back, its own buttons in reach.
    await page.getByTestId("grant-sheet-cancel").click();
    await expect(page.getByTestId("grant-sheet")).toHaveCount(0);
    await expect(page.getByTestId(go)).toBeInViewport({ ratio: 1 });
    await expect(page.locator(".pinned-foot, .sheet-body[data-above]")).toHaveCount(0);
  });

  test(`${name}, ${height} high, a wallet without a passphrase: Confirm is in view, and nothing is asked`, async ({ page }) => {
    await page.setViewportSize({ width: 920, height });
    await page.addInitScript(() => {
      let fixture: typeof window.__dwFixture;
      Object.defineProperty(window, "__dwFixture", {
        configurable: true,
        get: () => fixture,
        set: (f: NonNullable<typeof window.__dwFixture>) => {
          f.world.lock = { ...f.world.lock, encrypted: false };
          fixture = f;
        },
      });
    });
    await page.goto(fixtureUrl("funded", "light"));
    await review(page, route, amount, go);
    // A review longer than the lowest window is scrolled to its button: it never stands over what it sends.
    if (height === 600) await expect(page.getByTestId(go)).toBeInViewport({ ratio: 1 });
    await page.getByTestId(go).scrollIntoViewIfNeeded();
    await record(page);
    await page.getByTestId(go).click();
    await expect(page.getByTestId(go)).toHaveCount(0, { timeout: 15_000 });
    expect(await frames(page), "no passphrase step").toEqual([]);
  });
}

// The languages with the longest words, and the one written from the right, on the longest review.
for (const height of [600, 450]) for (const { tag } of SHIPPED_LOCALES.filter((l) => ["de", "ru", "pl", "ar"].includes(l.tag)))
  test(`Shielded to Dash in ${tag}, ${height} high: the passphrase, Authorize and Cancel stand in view, with room for the review`, async ({ page }) => {
    const [, route, amount, go] = MOVES[1];
    await page.setViewportSize({ width: 920, height });
    await page.goto(fixtureUrl("funded", "light", `&lang=${tag}`));
    await review(page, route, amount, go);
    await page.getByTestId(go).click();
    await expect(page.getByTestId("grant-sheet").locator('input[type="password"]')).toBeFocused();
    await page.waitForTimeout(1200);
    await record(page);
    expect((await frames(page)).at(-1)!.hidden).toEqual([]);
    const { room, cut } = await page.locator(".pinned-foot").evaluate((el) => ({
      room: el.getBoundingClientRect().top - el.closest(".sheet-body")!.getBoundingClientRect().top,
      cut: [...el.querySelectorAll<HTMLElement>(".dash-button, label, p")].filter((e) => e.scrollWidth > e.clientWidth + 1 && !e.classList.contains("sr-only")).map((e) => e.textContent),
    }));
    if (height === 450) await expect(page.locator(".sheet-body[data-above]"), "longer than its window").toHaveCount(1);
    expect(room, "px of the review above the step").toBeGreaterThan(100);
    expect(cut, "words past their box").toEqual([]);
  });
