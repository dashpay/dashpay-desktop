import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { expect, test, type Page } from "./base";
import { stubMapTiles, THEMES, type Theme } from "../helpers";
import { fromMore, horizontalOverflow, openPhone, settle } from "./phone";

// Spend & buy on a phone: the directory (no question), Stores with its map over the list, a pin
// opening its merchant, filters, ATMs with their map, Buy Dash, and gift cards as merchants in Stores,
// each checked for sideways overflow. The map's tiles are stubbed (helpers.ts `stubMapTiles`;
// DW_LIVE_TILES=1 loads the real ones for screenshots). DW_EXPLORE_SHOTS=<dir> writes
// <dir>/<theme>/NN-name-<width>.png from the WebKit and Android projects.

const OUT = process.env.DW_EXPLORE_SHOTS;

async function shot(page: Page, theme: Theme, name: string, project: string) {
  await settle(page);
  expect.soft(await horizontalOverflow(page), name).toEqual([]);
  if (!OUT || project === "iphone-chromium") return;
  const dir = join(OUT, theme);
  mkdirSync(dir, { recursive: true });
  await page.screenshot({ path: join(dir, `${name}-${page.viewportSize()!.width}.png`) });
}

async function openExplore(page: Page, theme: Theme, network = "mainnet") {
  await stubMapTiles(page);
  await openPhone(page, "funded", theme, `&network=${network}`);
  await fromMore(page, "explore-spend");
  await page.getByTestId("page-explore").waitFor();
}

/** Stores, ATMs or Buy Dash: each a screen of its own, opened from the money sheet. */
async function tabTo(page: Page, name: "Stores" | "ATMs" | "Buy Dash") {
  await page.getByTestId("tab-money").tap();
  await page.getByTestId({ Stores: "money-stores", ATMs: "money-atms", "Buy Dash": "money-buy" }[name]).tap();
  await expect(page.getByTestId("compact-title")).toHaveText(name);
}

async function chooseNewYork(page: Page, bar: string) {
  await page.getByTestId(bar).tap();
  await page.getByTestId("explore-place-input").fill("New");
  await page.getByTestId("explore-place-results").getByRole("button", { name: "New York, New York" }).tap();
}

