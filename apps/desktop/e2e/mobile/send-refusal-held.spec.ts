import { expect, test, type Page } from "./base";
import { openPhone, settle } from "./phone";
import { sendFromDash } from "../helpers";

// Each takes 20 to 30 s on a loaded runner: the slow budget, not the 30 s default.
test.slow();

// Send's one-line refusal is the refusal of the amount now in the field, never of one typed before it, and
// typing past the balance moves nothing: a valid amount, then one past the balance, then a third while the
// parse and estimate of it are still held. The form's blocks keep their places through all three, and while the third
// is held its row never says the second's refusal.

const ADDRESS = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";
const os = (name: string) => (name.startsWith("android") ? "android" : "ios");
const SIZES = [[360, 740, "1"], [360, 740, "1.3"], [390, 844, "1"], [390, 844, "1.3"]] as const;
const REFUSED = "More than you can send";

const keys = async (page: Page, text: string) => {
  for (const k of text) await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
};
const clear = async (page: Page) => {
  while ((await page.getByTestId("pay-amount").inputValue()) !== "") await page.getByTestId("amount-key-delete").tap();
};

/** Where Send's blocks lie, and what the amount row's line says. */
const layout = (page: Page) =>
  page.evaluate(() => {
    const box = (sel: string) => {
      const r = document.querySelector(sel)!.getBoundingClientRect();
      return [Math.round(r.top * 2) / 2, Math.round(r.height * 2) / 2];
    };
    return {
      row: box(".pay-amount-row"),
      sub: box(".pay-amount-row .ph-amount-sub"),
      from: box('[data-testid="pay-from-fold"]'),
      options: box('[data-testid="pay-options-fold"]'),
      footer: box('[data-testid="pay-continue"]'),
    };
  });
const line = (page: Page) => page.locator(".pay-amount-row .ph-amount-sub").innerText();

for (const [width, height, scale] of SIZES)
  test(`on a ${width} × ${height} phone at text size ${scale}: a valid amount, one past the balance, then a third held: nothing moves, and the held one never reads the refusal before it`, async ({ page }, info) => {
    await page.setViewportSize({ width, height });
    await openPhone(page, "funded", "light", `&textScale=${scale}`, os(info.project.name));
    await page.evaluate(() => {
      const f = window.__dwFixture!;
      const wallet = f.world.wallets[0];
      const c = wallet.coins[0];
      wallet.coins = [{ ...c, outpoint: { ...c.outpoint, vout: 900 }, amount: 100_000_000, spendable: true, confirmations: 10 }];
    });
    await page.getByTestId("tab-money").tap();
    await page.getByTestId("money-send").tap();
    await page.getByTestId("pay-address").fill(ADDRESS);
    await page.getByTestId("compact-title").tap();
    await sendFromDash(page);
    await page.getByTestId("pay-amount").tap().catch(() => undefined);
    await page.getByTestId("amount-keypad").waitFor();

    await keys(page, "0.1");
    await page.getByTestId("pay-fee-line").waitFor();
    await expect(page.getByTestId("pay-continue")).toBeEnabled();
    await settle(page);
    const first = await layout(page);
    expect(await line(page)).not.toContain(REFUSED);

    await clear(page);
    await keys(page, "9");
    await expect(page.locator(".pay-amount-row .ph-amount-sub")).toContainText(REFUSED);
    await settle(page);
    expect(await layout(page), "past the balance").toEqual(first);

    // The third amount typed with its parse and its estimate held: the row is the third's, never the
    // second's refusal; then the parse answers, the estimate still held; then the estimate.
    await page.evaluate(() => {
      const w = window as unknown as { __releases: Record<string, () => void> };
      w.__releases = { parse: window.__dwFixture!.hold("parse_amount" as never), estimate: window.__dwFixture!.hold("draft_estimate" as never) };
    });
    const release = (which: "parse" | "estimate") => page.evaluate((k) => (window as unknown as { __releases: Record<string, () => void> }).__releases[k](), which);
    await clear(page);
    await keys(page, "0.2");
    await page.waitForTimeout(800);
    await settle(page);
    expect(await line(page), "the third's parse held").not.toContain(REFUSED);
    await expect(page.getByTestId("pay-continue")).toBeDisabled();
    expect(await layout(page), "the third's parse held").toEqual(first);
    await release("parse");
    await page.waitForTimeout(800);
    await settle(page);
    expect(await line(page), "the third's estimate held").not.toContain(REFUSED);
    await expect(page.getByTestId("pay-continue")).toBeDisabled();
    expect(await layout(page), "the third's estimate held").toEqual(first);
    await release("estimate");
    await page.getByTestId("pay-fee-line").waitFor();
    await expect(page.getByTestId("pay-continue")).toBeEnabled();
    await settle(page);
    expect(await line(page)).not.toContain(REFUSED);
    expect(await layout(page), "the third answered").toEqual(first);
  });
