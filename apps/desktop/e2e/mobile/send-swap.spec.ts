import { expect, test, type Page } from "./base";
import { fixtureUrl } from "../helpers";
import { onePlainCoin } from "./fixtureCoins";
import { horizontalOverflow, openPhone, settle } from "./phone";

// A payment another chain's address takes through a swap is Send's own form on a phone: the same amount row,
// From row and footer at the same places as a payment to a Dash address, with the figure that arrives under From.

const BTC = "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4";
const EVM = "0x60F5fbf16B71914B674fD28e68E3425b4C7Fb6FA";
const DASH = "XNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";
const ARB_USDC = "ARB.USDC-0XAF88D065E77C8CC2239327C5EDB3A432268E5831";
const os = (name: string) => (name.startsWith("android") ? "android" : "ios");

async function open(page: Page, project: string, address: string, scale = "1", oneCoin = true) {
  await openPhone(page, "funded", "light", `&network=mainnet&textScale=${scale}`, os(project));
  if (oneCoin) await onePlainCoin(page, 50_000_000);
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await page.getByTestId("pay-address").fill(address);
  await page.getByTestId("amount-keypad").waitFor();
  await settle(page);
}

async function press(page: Page, keys: string) {
  for (const k of keys) await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
}

const row = (page: Page) => page.locator(".pay-amount-row");
const line = (page: Page) => row(page).locator(".field-error").first();

const geometry = (page: Page) =>
  page.evaluate(() => {
    const at = (sel: string) => {
      const r = document.querySelector(sel)!.getBoundingClientRect();
      return [r.left, r.top, r.width, r.height].map((n) => Math.round(n));
    };
    return {
      amount: at(".pay-amount-row .ph-amount-track"),
      max: at(".pay-amount-row .ph-amount-max"),
      under: at(".pay-amount-row .ph-amount-sub").slice(1, 2),
      from: at('[data-testid="pay-from-fold"], [data-testid="pay-from-only"]'),
      footer: at(".pay-footer"),
      action: at(".pay-footer > .dash-button"),
    };
  });

for (const scale of ["1", "1.3"])
  test(`a swap's form stands where a Dash address's does, at text size ${scale}`, async ({ page }, info) => {
    await open(page, info.project.name, DASH, scale);
    await press(page, "0.2");
    await settle(page);
    const plain = await geometry(page);
    await open(page, info.project.name, BTC, scale);
    const empty = await geometry(page);
    await press(page, "0.2");
    await settle(page);
    const typed = await geometry(page);
    expect(typed).toEqual(plain);
    expect(empty.from).toEqual(typed.from);
    expect(await horizontalOverflow(page)).toEqual([]);
  });

test("a Bitcoin address: DASH, USD and BTC typed in the one amount row", async ({ page }, info) => {
  await open(page, info.project.name, BTC);
  await expect(page.getByTestId("pay-recipient-kind")).toHaveText("Bitcoin address");
  const receive = page.getByTestId("pay-external-receive");
  const go = page.getByTestId("pay-continue-dex");
  await expect(go).toBeDisabled();

  await press(page, "0.2");
  await expect(page.getByTestId("pay-amount-other")).toHaveText(/^\$\d+\.\d\d$/);
  await expect(receive).toContainText(/≈ 0\.\d+ BTC/);
  await expect(go).toBeEnabled();

  await page.getByTestId("pay-amount-toggle").tap();
  await expect(row(page).locator(".amount-unit")).toHaveText("USD");
  await expect(page.getByTestId("pay-amount-other")).toHaveText("0.20 DASH");
  await expect(page.getByTestId("amount-keypad")).toBeVisible();

  await receive.tap();
  await expect(receive).toHaveAttribute("aria-pressed", "true");
  await expect(row(page).locator(".amount-unit")).toHaveText("BTC");
  await expect(page.getByTestId("pay-amount-other")).toHaveText(/^≈ 0\.\d{2,4} DASH$/);
  await expect(go).toBeEnabled();
  await expect(page.getByTestId("amount-keypad")).toBeVisible();

  await page.getByTestId("pay-amount-toggle").tap();
  await expect(receive).toHaveAttribute("aria-pressed", "false");
  await expect(page.getByTestId("pay-amount")).toHaveValue(/^0\.2/);
  await go.tap();
  await expect(page.getByTestId("dex-sell-review")).toBeVisible();
  await expect(page.getByTestId("dex-sell-dest-shown")).toHaveText(BTC);
  await expect(page.getByTestId("dex-sell-summary-line")).toContainText("0.2 DASH");
});

test("a refused amount is said on the row alone, as for a Dash address", async ({ page }, info) => {
  await open(page, info.project.name, BTC);
  const before = await geometry(page);
  await press(page, "9000");
  await expect(line(page)).toHaveText("More than you can send");
  await expect(page.getByTestId("pay-amount")).toHaveAttribute("aria-invalid", "true");
  // Read out as why the action is off, never drawn a second time over it.
  const reason = page.locator("#pay-external-reason");
  await expect(reason).toHaveText("Amount exceeds your spendable balance.");
  expect((await reason.boundingBox())!.width).toBeLessThanOrEqual(1);
  expect(await geometry(page)).toEqual(before);

  await page.getByTestId("pay-max").tap();
  await expect(page.getByTestId("pay-max")).toHaveAttribute("aria-pressed", "true");
  await expect(line(page)).toHaveCount(0);
  await expect(page.getByTestId("pay-continue-dex")).toBeEnabled();

  // More arrives: the amount is no longer the most, and Max stops saying it is.
  const most = await page.getByTestId("pay-amount").inputValue();
  await onePlainCoin(page, 80_000_000);
  await expect(page.getByTestId("pay-max")).toHaveAttribute("aria-pressed", "false");
  await expect(page.getByTestId("pay-amount")).toHaveValue(most);
});

