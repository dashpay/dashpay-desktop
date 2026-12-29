import { expect, test, type Page } from "@playwright/test";
import { IDENTITY } from "../src/fixture/dashpay";
import { marketplaceWorld } from "../src/fixture/marketplace";
import { seriousAxeViolations } from "./axe";
import { armed, authorize, EXPLORE_NETWORK, fixtureUrl, fontsReady, openExplore, FUNCTIONAL_THEMES, trackPageErrors, type Theme } from "./helpers";

// The username marketplace on the fixture: names for sale lead, cheapest first, and the rest show
// in a search or under All names; its trade controls buy a listed name, list, reprice and delist one
// of the wallet's own, and give one to another DashPay user, each under the passphrase sheet; the
// refusals stay in their sheet in plain words.

const LONG = "averylongusernamewithoutanyplacetobreakit0123456789abcdefghijkm";
const FOR_SALE = ["moon", "bob-shop", "dash-dev", "alice-art", LONG, "coffee", "pizza", "vault", "satoshi", "whale"];

/** The names in `list` as shown, polled until they equal `expected` (the search settles after 300 ms). */
const expectCards = (page: Page, list: string, expected: string[]) =>
  expect
    .poll(() => page.getByTestId(list).getByRole("button").evaluateAll((cards) => cards.map((c) => c.getAttribute("data-testid")!.replace("marketplace-name-", ""))))
    .toEqual(expected);

async function openMarketplace(page: Page, theme: Theme = "light", scenario = "dashpay-registered") {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl(scenario, theme));
  await page.getByTestId("toolbar-wallet-picker").click();
  await page.getByTestId("toolbar-menu-marketplace").click();
  await expect(page.getByTestId("marketplace-check")).toHaveText("All 27 names checked.");
  return errors;
}

/** Opens `label` under All names, where every name shows whether or not it has a price. */
async function openName(page: Page, label: string, theme: Theme = "light") {
  const errors = await openMarketplace(page, theme);
  await page.getByTestId("marketplace-view-all").click();
  await page.getByTestId(`marketplace-name-${label}`).click();
  await expect(page.getByTestId("marketplace-detail")).toContainText(label);
  return errors;
}

for (const theme of FUNCTIONAL_THEMES) {
  test(`marketplace ${theme}: names for sale lead, cheapest first; All names and a search add the rest; 0 serious axe issues`, async ({ page }) => {
    const errors = await openMarketplace(page, theme);
    await expectCards(page, "marketplace-for-sale", FOR_SALE);
    await expect(page.getByTestId("marketplace-not-for-sale")).toHaveCount(0);
    await expect(page.getByTestId("marketplace-name-moon")).toContainText("0.25 tDASH");
    await expect(page.getByTestId("marketplace-name-alice-art")).toContainText("Yours");
    await fontsReady(page);
    expect(await seriousAxeViolations(page)).toEqual([]);

    await page.getByTestId("marketplace-view-all").click();
    await expectCards(page, "marketplace-for-sale", FOR_SALE);
    await expect(page.getByTestId("marketplace-not-for-sale").getByRole("button")).toHaveCount(17);
    await expect(page.getByTestId("marketplace-not-for-sale").getByRole("button").first()).toHaveAttribute("data-testid", "marketplace-name-000");
    expect(await seriousAxeViolations(page)).toEqual([]);

    // A search lists every match, those for sale first; the view switch waits for it to clear.
    await page.getByTestId("marketplace-view-forSale").click();
    await page.getByTestId("marketplace-search").fill("da");
    await expect(page.getByTestId("marketplace-view")).toHaveCount(0);
    await expectCards(page, "marketplace-for-sale", ["dash-dev"]);
    await expectCards(page, "marketplace-not-for-sale", ["dash-fan"]);
    await page.getByTestId("marketplace-search").fill("zzq");
    await expect(page.getByTestId("marketplace-no-match")).toContainText("No usernames match “zzq”");
    expect(await seriousAxeViolations(page)).toEqual([]);
    await page.getByTestId("marketplace-search").press("Escape");
    await expect(page.getByTestId("marketplace-view")).toBeVisible();
    await expectCards(page, "marketplace-for-sale", FOR_SALE);
    expect(errors).toEqual([]);
  });
}

