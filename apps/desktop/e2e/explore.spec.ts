import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { expect, test, type Page } from "@playwright/test";
import { fixtureUrl, fontsReady, stubMapTiles, THEMES, trackPageErrors, type Theme } from "./helpers";

// Spend & buy in a window: the directory's download (it starts by itself), Stores with its map and
// detail pane, ATMs, Buy Dash and Gift cards, all on the fixture's directory. The map's tiles are
// stubbed (helpers.ts `stubMapTiles`): the pins and the selection are the app's own.

const calls = (page: Page) => page.evaluate(() => window.__dwFixture!.calls);
const pin = (page: Page, name: string) => page.locator(`[data-testid="explore-map-pin"][aria-label="${name}"]`);

test.beforeEach(async ({ page }) => stubMapTiles(page));

async function openExplore(page: Page, theme: Theme = "light", network = "mainnet") {
  await page.goto(fixtureUrl("funded", theme, `&network=${network}`));
  await page.getByTestId("sidebar-explore").click();
  await expect(page.getByTestId("page-explore")).toBeVisible();
}

/** The directory downloads by itself when Explore opens: no question, no button. */
async function download(page: Page) {
  await expect(page.getByTestId("explore-footer")).toBeVisible();
  await expect(page.getByTestId("explore-agree")).toHaveCount(0);
  expect(await calls(page)).toContain("explore_sync");
}

async function near(page: Page, text: string, label: string) {
  await page.getByTestId("explore-location").click();
  await page.getByTestId("explore-place-input").fill(text);
  await page.getByTestId("explore-place-results").getByRole("button", { name: label }).click();
  await expect(page.getByTestId("explore-place-sheet")).toHaveCount(0);
}

for (const theme of THEMES) {
  test(`Where to Spend downloads only after consent, then lists merchants nearest first (${theme})`, async ({ page }) => {
    const errors = trackPageErrors(page);
    await openExplore(page, theme);
    await expect(page.getByTestId("explore-tabs").getByRole("tab", { name: "Stores" })).toHaveAttribute("aria-selected", "true");
    await download(page);
    await expect(page.getByTestId("explore-scope-all")).toHaveAttribute("aria-pressed", "true");
    await expect(page.getByTestId("explore-need-place")).toHaveCount(0);
    await page.getByTestId("explore-privacy").click();
    // Who Spend & buy contacts, by name, and what they learn; no host names.
    const privacy = page.getByTestId("explore-privacy-sheet");
    for (const who of ["Google Firebase", "CTX", "PiggyCards", "Bitrefill", "CardsRelay", "NEAR Intents", "Maya Protocol", "OpenFreeMap", "IP address"]) await expect(privacy).toContainText(who);
    await expect(privacy).not.toContainText("googleapis.com");
    await expect(privacy.locator(".explore-privacy-lines > p")).toHaveCount(5);
    // The directory's own logos come from three hosts whatever the gift card settings: all named first.
    await expect(privacy.locator(".explore-privacy-lines > p").first()).toHaveText("Store list: Google Firebase. Logos: Google, CTX and PiggyCards. Each sees your IP address.");
    await page.keyboard.press("Escape");
    await page.getByTestId("explore-scope-nearby").click();
    await expect(page.getByTestId("explore-need-place")).toBeVisible();
    await near(page, "Hobo", "Hoboken, New Jersey");
    await expect(page.getByTestId("explore-location")).toContainText("Hoboken, New Jersey");
    const rows = page.getByTestId("explore-merchant-row");
    await expect(rows.first()).toContainText("Ironside Hardware");
    await expect(rows.first()).toContainText("Gift card");
    // No provider that is on sells its cards here: the directory's 2.8% is not offered as a saving.
    await expect(rows.first()).not.toContainText("Save");
    await expect(page.getByTestId("explore-detail-name")).toHaveText("Ironside Hardware");
    await rows.filter({ hasText: "Taqueria Sol" }).click();
    await expect(page.getByTestId("explore-detail-name")).toHaveText("Taqueria Sol");
    await expect(page.getByTestId("explore-detail")).toContainText("Dash accepted");
    await expect(page.getByTestId("explore-detail-actions-call")).toBeVisible();
    await expect(page.getByTestId("explore-detail-actions-website")).toHaveCount(0);
    // The map: a pin per listed place, the chosen one marked; a pin chooses its row.
    await expect(page.getByTestId("explore-map")).toHaveAttribute("data-state", "ready");
    await expect(pin(page, "Taqueria Sol")).toHaveAttribute("aria-current", "true");
    await pin(page, "Ironside Hardware").click();
    await expect(page.getByTestId("explore-detail-name")).toHaveText("Ironside Hardware");
    await expect(rows.filter({ hasText: "Ironside Hardware" })).toHaveAttribute("aria-current", "true");
    expect(errors).toEqual([]);
  });
}

