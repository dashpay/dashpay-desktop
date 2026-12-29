import { expect, test, type Locator, type Page } from "./base";
import { openPhone, settle } from "./phone";

// Each takes 20 to 30 s on a loaded runner: the slow budget, not the 30 s default.
test.slow();

// Who is paid in a review of rows on a phone: the Shielded route's review and an unfinished two-step payment's sheet.
// The address is whole and on one line at a phone's text sizes: its type steps down to its room; it is never wrapped,
// chunked or elided. A Dash address is at most 34 characters.

const ADDRESS = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";
const os = (name: string) => (name.startsWith("android") ? "android" : "ios");

async function oneWholeLine(row: Locator, address: string) {
  const line = row.locator(".address-line");
  await expect(line).toHaveText(address);
  await expect(line.locator(".address-line-head"), "no cut drawn over who is paid").not.toHaveAttribute("data-cut");
  const m = await line.evaluate((el) => {
    const r = document.createRange();
    r.selectNodeContents(el);
    const half = parseFloat(getComputedStyle(el).fontSize) / 2;
    const bottoms: number[] = [];
    for (const b of r.getClientRects()) if (b.width > 0 && !bottoms.some((y) => Math.abs(y - b.bottom) < half)) bottoms.push(b.bottom);
    const text = r.getBoundingClientRect();
    const value = el.closest(".detail-value")!.getBoundingClientRect();
    return { lines: bottoms.length, inside: text.left >= value.left - 0.5 && text.right <= value.right + 0.5 };
  });
  expect(m.lines, "one line").toBe(1);
  expect(m.inside, "within its value, nothing cut").toBe(true);
  // As main: the label on its own line, the address across the card's width, never under 13 px.
  const stacked = await line.evaluate((el) => {
    const row = el.closest(".detail-row")!;
    const label = row.querySelector(".detail-label")!.getBoundingClientRect();
    const value = row.querySelector(".detail-value")!.getBoundingClientRect();
    return { size: parseFloat(getComputedStyle(el).fontSize), over: label.bottom <= value.top + 0.5 };
  });
  expect(stacked.size, "the address's type").toBeGreaterThanOrEqual(13);
  expect(stacked.over, "the label over the address").toBe(true);
}

async function openRouteReview(page: Page, project: string, width: number, height: number, scale: number) {
  await page.setViewportSize({ width, height });
  await openPhone(page, "fiat-testnet-dashpay", "light", scale === 1 ? "" : `&textScale=${scale}`, os(project));
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await page.getByTestId("pay-from-fold").tap();
  await page.getByTestId("pay-from-fold-sheet").waitFor();
  await page.getByText("Shielded balance", { exact: true }).first().tap();
  await page.getByTestId("pay-address").fill(ADDRESS);
  await page.getByTestId("pay-amount").tap();
  for (const k of "0.1") await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
  await expect(page.getByTestId("pay-continue")).toBeEnabled({ timeout: 15_000 });
  await page.getByTestId("pay-continue").tap();
  await expect(page.getByTestId("pay-route-sheet")).toBeVisible();
  await settle(page);
}

for (const scale of [1, 1.3])
  for (const [width, height] of [[390, 844], [360, 740]] as const) {
    test(`on a ${width} × ${height} phone at text ${scale}, the Shielded route's review writes who is paid whole on one line`, async ({ page }, info) => {
      await openRouteReview(page, info.project.name, width, height, scale);
      await oneWholeLine(page.getByTestId("pay-route-confirm-to"), ADDRESS);
    });

    test(`on a ${width} × ${height} phone at text ${scale}, an unfinished payment's sheet writes who is paid whole on one line`, async ({ page }, info) => {
      await page.setViewportSize({ width, height });
      await openPhone(page, "two-step-ready", "light", scale === 1 ? "" : `&textScale=${scale}`, os(info.project.name));
      const recipient = await page.evaluate(() => Object.values(window.__dwFixture!.world.sendRoutes!)[0][0].recipient);
      await page.locator('[data-txid="route:route-1"]').tap();
      const sheet = page.getByTestId("route-sheet");
      await expect(sheet.getByTestId("route-sheet-to")).toBeVisible();
      await settle(page);
      await oneWholeLine(sheet.getByTestId("route-sheet-to"), recipient);
    });
  }