for (const theme of THEMES) {
  test(`Where to Spend on a phone (${theme})`, async ({ page }, info) => {
    const p = info.project.name;
    await openExplore(page, theme);
    await expect(page.getByTestId("explore-agree")).toHaveCount(0);
    await expect(page.getByTestId("explore-scope-nearby")).toHaveAttribute("aria-pressed", "true");
    await page.getByTestId("explore-need-place").waitFor();
    await shot(page, theme, "02-need-place", p);
    await page.getByTestId("explore-location").tap();
    await page.getByTestId("explore-place-input").fill("New");
    await page.getByTestId("explore-place-results").getByRole("button", { name: "New York, New York" }).waitFor();
    await shot(page, theme, "03-place-sheet", p);
    await page.getByTestId("explore-place-results").getByRole("button", { name: "New York, New York" }).tap();
    await expect(page.getByTestId("explore-merchant-row").first()).toBeVisible();
    // No split view on a phone: the map over the list, and a row or a pin opens the merchant in a sheet.
    await expect(page.getByTestId("explore-detail-pane")).toHaveCount(0);
    await expect(page.getByTestId("explore-map")).toHaveAttribute("data-state", "ready");
    await expect(page.locator('[data-testid="explore-map-pin"], [data-testid="explore-map-group"]').first()).toBeVisible();
    await shot(page, theme, "04-nearby", p);
    await page.locator('[data-testid="explore-map-pin"][aria-label="Paragon Cinemas"]').tap();
    await expect(page.getByTestId("explore-merchant-sheet")).toContainText("Paragon Cinemas");
    await page.getByTestId("explore-merchant-sheet").getByRole("button", { name: "Close" }).first().tap();
    await expect(page.getByTestId("explore-merchant-sheet")).toHaveCount(0);
    // A merchant sold by gift card opens its purchase from its pin as from its row, its places
    // under it.
    await page.locator('[data-testid="explore-map-pin"][aria-label="Hudson Market"]').tap();
    const buying = page.getByTestId("gift-purchase-pane");
    await expect(buying).toBeVisible();
    await expect(buying.getByTestId("gift-merchant-places").getByTestId("explore-locations")).toContainText("250 W 57th St");
    await shot(page, theme, "05-merchant", p);
    await page.getByTestId("compact-back").tap();
    await page.locator('[data-testid="explore-merchant-row"]', { hasText: "Hudson Market" }).tap();
    await expect(buying).toBeVisible();
    await page.getByTestId("compact-back").tap();
    await expect(buying).toHaveCount(0);
    // A merchant paid in Dash opens its card: every place named, the action flush with the sheet's
    // foot (nothing scrolls past under it), nothing wider than the screen.
    await page.locator('[data-testid="explore-merchant-row"]', { hasText: "Slice of Liberty" }).tap();
    const sheet = page.getByTestId("explore-merchant-sheet");
    await expect(sheet.getByTestId("explore-detail")).toBeVisible();
    for (const street of await sheet.locator(".explore-location-address > :first-child").allInnerTexts()) expect(street.trim()).not.toBe("");
    await expect(sheet.locator(".explore-location-address > :first-child").filter({ hasText: "Slice of Liberty" })).toHaveCount(3);
    const body = sheet.locator(".sheet-body");
    const gapUnderAction = () =>
      body.evaluate((el) => {
        el.scrollTo(0, el.scrollHeight);
        const cta = el.querySelector(".explore-detail-cta")!.getBoundingClientRect();
        return Math.abs(el.getBoundingClientRect().bottom - cta.bottom);
      });
    // Measured once the sheet has slid in.
    await expect.poll(gapUnderAction).toBeLessThanOrEqual(1);
    expect(await body.evaluate((el) => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(0);
    await shot(page, theme, "05b-dash-merchant", p);
    await sheet.getByRole("button", { name: "Close" }).first().tap();
    await expect(sheet).toHaveCount(0);
    await page.getByTestId("explore-filters").tap();
    await page.getByTestId("explore-filter-sheet").waitFor();
    await shot(page, theme, "06-filters", p);
    await page.getByTestId("explore-filter-payment").getByRole("button", { name: "Pay with Dash" }).tap();
    await page.getByTestId("explore-filter-apply").tap();
    await expect(page.getByTestId("explore-merchant-row").filter({ hasText: "Hudson Market" })).toHaveCount(0);
    await page.getByTestId("explore-scope-online").tap();
    await expect(page.getByTestId("explore-merchant-row").filter({ hasText: "Cloudline VPN" })).toBeVisible();
    await shot(page, theme, "07-online", p);
  });

  test(`ATMs, Buy Dash and Gift cards on a phone (${theme})`, async ({ page }, info) => {
    const p = info.project.name;
    await openExplore(page, theme);
    await tabTo(page, "ATMs");
    await page.getByTestId("explore-footer").waitFor();
    await chooseNewYork(page, "explore-atm-location");
    await expect(page.getByTestId("explore-atm-row").first()).toBeVisible();
    await expect(page.getByTestId("explore-atm-map")).toHaveAttribute("data-state", "ready");
    await shot(page, theme, "08-atms", p);
    await page.getByTestId("explore-atm-row").first().tap();
    await expect(page.getByTestId("explore-atm-sheet")).toBeVisible();
    await shot(page, theme, "09-atm", p);
    await page.getByTestId("explore-atm-sheet").getByRole("button", { name: "Close" }).first().tap();
    await tabTo(page, "Buy Dash");
    // Swap is beside Buy Dash on a phone, not inside it.
    await expect(page.getByTestId("explore-buy-swap")).toHaveCount(0);
    await shot(page, theme, "10-buy", p);
    await expect(page.getByTestId("explore-buy")).not.toContainText("Opening one copies");
    // No tabs on a phone: each product is a screen of its own.
    await expect(page.getByTestId("explore-tabs")).toBeHidden();
    await tabTo(page, "Stores");
    await page.getByTestId("explore-scope-all").tap();
    const corner = page.locator('[data-testid="explore-merchant-row"][data-gift-key="corner roast coffee"]');
    await expect(corner).toContainText("Gift card");
    await expect(corner).toContainText("Save 6.5%");
    await shot(page, theme, "11-stores-all", p);
    await corner.tap();
    await expect(page.getByTestId("gift-purchase-pane")).toBeVisible();
    await expect(page.getByTestId("explore-tabs")).toBeHidden();
    await shot(page, theme, "12-gift-buy", p);
    await page.getByTestId("compact-back").tap();
    await page.getByTestId("explore-my-cards").tap();
    await expect(page.getByTestId("gift-orders-empty")).toBeVisible();
    await shot(page, theme, "13-my-gift-cards", p);
    await page.getByTestId("compact-back").tap();
    await expect(page.getByTestId("explore-merchants")).toBeVisible();
  });
}

test("the money sheet has one Stores tile, and it opens the one list", async ({ page }) => {
  await stubMapTiles(page);
  await openPhone(page, "funded", "light", "&network=mainnet");
  await page.getByTestId("tab-money").tap();
  await expect(page.getByTestId("money-giftCards")).toHaveCount(0);
  await page.getByTestId("money-stores").tap();
  await page.getByTestId("page-explore").waitFor();
  await expect(page.getByTestId("compact-title")).toHaveText("Stores");
  await page.getByTestId("explore-scope-all").tap();
  await expect(page.locator('[data-testid="explore-merchant-row"][data-gift-key="corner roast coffee"]')).toBeVisible();
});

test("testnet's Buy Dash shows the faucet on a phone", async ({ page }, info) => {
  await openExplore(page, "dark", "testnet");
  await tabTo(page, "Buy Dash");
  await expect(page.getByTestId("explore-buy-faucet")).toBeVisible();
  await shot(page, "dark", "14-buy-testnet", info.project.name);
});

// OSMF's attribution guidelines: the credit shows when the map opens, may fold to its ⓘ after five
// seconds or at the first touch of the map, and needn't show in full again in the same run.
test("the map's credit shows, then folds to its ⓘ by itself, in the app's colours", async ({ page }) => {
  await openExplore(page, "dark");
  await chooseNewYork(page, "explore-location");
  await expect(page.getByTestId("explore-map")).toHaveAttribute("data-state", "ready");
  const credit = page.getByTestId("explore-map").locator(".maplibregl-ctrl-attrib");
  await expect(credit).toHaveClass(/maplibregl-compact-show/);
  await expect(credit).toContainText("OpenStreetMap");
  const background = await credit.evaluate((el) => getComputedStyle(el).backgroundColor);
  expect(background).not.toMatch(/^rgba?\(255, 255, 255/);
  await expect(credit).not.toHaveClass(/maplibregl-compact-show/, { timeout: 8_000 });
  // Folded, its ⓘ opens it again.
  await credit.locator(".maplibregl-ctrl-attrib-button").tap();
  await expect(credit).toHaveClass(/maplibregl-compact-show/);
  // The next map in this run starts folded.
  await tabTo(page, "ATMs");
  await tabTo(page, "Stores");
  await expect(page.getByTestId("explore-map")).toHaveAttribute("data-state", "ready");
  await expect(page.getByTestId("explore-map").locator(".maplibregl-ctrl-attrib")).toHaveClass(/maplibregl-compact(?!-)/);
  await expect(page.getByTestId("explore-map").locator(".maplibregl-ctrl-attrib")).not.toHaveClass(/maplibregl-compact-show/);
});

// The chosen place is the origin of the list, the count and the map: a place far from every ATM
// says none is near and shows the nearest beyond, each with its distance, instead of a count of
// every ATM anywhere beside the place's name.
test("ATMs near a place far from all of them: none near, the nearest beyond, the count for the place", async ({ page }) => {
  await openExplore(page, "light");
  await tabTo(page, "ATMs");
  await page.getByTestId("explore-footer").waitFor();
  await page.getByTestId("explore-atm-location").tap();
  await page.getByTestId("explore-place-input").fill("Chic");
  await page.getByTestId("explore-place-results").getByRole("button", { name: "Chicago, Illinois" }).tap();
  await expect(page.getByTestId("explore-atm-location")).toContainText("Chicago, Illinois");
  await expect(page.getByTestId("explore-atm-location")).toContainText("0 ATMs");
  // One line, no heading over it ("Nothing here yet" said nothing the line does not).
  await expect(page.getByTestId("explore-atms-empty")).toHaveText(/^No ATMs within \d+ (mi|km)\.$/);
  await expect(page.getByTestId("explore-atms-empty").getByRole("heading")).toHaveCount(0);
  const nearest = page.getByTestId("explore-atms-nearest").getByTestId("explore-atm-row");
  await expect(nearest.first()).toBeVisible();
  expect(await nearest.count()).toBeLessThanOrEqual(3);
  // Hundreds of miles (or km) away, and said so on each row.
  await expect(nearest.first().locator(".explore-row-distance")).toHaveText(/^\d[\d,]{2,} (mi|km)$/);
  // Back near New York: ATMs there, counted for New York.
  await chooseNewYork(page, "explore-atm-location");
  await expect(page.getByTestId("explore-atms-empty")).toHaveCount(0);
  await expect(page.getByTestId("explore-atm-row").first()).toBeVisible();
});

test("searching Nearby on a phone shows every nearby location of a gift card merchant", async ({ page }) => {
  await openExplore(page, "light");
  await chooseNewYork(page, "explore-location");
  await expect(page.getByTestId("explore-merchant-row").first()).toBeVisible();
  await page.getByTestId("explore-search").fill("hudson");
  const rows = page.getByTestId("explore-merchant-row");
  await expect(rows).toHaveCount(3);
  await expect(page.getByTestId("explore-location-count")).toHaveText("3 locations");
  await expect(rows.nth(0)).toContainText("250 W 57th St");
  await expect(rows.nth(1)).toContainText("405 Broadway");
  await expect(rows.nth(2)).toContainText("1 Journal Sq");
  expect(await horizontalOverflow(page)).toEqual([]);
  await rows.nth(1).tap();
  const buying = page.getByTestId("gift-purchase-pane");
  await expect(buying).toBeVisible();
  await expect(buying.getByTestId("explore-locations").locator("li").first()).toContainText("405 Broadway");
});