test("search, scope and filters narrow the list, and a PiggyCards merchant offers its sign-in", async ({ page }) => {
  await openExplore(page);
  await download(page);
  await near(page, "10012", "New York, New York");
  await page.getByTestId("explore-search").fill("bean");
  await expect(page.getByTestId("explore-merchant-row")).toHaveCount(1);
  await expect(page.getByTestId("explore-location-count")).toHaveText("1 merchant");
  await page.getByTestId("explore-search").fill("");
  await page.getByTestId("explore-scope-online").click();
  await expect(page.getByTestId("explore-location")).toHaveCount(0);
  await expect(page.getByTestId("explore-merchant-row").filter({ hasText: "Cloudline VPN" })).toBeVisible();
  await expect(page.getByTestId("explore-merchant-row").filter({ hasText: "Taqueria Sol" })).toHaveCount(0);
  await page.getByTestId("explore-filters").click();
  await page.getByTestId("explore-filter-payment").getByRole("button", { name: "Gift card" }).click();
  await page.getByTestId("explore-filter-sort").getByRole("button", { name: "Discount" }).click();
  await page.getByTestId("explore-filter-apply").click();
  await expect(page.getByTestId("explore-filters")).toContainText("2");
  // First the best saving that can be had here (CTX's), not the directory's 8% for PiggyCards, which
  // lists its cards to its account holders only.
  await expect(page.getByTestId("explore-merchant-row").first()).toContainText("Corner Roast Coffee");
  await expect(page.getByTestId("explore-merchant-row").first()).toContainText("Save 6.5%");
  await expect(page.getByTestId("explore-merchant-row").filter({ hasText: "Paragon Cinemas" })).not.toContainText("Save");
  await expect(page.getByTestId("explore-merchant-row").filter({ hasText: "Cloudline VPN" })).toHaveCount(0);
  // Its card offers the sign-in, one tap away.
  await page.getByTestId("explore-merchant-row").filter({ hasText: "Paragon Cinemas" }).click();
  await page.getByTestId("explore-detail-pane").getByTestId("explore-piggy-sign-in").click();
  await expect(page.getByTestId("gift-accounts-drawer").getByTestId("piggy-account-panel")).toBeVisible();
});

test("one list: a provider's merchant joins Stores, a directory merchant gets the live offer, and its row and its pin both open its purchase", async ({ page }) => {
  await openExplore(page);
  await download(page);
  await page.getByTestId("explore-scope-all").click();
  const rows = page.getByTestId("explore-merchant-row");
  // Only CTX lists Corner Roast Coffee: it is an online merchant in the list, sold as a gift card.
  const corner = rows.filter({ hasText: "Corner Roast Coffee" });
  await expect(corner).toHaveCount(1);
  await expect(corner).toContainText("Online");
  await expect(corner).toContainText("Save 6.5%");
  // Hudson Market is in the directory and in CTX's and Bitrefill's lists: one row.
  await expect(rows.filter({ hasText: "Hudson Market" })).toHaveCount(1);
  await page.getByTestId("explore-search").fill("corner");
  await expect(rows).toHaveCount(1);
  await page.getByTestId("explore-search").fill("");
  // A merchant sold as a gift card opens its purchase from its row, beside the list.
  await rows.filter({ hasText: "Hudson Market" }).click();
  await expect(page.getByTestId("gift-purchase-pane")).toContainText("Hudson Market");
  await expect(page.getByTestId("explore-merchants")).toBeVisible();
  await page.getByTestId("gift-back").click();
  // Its pin opens the same purchase, with where it is under it.
  await near(page, "10012", "New York, New York");
  await expect(page.getByTestId("explore-map")).toHaveAttribute("data-state", "ready");
  await pin(page, "Hudson Market").click();
  const buying = page.getByTestId("gift-purchase-pane");
  await expect(buying).toContainText("Hudson Market");
  await expect(buying.getByTestId("gift-merchant-places").getByTestId("explore-locations")).toContainText("250 W 57th St");
  await page.getByTestId("gift-back").click();
  // Pay with Dash leaves the gift-card-only merchants out.
  await page.getByTestId("explore-filters").click();
  await page.getByTestId("explore-filter-payment").getByRole("button", { name: "Pay with Dash" }).click();
  await page.getByTestId("explore-filter-apply").click();
  await expect(corner).toHaveCount(0);
});

