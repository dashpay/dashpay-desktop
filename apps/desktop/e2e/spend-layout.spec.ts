import { expect, test, type Locator, type Page } from "@playwright/test";
import { fixtureUrl } from "./helpers";

// Spend & buy across a change of layout (a tablet turned past the phone layout's width), and an ATM's
// whole address.

const WIDE = { width: 1280, height: 820 };
const NARROW = { width: 600, height: 900 };

async function open(page: Page) {
  await page.setViewportSize(WIDE);
  await page.goto(fixtureUrl("funded", "light", "&network=mainnet"));
  await expect(page.getByTestId("sidebar-explore")).toBeVisible();
}

const compact = async (page: Page) => (await page.locator("html").getAttribute("data-layout")) === "compact";

test("a gift card purchase open in Stores stays open as the layout changes to a phone's and back", async ({ page }) => {
  await open(page);
  await page.getByTestId("sidebar-explore").click();
  await page.getByTestId("explore-scope-all").click();
  await page.locator('[data-testid="explore-merchant-row"][data-gift-key="hudson market"]').click();
  const buy = page.getByTestId("explore-detail-pane").getByTestId("explore-buy-gift-card");
  const pane = page.getByTestId("gift-purchase-pane");
  await expect(pane.or(buy)).toBeVisible();
  if (!(await pane.isVisible())) await buy.click();
  await expect(pane).toBeVisible();
  await expect(pane).toHaveAttribute("aria-label", "Hudson Market");
  for (const size of [NARROW, WIDE, NARROW]) {
    await page.setViewportSize(size);
    await expect.poll(() => compact(page)).toBe(size === NARROW);
    await expect(pane, `${size.width} wide: the purchase is still open`).toBeVisible();
    await expect(pane).toHaveAttribute("aria-label", "Hudson Market");
  }
});

for (const size of [{ width: 1000, height: 620 }, { width: 920, height: 600 }])
  test(`in a ${size.width} × ${size.height} window a gift card purchase beside the list scrolls on its own, to its end`, async ({ page }) => {
    await open(page);
    await page.setViewportSize(size);
    await page.getByTestId("sidebar-explore").click();
    await page.getByTestId("explore-scope-all").click();
    const scroller = page.getByTestId("page-explore");
    // What a pane beside the list may take: the page's visible height, less its gap above and below.
    const room = (pane: Locator) =>
      pane.evaluate((el) => {
        const style = getComputedStyle(el);
        return { cap: parseFloat(style.maxHeight), fits: el.closest("main")!.clientHeight - 2 * parseFloat(style.top) };
      });
    const detail = await room(page.getByTestId("explore-detail-pane"));
    expect(detail.cap, "the merchant's detail is no taller than the page shows").toBeLessThanOrEqual(detail.fits);
    await page.locator('[data-testid="explore-merchant-row"][data-gift-key="hudson market"]').click();
    const buy = page.getByTestId("explore-detail-pane").getByTestId("explore-buy-gift-card");
    const pane = page.getByTestId("gift-purchase-pane");
    await expect(pane.or(buy)).toBeVisible();
    if (!(await pane.isVisible())) await buy.click();
    await expect(page.getByTestId("gift-quote-submit")).toBeVisible();
    // The list scrolled a little, most of it still below: the pane has stopped under the page's top.
    const LIST_AT = 200;
    await scroller.evaluate((el, top) => el.scrollTo(0, top), LIST_AT);
    const boxes = () =>
      pane.evaluate((el) => {
        const page = el.closest("main")!;
        const [p, m] = [el.getBoundingClientRect(), page.getBoundingClientRect()];
        return { above: p.top - m.top, below: m.bottom - p.bottom, hidden: el.scrollHeight - el.clientHeight, scrolled: el.scrollTop, list: page.scrollTop };
      });
    const before = await boxes();
    expect(before.above, "the whole pane is in the page's view: its top").toBeGreaterThanOrEqual(0);
    expect(before.below, "the whole pane is in the page's view: its end").toBeGreaterThanOrEqual(0);
    expect(before.hidden, "the purchase is taller than the pane").toBeGreaterThan(100);
    expect(before.list).toBe(LIST_AT);
    // The wheel over the pane moves the purchase, not the list.
    await pane.hover();
    await page.mouse.wheel(0, 100);
    await expect.poll(async () => (await boxes()).scrolled).toBe(100);
    expect((await boxes()).list).toBe(LIST_AT);
    // The purchase's last line is reached with the list where it was.
    const last = await pane.evaluate((el) => {
      el.scrollTo(0, el.scrollHeight);
      const end = el.lastElementChild!.getBoundingClientRect().bottom;
      return { inPane: el.getBoundingClientRect().bottom - end, inPage: el.closest("main")!.getBoundingClientRect().bottom - end };
    });
    expect(last.inPane, "the last line is inside the pane").toBeGreaterThanOrEqual(0);
    expect(last.inPage, "the last line is above the status bar").toBeGreaterThanOrEqual(0);
    expect((await boxes()).list).toBe(LIST_AT);
  });

