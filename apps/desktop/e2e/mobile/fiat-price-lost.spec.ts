import { expect, test, type Page } from "./base";
import { openPhone, settle } from "./phone";

// An amount typed in a currency on a phone keeps its unit when the price gets too old. The row says so in one line,
// with the switch to DASH beside it.
const PAYEE = "XXdjeVZqmWp4ZcVJ2Hh8hcFhUzFE8wD1Cd";
const os = (name: string) => (name.startsWith("android") ? "android" : "ios");

const BTC = "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4";
const sendTo = (address: string) => async (page: Page) => {
  await page.getByTestId("money-send").tap();
  await page.getByTestId("pay-address").fill(address);
  await page.getByTestId("pay-amount").tap();
};
const FORMS = [
  { name: "Send", currency: "USD", id: "pay-amount", toFiat: "pay-amount-toggle", toDash: "pay-amount-toggle", next: "pay-continue", go: sendTo(PAYEE) },
  { name: "Receive", currency: "USD", id: "request-amount", toFiat: "request-amount-toggle", toDash: "request-amount-toggle", next: "request-create", go: async (page: Page) => { await page.getByTestId("money-receive").tap(); await page.getByTestId("request-fold").tap(); } },
  // In euros: the swap catalog's own price is in dollars.
  { name: "Send to another chain", currency: "EUR", id: "pay-amount", toFiat: "pay-amount-toggle", toDash: "pay-amount-toggle", next: "pay-continue-dex", go: sendTo(BTC) },
  { name: "Swap", currency: "EUR", id: "dex-sell-amount", toFiat: "dex-sell-unit-fiat", toDash: "dex-sell-unit-dash", next: "dex-sell-next-dest", go: async (page: Page) => { await page.getByTestId("money-swap").tap(); await page.getByTestId("dex-start-sell").tap(); await page.getByTestId("dex-sell-amount").tap(); } },
];
const lose = (page: Page) =>
  page.evaluate(() => {
    const f = window.__dwFixture!;
    f.world.rates.cached = f.world.rates.cached.map((r) => ({ ...r, rateAt: r.rateAt - 3600 }));
    f.world.rates.serves = null;
    f.emit({ kind: "rates" });
  });

for (const form of FORMS)
  for (const [text, typed] of [["25", 0], ["25", 1], ["0.50", 2], ["0.50", 4]] as const)
    test(`${form.name}: a price lost after ${typed} keys of ${text} leaves the amount in ${form.currency}, and the user can go on in DASH`, async ({ page }, info) => {
      await openPhone(page, "fiat", "light", "", os(info.project.name));
      if (form.currency !== "USD")
        await page.evaluate((currency) => (window as unknown as { __TAURI_INTERNALS__: { invoke(c: string, a: unknown): Promise<unknown> } }).__TAURI_INTERNALS__.invoke("set_rates_settings", { settings: { enabled: true, currency, disclosed: true } }), form.currency);
      await page.getByTestId("tab-money").tap();
      await form.go(page);
      await expect(page.getByTestId("amount-keypad")).toBeVisible();
      await settle(page);
      const amount = page.getByTestId(form.id);
      const keys = async (text: string) => {
        for (const key of text) await page.getByTestId(`amount-key-${key === "." ? "point" : key}`).tap();
      };
      await page.getByTestId(form.toFiat).tap();
      await settle(page);
      if (!(await page.getByTestId("amount-keypad").isVisible())) await amount.tap();
      await keys(text.slice(0, typed));
      await lose(page);
      await expect(page.locator(".field-error:visible", { hasText: `${form.currency} price is unavailable.` }).first()).toBeVisible();
      await keys(text.slice(typed));
      await expect(amount).toHaveValue(text);
      await expect(page.getByTestId(form.next)).toBeDisabled();
      const toDash = page.getByTestId(form.toDash);
      if (form.name !== "Swap") {
        const said = page.locator(".amount-switch-line > .field-error").last();
        const [a, b] = await Promise.all([said, toDash].map(async (l) => (await l.boundingBox())!));
        expect(b.x - a.x - a.width).toBeGreaterThanOrEqual(3);
      }
      await toDash.tap();
      await expect(amount).toHaveValue("");
      await settle(page);
      if (!(await page.getByTestId("amount-keypad").isVisible())) await amount.tap();
      await keys("0.5");
      await expect(amount).toHaveValue("0.5");
      await expect(page.getByTestId(form.next)).toBeEnabled();
    });

// The longest words, on the narrowest phone, in larger text: the reason is whole and the switch beside it.
for (const lang of ["de", "ru", "fr", "ar"])
  test(`the reason and the switch fit one line at 360 px and text 1.3: ${lang}`, async ({ page }, info) => {
    await page.setViewportSize({ width: 360, height: 740 });
    await openPhone(page, "fiat", "light", `&textScale=1.3&lang=${lang}`, os(info.project.name));
    await page.getByTestId("tab-money").tap();
    await FORMS[0].go(page);
    await page.getByTestId("pay-amount-toggle").tap();
    await lose(page);
    const said = page.locator(".ph-amount-sub > .field-error");
    await expect(said).toBeVisible();
    await settle(page);
    expect(await said.evaluate((e) => e.scrollWidth - e.clientWidth)).toBeLessThanOrEqual(1);
    const [a, b] = await Promise.all([said, page.getByTestId("pay-amount-toggle")].map(async (l) => (await l.boundingBox())!));
    expect(Math.max(a.x, b.x)).toBeGreaterThanOrEqual(Math.min(a.x + a.width, b.x + b.width));
    expect(Math.min(a.x, b.x)).toBeGreaterThanOrEqual(0);
    expect(Math.max(a.x + a.width, b.x + b.width)).toBeLessThanOrEqual(360);
  });

for (const form of FORMS.filter((f) => f.currency === "EUR"))
  test(`${form.name}: a DASH amount only shown in EUR stays that amount without a price, and the user can go on`, async ({ page }, info) => {
    await openPhone(page, "fiat", "light", "", os(info.project.name));
    await page.evaluate(() => (window as unknown as { __TAURI_INTERNALS__: { invoke(c: string, a: unknown): Promise<unknown> } }).__TAURI_INTERNALS__.invoke("set_rates_settings", { settings: { enabled: true, currency: "EUR", disclosed: true } }));
    await page.getByTestId("tab-money").tap();
    await form.go(page);
    await expect(page.getByTestId("amount-keypad")).toBeVisible();
    await settle(page);
    const amount = page.getByTestId(form.id);
    for (const key of ["0", "point", "2", "5"]) await page.getByTestId(`amount-key-${key}`).tap();
    await expect(amount).toHaveValue("0.25");
    await page.getByTestId(form.toFiat).tap();
    await expect(amount).not.toHaveValue("0.25");
    const euros = await amount.inputValue();
    await lose(page);
    await expect(amount).toHaveValue(euros);
    await expect(page.getByTestId(`${form.id}-other`)).toContainText("0.25 DASH");
    await expect(page.getByTestId(form.next)).toBeEnabled();
  });