test("a failed download says why and keeps a way to try again", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light", "&network=mainnet"));
  const explore = page.getByTestId("sidebar-explore");
  await expect(explore).toBeVisible();
  // The directory fixture reads onLine. Keep the server reachable for lazy screen chunks.
  await page.evaluate(() => {
    Object.defineProperty(navigator, "onLine", { configurable: true, value: false });
  });
  await explore.click();
  await expect(page.getByTestId("explore-sync-failed")).toContainText("Can't reach the directory");
  await page.evaluate(() => Reflect.deleteProperty(navigator, "onLine"));
  await page.getByTestId("explore-retry").click();
  await expect(page.getByTestId("explore-footer")).toBeVisible();
});

test("the directory has no upkeep buttons; deleted in Settings, it stays deleted until its button brings it back", async ({ page }) => {
  await openExplore(page);
  await download(page);
  await expect(page.getByTestId("explore-footer").getByRole("button")).toHaveCount(1);
  await page.getByTestId("sidebar-settings").click();
  await page.getByRole("tab", { name: "Advanced" }).click();
  await page.getByTestId("explore-remove").click();
  await page.getByTestId("explore-remove-confirm").click();
  await expect(page.getByTestId("settings-directory")).toHaveCount(0);
  await page.getByTestId("sidebar-explore").click();
  await expect(page.getByTestId("explore-setup")).toBeVisible();
  await expect(page.getByTestId("explore-footer")).toHaveCount(0);
  // Gift cards bought stay a tap away while the directory is gone.
  await page.getByTestId("explore-gate-my-cards").click();
  await expect(page.getByTestId("gift-cards")).toBeVisible();
  await page.getByTestId("explore-my-cards-back").click();
  await page.getByTestId("explore-agree").click();
  await expect(page.getByTestId("explore-footer")).toBeVisible();
});

test("ATMs filter by what they do and show their details", async ({ page }) => {
  await openExplore(page);
  await page.getByTestId("explore-tabs").getByRole("tab", { name: "ATMs" }).click();
  await download(page);
  await expect(page.getByTestId("explore-atm-row")).toHaveCount(4);
  await page.getByTestId("explore-atm-filter-sell").click();
  await expect(page.getByTestId("explore-atm-row")).toHaveCount(2);
  await page.getByTestId("explore-atm-row").filter({ hasText: "Journal Square Market" }).click();
  await expect(page.getByTestId("explore-atm-detail")).toContainText("2 Journal Sq");
  await expect(page.getByTestId("explore-atm-actions-website")).toBeVisible();
  await page.getByTestId("explore-atm-actions-directions").click();
  expect(await calls(page)).toContain("explore_open");
  // No place chosen, no map; with one, a pin per ATM, and a pin opens its ATM.
  await expect(page.getByTestId("explore-atm-map")).toHaveCount(0);
  await page.getByTestId("explore-atm-location").click();
  await page.getByTestId("explore-place-input").fill("Hobo");
  await page.getByTestId("explore-place-results").getByRole("button", { name: "Hoboken, New Jersey" }).click();
  await expect(page.getByTestId("explore-atm-map")).toHaveAttribute("data-state", "ready");
  await expect(page.getByTestId("explore-map-pin")).toHaveCount(2);
  await pin(page, "Journal Square Market").click();
  await expect(page.getByTestId("explore-atm-detail")).toContainText("2 Journal Sq");
  await expect(pin(page, "Journal Square Market")).toHaveAttribute("aria-current", "true");
});

test("Buy Dash copies the receiving address before opening a provider in the browser", async ({ page, context, browserName }) => {
  // WebKit grants no clipboard permissions; its copy runs inside the click.
  if (browserName === "chromium") await context.grantPermissions(["clipboard-read", "clipboard-write"]);
  await openExplore(page);
  await page.getByTestId("explore-tabs").getByRole("tab", { name: "Buy Dash" }).click();
  await expect(page.getByTestId("explore-buy-faucet")).toHaveCount(0);
  await page.getByTestId("explore-buy-topper").click();
  await expect.poll(async () => (await calls(page)).filter((c) => c === "explore_open_buy").length).toBe(1);
  expect(await calls(page)).toContain("current_receive_address");
  await expect(page.getByText(/Your Dash address is copied/)).toBeVisible();
});