test("with no name for sale, the username marketplace says so and offers all names", async ({ page }) => {
  const world = marketplaceWorld();
  const unpriced = { ...world, names: world.names.map((n) => ({ ...n, price: null })) };
  await page.goto(fixtureUrl("dashpay-registered", "light"));
  await page.getByTestId("toolbar").waitFor();
  await page.evaluate((w) => void (window.__dwFixture!.world.marketplace = w), unpriced);
  await page.getByTestId("toolbar-wallet-picker").click();
  await page.getByTestId("toolbar-menu-marketplace").click();
  await expect(page.getByTestId("marketplace-none-for-sale")).toContainText("No username has a price right now.");
  await fontsReady(page);
  expect(await seriousAxeViolations(page)).toEqual([]);
  await page.getByTestId("marketplace-show-all").click();
  await expect(page.getByTestId("marketplace-not-for-sale").getByRole("button")).toHaveCount(27);
  await expect(page.getByTestId("marketplace-for-sale")).toHaveCount(0);
});

test("a chosen name's pane sits beside the names in a wide window and takes their place in a small one", async ({ page }) => {
  await openMarketplace(page);
  await page.getByTestId("marketplace-name-bob-shop").click();
  await expect(page.getByTestId("marketplace-name-moon")).toBeVisible();
  await expect(page.getByTestId("marketplace-back")).toBeHidden();
  await page.getByTestId("marketplace-close").click();
  await expect(page.getByTestId("marketplace-detail")).toHaveCount(0);

  await page.setViewportSize({ width: 900, height: 640 });
  await page.getByTestId("marketplace-name-bob-shop").click();
  await expect(page.getByTestId("marketplace-detail")).toContainText("bob-shop");
  await expect(page.getByTestId("marketplace-names")).toBeHidden();
  await expect(page.getByTestId("marketplace-close")).toBeHidden();
  await expect(page.getByTestId("marketplace-back")).toBeFocused();
  await page.getByTestId("marketplace-back").click();
  await expect(page.getByTestId("marketplace-detail")).toHaveCount(0);
  await expect(page.getByTestId("marketplace-name-bob-shop")).toBeFocused();
});

for (const theme of FUNCTIONAL_THEMES) {
  test(`marketplace ${theme}: another identity's listed name offers Buy, an own name List, Remove and Transfer; 0 serious axe issues`, async ({ page }) => {
    const errors = await openName(page, "bob-shop", theme);
    const actions = page.getByTestId("marketplace-actions");
    await expect(actions.getByRole("button")).toHaveText(["Buy for 0.50 tDASH"]);
    await fontsReady(page);
    expect(await seriousAxeViolations(page)).toEqual([]);

    await page.getByTestId("marketplace-name-alice-art").click();
    await expect(page.getByTestId("marketplace-owned")).toBeVisible();
    await expect(actions.getByRole("button")).toHaveText(["Change price", "Remove listing", "Transfer"]);
    await page.getByTestId("marketplace-name-alice").click();
    await expect(actions.getByRole("button")).toHaveText(["List for sale", "Transfer"]);
    // Not for sale and not the wallet's: nothing to do.
    await page.getByTestId("marketplace-name-dash-fan").click();
    await expect(actions).toHaveCount(0);

    for (const [open, sheet] of [
      ["marketplace-name-bob-shop", "buy"],
      ["marketplace-name-alice-art", "list"],
      ["marketplace-name-alice-art", "delist"],
      ["marketplace-name-alice-art", "transfer"],
    ] as const) {
      await page.getByTestId(open).click();
      await page.getByTestId(`marketplace-${sheet}`).click();
      await expect(page.getByTestId(`marketplace-${sheet}-sheet`)).toBeVisible();
      await fontsReady(page);
      expect(await seriousAxeViolations(page)).toEqual([]);
      await page.keyboard.press("Escape");
      await expect(page.getByTestId(`marketplace-${sheet}-sheet`)).toHaveCount(0);
    }
    expect(errors).toEqual([]);
  });
}

