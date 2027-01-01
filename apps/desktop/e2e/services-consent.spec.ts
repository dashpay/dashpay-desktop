import { expect, test, type Page } from "@playwright/test";
import { fixtureUrl } from "./helpers";

const BTC = "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4";

/** The engine calls so far that reach a swap service or a gift card seller. */
const contacts = (page: Page) =>
  page.evaluate(() => window.__dwFixture!.calls.filter((c) => /dex_|gift_card/.test(c) && !["dex_orders", "gift_card_payments", "ctx_gift_card_post_due"].includes(c)));
const open = (page: Page, extra = "&network=mainnet") => page.goto(fixtureUrl("funded", "light", `&services=ask${extra}`));
const close = (page: Page, sheet: string) => page.getByTestId(sheet).getByRole("button", { name: "Close", exact: true }).click();
/** Time for a call that should not come. */
const settle = (page: Page) => page.waitForTimeout(600);

for (const [network, catalog] of [["mainnet", "dex_assets"], ["testnet", "dex_preview_assets"]] as const)
  test(`Swap on ${network} contacts nobody until the user agrees`, async ({ page }) => {
    await open(page, `&network=${network}`);
    await page.getByTestId("sidebar-swap").click();
    await expect(page.getByTestId("dex-start-buy")).toBeEnabled();
    await expect(page.getByTestId("dex-loading")).toHaveCount(0);
    for (const start of ["dex-start-buy", "dex-start-sell"]) {
      await page.getByTestId(start).click();
      await expect(page.getByTestId("services-names")).toHaveText("NEAR Intents and Maya Protocol");
      await close(page, "swap-services");
      await expect(page.getByTestId("swap-services")).toHaveCount(0);
      await expect(page.getByTestId("dex-portal")).toBeVisible();
    }
    await settle(page);
    expect(await contacts(page)).toEqual([]);

    await page.getByTestId("dex-start-buy").click();
    await page.getByTestId("services-continue").click();
    await expect(page.getByTestId("dex-buy-step1").getByTestId("dex-selected-asset")).toContainText("BTC");
    expect(await contacts(page)).toContain(catalog);

    // Agreed once: neither this run nor the next asks again.
    await page.reload();
    await page.getByTestId("sidebar-swap").click();
    await page.getByTestId("dex-start-sell").click();
    await expect(page.getByTestId("dex-sell-step1")).toBeVisible();
    await expect(page.getByTestId("swap-services")).toHaveCount(0);
  });

for (const from of ["list", "details"])
  test(`a saved swap is not refreshed from its ${from} until the user agrees`, async ({ page }) => {
    await open(page);
    await page.getByTestId("sidebar-home").waitFor();
    await page.evaluate((toAddress) => {
      const now = Math.floor(Date.now() / 1000);
      (window.__dwFixture!.world.swapOrders ??= {})["a1".repeat(32)] = [{
        id: "saved", direction: "sell", provider: "near", assetId: "BTC.BTC", symbol: "BTC", chain: "BTC",
        fromAmount: "1.5", expectedToAmount: "0.0005", actualToAmount: null, toAddress, refundAddress: null,
        depositAddress: "x", depositMemo: null, dashTxid: "cd".repeat(32), outboundTxHash: null, explorerUrl: null,
        refundReason: null, status: "pending", createdAt: now, expiresAt: now + 3600, updatedAt: now,
      }];
    }, BTC);
    await page.getByTestId("sidebar-swap").click();
    const row = page.getByTestId("dex-order-saved");
    await expect(row).toBeVisible();
    if (from === "details") await row.click();
    const refresh = from === "details" ? page.getByTestId("dex-order-refresh") : page.getByRole("button", { name: "Refresh", exact: true });
    await refresh.click();
    await close(page, "swap-services");
    // Open details refresh themselves every 5 seconds, once the user agreed.
    if (from === "details") await page.waitForTimeout(5500);
    else await settle(page);
    expect(await contacts(page)).toEqual([]);

    await refresh.click();
    await page.getByTestId("services-continue").click();
    // At once: a later refresh could be the details' own.
    expect(await contacts(page)).toContain("dex_refresh_order");
  });

test("Send asks before it prices another coin's address, and a no keeps what was typed", async ({ page }) => {
  await open(page);
  await page.getByTestId("sidebar-pay").click();
  await page.getByTestId("pay-address").fill(BTC);
  const go = page.getByTestId("pay-continue-dex");
  await expect(go).toBeEnabled();
  await page.getByTestId("pay-amount").fill("1.5");
  await go.click();
  await close(page, "swap-services");
  await expect(page.getByTestId("swap-services")).toHaveCount(0);
  await expect(page.getByTestId("pay-amount")).toHaveValue("1.5");
  await settle(page);
  expect(await contacts(page)).toEqual([]);

  await go.click();
  await page.getByTestId("services-continue").click();
  await expect(page.getByTestId("dex-sell-review")).toBeVisible();
  await expect(page.getByTestId("dex-sell-review")).toContainText("1.5");
});