test("testnet's Buy Dash offers the faucet and the Swap preview", async ({ page }) => {
  await openExplore(page, "dark", "testnet");
  await page.getByTestId("explore-tabs").getByRole("tab", { name: "Buy Dash" }).click();
  await expect(page.getByTestId("explore-buy-swap")).toBeVisible();
  // Each provider shows its own mark.
  await expect(page.getByTestId("explore-buy-providers").locator("img.is-provider-logo")).toHaveCount(4);
  await page.getByTestId("explore-buy-faucet").getByRole("button").click();
  await expect.poll(async () => (await calls(page)).filter((c) => c === "explore_open_buy").length).toBe(1);
});

test("gift cards turn on by themselves the first time Stores opens, and no provider is contacted before", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light", "&network=mainnet"));
  await expect(page.getByTestId("sidebar-explore")).toBeVisible();
  const giftCalls = async () => (await calls(page)).filter((c) => /^(ctx_gift|bitrefill_gift|gift_card(?!_payments)|cardsrelay)/.test(c));
  expect(await giftCalls()).toEqual([]);
  await page.getByTestId("sidebar-explore").click();
  await expect(page.getByTestId("explore-my-cards")).toBeVisible();
  await expect.poll(giftCalls).toContain("ctx_gift_card_merchants");
  await page.getByTestId("sidebar-settings").click();
  for (const id of ["piggycards", "ctx", "bitrefill", "cardsrelay"]) await expect(page.getByTestId(`settings-gift-cards-${id}`)).toBeChecked();
  // Turned off in Settings, they stay off.
  for (const id of ["piggycards", "ctx", "bitrefill", "cardsrelay"]) await page.getByTestId(`settings-gift-cards-${id}`).uncheck();
  await page.getByTestId("sidebar-explore").click();
  await expect(page.getByTestId("explore-scope")).toBeVisible();
  await expect(page.getByTestId("explore-my-cards")).toHaveCount(0);
  await page.getByTestId("sidebar-settings").click();
  await expect(page.getByTestId("settings-gift-cards-ctx")).not.toBeChecked();
});

// The Albertsons card pays at Shaw's and a dozen other chains the directory does not have.
test("a search for a store whose card has another brand's name finds that brand and says where the card works", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light", "&network=mainnet"));
  await expect(page.getByTestId("sidebar-explore")).toBeVisible();
  await page.evaluate(() => void (window.__dwFixture!.world.ctxMerchantNames = { "ctx-2": "Albertsons" }));
  await page.getByTestId("sidebar-explore").click();
  await page.getByTestId("explore-scope-all").click();
  await expect(page.getByTestId("explore-my-cards")).toHaveText("My gift cards");
  await page.getByTestId("explore-search").fill("shaws");
  const rows = page.getByTestId("explore-merchant-row");
  await expect(rows).toHaveCount(1);
  await expect(rows).toContainText("Albertsons");
  await expect(rows).toContainText("Card works at Shaw's");
  await rows.click();
  await expect(page.getByTestId("gift-also-at")).toContainText("Safeway, Vons, Jewel-Osco, Shaw's");
});

// DW_EXPLORE_SHOTS=<dir> writes each state at 1280×820 to <dir>/<theme>/NN-name.png.
const SHOTS = process.env.DW_EXPLORE_SHOTS;
for (const theme of THEMES) {
  test(`Explore's states for review (${theme})`, async ({ page }, info) => {
    test.skip(!SHOTS || info.project.name !== "chromium", "DW_EXPLORE_SHOTS is not set");
    await page.setViewportSize({ width: 1280, height: 820 });
    const dir = join(SHOTS!, theme);
    mkdirSync(dir, { recursive: true });
    const shot = async (name: string) => {
      await fontsReady(page);
      await page.evaluate(() => Promise.all(document.getAnimations().map((a) => a.finished.catch(() => undefined))));
      await page.screenshot({ path: join(dir, `${name}.png`) });
    };
    await openExplore(page, theme);
    await download(page);
    await page.getByTestId("explore-scope-nearby").click();
    await shot("02-need-place");
    await page.getByTestId("explore-location").click();
    await page.getByTestId("explore-place-input").fill("New");
    await page.getByTestId("explore-place-results").getByRole("button").first().waitFor();
    await shot("03-place-sheet");
    await page.getByTestId("explore-place-results").getByRole("button", { name: "New York, New York" }).click();
    await expect(page.getByTestId("explore-detail")).toBeVisible();
    await shot("04-nearby");
    await page.getByTestId("explore-scope-all").click();
    await page.getByTestId("explore-merchant-row").filter({ hasText: "Hudson Market" }).click();
    await expect(page.getByTestId("gift-purchase-pane")).toContainText("Hudson Market");
    await shot("05-merchant-gift-card");
    await page.getByTestId("explore-filters").click();
    await shot("06-filters");
    await page.getByTestId("explore-filter-sheet").getByRole("button", { name: "Close" }).first().click();
    await page.getByTestId("explore-scope-online").click();
    await expect(page.getByTestId("explore-merchant-row").filter({ hasText: "Cloudline VPN" })).toBeVisible();
    await shot("07-online");
    await page.getByTestId("explore-tabs").getByRole("tab", { name: "ATMs" }).click();
    await expect(page.getByTestId("explore-atm-detail")).toBeVisible();
    await shot("08-atms");
    await page.getByTestId("explore-tabs").getByRole("tab", { name: "Buy Dash" }).click();
    await shot("09-buy");
    await page.getByTestId("explore-tabs").getByRole("tab", { name: "Stores" }).click();
    await page.getByTestId("explore-my-cards").click();
    await expect(page.getByTestId("gift-cards")).toBeVisible();
    await shot("11-my-gift-cards");
  });
}

