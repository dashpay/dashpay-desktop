import { expect, test, type Page } from "@playwright/test";
import { exact } from "../src/format/amount";
import { minorToDuffs } from "../src/format/fiat";
import { FIXTURE_NOW } from "../src/fixture/wallet";
import { fixtureUrl, sendFromDash } from "./helpers";
import { PAYEE } from "./wallet";

// An amount typed with a comma, as a keyboard for German or French has it (src/format/typedAmount.ts): "0,5" pays what
// "0.5" pays, the field keeps what was typed, and Review shows the app's own form. What could be two numbers is refused.

const UNCLEAR = ["1,000", "1.234,50", "1,234.50"];
const MAIN_PAYEE = "XXdjeVZqmWp4ZcVJ2Hh8hcFhUzFE8wD1Cd";

async function open(page: Page, scenario: string, extra = "") {
  await page.goto(fixtureUrl(scenario, "light", extra));
  await page.getByTestId("toolbar").waitFor();
}

async function review(page: Page) {
  await page.getByTestId("pay-continue").and(page.locator(":enabled")).waitFor();
  await page.getByTestId("pay-continue").click();
  return page.getByTestId("pay-confirm-amount");
}

test("Send: the field keeps the comma, Review and the draft have the amount it means", async ({ page }) => {
  await open(page, "funded");
  await page.getByTestId("sidebar-pay").click();
  await page.getByTestId("pay-address").fill(PAYEE);
  await sendFromDash(page);
  const field = page.getByTestId("pay-amount");
  for (const typed of UNCLEAR) {
    await field.fill(typed);
    await expect(field, typed).toHaveAttribute("aria-invalid", "true");
    await expect(page.getByTestId("pay-continue"), typed).toBeDisabled();
  }
  await field.fill("0,25");
  await expect(field).toHaveAttribute("aria-invalid", "false");
  const amount = await review(page);
  await expect(field).toHaveValue("0,25");
  await expect(amount).toContainText("0.25");
  await expect(page.getByTestId("pay-confirm")).not.toContainText("0,25");
  expect(await page.evaluate(() => Object.values(window.__dwFixture!.world.send.drafts).map((d) => d.recipients[0]?.amount))).toContain(25_000_000);
});

test("Send in dollars: a comma converts as a point does, and switching units with one changes nothing", async ({ page }) => {
  await open(page, "fiat");
  await page.getByTestId("sidebar-pay").click();
  await page.getByTestId("pay-address").fill(MAIN_PAYEE);
  await sendFromDash(page);
  const [field, other, toggle] = [page.getByTestId("pay-amount"), page.getByTestId("pay-amount-other"), page.getByTestId("pay-amount-toggle")];
  await field.fill("1,23456789");
  await expect(other).toContainText("$60.61");
  await toggle.click();
  await expect(field).toHaveValue("60.61");
  await expect(other).toHaveText("1.23 DASH");
  await expect(other.locator("[title]")).toHaveAttribute("title", "1.23456789 DASH");
  await toggle.click();
  await expect(field).toHaveValue("1,23456789");
  await expect(other).toContainText("$60.61");

  await toggle.click();
  const duffs = Number(minorToDuffs(1250n, "49.0967", "USD"));
  await field.fill("12,50");
  await expect(other).toHaveText(/^0\.\d{4} DASH$/);
  await expect(other.locator("[title]")).toHaveAttribute("title", `${exact(duffs, false, "DASH")} DASH`);
  for (const typed of UNCLEAR) {
    await field.fill(typed);
    await expect(other, typed).toHaveCount(0);
    await expect(page.getByTestId("pay-continue"), typed).toBeDisabled();
  }
  await field.fill("12,50");
  await expect(await review(page)).toContainText(exact(duffs, false, "DASH"));
  await page.keyboard.press("Escape");
  await toggle.click();
  await expect(field).toHaveValue(exact(duffs, false, "DASH"));
});

test("Swap: Sell quotes what the comma means, and says how to write what is unclear", async ({ page }) => {
  await open(page, "funded", "&network=mainnet");
  await page.getByTestId("sidebar-swap").click();
  await page.getByTestId("dex-start-sell").click();
  const field = page.getByTestId("dex-sell-amount");
  for (const typed of UNCLEAR) {
    await field.fill(typed);
    await expect(page.getByTestId("dex-sell-flow"), typed).toContainText("Use a dot (.) for decimals.");
    await expect(page.getByTestId("dex-sell-next-dest"), typed).toBeDisabled();
  }
  await field.fill("1,5");
  await expect(page.getByTestId("dex-sell-dry-quote")).toBeVisible();
  await expect(field).toHaveValue("1,5");
  await page.getByTestId("dex-sell-next-dest").click();
  await page.getByTestId("dex-sell-address").fill("bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4");
  await page.getByTestId("dex-sell-next-review").click();
  await expect(page.getByTestId("dex-sell-summary-line")).toContainText("1.5 DASH");
});

test("Receive's request and Activity's smallest amount take a comma", async ({ page }) => {
  await open(page, "funded");
  await page.getByTestId("sidebar-receive").click();
  await page.getByTestId("request-amount").fill("0,25");
  await page.getByTestId("request-create").click();
  await expect(page.getByTestId("request-uri")).toContainText("?amount=0.25");
  await page.keyboard.press("Escape");
  await page.getByTestId("sidebar-activity").click();
  const min = page.getByTestId("tx-min-amount");
  await min.fill("1,000");
  await expect(min).toHaveAttribute("aria-invalid", "true");
  await min.fill("0,5");
  await expect(min).toHaveAttribute("aria-invalid", "false");
});

test("a token amount: Review names it as it is sent", async ({ page }) => {
  await open(page, "dashpay-tokens");
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "pay" }));
  await page.getByTestId("pay-tokens").click();
  const row = page.locator('[data-testid=tokens-row][data-token="GEMtokenFixture1111111111111111111111111111"]');
  await row.getByTestId("tokens-shielded-balance").waitFor();
  await row.click();
  await page.getByTestId("token-send").click();
  await page.getByTestId("token-send-recipient").fill("tdash1" + "q9".repeat(36));
  await page.getByTestId("token-send-amount").fill("1,000");
  await expect(page.getByTestId("token-send-review")).toBeDisabled();
  await page.getByTestId("token-send-amount").fill("12,5");
  await page.getByTestId("token-send-review").click();
  await expect(page.getByTestId("token-send-sheet")).toContainText("12.5");
  await expect(page.getByTestId("token-send-sheet")).not.toContainText("12,5");
});

test("a shared masternode's setup takes the share it says is left, in German", async ({ page }) => {
  await page.clock.setFixedTime(FIXTURE_NOW);
  await open(page, "sh-capability-active", "&lang=de");
  await page.getByTestId("sidebar-masternodes").click();
  await page.getByTestId("mn-shared").click();
  await page.getByTestId("sh-start-continue").click();
  await page.getByTestId("sh-setup-add").click();
  await page.getByTestId("sh-setup-amount-0").fill("333,3333");
  await page.getByTestId("sh-setup-amount-1").fill("333.333");
  await page.getByTestId("sh-setup-amount-2").fill("");
  const total = page.getByTestId("sh-setup-total");
  await expect(total).toContainText("333.3337");
  await page.getByTestId("sh-setup-amount-2").fill("333.3337");
  await expect(total).not.toContainText("333");
});
