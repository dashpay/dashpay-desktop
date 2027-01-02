import { expect, type Page } from "@playwright/test";
import type { CheckoutKind, Unit } from "./giftCheckoutUnit";
import { fixtureUrl } from "./helpers";

const toggle = (page: Page, name: string) => page.getByRole("checkbox", { name, exact: true });

async function toStores(page: Page) {
  await page.getByTestId("sidebar-explore").click();
  if (await page.getByTestId("explore-my-cards-back").isVisible()) await page.getByTestId("explore-my-cards-back").click();
  await page.getByTestId("explore-scope-all").click();
}

async function openGift(page: Page, key: string) {
  await page.locator(`[data-testid="explore-merchant-row"][data-gift-key="${key}"]`).click();
  const buy = page.getByTestId("explore-detail-pane").getByTestId("explore-buy-gift-card");
  const pane = page.getByTestId("gift-purchase-pane");
  await expect(pane.or(buy)).toBeVisible();
  if (!(await pane.isVisible())) await buy.click();
  await expect(pane).toBeVisible();
}

/** Chooses `provider` in the card's "Choose a provider" list. */
export async function chooseSeller(page: Page, provider: string) {
  await page.getByTestId("gift-provider-picker").click();
  await page.getByTestId(`gift-offer-${provider}`).click();
  await expect(page.getByTestId("gift-provider-picker")).toHaveAttribute("data-provider", provider);
}

async function ctxSignIn(page: Page) {
  await page.getByTestId("ctx-account-panel").getByLabel("Email", { exact: true }).fill("ctx@example.invalid");
  await page.getByRole("button", { name: "Send login code" }).click();
  await page.getByLabel("Verification code", { exact: true }).fill("123456");
  await page.getByRole("button", { name: "Verify" }).click();
  await expect(page.getByTestId("ctx-account-panel")).toHaveCount(0);
}

/** Opens a checkout of `kind` in a window with `unit` chosen in Settings; returns its amount. */
export async function windowCheckout(page: Page, kind: CheckoutKind, unit: Unit) {
  await page.goto(fixtureUrl("funded", "light", "&network=mainnet"));
  await expect(page.getByTestId("sidebar-explore")).toBeVisible();
  await page.getByTestId("sidebar-settings").click();
  await page.getByTestId(`settings-unit-${unit}`).click();
  await expect(page.getByTestId(`settings-unit-${unit}`)).toHaveAttribute("aria-pressed", "true");
  await toggle(page, kind === "piggy" ? "PiggyCards" : kind === "bitrefill" ? "Bitrefill" : "CTX").check({ timeout: 3000 });
  await toStores(page);
  if (kind === "piggy") {
    await page.getByTestId("explore-my-cards").click();
    await page.getByTestId("gift-accounts-toggle").click();
    await page.getByLabel("Email", { exact: true }).fill("fixture@example.invalid");
    await page.getByLabel("I accept the PiggyCards terms and conditions").check();
    await page.getByRole("button", { name: "Send email code" }).click();
    await page.getByLabel("Email code", { exact: true }).fill("123456");
    await page.getByRole("button", { name: "Verify email" }).click();
    await page.getByTestId("gift-accounts-drawer").getByRole("button", { name: "Close", exact: true }).click();
    await toStores(page);
    await openGift(page, "hudson market");
    await page.getByTestId("gift-amount-2500").click();
    await page.getByTestId("gift-quote-submit").click();
    return page.locator(".gift-checkout .gift-quote > .amount");
  }
  if (kind === "bitrefill") {
    await page.getByTestId("explore-filters").click();
    await page.getByTestId("gift-country-select").click();
    await page.getByTestId("gift-country-select-DE").click();
    await page.getByTestId("explore-filter-apply").click();
    await openGift(page, "amazon de");
    await page.getByTestId("gift-amount-2500").click();
    await page.getByTestId("gift-quote-submit").click();
    await page.getByTestId("bitrefill-guest-email-input").fill("guest@example.invalid");
    await page.getByTestId("bitrefill-guest-buy").click();
    return page.locator(".gift-checkout .gift-quote > .amount");
  }
  if (kind === "ctx-request") await page.evaluate(() => void (window.__dwFixture!.world.ctxPaymentRequest = "acknowledged"));
  await openGift(page, "hudson market");
  await page.getByTestId("gift-purchase-pane").getByLabel("Card value (USD)").fill("25");
  await page.getByTestId("gift-quote-submit").click();
  await ctxSignIn(page);
  await page.getByTestId("gift-quote-submit").click();
  const checkout = kind === "ctx-request" ? page.getByTestId("ctx-request-checkout") : page.locator(".gift-checkout:not([data-testid])");
  return checkout.locator(".gift-quote > .amount");
}