// A store's saving is the one its page sells: the list never shows the directory's figure for a
// provider that is off or not signed in, and the page offers that provider one sign-in away.
test("a store's saving is one it sells; PiggyCards, before its sign-in, is offered on the store page", async ({ page }) => {
  await openExplore(page);
  await download(page);
  await page.getByTestId("explore-scope-all").click();
  const hudson = page.getByTestId("explore-merchant-row").filter({ hasText: "Hudson Market" });
  // CTX sells it at 5% (the directory says 4.5%, PiggyCards 3%): the list says CTX's.
  await expect(hudson).toContainText("Save 5%");
  await hudson.click();
  const buying = page.getByTestId("gift-purchase-pane");
  await expect(buying).toBeVisible();
  await buying.getByTestId("gift-provider-picker").click();
  const join = buying.getByTestId("gift-offer-piggy");
  await expect(join).toContainText("PiggyCards");
  await expect(join).toContainText("Sign in for its price");
  await expect(join).not.toContainText("%");
  await join.click();
  await buying.getByRole("button", { name: "Sign in to PiggyCards" }).click();
  await expect(page.getByTestId("gift-seller-step").getByTestId("piggy-account-panel")).toBeVisible();
  await page.keyboard.press("Escape");
  // A store only PiggyCards sells: its seller row asks for the sign-in, with no figure and no "Best".
  await page.getByTestId("explore-merchant-row").filter({ hasText: "Paragon Cinemas" }).click();
  const sellers = page.getByTestId("explore-sellers");
  await expect(sellers).toContainText("PiggyCards");
  await expect(sellers).toContainText("Sign in for its price");
  await expect(sellers).not.toContainText("%");
  await expect(sellers.locator(".is-best")).toHaveCount(0);
});

test("Stores defaults to All on desktop even in a compact viewport", async ({ page }) => {
  await page.setViewportSize({ width: 600, height: 900 });
  await page.goto(fixtureUrl("funded", "light", "&network=mainnet"));
  await page.getByTestId("tab-money").click();
  await page.getByTestId("money-stores").click();
  await expect(page.getByTestId("page-explore")).toBeVisible();
  await download(page);
  await expect(page.getByTestId("explore-scope-all")).toHaveAttribute("aria-pressed", "true");
  await expect(page.getByTestId("explore-need-place")).toHaveCount(0);
  await expect(page.getByTestId("explore-merchant-row").first()).toBeVisible();
});

test("Stores defaults to Nearby on mobile even on a wide tablet", async ({ page }) => {
  await page.setViewportSize({ width: 1024, height: 768 });
  await page.goto(fixtureUrl("funded", "light", "&network=mainnet&device=ios"));
  await page.getByTestId("sidebar-explore").click();
  await expect(page.getByTestId("page-explore")).toBeVisible();
  await download(page);
  await expect(page.getByTestId("explore-scope-nearby")).toHaveAttribute("aria-pressed", "true");
  await expect(page.getByTestId("explore-need-place")).toBeVisible();
});