test("buying a listed name asks for the passphrase, then the name is the wallet's", async ({ page }) => {
  await openName(page, "bob-shop");
  await page.getByTestId("marketplace-buy").click();
  await expect(page.getByTestId("marketplace-buy-sheet")).toContainText("Buy bob-shop for 0.50 tDASH.");
  await page.getByTestId("marketplace-buy-confirm").click();
  // Buy is the authorisation: its credential step is the buy sheet's own, not a second sheet.
  await expect(page.getByTestId("marketplace-buy-sheet").getByTestId("grant-sheet")).toBeVisible();
  await expect(page.getByRole("dialog", { name: "Authorize" })).toHaveCount(0);
  await authorize(page, "pending");
  await expect(page.getByTestId("marketplace-buy-sheet")).toHaveCount(0);
  await expect(page.getByTestId("marketplace-outcome")).toHaveText("bob-shop is yours now.");
  await expect(page.getByTestId("marketplace-owned")).toBeVisible();
  await expect(page.getByTestId("marketplace-detail")).toContainText(IDENTITY.alice);
  await expect(page.getByTestId("marketplace-history").locator("li").first()).toContainText("Purchased");
  await expect(page.getByTestId("marketplace-name-bob-shop")).toContainText("Not for sale");
});

test("a purchase the identity's credits can't cover stays in its sheet and says so", async ({ page }) => {
  await openName(page, "coffee");
  await page.getByTestId("marketplace-buy").click();
  await authorize(page, page.getByTestId("marketplace-buy-confirm"));
  await expect(page.getByTestId("marketplace-trade-problem")).toHaveText("Your DashPay balance is too low. Top it up and try again.");
  await expect(page.getByTestId("marketplace-buy-sheet")).toBeVisible();
  await expect(page.getByTestId("marketplace-outcome")).toHaveText("");
});

test("listing an own name at a price, then removing the listing", async ({ page }) => {
  await openName(page, "alice");
  await page.getByTestId("marketplace-list").click();
  await armed(page.getByTestId("marketplace-list-confirm"));
  await expect(page.getByTestId("marketplace-list-confirm")).toBeDisabled();
  await page.getByTestId("marketplace-list-price").fill("0");
  await page.getByTestId("marketplace-list-confirm").click();
  await expect(page.getByTestId("marketplace-list-invalid")).toHaveText("Enter a price above zero.");
  await page.getByTestId("marketplace-list-price").fill("3");
  await authorize(page, page.getByTestId("marketplace-list-confirm"));
  await expect(page.getByTestId("marketplace-outcome")).toHaveText("alice is listed for sale.");
  await expect(page.getByTestId("marketplace-detail")).toContainText("3.00 tDASH");
  await expect(page.getByTestId("marketplace-name-alice")).toContainText("3.00 tDASH");

  await page.getByTestId("marketplace-delist").click();
  await authorize(page, page.getByTestId("marketplace-delist-confirm"));
  await expect(page.getByTestId("marketplace-outcome")).toHaveText("alice is no longer for sale.");
  await expect(page.getByTestId("marketplace-delist")).toHaveCount(0);
  await expect(page.getByTestId("marketplace-name-alice")).toContainText("Not for sale");
});

