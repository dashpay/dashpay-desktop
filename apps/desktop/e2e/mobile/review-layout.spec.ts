import { expect, test, type Page } from "./base";
import { openPhone, settle } from "./phone";
import { expectOneReviewLayout } from "./reviewGeometry";
import { sendFromDash } from "../helpers";

// One review layout (audit B-27, B-31): wherever money leaves the wallet, the review is one headline, a card
// of rows that each read as label at the start and value at the end of one line, and exactly one marked
// Total (`.review-summary-total`), its label and figure what a confirmation repeats. Transfer's routes and
// Send's review, both phones, text size 1 and 1.3.

const os = (name: string) => (name.startsWith("android") ? "android" : "ios");
const ADDRESS = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";

// `binds`: the Total is what the authorisation binds (exact, or the grant's cap).
const ROUTES = [
  { route: "coreToShielded", from: null, to: null, go: "shielded-go", amount: "0.5", binds: true },
  { route: "coreToPlatform", from: null, to: "platform", go: "platform-fund-go", amount: "0.5", binds: true },
  { route: "shieldedToCore", from: "shielded", to: "core", go: "shielded-go", amount: "0.5", binds: true },
  { route: "shieldedToPlatform", from: "shielded", to: "platform", go: "shielded-go", amount: "0.5", binds: true },
  { route: "platformToShielded", from: "platform", to: "shielded", go: "platform-shield-go", amount: "0.1", binds: true },
  { route: "platformToCore", from: "platform", to: "core", go: "platform-move-go", amount: "", binds: true },
] as const;

async function phoneReview(page: Page) {
  await page.getByTestId("shortcut-send").tap();
  await page.getByTestId("pay-address").fill(ADDRESS);
  await page.getByTestId("compact-title").tap();
  await expect(page.getByTestId("pay-recipient-chip")).toBeVisible();
  await sendFromDash(page);
  await page.getByTestId("pay-amount").tap().catch(() => undefined);
  for (const k of "0.25") await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
  await page.getByTestId("pay-fee-line").waitFor();
  await page.getByTestId("pay-continue").tap();
  await page.getByTestId("pay-confirm-address").waitFor();
  await settle(page);
}

/** Who is paid is never elided: the address's text is the whole address, no cut is drawn over it, and nothing
 * between it and its row clips it. */
async function expectAddressWhole(page: Page) {
  const row = page.getByTestId("pay-confirm-address");
  await expect(row.locator(".address-line")).toHaveText(ADDRESS);
  await expect(row.locator(".address-line-head"), "no cut is drawn over it").not.toHaveAttribute("data-cut");
  const clipped = await row.evaluate((el) => {
    const line = el.querySelector(".address-line")!;
    const out: string[] = [];
    for (let n: Element | null = line; n && n !== el; n = n.parentElement) if (n.scrollWidth > n.clientWidth + 0.5) out.push(n.className);
    const range = document.createRange();
    range.selectNodeContents(line);
    const box = el.getBoundingClientRect();
    for (const r of range.getClientRects()) if (r.width > 0 && (r.left < box.left - 0.5 || r.right > box.right + 0.5)) out.push("text outside its row");
    return out;
  });
  expect(clipped, "nothing clips the address").toEqual([]);
}

async function transferReview(page: Page, r: (typeof ROUTES)[number], scale: string) {
  await openPhone(page, "funded", "light", `&textScale=${scale}`, os(test.info().project.name));
  await page.getByTestId("shortcut-transfer").tap();
  await page.getByTestId("transfer-from").waitFor();
  for (const [end, pool] of [["from", r.from], ["to", r.to]] as const) {
    if (!pool) continue;
    await page.getByTestId(`transfer-${end}`).tap();
    await page.getByTestId(`transfer-picker-${pool}`).tap();
  }
  for (const k of r.amount) await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
  await expect(page.getByTestId("transfer-continue")).toBeEnabled();
  await page.getByTestId("transfer-continue").tap();
  await expect(page.getByTestId(r.go)).toBeEnabled();
  await settle(page);
}

for (const scale of ["1", "1.3", "1.6"]) {
  for (const r of ROUTES)
    test(`${r.route} at text size ${scale}: one review layout, one Total`, async ({ page }) => {
      await transferReview(page, r, scale);
      await expectOneReviewLayout(page.getByTestId("transfer-sheet").locator(".review-summary"), { binds: r.binds });
    });

  test(`Send to an address at text size ${scale}: one review layout, one Total`, async ({ page }) => {
    await openPhone(page, "funded", "light", `&textScale=${scale}`, os(test.info().project.name));
    await phoneReview(page);
    const m = await expectOneReviewLayout(page.locator("form.confirm"));
    expect(m.totals[0].label).toBe("Total");
    await expectAddressWhole(page);
  });
}

