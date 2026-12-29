import { expect, test, type Page } from "./base";
import { openActivity, openPhone, settle } from "./phone";
import { authorize, sendFromDash } from "../helpers";
import { failOnResizeLoops } from "../resizeLoops";

failOnResizeLoops();

// Details on a phone open as their own sheet: the confirm's (exact fee and total, how the fee was
// set) and a transaction's (id, raw transaction, inputs and outputs). Opening and closing them moves
// nothing on the sheet under them.

const ADDRESS = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";
const boxes = (page: Page, ids: string[]) => Promise.all(ids.map((id) => page.getByTestId(id).boundingBox()));
const os = (name: string) => (name.startsWith("android") ? "android" : "ios");

test("the confirm's Details open over it; Send, the total and the header stay put", async ({ page }, info) => {
  await openPhone(page, "fiat-testnet-dashpay", "light", "", os(info.project.name));
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await page.getByTestId("pay-address").fill(ADDRESS);
  await sendFromDash(page);
  await page.getByTestId("pay-amount").tap();
  for (const k of "0.25") await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
  await page.getByTestId("pay-fee-line").waitFor();
  await page.getByTestId("pay-continue").tap();
  await page.getByTestId("pay-confirm-total").waitFor();
  await settle(page);
  await page.getByTestId("pay-confirm-details").scrollIntoViewIfNeeded();
  const confirmIds = ["pay-confirm-total", "pay-confirm-details", "pay-confirm-header"];
  const before = await boxes(page, confirmIds);
  expect(before.every((b) => b !== null)).toBe(true);
  await page.getByTestId("pay-confirm-details").tap();
  await expect(page.getByTestId("pay-confirm-details-sheet")).toBeVisible();
  await expect(page.getByTestId("pay-confirm-fee-mode")).toBeVisible();
  expect(await boxes(page, confirmIds)).toEqual(before);
  await page.getByTestId("pay-confirm-details-sheet").getByRole("button", { name: "Close" }).tap();
  await expect(page.getByTestId("pay-confirm-details-sheet")).toHaveCount(0);
  await settle(page);
  expect(await boxes(page, confirmIds)).toEqual(before);
});

// A PIN wallet without its biometric: the last digit sends, so the second tap of a double tap that closes Details
// over the pad is not one.
test("a double tap that closes the confirm's Details over the PIN pad types no last digit", async ({ page }, info) => {
  // A phone whose pad reaches above Details.
  await page.setViewportSize({ width: 360, height: 740 });
  await openPhone(page, "funded", "light", "&unlock=pin-nobio", os(info.project.name));
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await page.getByTestId("pay-address").fill(ADDRESS);
  await sendFromDash(page);
  await page.getByTestId("pay-amount").tap();
  for (const k of "0.25") await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
  await page.getByTestId("pay-fee-line").waitFor();
  await page.getByTestId("pay-continue").tap();
  await expect(page.getByTestId("pay-confirm-pin-key-1")).toBeEnabled({ timeout: 15_000 });
  await settle(page);
  for (const d of "12345") await page.getByTestId(`pay-confirm-pin-key-${d}`).tap();
  const dots = page.getByTestId("pay-confirm-pin-dots");
  await expect(dots).toHaveAttribute("data-count", "5");
  await page.getByTestId("pay-confirm-details").tap();
  const details = page.getByTestId("pay-confirm-details-sheet");
  await details.waitFor();
  await settle(page);
  await page.waitForTimeout(700);
  const at = await page.evaluate(() => {
    const over = (el: Element) => {
      const r = el.getBoundingClientRect();
      return { x: r.x + r.width / 2, y: r.y + r.height / 2 };
    };
    const keys = [...document.querySelectorAll('[data-testid^="pay-confirm-pin-key-"]')];
    const close = over(document.querySelector('[data-testid="pay-confirm-details-sheet"] .sheet-close')!);
    const under = keys.find((k) => {
      const r = k.getBoundingClientRect();
      return close.x > r.left && close.x < r.right && close.y > r.top && close.y < r.bottom;
    });
    return under ? close : keys.map(over).find(({ x, y }) => document.elementFromPoint(x, y)?.className === "sheet-scrim");
  });
  expect(at, "a key of the pad under Details' close or the dimming").toBeTruthy();
  await page.touchscreen.tap(at!.x, at!.y);
  await page.touchscreen.tap(at!.x, at!.y);
  await expect(details).toHaveCount(0);
  await page.waitForTimeout(700);
  await expect(dots).toHaveAttribute("data-count", "5");
  expect(await page.evaluate(() => window.__dwFixture!.calls)).not.toContain("authorize");
  await page.getByTestId("pay-confirm-pin-key-6").tap();
  await expect(page.getByTestId("pay-result-sent")).toBeVisible();
});

