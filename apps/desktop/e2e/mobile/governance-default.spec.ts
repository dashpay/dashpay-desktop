import { expect, test } from "./base";
import { fromMore, openPhone, settle } from "./phone";
import { enterPin, FIXTURE_PIN_DIGITS as PIN } from "./pin";

// Governance data on a phone: on by default (Masternodes turns it on with no question), and
// Settings ▸ Advanced's switch turns it off for good. A desktop asks (e2e/governance.spec.ts).

test("never turned on: opening Masternodes turns governance data on, with no question and no off notice", async ({ page }) => {
  await openPhone(page, "governance-never-on");
  await fromMore(page, "masternodes");
  await page.getByTestId("masternodes-tabs-governance").tap();
  await expect(page.getByTestId("proposal-list")).toBeVisible();
  await expect(page.getByTestId("governance-disabled")).toHaveCount(0);
  await expect(page.getByTestId("settings-governance-ask")).toHaveCount(0);
});

test("turned off in Settings ▸ Advanced, it stays off when Masternodes opens", async ({ page }) => {
  await openPhone(page, "governance");
  await fromMore(page, "settings-advanced");
  const data = page.getByTestId("settings-governance-data");
  await expect(data).toBeChecked();
  await data.uncheck();
  await expect(data).not.toBeChecked();
  await fromMore(page, "masternodes");
  await page.getByTestId("masternodes-tabs-governance").tap();
  await expect(page.getByTestId("governance-disabled")).toBeVisible();
  await fromMore(page, "settings-advanced");
  await expect(page.getByTestId("settings-governance-data")).not.toBeChecked();
});

for (const [width, height] of [[360, 740], [320, 720]]) {
  test(`create proposal review: Payments and the exact total are readable at ${width} × ${height} and text ×1.3`, async ({ page }, { project }) => {
    await page.setViewportSize({ width, height });
    await openPhone(page, "governance", "light", "&textScale=1.3", project.name === "android-chromium" ? "android" : "ios");
    await fromMore(page, "masternodes");
    await page.getByTestId("masternodes-tabs-governance").tap();
    await page.getByTestId("proposal-list").waitFor();
    await page.getByTestId("governance-create").tap();
    await page.getByTestId("create-name").fill("test-proposal");
    await page.getByTestId("create-url").fill("https://example.invalid/test");
    await page.getByTestId("create-continue").tap();
    await page.getByTestId("create-count").tap();
    await page.getByTestId("create-count-3").tap();
    await page.getByTestId("create-amount").fill("12.5");
    await page.getByTestId("create-continue").tap();

    const sheet = page.getByTestId("create-sheet");
    const total = sheet.getByTestId("create-review-total").locator("dd");
    await expect(total).toContainText("1.000227");
    await settle(page);
    const footerTop = await sheet.locator("footer.mg-sheet-footer").evaluate((el) => el.getBoundingClientRect().top);
    const totalBottom = await total.evaluate((el) => {
      const text = document.createRange();
      text.selectNodeContents(el);
      return text.getBoundingClientRect().bottom;
    });
    expect(totalBottom, "the exact total clears the sticky Pay footer").toBeLessThanOrEqual(footerTop);

    const row = sheet.getByTestId("create-review-payments");
    const label = row.locator("dt");
    await expect(label).toHaveText("Payments");
    const labelBounds = await label.evaluate((el) => {
      const text = document.createRange();
      text.selectNodeContents(el);
      return { right: text.getBoundingClientRect().right, lines: text.getClientRects().length };
    });
    const valueLeft = await row.locator("dd").evaluate((el) => el.getBoundingClientRect().left);
    expect(labelBounds.right, "the Payments label clears its value").toBeLessThan(valueLeft);
    expect(labelBounds.lines, "the Payments label stays on one line").toBe(1);
  });
}

test("a vote cast offline: each masternode's result takes the row beside its Waiting chip", async ({ page }) => {
  await openPhone(page, "governance", "light", "&unlock=pin-nobio");
  await page.evaluate(() => void (window.__dwFixture!.world.governance.sync.peers = 0));
  await fromMore(page, "masternodes");
  await page.getByTestId("masternodes-tabs-governance").tap();
  await page.getByTestId("proposal-row-dashcon-2027-venue").tap();
  await page.getByTestId("proposal-vote").tap();
  await page.getByTestId("vote-outcome-yes").tap();
  await page.getByTestId("vote-send").tap();
  await expect(page.getByTestId("vote-pin-key-1")).toBeEnabled();
  await enterPin(page, "vote-pin", PIN);
  await expect(page.getByTestId("vote-result-title")).toHaveText("2 of 2 votes waiting to be sent", { timeout: 15_000 });
  await settle(page);
  const row = page.getByTestId("vote-result-b2b2b2b2");
  await expect(row).toContainText("Waiting");
  const [all, text] = await Promise.all([row.boundingBox(), row.locator("> span").first().boundingBox()]);
  expect(text!.width).toBeGreaterThan(all!.width / 2);
});