test("Send to a contact: one review layout; the name and the handle share their start (B-31)", async ({ page }) => {
  await openPhone(page, "dashpay-registered", "light", "", os(test.info().project.name));
  await page.getByTestId("tab-contacts").tap();
  await page.getByTestId("contact-row").filter({ hasText: "Bob Builder" }).first().tap();
  await page.getByTestId("contact-pay").tap();
  await sendFromDash(page);
  await page.getByTestId("pay-amount").tap().catch(() => undefined);
  for (const k of "0.25") await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
  await page.getByTestId("pay-fee-line").waitFor();
  await page.getByTestId("pay-continue").tap();
  await page.getByTestId("pay-confirm-contact").waitFor();
  await settle(page);
  await expectOneReviewLayout(page.locator("form.confirm"));
  // Where each line's text starts, not its box (a column's boxes share an edge whatever their text does).
  const starts = await page.getByTestId("pay-confirm-contact").locator(".pay-payee-names > *").evaluateAll((els) =>
    els.map((e) => {
      const range = document.createRange();
      range.selectNodeContents(e);
      return Math.min(...[...range.getClientRects()].filter((r) => r.width > 0).map((r) => r.left));
    }),
  );
  expect(starts).toHaveLength(2);
  expect(Math.abs(starts[0] - starts[1])).toBeLessThanOrEqual(0.5);
});

test("Accept and pay: one review layout; its Total unmarked, as a Platform grant rides along", async ({ page }) => {
  await openPhone(page, "dashpay-registered", "light", "", os(test.info().project.name));
  await page.getByTestId("shortcut-send").tap();
  await page.getByTestId("pay-address").tap();
  await page.getByTestId("pay-picker-row").filter({ has: page.locator(".contact-row-name", { hasText: "Grace Hopper" }) }).first().tap();
  await page.getByTestId("pay-amount").tap().catch(() => undefined);
  for (const k of "0.02") await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
  await page.getByTestId("pay-fee-line").waitFor();
  await page.getByTestId("pay-continue").tap();
  await page.getByTestId("pay-confirm-accept").waitFor();
  await settle(page);
  const m = await expectOneReviewLayout(page.locator("form.confirm"), { binds: false });
  await expect(page.getByTestId("pay-confirm-total")).toHaveClass(/\breview-summary-sum\b/);
  expect(m.rows.map((r) => r.label)).toContain("Total");
});

test("the Fees sheet's sum is no second Total: one marked Total on the page", async ({ page }) => {
  await transferReview(page, ROUTES[0], "1");
  await page.getByTestId("shielded-quote-details").tap();
  await page.getByTestId("shielded-quote-details-sheet").waitFor();
  await expect(page.locator(".review-summary-total")).toHaveCount(1);
  await expect(page.getByTestId("shielded-quote-details-sheet").locator(".review-fee-parts-total")).toHaveCount(1);
});

test("right to left: the same review layout, mirrored", async ({ page }) => {
  await openPhone(page, "funded", "dark", "&lang=ar", os(test.info().project.name));
  await phoneReview(page);
  await expectOneReviewLayout(page.locator("form.confirm"));
});

/** A shown figure in duffs: isolates, joiners, signs, "≈", spaces and the unit dropped. */
const shownDuffs = (text: string) => Math.round(Number(text.replace(/[^\d.]/g, "")) * 1e8);

for (const r of ROUTES)
  test(`${r.route}: ${r.binds ? "the Total is what the authorisation binds, the grant's cap" : "the Total is an estimate, unmarked"}`, async ({ page }) => {
    await transferReview(page, r, "1");
    const sheet = page.getByTestId("transfer-sheet");
    if (!r.binds) {
      await expect(sheet.locator(".review-summary-total")).toHaveCount(0);
      await expect(sheet.locator(".review-summary-sum .detail-label")).toHaveText(/^Total/);
      await expect(sheet.locator(".review-summary-sum")).toContainText(/about|≈/);
      return;
    }
    const total = sheet.locator(".review-summary-total");
    const label = (await total.locator(".detail-label").textContent()) ?? "";
    const text = (await total.locator(".detail-value").textContent()) ?? "";
    const figure = shownDuffs(text);
    const before = await page.evaluate(() => window.__dwFixture!.world.grants.length);
    await page.getByTestId(r.go).tap();
    // The grant this confirmation asked for: one that moves money (a quiet resume's grant is not it).
    const caps = () =>
      page.evaluate((from) => {
        const moving = window.__dwFixture!.world.grants.slice(from).map((g) => g.grant.purpose as { kind: string; maxDuffs?: number; maxCredits?: string }).filter((p) => ["spend", "payment", "platformOp", "shieldPayment"].includes(p.kind));
        // A credits cap shown in duffs rounds up: a limit never reads below what it binds.
        return moving.map((p) => (p.maxDuffs ?? 0) + Math.ceil(Number(p.maxCredits ?? "0") / 1000));
      }, before);
    await expect.poll(async () => (await caps()).length).toBeGreaterThan(0);
    expect(figure, `${label}: the cap the grant binds`).toBe((await caps())[0]);
    // A cap is never shown as an estimate.
    expect(`${label} ${text}`).not.toMatch(/about|≈/);
  });