test("a transaction's Details open over it; the amount, the notes and Details stay put", async ({ page }, info) => {
  await openPhone(page, "funded", "light", "", os(info.project.name));
  await openActivity(page);
  await page.locator("[data-txid]").first().tap();
  await page.getByTestId("tx-detail-facts").waitFor();
  await settle(page);
  await page.getByTestId("tx-detail-technical").scrollIntoViewIfNeeded();
  const ids = ["tx-detail-amount", "tx-detail-label", "tx-detail-technical"];
  const before = await boxes(page, ids);
  await page.getByTestId("tx-detail-technical").tap();
  const sheet = page.getByTestId("tx-detail-technical-sheet");
  await expect(sheet).toBeVisible();
  await expect(sheet.getByTestId("tx-detail-txid")).toBeVisible();
  await expect(sheet.getByTestId("tx-detail-outputs").locator(".amount .glyph").first()).toBeVisible();
  await expect(sheet.locator(".amount-unit")).toHaveCount(0);
  // The raw transaction on one line.
  const raw = sheet.getByTestId("tx-detail-raw").locator(".address-line");
  expect(new Set((await raw.evaluate((e) => [...e.getClientRects()].map((r) => Math.round(r.top))))).size).toBe(1);
  expect(await boxes(page, ids)).toEqual(before);
  await sheet.getByRole("button", { name: "Close" }).tap();
  await expect(sheet).toHaveCount(0);
  await settle(page);
  expect(await boxes(page, ids)).toEqual(before);
});

/** Shielded → Dash wallet, 0.5, through to its review. */
async function transferReview(page: Page, project: string) {
  await openPhone(page, "funded", "light", "", os(project));
  await page.getByTestId("shortcut-transfer").tap();
  await page.getByTestId("transfer-body").waitFor();
  await page.getByTestId("transfer-from").tap();
  await page.getByTestId("transfer-picker-shielded").tap();
  await page.getByTestId("transfer-to").tap();
  await page.getByTestId("transfer-picker-core").tap();
  await page.getByTestId("transfer-amount").tap();
  for (const k of "0.5") await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
  await expect(page.getByTestId("transfer-continue")).toBeEnabled();
  await page.getByTestId("transfer-continue").tap();
  await page.getByTestId("shielded-go").waitFor();
  await settle(page);
}

/** Every element with a test id in the sheet, and where it is. */
const sheetBoxes = (page: Page, sheet: string) =>
  page.getByTestId(sheet).locator("[data-testid]").evaluateAll((els) =>
    els.filter((e) => e.getClientRects().length > 0).map((e) => {
      const r = e.getBoundingClientRect();
      return `${e.getAttribute("data-testid")} ${Math.round(r.x)},${Math.round(r.y)} ${Math.round(r.width)}x${Math.round(r.height)}`;
    }),
  );

test("a review's fees are one line, short, and open in their own sheet from Details; nothing on the review moves", async ({ page }, info) => {
  await transferReview(page, info.project.name);
  const fees = page.getByTestId("shielded-quote-fees");
  await expect(fees.locator(".detail-label")).toHaveText("Fees");
  // Money leaving the wallet is exact on a phone too: "≈" only before the estimate, no padding zeros.
  await expect(page.getByTestId("shielded-quote-fees-total")).toHaveText(/^≈ 0\.\d*[1-9] tDASH$/);
  await expect(page.getByTestId("shielded-quote-total")).toHaveText(/^0\.\d*[1-9] tDASH$/);
  await expect(page.getByTestId("shielded-quote-receive")).toHaveText("0.50 tDASH");
  // One line: every piece of the row on the same top.
  expect(new Set(await fees.locator(".detail-label, bdi").evaluateAll((els) => els.map((e) => Math.round(e.getBoundingClientRect().top / 8))))).toHaveProperty("size", 1);
  const before = await sheetBoxes(page, "transfer-sheet");
  // The fees row is a row like the others (no chevron, nothing to press); every fee is under Details, as on Send.
  await expect(fees.locator("button, .details-sheet-row-chevron")).toHaveCount(0);
  // The Total's rule is the hairline every row has, not a darker one.
  const rule = (sel: string) => page.locator(sel).evaluate((el) => getComputedStyle(el).borderTopColor);
  expect(await rule('[data-testid="shielded-quote-rows"] > .review-summary-total')).toBe(await rule('[data-testid="shielded-quote-fees"]'));
  await page.getByTestId("shielded-quote-details").tap();
  const parts = page.getByTestId("shielded-quote-details-sheet");
  await expect(parts).toBeVisible();
  await expect(parts.getByTestId("shielded-quote-fee")).toHaveText(/^0\.\d*[1-9] tDASH$/);
  expect(await sheetBoxes(page, "transfer-sheet")).toEqual(before);
  await parts.getByRole("button", { name: "Close" }).tap();
  await expect(parts).toHaveCount(0);
  await settle(page);
  expect(await sheetBoxes(page, "transfer-sheet")).toEqual(before);
});

