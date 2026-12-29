import { expect, test, type Page } from "./base";
import { onePlainCoin } from "./fixtureCoins";
import { openPhone } from "./phone";

// Another coin's code read by the phone's scanner goes on as a Dash code does: one that names an amount opens the
// review of a swap that delivers exactly that amount.
const BTC = "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4";
const DOGE = "DH5yaieqoZN36fDVciNyRueRGvGLR3mr7L";
const EVM = "0x60F5fbf16B71914B674fD28e68E3425b4C7Fb6FA";

async function scan(page: Page, project: string, code: string, { extra = "", duffs = 0, hold = null as "dex_assets" | "dex_quote" | "unshield_quote" | null } = {}) {
  await openPhone(page, "funded", "light", `&network=mainnet&nativeScan=1${extra}`, project.startsWith("android") ? "android" : "ios");
  if (duffs) await onePlainCoin(page, duffs);
  const release = hold && (await page.evaluateHandle((command) => window.__dwFixture!.hold(command, undefined, true), hold));
  await page.getByTestId("shortcut-scan").tap();
  await expect(page.getByTestId("scan-screen")).toHaveAttribute("data-state", "live");
  await page.evaluate((text) => window.__dwFixture!.shellEvent({ kind: "scanned", texts: [text] }), code);
  await expect(page.getByTestId("scan-screen")).toHaveCount(0);
  return () => release?.evaluate((done) => done());
}

const swapCalls = (page: Page) => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c.startsWith("dex_") && c !== "dex_orders"));

for (const [name, code, address, amount] of [
  ["a Bitcoin code in capitals", `BITCOIN:${BTC.toUpperCase()}?AMOUNT=0.0001`, BTC, "0.0001 BTC"],
  ["a Dogecoin code", `dogecoin:${DOGE}?amount=12.5`, DOGE, "12.5 DOGE"],
] as const)
  test(`${name} opens the review of exactly its amount`, async ({ page }, info) => {
    await scan(page, info.project.name, code);
    const review = page.getByTestId("dex-sell-review");
    await expect(review).toBeVisible({ timeout: 15_000 });
    await expect(page.getByTestId("dex-sell-requested-from-pay")).toHaveText(amount);
    await expect(page.getByTestId("dex-sell-summary-line")).toContainText(`→ ${amount}`);
    await expect(page.getByTestId("dex-sell-dest-shown")).toHaveText(address);
    await expect(page.getByTestId("dex-sell-confirm")).toBeEnabled();
  });

test("an amount finer than 8 decimals waits for the coins, without a false error", async ({ page }, info) => {
  const release = await scan(page, info.project.name, `ethereum:${EVM}@1?value=1.23456789012e16`, { hold: "dex_assets" });
  await expect(page.getByTestId("pay-amount")).toHaveValue("0.0123456789012", { timeout: 15_000 });
  await page.waitForTimeout(1500);
  await expect(page.locator(".pay-amount-row .field-error")).toHaveCount(0);
  await release();
  await expect(page.getByTestId("dex-sell-requested-from-pay")).toHaveText("0.0123456789012 ETH", { timeout: 15_000 });
});

test("an amount changed while its quote is read stays on Send", async ({ page }, info) => {
  const release = await scan(page, info.project.name, `dogecoin:${DOGE}?amount=12.5`, { hold: "dex_quote" });
  await expect(page.getByTestId("pay-amount")).toHaveValue("12.5", { timeout: 15_000 });
  await page.getByTestId("pay-amount").tap();
  await page.getByTestId("amount-key-0").tap();
  await release();
  await expect(page.getByTestId("pay-continue-dex")).toBeEnabled({ timeout: 15_000 });
  await page.waitForTimeout(600);
  await expect(page.getByTestId("pay-amount")).toHaveValue("12.50");
  await expect(page.getByTestId("dex-sell-review")).toHaveCount(0);
});

test("the first scan asks about the swap services, then goes on to the review", async ({ page }, info) => {
  await scan(page, info.project.name, `dogecoin:${DOGE}?amount=12.5`, { extra: "&services=ask" });
  await expect(page.getByTestId("swap-services")).toBeVisible({ timeout: 15_000 });
  expect(await swapCalls(page)).toEqual([]);
  await page.getByTestId("services-continue").tap();
  await expect(page.getByTestId("dex-sell-review")).toBeVisible({ timeout: 15_000 });
  await expect(page.getByTestId("dex-sell-requested-from-pay")).toHaveText("12.5 DOGE");
});

test("a no to the swap services stays on Send with the amount, and is not asked again", async ({ page }, info) => {
  await scan(page, info.project.name, `dogecoin:${DOGE}?amount=12.5`, { extra: "&services=ask" });
  await page.getByTestId("swap-services").getByRole("button", { name: "Close", exact: true }).tap({ timeout: 15_000 });
  await page.waitForTimeout(600);
  await expect(page.getByTestId("swap-services")).toHaveCount(0);
  await expect(page.getByTestId("pay-amount")).toHaveValue("12.5");
  expect(await swapCalls(page)).toEqual([]);
});

test("an amount over the balance stays on Send and says so", async ({ page }, info) => {
  await scan(page, info.project.name, `bitcoin:${BTC}?amount=5`, { duffs: 50_000_000 });
  await expect(page.locator(".pay-amount-row .field-error").first()).toHaveText("More than you can send", { timeout: 15_000 });
  await expect(page.getByTestId("pay-amount")).toHaveValue("5");
  await expect(page.getByTestId("pay-continue-dex")).toBeDisabled();
});

test("too little Dash is known before the swap opens, however slowly the Shielded balance answers", async ({ page }, info) => {
  const release = await scan(page, info.project.name, `bitcoin:${BTC}?amount=5`, { duffs: 50_000_000, hold: "unshield_quote" });
  await expect(page.getByTestId("pay-amount-other")).toHaveText(/DASH$/, { timeout: 15_000 });
  await page.waitForTimeout(1000);
  await expect(page.getByTestId("pay-amount")).toHaveValue("5");
  await expect(page.locator(".pay-amount-row .field-error")).toHaveCount(0);
  await release();
  await expect(page.locator(".pay-amount-row .field-error").first()).toHaveText("More than you can send", { timeout: 15_000 });
  await expect(page.getByTestId("pay-amount")).toHaveValue("5");
});

test("an Ethereum code that names no network leaves it to choose on Send", async ({ page }, info) => {
  await scan(page, info.project.name, `ethereum:${EVM}?value=5e15`);
  await expect(page.getByTestId("pay-continue-dex")).toBeEnabled({ timeout: 15_000 });
  await expect(page.getByTestId("pay-amount")).toHaveValue("0.005");
  await page.waitForTimeout(600);
  await expect(page.getByTestId("pay-address-form")).toBeVisible();
});