test("Stores contacts no gift card seller until the user agrees, and asks by itself once", async ({ page }) => {
  await open(page);
  const sheet = page.getByTestId("gift-services");
  const stores = async () => {
    await page.getByTestId("sidebar-explore").click();
    await page.getByTestId("explore-scope").waitFor();
  };
  await stores();
  await expect(page.getByTestId("services-names")).toHaveText("CTX, PiggyCards, Bitrefill and CardsRelay");
  await expect(page.getByTestId("gift-services")).toContainText("Bitrefill and CardsRelay also see your country.");
  await close(page, "gift-services");
  await page.getByTestId("explore-scope-all").click();
  // The directory still lists its stores, with only its own logos.
  await expect(page.locator(".explore-row, [data-testid=explore-merchant-row]", { hasText: "Bean & Barrel" }).first().locator(".explore-logo.has-image")).toBeVisible();
  const hudson = page.getByTestId("explore-merchant-row").filter({ hasText: "Hudson Market" }).first();
  await expect(hudson).toBeVisible();
  await expect(hudson.locator(".has-image")).toHaveCount(0);
  await page.getByTestId("sidebar-home").click();
  await stores();
  await settle(page);
  await expect(sheet).toHaveCount(0);

  // A gift card's own button asks again.
  await hudson.click();
  await page.getByTestId("explore-detail-pane").getByTestId("explore-buy-gift-card").click();
  await close(page, "gift-services");
  await settle(page);
  expect(await contacts(page)).toEqual([]);

  await page.getByTestId("explore-detail-pane").getByTestId("explore-buy-gift-card").click();
  await page.getByTestId("services-continue").click();
  await expect(sheet).toHaveCount(0);
  await expect(page.locator('[data-testid="explore-merchant-row"][data-gift-key="hudson market"]')).toBeVisible();
  await expect(hudson.locator(".has-image")).toBeVisible();
  expect(await contacts(page)).toEqual(expect.arrayContaining(["ctx_gift_card_merchants", "bitrefill_gift_card_merchants", "cardsrelay_gift_card_merchants"]));
});

test("sellers turned on before this version still wait, in Stores and My gift cards", async ({ page }) => {
  await open(page, "&network=mainnet&giftCards=on");
  await page.getByTestId("sidebar-explore").click();
  await expect(page.getByTestId("services-names")).toHaveText("CTX and CardsRelay");
  await close(page, "gift-services");
  await page.getByTestId("explore-my-cards").click();
  await expect(page.getByTestId("gift-services")).toBeVisible();
  await close(page, "gift-services");
  await expect(page.getByTestId("explore-scope")).toBeVisible();
  await settle(page);
  expect(await contacts(page)).toEqual([]);
  await page.getByTestId("explore-my-cards").click();
  await page.getByTestId("services-continue").click();
  await expect(page.getByTestId("gift-cards")).toBeVisible();
});

test("Choose sellers opens their switches without contacting one", async ({ page }) => {
  await open(page);
  await page.getByTestId("sidebar-explore").click();
  await page.getByTestId("services-choose").click();
  await page.getByTestId("settings-gift-cards-ctx").check();
  await page.getByTestId("sidebar-explore").click();
  await expect(page.getByTestId("services-names")).toHaveText("CTX");
  expect(await contacts(page)).toEqual([]);
});

test("agreeing to one seller does not let in another turned on later", async ({ page }) => {
  await open(page, "&network=mainnet&giftCards=on");
  await page.getByTestId("sidebar-explore").click();
  await page.getByTestId("services-continue").click();
  await expect(page.locator('[data-testid="explore-merchant-row"][data-gift-key="hudson market"]')).toBeVisible();
  await page.getByTestId("sidebar-settings").click();
  await page.getByTestId("settings-gift-cards-bitrefill").check();
  await page.getByTestId("sidebar-explore").click();
  await expect(page.getByTestId("services-names")).toHaveText("CTX, Bitrefill and CardsRelay");
  await close(page, "gift-services");
  await settle(page);
  const made = await contacts(page);
  expect(made).toContain("ctx_gift_card_merchants");
  expect(made.filter((c) => !/^(ctx|cardsrelay)_/.test(c))).toEqual([]);
  // My gift cards asks too, and a no still leaves CTX's cards; changing the sellers makes Stores ask again.
  await page.getByTestId("explore-my-cards").click();
  await close(page, "gift-services");
  await expect(page.getByTestId("gift-cards")).toBeVisible();
  await page.getByTestId("explore-my-cards-back").click();
  await page.getByTestId("sidebar-settings").click();
  await page.getByTestId("settings-gift-cards-cardsrelay").uncheck();
  await page.getByTestId("sidebar-explore").click();
  await expect(page.getByTestId("services-names")).toHaveText("CTX and Bitrefill");
});

