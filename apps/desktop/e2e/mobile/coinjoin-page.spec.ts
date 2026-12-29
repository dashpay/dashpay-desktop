import { expect, test } from "./base";
import { armed, openTransfer } from "../helpers";
import { fromMore, mixedBefore, openPhone, settle } from "./phone";

// The CoinJoin page on a phone: nothing jammed under the top bar, Max on the amount's line, only
// amounts the mixer takes as typed, and after a stop the page says where the money is.

test("How CoinJoin works sits with the page's other links, not under the back button; Max is on the amount's line", async ({ page }) => {
  await openPhone(page, "funded", "light", "&coinjoin=on");
  await fromMore(page, "coinJoin");
  await settle(page);
  await expect(page.getByTestId("coinjoin-more").getByTestId("coinjoin-explainer-open")).toBeVisible();
  const field = (await page.getByTestId("mix-amount-amount").boundingBox())!;
  const max = (await page.getByTestId("mix-amount-max").boundingBox())!;
  expect(Math.abs(max.y + max.height / 2 - (field.y + field.height / 2))).toBeLessThan(4);
  expect(max.x).toBeGreaterThan(field.x + field.width / 2);
});

test("the amount takes whole Dash from the engine's smallest target up, refused in a line under it", async ({ page }) => {
  await openPhone(page, "funded", "light", "&coinjoin=on");
  await fromMore(page, "coinJoin");
  const amount = page.getByTestId("mix-amount-amount");
  const line = page.getByTestId("mix-amount-line");
  await amount.fill("0.01");
  await expect(line).toHaveText("Mix whole Dash, such as 2.00 tDASH.");
  await expect(line).toBeVisible();
  await amount.fill("1");
  await expect(line).toHaveText("You need at least 2.00 tDASH to mix.");
  await amount.fill("3");
  await expect(line).toHaveText(/^Mixes until [\d.]+ tDASH is mixed\. Moves up to [\d.]+ tDASH into CoinJoin, plus fees\.$/);
  await expect(page.getByTestId("mix-amount-start")).toBeEnabled();
});

test("mixing is said once, by the status card, and Stop leaves nothing under the amount", async ({ page }) => {
  await openPhone(page, "funded", "light", "&coinjoin=on");
  await fromMore(page, "coinJoin");
  await page.getByTestId("mix-amount-amount").fill("3");
  await page.getByTestId("mix-amount-start").tap();
  await page.getByTestId("coinjoin-explainer-start").waitFor();
  await armed(page.getByTestId("coinjoin-explainer-start"));
  await page.getByTestId("coinjoin-explainer-start").tap();
  await expect(page.getByTestId("coinjoin-status")).toHaveAttribute("data-state", /^(starting|mixing)$/);
  await expect(page.getByTestId("mix-amount-line")).toHaveText("");
  await page.getByTestId("coinjoin-action").tap();
  await page.getByTestId("coinjoin-stop-confirm").tap();
  await expect(page.getByTestId("coinjoin-status")).not.toHaveAttribute("data-state", /^(starting|mixing|stopping)$/);
  // Off again, the line says what Mix would take, as it does before the first start.
  await expect(page.getByTestId("mix-amount-line")).toHaveText(/^Mixes until [\d.]+ tDASH is mixed\. Moves up to [\d.]+ tDASH into CoinJoin, plus fees\.$/);
});

test("what CoinJoin holds is said once, \"… in CoinJoin\", with Return to wallet beside it", async ({ page }) => {
  await openPhone(page, "coinjoin-resume", "light", "&coinjoin=on");
  await fromMore(page, "coinJoin");
  const row = page.getByTestId("coinjoin-in");
  await expect(row.getByTestId("coinjoin-in-amount")).toHaveText(/^\d[\d.,]* tDASH in CoinJoin$/);
  await expect(row.getByTestId("coinjoin-return-open")).toHaveText("Return to wallet");
  const text = (await page.getByTestId("page-coinJoin").innerText()).replace(/\s+/g, " ");
  expect(text.match(/tDASH in CoinJoin\b/g)?.length, text).toBe(1);
  expect(text).not.toMatch(/is held|in your Dash balance|mixed balance/i);
});

test("on a phone, Mix from Transfer turns CoinJoin on too: no screen sends anyone to a switch that is not there", async ({ page }) => {
  await openPhone(page);
  // Transfer offers Mixing to a wallet that asked for CoinJoin (app/coinJoinAsked.ts): one that mixed before, now off.
  await mixedBefore(page);
  await openTransfer(page, "coreToMixing");
  await page.getByTestId("mix-amount-amount").fill("3");
  await expect(page.getByTestId("mix-amount-line")).not.toContainText("turned off");
  await page.getByTestId("mix-amount-start").tap();
  const explainer = page.getByTestId("coinjoin-explainer-start");
  await explainer.waitFor();
  await armed(explainer);
  await explainer.tap();
  await expect.poll(() => page.evaluate(() => window.__dwFixture!.world.coinjoin.settings.enabled)).toBe(true);
});