test("an amount that waits for Shielded is not called too much: the reason stands over the action", async ({ page }, info) => {
  await open(page, info.project.name, BTC, "1", false);
  await page.evaluate(() => {
    const { world, emit } = window.__dwFixture!;
    const network = world.launch.network.dirName;
    world.pending.shielded!.used = true;
    world.pending.shielded!.ready = false;
    emit({ kind: "platform", network, walletId: world.wallets[0].summary.walletId, change: { domain: "shielded" } });
  });
  await press(page, "0.2");
  const reason = page.locator("#pay-external-reason");
  await expect(reason).toHaveText("Your Shielded balance is still syncing. To pay without it, choose Dash wallet under From.");
  await expect(reason).toBeInViewport({ ratio: 1 });
  expect((await reason.boundingBox())!.width).toBeGreaterThan(200);
  await expect(line(page)).toHaveCount(0);
  await expect(page.getByTestId("pay-continue-dex")).toBeDisabled();
});

test("an amount still confirming says so on the row, and when under the card", async ({ page }, info) => {
  await open(page, info.project.name, BTC, "1", false);
  // More than the 30.19697079 DASH it can spend and the 1.25 in Shielded, less than those and the 0.2 pending.
  await press(page, "31.5");
  await expect(line(page)).toHaveText(/^0\.2\d* DASH pending$/);
  await expect(page.getByTestId("pay-amount-notice")).toHaveText("Try again in a few minutes.");
});

test("From is a row that opens the balances: any, Shielded or the Dash wallet", async ({ page }, info) => {
  await open(page, info.project.name, BTC);
  await press(page, "0.6");
  const from = page.getByTestId("pay-from-value");
  await expect(from).toContainText("Any balance");
  await expect(from).toContainText("Comes from your Shielded balance.");
  await expect(page.getByTestId("pay-continue-dex")).toBeEnabled();
  await page.getByTestId("pay-from-fold").tap();
  await page.getByTestId("pay-from-core").tap();
  // The Dash wallet holds 0.5.
  await expect(from).toContainText("Dash wallet");
  await expect(page.getByTestId("pay-continue-dex")).toBeDisabled();
  await page.getByTestId("pay-from-fold").tap();
  await page.getByTestId("pay-from-shielded").tap();
  await expect(from).toContainText("Shielded balance");
  await expect(page.getByTestId("pay-continue-dex")).toBeEnabled();
  expect(await horizontalOverflow(page)).toEqual([]);
});

test("an EVM address: its network and coin are a row of the card", async ({ page }, info) => {
  await open(page, info.project.name, EVM);
  const network = page.getByTestId("pay-external-evm-select");
  await expect(network).toContainText("ETH (Ethereum)");
  await network.tap();
  await page.getByTestId(`pay-external-evm-select-${ARB_USDC}`).tap();
  await expect(network).toContainText("USDC (Arbitrum)");
  await expect(page.getByTestId("pay-external-evm-select-sheet")).toHaveCount(0);
  await page.getByTestId("pay-amount").tap();
  await press(page, "0.2");
  await expect(page.getByTestId("pay-external-receive")).toContainText(/≈ \d+\.\d\d USDC/);
});

test("a payment request's amount is typed in its own coin", async ({ page }, info) => {
  await open(page, info.project.name, `bitcoin:${BTC}?amount=0.0001`);
  await expect(page.getByTestId("pay-amount")).toHaveValue("0.0001");
  await expect(row(page).locator(".amount-unit")).toHaveText("BTC");
  await expect(page.getByTestId("pay-external-uri-amount")).toHaveText("Payment request asks for 0.0001 BTC.");
  await expect(page.getByTestId("pay-continue-dex")).toBeEnabled();
});

// The phone projects' user agent would make it a phone, keypad and all: this one is a desktop browser's.
test.describe("a narrow desktop window", () => {
  test.use({ userAgent: "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36" });
  test("in a window as narrow as a phone the amount and its units are the window's", async ({ page }) => {
    await page.goto(fixtureUrl("funded", "light", "&network=mainnet"));
    await page.getByTestId("tab-money").tap();
    await page.getByTestId("money-send").tap();
    await page.getByTestId("pay-address").fill(BTC);
    await expect(page.getByTestId("pay-unit-asset")).toBeVisible();
    await page.getByTestId("pay-amount").fill("9000");
    expect((await page.getByTestId("pay-amount").boundingBox())!.width).toBeGreaterThan(60);
    await expect(page.locator("#pay-external-reason")).toHaveText("Amount exceeds your spendable balance.");
    expect((await page.locator("#pay-external-reason").boundingBox())!.width).toBeGreaterThan(60);
    expect(await horizontalOverflow(page)).toEqual([]);
  });
});