test("searching Nearby for a gift card merchant shows every nearby location and pin, not just the closest", async ({ page }) => {
  await openExplore(page);
  await download(page);
  await page.getByTestId("explore-scope-nearby").click();
  await near(page, "10012", "New York, New York");
  await page.getByTestId("explore-search").fill("hudson");
  const rows = page.getByTestId("explore-merchant-row");
  await expect(rows).toHaveCount(3);
  await expect(page.getByTestId("explore-location-count")).toHaveText("3 locations");
  await expect(rows.nth(0)).toContainText("250 W 57th St");
  await expect(rows.nth(1)).toContainText("405 Broadway");
  await expect(rows.nth(2)).toContainText("1 Journal Sq");
  await expect(page.getByTestId("explore-merchants")).not.toContainText("1600 Market St");
  // Every nearby location is plotted on the map (as individual pins or counted inside a cluster).
  await expect(page.getByTestId("explore-map")).toHaveAttribute("data-state", "ready");
  await expect
    .poll(async () =>
      page.getByTestId("explore-map").evaluate((el) => {
        const singles = el.querySelectorAll('[data-testid="explore-map-pin"]').length;
        const grouped = [...el.querySelectorAll('[data-testid="explore-map-group"]')].reduce((sum, g) => sum + Number(g.textContent || 0), 0);
        return singles + grouped;
      }),
    )
    .toBe(3);
  // Picking a farther location opens the gift card purchase with that location first.
  await rows.nth(1).click();
  const buying = page.getByTestId("gift-purchase-pane");
  await expect(buying).toContainText("Hudson Market");
  await expect(buying.getByTestId("explore-locations").locator("li").first()).toContainText("405 Broadway");
  await page.getByTestId("gift-back").click();
  // Filtering Nearby by Gift card keeps all 3 matching locations.
  await page.getByTestId("explore-filters").click();
  await page.getByTestId("explore-filter-payment").getByRole("button", { name: "Gift card" }).click();
  await page.getByTestId("explore-filter-apply").click();
  await expect(rows).toHaveCount(3);
  // Switching to All (without moving the map) groups back to one row per brand.
  await page.getByTestId("explore-scope-all").click();
  await expect(rows).toHaveCount(1);
  await expect(page.getByTestId("explore-location-count")).toHaveText("1 merchant");
});

/** Zooms the map out with real mouse wheel events so a wider region comes into view. */
async function zoomMapOut(page: Page, testId: string, ticks = 8) {
  const box = (await page.getByTestId(testId).boundingBox())!;
  const cx = box.x + box.width / 2;
  const cy = box.y + box.height / 2;
  await page.mouse.move(cx, cy);
  for (let i = 0; i < ticks; i++) {
    await page.mouse.wheel(0, 350);
    await page.waitForTimeout(40);
  }
}

/** Pans the map by dragging its canvas across `(dx, dy)` pixels. */
async function dragMap(page: Page, testId: string, dx: number, dy: number) {
  const box = (await page.getByTestId(testId).boundingBox())!;
  const sx = box.x + box.width / 2;
  const sy = box.y + box.height / 2;
  await page.mouse.move(sx, sy);
  await page.mouse.down();
  await page.mouse.move(sx + dx, sy + dy, { steps: 10 });
  await page.mouse.up();
}