test("a payment link's own coin amount waits for the agreement without a false error", async ({ page }) => {
  await open(page);
  await page.getByTestId("sidebar-pay").click();
  await page.getByTestId("pay-address").fill(`bitcoin:${BTC}?amount=0.001`);
  await expect(page.getByTestId("pay-continue-dex")).toBeEnabled();
  await expect(page.getByTestId("pay-amount")).toHaveValue("0.001");
  await expect(page.getByTestId("pay-address-form").getByRole("alert")).toHaveCount(0);
  await page.getByTestId("pay-continue-dex").click();
  await page.getByTestId("services-continue").click();
  await expect(page.getByTestId("pay-amount")).toHaveValue("0.001");
  await expect(page.getByTestId("pay-continue-dex")).toBeEnabled();
  await page.getByTestId("pay-continue-dex").click();
  await expect(page.getByTestId("dex-sell-review")).toContainText("0.001");
});

test("CardsRelay, agreed to before it saw the country, is asked about again and not called before a yes", async ({ page }) => {
  const sheet = page.getByTestId("gift-services");
  const cardsrelay = async () => (await contacts(page)).filter((c) => c.startsWith("cardsrelay_"));
  await page.addInitScript(() => ["ctx", "piggy", "bitrefill", "cardsrelay"].forEach((s) => localStorage.setItem(`dw.services.agreed.${s}`, "1")));
  await open(page, "&network=mainnet&giftCards=on");
  await page.getByTestId("sidebar-explore").click();
  await expect(page.getByTestId("services-names")).toHaveText("CTX and CardsRelay");
  await expect(page.getByTestId("gift-services")).toContainText("CardsRelay also sees your country.");
  await close(page, "gift-services");
  await expect(page.locator('[data-testid="explore-merchant-row"][data-gift-key="hudson market"]')).toBeVisible();
  await settle(page);
  expect(await contacts(page)).toContain("ctx_gift_card_merchants");
  expect(await cardsrelay()).toEqual([]);
  // A no stands: My gift cards doesn't ask about a seller that isn't on, and nothing turns on.
  await page.getByTestId("explore-my-cards").click();
  await expect(page.getByTestId("gift-cards")).toBeVisible();
  await settle(page);
  await expect(sheet).toHaveCount(0);
  await page.getByTestId("explore-my-cards-back").click();
  await page.getByTestId("sidebar-settings").click();
  await expect(page.getByTestId("settings-gift-cards-cardsrelay")).not.toBeChecked();
  expect(await cardsrelay()).toEqual([]);

  await page.getByTestId("settings-gift-cards-cardsrelay").check();
  await page.getByTestId("sidebar-explore").click();
  await page.getByTestId("services-continue").click();
  await expect.poll(cardsrelay).toContain("cardsrelay_gift_card_merchants");
  await expect(sheet).toHaveCount(0);
});

test("one yes covers CardsRelay too, and after a no another country lists no US gift card store", async ({ page }) => {
  await open(page, "&network=mainnet&giftCards=on");
  await page.getByTestId("sidebar-explore").click();
  await close(page, "gift-services");
  await page.getByTestId("explore-scope-all").click();
  const rows = page.getByTestId("explore-merchant-row");
  await expect(rows.filter({ hasText: "Hudson Market" })).toHaveCount(1);
  await page.getByTestId("explore-filters").click();
  await page.getByTestId("gift-country-select").click();
  await page.getByTestId("gift-country-select-ES").click();
  await page.getByTestId("explore-filter-apply").click();
  await expect(rows.filter({ hasText: "Hudson Market" })).toHaveCount(0);
  await expect(rows.filter({ hasText: "Cloudline VPN" })).toHaveCount(1);
  expect(await contacts(page)).toEqual([]);
  await page.getByTestId("explore-my-cards").click();
  await page.getByTestId("services-continue").click();
  await page.getByTestId("explore-my-cards-back").click();
  await expect.poll(() => contacts(page)).toContain("cardsrelay_gift_card_merchants");
  await expect(page.getByTestId("gift-services")).toHaveCount(0);
});

test.describe("on a new wallet whose system is set to Germany", () => {
  test.use({ locale: "en-DE" });
  test("a no lists no US gift card store, and the filters still offer every country", async ({ page }) => {
    await open(page);
    await page.getByTestId("sidebar-explore").click();
    await close(page, "gift-services");
    await page.getByTestId("explore-scope-all").click();
    const rows = page.getByTestId("explore-merchant-row");
    await expect(rows.filter({ hasText: "Cloudline VPN" })).toHaveCount(1);
    await expect(rows.filter({ hasText: "Hudson Market" })).toHaveCount(0);
    // Only gift cards wanted: the empty list asks again.
    await page.getByTestId("explore-filters").click();
    await page.getByTestId("explore-filter-payment").getByRole("button", { name: "Gift card" }).click();
    await page.getByTestId("explore-filter-apply").click();
    await page.getByTestId("explore-empty-ask").click();
    await close(page, "gift-services");
    await page.getByTestId("explore-filters").click();
    await page.getByTestId("explore-filter-payment").getByRole("button", { name: "Any" }).click();
    await expect(page.getByTestId("gift-country-select")).toContainText("Germany");
    await page.getByTestId("gift-country-select").click();
    await page.getByTestId("gift-country-select-US").click();
    await page.getByTestId("explore-filter-apply").click();
    await expect(rows.filter({ hasText: "Hudson Market" })).toHaveCount(1);
    expect(await contacts(page)).toEqual([]);
  });
});