test("a result is its mark, its words and Done; the fees are under Details, which opens over it", async ({ page }, info) => {
  await transferReview(page, info.project.name);
  await authorize(page, page.getByTestId("shielded-go"));
  await page.locator("[data-result-success]").waitFor();
  await settle(page);
  await expect(page.getByTestId("shielded-outcome-fee-line")).toHaveCount(0);
  await expect(page.locator("[data-result-success]")).not.toContainText(/about \d+\.\d{5,}/i);
  const before = await sheetBoxes(page, "transfer-sheet");
  await page.getByTestId("shielded-details").tap();
  const sheet = page.getByTestId("shielded-details-sheet");
  await expect(sheet.getByTestId("shielded-outcome-fee-line")).toBeVisible();
  expect(await sheetBoxes(page, "transfer-sheet")).toEqual(before);
  await sheet.getByRole("button", { name: "Close" }).tap();
  await expect(sheet).toHaveCount(0);
  await settle(page);
  expect(await sheetBoxes(page, "transfer-sheet")).toEqual(before);
});

// Move mixed coins to Shielded on a phone: its review says every fee and which coins move under one Details, never
// two (ReviewSummary's Details holds the caller's rows too).
test("move mixed coins to Shielded: one Details, with every fee and the coins it moves", async ({ page }, info) => {
  await openPhone(page, "coinjoin-move", "light", "", info.project.name.startsWith("android") ? "android" : "ios");
  await page.getByTestId("shortcut-transfer").tap();
  for (const [end, pool] of [["from", "mixed"], ["to", "shielded"]] as const) {
    if ((await page.getByTestId(`transfer-${end}`).getAttribute("data-pool")) === pool) continue;
    await page.getByTestId(`transfer-${end}`).tap();
    await page.getByTestId(`transfer-picker-${pool}`).tap();
  }
  await page.getByTestId("transfer-continue").tap();
  await expect(page.getByTestId("move-mixed-body")).toHaveAttribute("data-step", "confirm");
  await settle(page);
  await expect(page.getByTestId("move-mixed-plan-fees").locator("button, .details-sheet-row-chevron")).toHaveCount(0);
  await expect(page.getByTestId("move-mixed-sheet").locator(".details-sheet-row, .disclosure-toggle")).toHaveCount(1);
  await page.getByTestId("move-mixed-plan-details").tap();
  const details = page.getByTestId("move-mixed-plan-details-sheet");
  await expect(details.getByTestId("move-mixed-pool-fee")).toBeVisible();
  await expect(details.getByTestId("move-mixed-fully")).toContainText("0.20");
  // One row design: every row in a card as the fee rows are, its label and figure drawn alike (the fees' total aside).
  const rows = await details.locator(".detail-row:not(.review-fee-parts-total)").evaluateAll((all) =>
    all.map((row) => {
      const style = (sel: string) => {
        const s = getComputedStyle(row.querySelector(sel)!);
        return `${s.fontSize} ${s.fontWeight} ${s.color}`;
      };
      return { card: row.parentElement!.classList.contains("review-fee-sheet-parts"), padding: getComputedStyle(row).padding, label: style(".detail-label"), value: style(".detail-value") };
    }),
  );
  expect(rows.length).toBeGreaterThanOrEqual(4);
  expect(rows.every((r) => r.card), "every row in a card").toBe(true);
  expect([...new Set(rows.map((r) => JSON.stringify({ ...r, card: true })))], "one row design").toHaveLength(1);
});