test("zooming out and panning the map explores other cities on Nearby, All and ATMs", async ({ page }) => {
  await openExplore(page);
  await download(page);
  await page.getByTestId("explore-scope-nearby").click();
  await near(page, "10012", "New York, New York");
  await expect(page.getByTestId("explore-map")).toHaveAttribute("data-state", "ready");
  // Search Hudson Market: initially only the 3 NYC-area locations (Philadelphia is ~81 mi away).
  await page.getByTestId("explore-search").fill("hudson");
  const rows = page.getByTestId("explore-merchant-row");
  await expect(rows).toHaveCount(3);
  // Zoom out on Nearby so Philadelphia comes into the map viewport: all 4 locations now appear.
  await zoomMapOut(page, "explore-map", 12);
  await expect(page.getByTestId("explore-location")).toContainText("Map area");
  await expect(rows).toHaveCount(4, { timeout: 10_000 });
  await expect(page.getByTestId("explore-merchants")).toContainText("1600 Market St Ste 2036");
  // Same on All: clicking All resets to New York (1 grouped brand), then zooming out explores the
  // viewport and shows every matching location in it (excluding online-only brands).
  await page.getByTestId("explore-scope-all").click();
  await expect(page.getByTestId("explore-location")).toContainText("New York, New York");
  await expect(rows).toHaveCount(1);
  await zoomMapOut(page, "explore-map", 12);
  await expect(page.getByTestId("explore-location")).toContainText("Map area");
  await expect(rows).toHaveCount(4, { timeout: 10_000 });
  await page.getByTestId("explore-search").fill("");
  await expect(rows.filter({ hasText: "Cloudline VPN" })).toHaveCount(0);
  // Browsing Map area without search text keeps the viewport's location when opening a merchant.
  await dragMap(page, "explore-map", 140, -100);
  const hudsonRow = rows.filter({ hasText: "Hudson Market" });
  await expect(hudsonRow).not.toContainText("250 W 57th St", { timeout: 10_000 });
  const shownStreet = (await hudsonRow.locator(".explore-row-sub").textContent())!.split(",")[0].trim();
  await hudsonRow.click();
  await expect(page.getByTestId("gift-purchase-pane").getByTestId("explore-locations").locator("li").first()).toContainText(shownStreet);
  await page.getByTestId("gift-back").click();
  // Picking Nearby returns to the chosen place.
  await page.getByTestId("explore-scope-nearby").click();
  await expect(page.getByTestId("explore-location")).toContainText("New York, New York");
  // ATMs: starting in Philadelphia (0 nearby), zooming out discovers the NYC-area ATMs.
  await page.getByTestId("explore-tabs").getByRole("tab", { name: "ATMs" }).click();
  await page.getByTestId("explore-atm-location").click();
  await page.getByTestId("explore-place-input").fill("Phil");
  await page.getByTestId("explore-place-results").getByRole("button", { name: "Philadelphia, Pennsylvania" }).click();
  await expect(page.getByTestId("explore-atm-map")).toHaveAttribute("data-state", "ready");
  await expect(page.getByTestId("explore-atm-location")).toContainText("0 ATMs");
  await zoomMapOut(page, "explore-atm-map", 16);
  await dragMap(page, "explore-atm-map", -80, 60);
  await expect(page.getByTestId("explore-atm-location")).toContainText("Map area");
  await expect(page.getByTestId("explore-atm-location-count")).toHaveText("4 ATMs", { timeout: 10_000 });
  await expect(page.getByTestId("explore-atm-row")).toHaveCount(4);
});

/** The country whose gift cards Stores lists, in its filters. */
async function pickCountry(page: Page, code: string, payment?: string) {
  await page.getByTestId("explore-filters").click();
  if (payment) await page.getByTestId("explore-filter-payment").getByRole("button", { name: payment }).click();
  await page.getByTestId("gift-country-select").click();
  await page.getByTestId(`gift-country-select-${code}`).click();
  await page.getByTestId("explore-filter-apply").click();
}

test("another country lists its own cards and the ones that work anywhere, each saying where it works, and no US gift card store", async ({ page }) => {
  await openExplore(page);
  await download(page);
  const rows = page.getByTestId("explore-merchant-row");
  const row = (name: string) => rows.filter({ hasText: name });
  await expect(row("Paragon Cinemas")).toHaveCount(1);
  await expect(row("Fixture Groceries")).toHaveCount(1);
  await pickCountry(page, "DE");
  await expect(row("REWE")).toContainText("Online · Germany");
  await expect(row("Fixture Barcode")).toContainText("Online · Worldwide");
  // Places that take Dash stay; the directory's US gift card stores and US-only cards go.
  await expect(row("Taqueria Sol")).toHaveCount(1);
  for (const us of ["Paragon Cinemas", "Ironside Hardware", "Hudson Market", "Corner Roast Coffee", "Fixture Groceries"]) await expect(row(us)).toHaveCount(0);
  await expect(page.getByTestId("explore-location-count")).toHaveText(`${await rows.count()} merchants`);
  // Only gift cards wanted: only Germany's and the worldwide ones.
  await pickCountry(page, "DE", "Gift card");
  await expect(rows).toHaveCount(3);
  await expect(page.getByTestId("explore-location-count")).toHaveText("3 merchants");
  // A purchase open while the country changes keeps saying where its own card works.
  await pickCountry(page, "US", "Any");
  await row("Fixture Groceries").click();
  await expect(page.getByTestId("gift-works-in")).toHaveText("Works in: United States");
  await pickCountry(page, "DE", "Gift card");
  await expect(rows).toHaveCount(3);
  await expect(page.getByTestId("gift-works-in")).toHaveText("Works in: United States");
  // The purchase says it, and so does the order before it is paid.
  await row("REWE").click();
  await expect(page.getByTestId("gift-works-in")).toHaveText("Works in: Germany");
  // France sells a card of the same name and currency: the purchase stays with Germany's.
  await pickCountry(page, "FR");
  await expect(row("REWE")).toContainText("Online · France");
  await expect(page.getByTestId("gift-works-in")).toHaveText("Works in: Germany");
  await expect(page.getByTestId("gift-amount-3000")).toHaveCount(0);
  await page.getByTestId("gift-amount-2500").click();
  await page.getByTestId("gift-quote-submit").click();
  await page.getByTestId("bitrefill-guest-email-input").fill("guest@example.invalid");
  await page.getByTestId("bitrefill-guest-buy").click();
  await expect(page.getByTestId("gift-order-pane").getByTestId("gift-works-in")).toHaveText("Works in: Germany");
});

