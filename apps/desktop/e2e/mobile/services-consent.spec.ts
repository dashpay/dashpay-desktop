import { LANGUAGES } from "../../src/i18n";
import { expect, test, type Page } from "./base";
import { stubMapTiles } from "../helpers";
import { openPhone } from "./phone";

const contacts = (page: Page) =>
  page.evaluate(() => window.__dwFixture!.calls.filter((c) => /dex_|gift_card/.test(c) && !["dex_orders", "gift_card_payments", "ctx_gift_card_post_due"].includes(c)));
const os = (name: string) => (name.startsWith("android") ? "android" : "ios");

test("a phone's Swap and Stores contact nobody until the user agrees", async ({ page }, info) => {
  await openPhone(page, "funded", "light", "&network=mainnet&services=ask", os(info.project.name));
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-swap").tap();
  await page.getByTestId("dex-start-sell").tap();
  await page.getByTestId("swap-services").getByRole("button", { name: "Close", exact: true }).tap();
  await expect(page.getByTestId("swap-services")).toHaveCount(0);
  await expect(page.getByTestId("dex-portal-rows")).toBeVisible();
  await page.getByTestId("compact-back").tap();
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-stores").tap();
  await page.getByTestId("gift-services").getByRole("button", { name: "Close", exact: true }).tap();
  await expect(page.getByTestId("gift-services")).toHaveCount(0);
  await page.waitForTimeout(600);
  expect(await contacts(page)).toEqual([]);

  await page.getByTestId("explore-scope-all").tap();
  await page.getByTestId("explore-merchant-row").filter({ hasText: "Hudson Market" }).first().tap();
  await page.getByTestId("explore-merchant-sheet").getByTestId("explore-buy-gift-card").tap();
  await page.getByTestId("services-continue").tap();
  await expect(page.locator('[data-testid="explore-merchant-row"][data-gift-key="hudson market"]')).toHaveCount(1);
  expect(await contacts(page)).toContain("ctx_gift_card_merchants");
});

test("the sheet and the OS's location prompt never show together", async ({ page }, info) => {
  await stubMapTiles(page);
  await openPhone(page, "funded", "light", "&network=mainnet&services=ask&locate=prompt&locateAnswer=approximate", os(info.project.name));
  const located = () => page.evaluate(() => ((window as { __dwLocate?: unknown[] }).__dwLocate ?? []).length);
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-stores").tap();
  await expect(page.getByTestId("gift-services")).toBeVisible();
  await page.waitForTimeout(600);
  expect(await located()).toBe(0);
  await page.getByTestId("services-continue").tap();
  await expect.poll(located).toBe(1);
});

for (const { tag } of LANGUAGES)
  test(`the sheets fit a phone in ${tag}`, async ({ page }, info) => {
    await openPhone(page, "funded", "light", `&network=mainnet&services=ask&lang=${tag}`, os(info.project.name));
    const fits = async (id: string) => {
      const sheet = page.getByTestId(id);
      await expect(sheet).toBeVisible();
      await sheet.evaluate((s) => Promise.all(s.getAnimations({ subtree: true }).map((a) => a.finished)));
      expect(
        await sheet.evaluate((s) => {
          const body = s.querySelector(".sheet-body")!;
          const box = s.getBoundingClientRect();
          const out = [...s.querySelectorAll(".sheet-title, .services-names, .services-point > *, .dash-button")].filter((el) => {
            const range = document.createRange();
            range.selectNodeContents(el);
            const r = range.getBoundingClientRect();
            return r.left < box.left + 8 || r.right > box.right - 8;
          });
          return { sideways: body.scrollWidth - body.clientWidth, down: body.scrollHeight - body.clientHeight, out: out.map((el) => el.textContent) };
        }),
      ).toEqual({ sideways: 0, down: 0, out: [] });
    };
    await page.getByTestId("tab-money").tap();
    await page.getByTestId("money-swap").tap();
    await page.getByTestId("dex-start-sell").tap();
    await fits("swap-services");
    await page.getByTestId("swap-services").locator(".sheet-close").tap();
    await expect(page.getByTestId("swap-services")).toHaveCount(0);
    await page.getByTestId("compact-back").tap();
    await page.getByTestId("tab-money").tap();
    await page.getByTestId("money-stores").tap();
    await fits("gift-services");
  });