test("transferring an own name finds the user, confirms, then the name is theirs", async ({ page }) => {
  await openName(page, "alice-art");
  await page.getByTestId("marketplace-transfer").click();
  await page.getByTestId("marketplace-transfer-recipient").fill("@nobody");
  await page.getByTestId("marketplace-transfer-next").click();
  await expect(page.getByTestId("marketplace-transfer-not-found")).toHaveText("No DashPay user is named @nobody.");
  // A mistyped identity ID still looks like one; Platform has no such identity.
  await page.getByTestId("marketplace-transfer-recipient").fill(`${IDENTITY.marta.slice(0, -1)}X`);
  await page.getByTestId("marketplace-transfer-next").click();
  await expect(page.getByTestId("marketplace-transfer-not-found")).toHaveText("Platform has no identity with this ID. Check it and try again.");
  await page.getByTestId("marketplace-transfer-recipient").fill(IDENTITY.alice);
  await page.getByTestId("marketplace-transfer-next").click();
  await expect(page.getByTestId("marketplace-transfer-not-found")).toHaveText("That identity already owns this username.");
  await page.getByTestId("marketplace-transfer-recipient").fill("@marta");
  await page.getByTestId("marketplace-transfer-next").click();
  await expect(page.getByTestId("marketplace-transfer-sheet")).toContainText("Give alice-art to @marta?");
  await expect(page.getByTestId("marketplace-transfer-recipient-id")).toHaveText(IDENTITY.marta);
  await authorize(page, page.getByTestId("marketplace-transfer-confirm"));
  await expect(page.getByTestId("marketplace-outcome")).toHaveText("alice-art was transferred.");
  await expect(page.getByTestId("marketplace-detail")).toContainText(IDENTITY.marta);
  await expect(page.getByTestId("marketplace-owned")).toHaveCount(0);
  await expect(page.getByTestId("marketplace-actions")).toHaveCount(0);
});

// The wallet menu offers the username marketplace; the route still opens it without an identity.
test("a wallet without a DashPay identity browses but is told to join to buy", async ({ page }) => {
  await page.goto(fixtureUrl("dashpay-no-identity", "light"));
  await page.getByTestId("toolbar").waitFor();
  await expect(page.getByTestId("sidebar-marketplace")).toHaveCount(0);
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "marketplace" }));
  await page.getByTestId("marketplace-name-bob-shop").click();
  await expect(page.getByTestId("marketplace-sell")).toHaveCount(0);
  await expect(page.getByTestId("marketplace-needs-identity")).toHaveText("Join DashPay to buy usernames.");
  await expect(page.getByTestId("marketplace-actions")).toHaveCount(0);
});

test("Explore shows only merchants and gift cards: no username marketplace there", async ({ page }) => {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl("funded", "light", EXPLORE_NETWORK));
  await openExplore(page);
  await expect(page.getByTestId("page-explore").getByText("Username marketplace")).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("My profile's Usernames row opens the username marketplace", async ({ page }) => {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl("dashpay-registered", "light"));
  await page.getByTestId("toolbar-wallet-picker").click();
  await page.getByTestId("toolbar-menu-profile").click();
  await expect(page.getByTestId("profile-usernames").getByTestId("profile-marketplace")).toHaveText("Username marketplace");
  await page.getByTestId("profile-marketplace").click();
  await expect(page.getByTestId("page-marketplace")).toBeVisible();
  await expect(page.getByTestId("page-header")).toContainText("Username marketplace");
  await expect(page.getByTestId("marketplace-check")).toHaveText("All 27 names checked.");
  expect(errors).toEqual([]);
});

test("a name as long as DPNS allows wraps in its pane, and a price in the thousands fits its card", async ({ page }) => {
  await openMarketplace(page);
  const whale = page.getByTestId("marketplace-name-whale");
  await expect(whale).toContainText("2500.00 tDASH");
  const card = (await whale.boundingBox())!;
  const price = (await whale.locator(".marketplace-card-price").boundingBox())!;
  expect(price.x + price.width).toBeLessThanOrEqual(card.x + card.width);

  await page.getByTestId(`marketplace-name-${LONG}`).click();
  await expect(page.getByTestId("marketplace-detail")).toContainText(LONG);
  const pane = (await page.getByTestId("marketplace-detail").boundingBox())!;
  const close = (await page.getByTestId("marketplace-close").boundingBox())!;
  const label = (await page.locator(".marketplace-detail-label").boundingBox())!;
  expect(close.x + close.width).toBeLessThanOrEqual(pane.x + pane.width);
  expect(label.x + label.width).toBeLessThanOrEqual(close.x);

  // In a small window the pane takes the names' place, and the name still wraps inside it.
  await page.setViewportSize({ width: 900, height: 640 });
  await expect(page.getByTestId("marketplace-names")).toBeHidden();
  await expect(page.getByTestId("marketplace-back")).toBeVisible();
  const narrowPane = (await page.getByTestId("marketplace-detail").boundingBox())!;
  const narrowLabel = (await page.locator(".marketplace-detail-label").boundingBox())!;
  expect(narrowLabel.x).toBeGreaterThanOrEqual(narrowPane.x);
  expect(narrowLabel.x + narrowLabel.width).toBeLessThanOrEqual(narrowPane.x + narrowPane.width);
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
});

