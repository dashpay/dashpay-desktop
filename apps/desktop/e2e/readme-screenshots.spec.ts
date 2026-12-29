import { expect, test, type Page } from "@playwright/test";
import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { fixtureUrl, fontsReady } from "./helpers";

const output = resolve(import.meta.dirname, "../../../docs/screenshots/readme");

test.describe.configure({ mode: "serial" });
test.use({ viewport: { width: 1440, height: 900 }, deviceScaleFactor: 1 });
test.skip(!process.env.DW_README_SHOTS, "Run apps/desktop/scripts/readme-screenshots.sh to regenerate README screenshots");

type Theme = "light" | "dark";

const HOME_MN_HASH = "4e".repeat(32);

async function open(page: Page, scenario: string, theme: Theme, extra = "") {
  await page.goto(fixtureUrl(scenario, theme, `&mainnetLook=1${extra}`));
  await expect(page.getByTestId("toolbar")).toBeVisible();
  await fontsReady(page);
}

async function capture(page: Page, name: string) {
  await page.screenshot({ path: resolve(output, `${name}.png`), animations: "disabled", caret: "hide" });
}

test("capture the README product tour", async ({ page }) => {
  mkdirSync(output, { recursive: true });
  await open(page, "dashpay-registered", "dark");
  await expect(page.getByTestId("hero")).toBeVisible();
  await capture(page, "home-dark");

  await open(page, "dashpay-registered", "light");
  await expect(page.getByTestId("hero")).toBeVisible();
  await capture(page, "home-light");

  await open(page, "dashpay-registered", "dark");
  await page.getByTestId("sidebar-pay").click();
  await expect(page.getByTestId("page-pay")).toBeVisible();
  await capture(page, "send-dark");

  await open(page, "dashpay-registered", "dark");
  await page.getByTestId("sidebar-contacts").click();
  await expect(page.getByTestId("page-contacts")).toBeVisible();
  await page.getByTestId("contact-row").filter({ hasText: "Bob Builder" }).click();
  await expect(page.getByRole("heading", { level: 2, name: "Bob Builder" })).toBeVisible();
  await expect(page.getByText("Loading payments...")).toHaveCount(0);
  await capture(page, "contacts-dark");

  await open(page, "dashpay-registered", "dark");
  await page.getByTestId("sidebar-receive").click();
  await expect(page.getByTestId("receive-card")).toBeVisible();
  await page.getByTestId("shielded-receive-open").click();
  await expect(page.getByTestId("shielded-receive-section")).toBeVisible();
  await expect(page.getByTestId("shielded-receive-address")).toContainText(/^dash1z/, { timeout: 5000 });
  await capture(page, "shielded-dark");

  await open(page, "dashpay-registered", "dark");
  await page.getByTestId("sidebar-swap").click();
  await expect(page.getByTestId("dex-portal")).toBeVisible();
  await page.getByTestId("dex-start-sell").click();
  await expect(page.getByTestId("dex-sell-flow")).toBeVisible();
  await page.getByTestId("dex-sell-amount").fill("1.5");
  await expect(page.getByTestId("dex-sell-dry-quote")).toBeVisible();
  await capture(page, "swap-dark");

  await open(page, "dashpay-registered", "dark");
  await page.getByTestId("sidebar-settings").click();
  await page.getByTestId("settings-gift-cards-piggycards").check();
  await page.getByTestId("settings-gift-cards-ctx").check();
  await page.getByTestId("sidebar-explore").click();
  await page.getByTestId("explore-scope-all").click();
  await page.getByTestId("explore-my-cards").click();
  await page.getByTestId("gift-accounts-toggle").click();
  const piggy = page.getByTestId("piggy-account-panel");
  await piggy.getByLabel("Email", { exact: true }).fill("alice@example.invalid");
  await piggy.getByLabel("I accept the PiggyCards terms and conditions").check();
  await piggy.getByRole("button", { name: "Send email code" }).click();
  await piggy.getByLabel("Email code", { exact: true }).fill("123456");
  await piggy.getByRole("button", { name: "Verify email" }).click();
  await piggy.getByRole("button", { name: "Sign out" }).waitFor();
  await page.getByTestId("gift-accounts-drawer").getByRole("button", { name: "Close", exact: true }).click();
  await page.getByTestId("explore-my-cards-back").click();
  const hudson = page.locator('[data-testid="explore-merchant-row"][data-gift-key="hudson market"]');
  await expect(page.locator('[data-testid="explore-merchant-row"][data-gift-key="corner roast coffee"]')).toBeVisible();
  await hudson.click();
  await page.getByTestId("gift-mode-fixed").click();
  await page.getByTestId("gift-amount-2500").click();
  await expect(page.getByTestId("gift-summary")).toBeVisible();
  await page.getByRole("button", { name: "Continue to payment" }).evaluate((button) => {
    button.style.scrollMarginBottom = "8px";
    button.scrollIntoView({ block: "end" });
  });
  await capture(page, "gift-cards-dark");

  await open(page, "coinjoin-mixing", "dark");
  await page.getByTestId("sidebar-coinJoin").click();
  await expect(page.getByTestId("page-coinJoin")).toBeVisible();
  await capture(page, "coinjoin-dark");

  await open(page, "mn-list", "dark");
  await page.getByTestId("sidebar-masternodes").click();
  await expect(page.getByTestId("page-masternodes")).toBeVisible();
  await page.getByTestId(`mn-row-${HOME_MN_HASH}`).click();
  await expect(page.getByRole("heading", { level: 2, name: "Home node" })).toBeVisible();
  await capture(page, "masternodes-dark");

  await open(page, "dashpay-two-wallets", "dark");
  await expect(page.getByTestId("hero")).toBeVisible();
  await page.getByTestId("toolbar-wallet-picker").click();
  await expect(page.getByTestId("toolbar-wallet-menu")).toBeVisible();
  await capture(page, "multi-wallet-dark");
});
