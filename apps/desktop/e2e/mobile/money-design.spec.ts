import { expect, test, type Page } from "./base";
import { fixtureUrl, sendFromDash } from "../helpers";
import { horizontalOverflow, openPhone, settle } from "./phone";

// The money screens' second design round on a phone: the amount is a display (no field box, the unit
// after the digits, the other currency as the switch), one quiet fee line in money, a keypad that
// reads as each OS's own, Transfer's fee at phone precision, Shielded receive like Dash's, and the
// request sheet titled for what it is.

const ADDRESS = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";

async function apis(page: Page) {
  await page.addInitScript(() => {
    const w = window as unknown as { __clip: string; __shared: unknown[] };
    w.__clip = "";
    w.__shared = [];
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { readText: async () => w.__clip, writeText: async (t: string) => void (w.__clip = t) } });
    navigator.share = async (data) => void w.__shared.push(data);
  });
}

async function openSend(page: Page, os: "ios" | "android" = "ios") {
  await apis(page);
  if (os === "ios") await openPhone(page, "fiat-testnet-dashpay");
  else {
    await page.goto(fixtureUrl("fiat-testnet-dashpay", "light", "&device=android"));
    await page.getByTestId("compact-topbar").waitFor();
  }
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await page.getByTestId("pay-address").fill(ADDRESS);
  await expect(page.getByTestId("amount-keypad")).toBeVisible();
  await sendFromDash(page);
  await page.getByTestId("pay-amount").tap();
}

const key = async (page: Page, keys: string) => {
  for (const k of keys) await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
};

test("Send: the amount is a display, the glyph after the digits; the fiat line switches the currency", async ({ page }) => {
  await openSend(page);
  await key(page, "0.25");
  const amount = page.getByTestId("pay-amount");
  await expect(amount).toBeFocused();
  const box = await amount.evaluate((e) => {
    const s = getComputedStyle(e);
    return { border: s.borderTopWidth, shadow: s.boxShadow, outline: s.outlineStyle, bg: s.backgroundColor };
  });
  expect(box).toEqual({ border: "0px", shadow: "none", outline: "none", bg: "rgba(0, 0, 0, 0)" });
  const unit = page.locator(".amount-display .amount-unit .glyph");
  await expect(unit).toBeVisible();
  // The unit sits right after the digits, not at the row's end.
  const digits = (await amount.boundingBox())!;
  const glyph = (await unit.boundingBox())!;
  expect(glyph.x - (digits.x + digits.width)).toBeLessThan(16);
  // The field's name is for a screen reader: the shared amount track draws its label's words at no size.
  await expect(page.locator(".pay-amount-main .ph-amount-track")).toHaveCSS("font-size", "0px");
  // A tap on the other currency's line types in it.
  const other = (await page.getByTestId("pay-amount-other").boundingBox())!;
  await page.touchscreen.tap(other.x + other.width / 2, other.y + other.height / 2);
  await expect(page.getByTestId("pay-amount-toggle")).toHaveAttribute("aria-pressed", "true");
  await expect(page.locator(".amount-display .amount-unit")).toHaveText("USD");
  expect(await horizontalOverflow(page)).toEqual([]);
});

test("Send: one quiet fee line in money above Review; the total is the Review's", async ({ page }) => {
  await openSend(page);
  await key(page, "0.25");
  await expect(page.getByTestId("pay-fee-line")).toHaveText("Network fee $0.01");
  await expect(page.getByTestId("pay-total")).toHaveCount(0);
  await expect(page.getByTestId("pay-footer")).not.toContainText(/\d\.\d{8}/);
});

test("Send: the keypad is flat digits on both OSes, as their own keypads are, with a press state", async ({ page }) => {
  const look = () => page.getByTestId("amount-key-5").evaluate((e) => {
    const s = getComputedStyle(e);
    return { fill: s.backgroundColor, radius: s.borderTopLeftRadius };
  });
  await openSend(page, "ios");
  expect((await look()).fill).toBe("rgba(0, 0, 0, 0)");
  await page.goto("about:blank");
  await openSend(page, "android");
  const android = await look();
  expect(android.fill).toBe("rgba(0, 0, 0, 0)");
  // Android's press is a round tint, the delete key's too.
  expect(parseFloat(android.radius)).toBeGreaterThan(100);
  await expect(page.getByTestId("amount-key-delete")).toHaveCSS("background-color", "rgba(0, 0, 0, 0)");
  await settle(page);
  // Review stays above the keypad.
  const review = (await page.getByTestId("pay-continue").boundingBox())!;
  const pad = (await page.getByTestId("amount-keypad").boundingBox())!;
  expect(review.y + review.height).toBeLessThanOrEqual(pad.y + 1);
});

test("Transfer: the amount as on Send, the fee in money and what arrives short", async ({ page }) => {
  await apis(page);
  await openPhone(page, "fiat-testnet");
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-transfer").tap();
  await page.getByTestId("transfer-amount").tap();
  await key(page, "0.5");
  await expect(page.locator(".transfer-amount-row .amount-unit .glyph")).toBeVisible();
  await expect(page.getByTestId("transfer-amount-fiat")).toBeVisible();
  await expect(page.getByTestId("transfer-fee")).toHaveText(/^Fee (< )?\$\d/);
  await expect(page.getByTestId("transfer-fee")).not.toContainText(/\d\.\d{8}/);
});

test("Receive: Shielded copies on a tap and shares like Dash; the request sheet is titled Payment request", async ({ page }) => {
  await apis(page);
  await openPhone(page, "fiat-testnet-dashpay");
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-receive").tap();
  await page.getByTestId("shielded-receive-open").tap();
  const copy = page.getByTestId("shielded-receive-copy");
  await expect(copy).toBeVisible();
  const address = (await page.getByTestId("shielded-receive-address-text").textContent())!;
  await copy.tap();
  expect(await page.evaluate(() => (window as unknown as { __clip: string }).__clip)).toBe(address.replace(/\s/g, ""));
  await page.getByTestId("shielded-receive-share").tap();
  expect(await page.evaluate(() => (window as unknown as { __shared: { text: string }[] }).__shared.map((s) => s.text))).toEqual([address.replace(/\s/g, "")]);
  await page.getByTestId("receive-select-dash").tap();
  await page.getByTestId("request-fold").tap();
  await page.getByTestId("request-amount").tap();
  await key(page, "1");
  await page.getByTestId("request-create").tap();
  await expect(page.getByTestId("request-sheet").getByRole("heading").first()).toHaveText("Payment request");
  await expect(page.getByTestId("request-copy-address")).toBeVisible();
});

test("Send: a ten-character amount stays clear of Max", async ({ page }) => {
  await openSend(page);
  await key(page, "0.12345678");
  await settle(page);
  const display = (await page.locator(".pay-amount-main .amount-display").boundingBox())!;
  const max = (await page.getByTestId("pay-max").boundingBox())!;
  expect(display.x + display.width).toBeLessThanOrEqual(max.x);
  const digits = (await page.getByTestId("pay-amount").boundingBox())!;
  expect(digits.width).toBeGreaterThan(0);
  expect(await page.getByTestId("pay-amount").evaluate((e) => (e as HTMLInputElement).scrollWidth <= (e as HTMLInputElement).clientWidth + 1)).toBe(true);
});