test("initial and subsequent page load failures show translated Platform error copy without raw transport text, and Retry targets the failed read", async ({ page }) => {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl("dashpay-registered", "light"));
  await page.getByTestId("toolbar").waitFor();
  await page.evaluate(() => window.__dwFixture!.fail("search_marketplace_names", "none"));
  await page.getByTestId("toolbar-wallet-picker").click();
  await page.getByTestId("toolbar-menu-marketplace").click();

  const card = page.getByTestId("marketplace-error");
  await expect(card).toContainText("Could not load names.");
  await expect(card).toContainText("Dash Platform didn't answer. Try again in a moment.");
  await expect(card).not.toContainText(/fixture:|internal error/i);
  await fontsReady(page);
  expect(await seriousAxeViolations(page)).toEqual([]);

  await page.evaluate(() => window.__dwFixture!.fail("search_marketplace_names", null));
  await card.getByRole("button", { name: "Retry" }).click();
  await expect(page.getByTestId("marketplace-check")).toHaveText("All 27 names checked.");
  await expectCards(page, "marketplace-for-sale", FOR_SALE);

  // Subsequent page failure: keep page 1 visible, show translated copy, and Retry calls fetchNextPage only.
  await page.goto(fixtureUrl("dashpay-registered", "light"));
  await page.getByTestId("toolbar").waitFor();
  await page.evaluate(() => {
    const names = Array.from({ length: 105 }, (_, i) => {
      const label = `name-${String(i).padStart(3, "0")}`;
      return {
        documentId: `Doc${String(i).padStart(37, "0")}`,
        label,
        normalizedLabel: label,
        ownerId: "8GopLQQPjKr2gXjNEt9G8k2PzRZrdbBqQBNTCXV2DYiN",
        price: i === 0 ? "50000000000" : i === 104 ? "100000000000" : null,
        createdAtMs: 0,
        updatedAtMs: 0,
        transferredAtMs: null,
      };
    });
    window.__dwFixture!.world.marketplace = { names, history: {} };
    (window as unknown as { __releasePage1?: () => void }).__releasePage1 = window.__dwFixture!.hold("search_marketplace_names");
  });
  await page.getByTestId("toolbar-wallet-picker").click();
  await page.getByTestId("toolbar-menu-marketplace").click();
  await expect.poll(() => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "search_marketplace_names").length)).toBe(1);
  await page.evaluate(() => {
    window.__dwFixture!.fail("search_marketplace_names", "none");
    (window as unknown as { __releasePage1?: () => void }).__releasePage1?.();
  });

  await expect(page.getByTestId("marketplace-name-name-000")).toBeVisible();
  await expect(card).toContainText("Could not load names.");
  await expect(card).toContainText("Dash Platform didn't answer. Try again in a moment.");
  await expect(card).not.toContainText(/fixture:|internal error/i);

  const callsBeforeRetry = await page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "search_marketplace_names").length);
  await page.evaluate(() => window.__dwFixture!.fail("search_marketplace_names", null));
  await card.getByRole("button", { name: "Retry" }).click();
  await expect(page.getByTestId("marketplace-check")).toHaveText("All 105 names checked.");
  await expectCards(page, "marketplace-for-sale", ["name-000", "name-104"]);
  const callsAfterRetry = await page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "search_marketplace_names").length);
  expect(callsAfterRetry - callsBeforeRetry).toBe(1);
  expect(errors).toEqual([]);
});