test("another country's list says when its sellers couldn't be read, and reads them again", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light", "&network=mainnet&fail=bitrefill_gift_card_merchants:none&fail=cardsrelay_gift_card_merchants:none"));
  await page.getByTestId("sidebar-explore").click();
  await pickCountry(page, "DE", "Gift card");
  await page.getByTestId("explore-scope-all").click();
  const failed = page.getByTestId("explore-sellers-failed");
  await expect(failed.getByRole("heading")).toHaveCount(2);
  await expect(page.getByTestId("explore-empty")).toHaveCount(0);
  // A list no seller's cards join keeps its own reason.
  await page.getByTestId("explore-filters").click();
  await page.getByTestId("explore-filter-region").click();
  await page.getByRole("option", { name: "New York" }).first().click();
  await page.getByTestId("explore-filter-apply").click();
  await expect(page.getByTestId("explore-empty").getByRole("button", { name: "Clear filters" })).toBeVisible();
  await expect(failed).toHaveCount(0);
  await page.getByTestId("explore-filters").click();
  await page.getByTestId("explore-filter-region").click();
  await page.getByRole("option", { name: "Anywhere" }).first().click();
  await page.getByTestId("explore-filter-apply").click();
  await expect(failed).toBeVisible();
  await page.evaluate(() => ["bitrefill_gift_card_merchants", "cardsrelay_gift_card_merchants"].forEach((c) => window.__dwFixture!.fail(c as never, null)));
  await failed.getByRole("button", { name: "Try again" }).click();
  await expect(page.getByTestId("explore-merchant-row").filter({ hasText: "REWE" })).toHaveCount(1);
  await expect(failed).toHaveCount(0);
});

test("outside the US the store page offers no PiggyCards sign-in, and in it the sign-in is on PiggyCards' own row", async ({ page }) => {
  await openExplore(page);
  await download(page);
  await page.getByTestId("explore-merchant-row").filter({ hasText: "Petal Post" }).click();
  const seller = page.getByTestId("explore-detail-pane").getByTestId("explore-seller").filter({ hasText: "PiggyCards" });
  await expect(seller.getByTestId("explore-piggy-sign-in")).toHaveText("Sign in for its price");
  await expect(page.getByTestId("explore-piggy-sign-in")).toHaveCount(1);
  await pickCountry(page, "ES");
  await expect(page.getByTestId("explore-merchant-row").filter({ hasText: "Taqueria Sol" })).toHaveCount(1);
  await expect(page.getByTestId("explore-merchant-row").filter({ hasText: "Petal Post" })).toHaveCount(0);
  await expect(page.getByTestId("explore-piggy-sign-in")).toHaveCount(0);
});

test("a network with sellers on from before that choice was kept gets CardsRelay once; a kept choice stands", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light", "&network=mainnet"));
  await page.getByTestId("sidebar-settings").click();
  const cardsrelay = page.getByTestId("settings-gift-cards-cardsrelay");
  await page.getByTestId("settings-gift-cards-ctx").check();
  const leave = async () => {
    await page.getByTestId("sidebar-explore").click();
    await expect(page.getByTestId("explore-my-cards")).toBeVisible();
    await expect(page.getByTestId("explore-merchant-row").filter({ hasText: "Hudson Market" })).toBeVisible();
    await page.getByTestId("sidebar-settings").click();
  };
  // A choice this version, or any since 1.0.0-rc.44, kept.
  await leave();
  await expect(cardsrelay).not.toBeChecked();
  // Sellers on, and no choice kept: a version before that.
  await page.evaluate(() => localStorage.removeItem("dw.giftCards.decided.mainnet"));
  await leave();
  await expect(cardsrelay).toBeChecked();
  await cardsrelay.uncheck();
  await leave();
  await expect(cardsrelay).not.toBeChecked();
});