test("an ATM's detail shows every line of its address, a kiosk on the second", async ({ page }) => {
  await open(page);
  await page.getByTestId("sidebar-explore").click();
  await page.getByTestId("explore-tabs").getByRole("tab", { name: "ATMs" }).click();
  await page.getByTestId("explore-atm-row").filter({ hasText: "Journal Square Market" }).click();
  const place = page.getByTestId("explore-atm-detail").getByTestId("explore-atm-place");
  await expect(place).toContainText("2 Journal Sq");
  await expect(place).toContainText("Kiosk 4");
  await expect(place).toContainText("Jersey City");
});

test("a gift card's QR, open for the cashier, is drawn again when the layout changes to a phone's", async ({ page }) => {
  // A whole purchase before the cashier view opens.
  test.slow();
  await open(page);
  await page.getByTestId("sidebar-settings").click();
  await page.getByRole("checkbox", { name: "Bitrefill", exact: true }).check();
  await page.getByTestId("sidebar-explore").click();
  if (await page.getByTestId("explore-my-cards-back").isVisible()) await page.getByTestId("explore-my-cards-back").click();
  await page.getByTestId("explore-scope-all").click();
  await page.getByTestId("explore-filters").click();
  await page.getByTestId("gift-country-select").click();
  await page.getByTestId("gift-country-select-DE").click();
  await page.getByTestId("explore-filter-apply").click();
  await page.locator('[data-testid="explore-merchant-row"][data-gift-key="amazon de"]').click();
  const buy = page.getByTestId("explore-detail-pane").getByTestId("explore-buy-gift-card");
  const pane = page.getByTestId("gift-purchase-pane");
  await expect(pane.or(buy)).toBeVisible();
  if (!(await pane.isVisible())) await buy.click();
  await page.getByTestId("gift-amount-2500").click();
  await page.getByTestId("gift-quote-submit").click();
  await page.getByTestId("bitrefill-guest-email-input").fill("guest@example.invalid");
  await page.getByTestId("bitrefill-guest-buy").click();
  await page.getByRole("button", { name: "Continue to Pay" }).click();
  await expect(page.getByTestId("pay-confirm")).toBeVisible();
  const passphrase = page.getByTestId("pay-confirm-passphrase");
  if (await passphrase.isVisible()) await passphrase.fill("demo");
  await page.getByTestId("pay-confirm-send").click();
  await expect(page.getByTestId("gift-redeem-code")).toHaveAttribute("data-format", "qr");
  await page.getByTestId("gift-redeem-code").click();
  // The cashier sheet's own QR, not the smaller one on the card under it.
  const qr = page.getByTestId("gift-cashier-sheet").getByTestId("gift-barcode-qr");
  await expect(qr).toBeVisible();
  await page.setViewportSize(NARROW);
  await expect.poll(() => compact(page)).toBe(true);
  // On a phone the cashier's QR is measured to its box: drawn as wide as the box allows (up to 360 px), short of it
  // only by the whole device pixels each module is drawn in; not left an empty box.
  await expect(qr).toBeVisible();
  const drawn = () =>
    qr.evaluate((svg) => {
      const box = svg.closest<HTMLElement>(".gift-barcode-box");
      const cap = Math.min(box?.clientWidth ?? 0, 360);
      const modules = Number(svg.getAttribute("viewBox")!.split(" ")[2]);
      const width = svg.getBoundingClientRect().width;
      return { inBox: box !== null, fits: width <= cap + 0.5, short: cap - width < modules / devicePixelRatio };
    });
  await expect.poll(drawn).toEqual({ inBox: true, fits: true, short: true });
});

for (const [from, to] of [[1, 0], [0, 1]] as const)
  test(`a merchant's detail stays open when a newer directory drops its one place, or brings it back (${from} → ${to})`, async ({ page }) => {
    await open(page);
    // A directory from an earlier run is on disk; this run's check is still out.
    await page.evaluate((from) => {
      const f = window.__dwFixture!;
      f.world.exploreDownloadedAt = Date.UTC(2026, 10, 1);
      if (from === 0) f.world.explorePlaceless = ["f-dentist"];
      (window as unknown as { __check: () => void }).__check = f.hold("explore_sync");
    }, from);
    await page.getByTestId("sidebar-explore").click();
    await page.getByTestId("explore-scope-all").click();
    await page.getByTestId("explore-merchant-row").filter({ hasText: "Midtown Dental Studio" }).first().click();
    const detail = page.getByTestId("explore-detail-pane").getByTestId("explore-detail");
    await expect(detail).toContainText("Midtown Dental Studio");
    const places = detail.locator(".explore-location-row");
    await expect(places).toHaveCount(from);
    await page.evaluate((to) => {
      window.__dwFixture!.world.explorePlaceless = to === 0 ? ["f-dentist"] : [];
      (window as unknown as { __check: () => void }).__check();
    }, to);
    await expect(places).toHaveCount(to);
    await expect(detail).toContainText("Midtown Dental Studio");
  });