test("Sell lists a secondary identity's username from the default view, then allows repricing and removal", async ({ page }) => {
  await openMarketplace(page, "light", "dashpay-identities");
  await expect(page.getByTestId("marketplace-name-alice")).toHaveCount(0);
  await page.getByRole("button", { name: "Sell a username" }).click();
  const picker = page.getByTestId("marketplace-sell-sheet");
  await expect(picker.getByRole("button", { name: "@aliceatwork" })).toBeVisible();
  await expect(picker.getByRole("button", { name: "@alice-art" })).toBeVisible();
  await expect(picker.getByRole("button", { name: "@bob-shop" })).toHaveCount(0);
  expect(await seriousAxeViolations(page)).toEqual([]);
  await picker.getByRole("button", { name: "@alice", exact: true }).click();
  await page.getByTestId("marketplace-list-price").fill("3");
  await authorize(page, page.getByTestId("marketplace-list-confirm"));
  const card = page.getByTestId("marketplace-name-alice");
  await expect(card).toContainText("3.00 tDASH");
  await expect(card).toContainText("Yours");
  await card.click();
  await expect(page.getByTestId("marketplace-buy")).toHaveCount(0);
  await expect(page.getByTestId("marketplace-delist")).toBeVisible();
  await page.getByTestId("marketplace-sell").click();
  await picker.getByRole("button", { name: "@alice", exact: true }).click();
  await expect(page.getByTestId("marketplace-list-current")).toContainText("3.00 tDASH");
  await page.getByTestId("marketplace-list-price").fill("2.5");
  await authorize(page, page.getByTestId("marketplace-list-confirm"));
  await expect(card).toContainText("2.50 tDASH");
  await page.getByTestId("marketplace-delist").click();
  await authorize(page, page.getByTestId("marketplace-delist-confirm"));
  await expect(card).toHaveCount(0);
});

test("Sell checks the current owner before offering a price, even for a name the wallet remembers", async ({ page }) => {
  await openMarketplace(page);
  await page.getByTestId("marketplace-sell").click();
  const picker = page.getByTestId("marketplace-sell-sheet");
  const alice = picker.getByRole("button", { name: "@alice", exact: true });
  await page.evaluate(() => window.__dwFixture!.fail("marketplace_name_state", "none"));
  await alice.click();
  await expect(picker.getByRole("alert")).toContainText("Dash Platform didn't answer");
  await page.evaluate((owner) => {
    window.__dwFixture!.fail("marketplace_name_state", null);
    window.__dwFixture!.world.marketplace!.names.find((n) => n.label === "alice")!.ownerId = owner;
  }, IDENTITY.bob);
  await alice.click();
  await expect(picker.getByRole("alert")).toHaveText("You no longer own @alice.");
  await expect(page.getByTestId("marketplace-list-sheet")).toHaveCount(0);
  expect(await page.evaluate(() => window.__dwFixture!.calls)).not.toContain("marketplace_set_price");
});

test("Sell can list a wallet name outside the loaded marketplace results", async ({ page }) => {
  await openMarketplace(page, "dark", "dashpay-identities");
  await page.getByTestId("marketplace-search").fill("bob");
  await expectCards(page, "marketplace-for-sale", ["bob-shop"]);
  await page.getByTestId("marketplace-sell").click();
  await page.getByRole("button", { name: "@aliceatwork" }).click();
  await page.getByTestId("marketplace-list-price").fill("0.25");
  await authorize(page, page.getByTestId("marketplace-list-confirm"));
  await expect(page.getByTestId("toast")).toHaveText("aliceatwork is listed for sale.");
  await page.getByTestId("marketplace-search").fill("aliceatwork");
  await expect(page.getByTestId("marketplace-name-aliceatwork")).toContainText("0.25 tDASH");
});

test("Sell distinguishes an empty wallet from usernames still being checked", async ({ page }) => {
  for (const [scenario, message] of [
    ["dashpay-no-username", "You don’t have a username to sell yet."],
    ["dashpay-names-updating", "Updating…"],
    ["dashpay-names-unknown", "Could not load names."],
  ]) {
    await openMarketplace(page, "light", scenario);
    await page.getByTestId("marketplace-search").fill("bob");
    await expectCards(page, "marketplace-for-sale", ["bob-shop"]);
    await page.getByTestId("marketplace-sell").click();
    await expect(page.getByTestId("marketplace-sell-sheet")).toContainText(message);
    await page.keyboard.press("Escape");
    await expect(page.getByTestId("marketplace-sell")).toBeFocused();
  }
});
