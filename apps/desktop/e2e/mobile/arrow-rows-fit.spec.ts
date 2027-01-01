import { LANGS } from "../languageFit";
import { expect, test, type Page } from "./base";
import { fromMore, openPhone, settle, tab } from "./phone";

// A row that opens something keeps its arrow beside its name, at the end of the row, however long the name's longest word:
// never on a line of its own under the icon, and never past the row's edge.
const ADDRESS = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";
const advanced = async (page: Page) => {
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await page.getByTestId("pay-address").fill(ADDRESS);
  await page.getByTestId("pay-options-fold").tap();
  await page.getByTestId("pay-more-options-toggle").tap();
  await page.getByTestId("change-row").waitFor();
};
const settings = (shown: string) => ({ shown: `Settings ▸ ${shown}`, scenario: "funded", open: (page: Page) => fromMore(page, `settings-${shown}`) });
const PAGES = [
  { shown: "More", scenario: "funded", open: (page: Page) => tab(page, "more") },
  { shown: "More ▸ Help", scenario: "funded", open: (page: Page) => fromMore(page, "help") },
  ...["general", "security", "wallets", "coinjoin", "backups", "advanced"].map(settings),
  {
    shown: "Join DashPay",
    scenario: "funded",
    open: (page: Page) => page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "joinDashPay" })),
  },
  { shown: "Send ▸ Advanced", scenario: "fiat-testnet-dashpay", open: advanced },
  {
    shown: "Send ▸ Advanced with an address for the change",
    scenario: "fiat-testnet-dashpay",
    open: async (page: Page) => {
      await advanced(page);
      await page.getByTestId("change-row").tap();
      await page.getByTestId("change-custom").check();
      await page.getByTestId("change-address").fill(ADDRESS);
      await page.getByTestId("change-done").tap();
      await expect(page.getByTestId("change-sheet")).toHaveCount(0);
    },
  },
];

for (const { shown, scenario, open } of PAGES)
  test(`${shown}: every arrow stays beside its name at the largest text size`, async ({ page }, info) => {
    test.slow();
    await page.setViewportSize({ width: 320, height: 740 });
    await openPhone(page, scenario, "light", "&textScale=1.5", info.project.name.startsWith("android") ? "android" : "ios");
    await open(page);
    const rows = page.locator(".ph-item:has(> .ph-item-chevron)");
    await expect(rows.first()).toBeVisible();
    for (const lang of ["en", ...LANGS]) {
      await page.evaluate((tag) => window.__dwFixture!.setLanguage(tag), lang);
      await expect(page.locator("html")).toHaveAttribute("lang", lang);
      await settle(page);
      const astray = () =>
        rows.evaluateAll((all) =>
          (all as HTMLElement[]).flatMap((row) => {
            const box = row.getBoundingClientRect();
            if (box.width === 0) return [];
            const arrow = row.querySelector(":scope > .ph-item-chevron")!.getBoundingClientRect();
            const name = row.querySelector(":scope > .ph-item-title")!.getBoundingClientRect();
            const s = getComputedStyle(row);
            const middle = (arrow.top + arrow.bottom) / 2;
            const left = s.direction === "rtl" ? arrow.left - box.left : box.right - arrow.right;
            const kept = middle > name.top && middle < name.bottom && Math.abs(left - parseFloat(s.paddingInlineEnd)) <= 1;
            return kept ? [] : [`${row.textContent!.slice(0, 40)}: ${left.toFixed(1)} from the end`];
          }),
        );
      await expect.poll(astray, { message: lang }).toEqual([]);
    }
  });

test("the recovery phrase's one long German word is drawn smaller, and stays one word", async ({ page }, info) => {
  await page.setViewportSize({ width: 320, height: 740 });
  await openPhone(page, "funded", "light", "&textScale=1.5", info.project.name.startsWith("android") ? "android" : "ios");
  await fromMore(page, "settings-security");
  await page.evaluate(() => window.__dwFixture!.setLanguage("de"));
  const row = page.getByTestId("settings-security-recovery-phrase");
  await expect(row).toContainText("Wiederherstellungsphrase");
  await expect.poll(() => row.evaluate((el) => Number(el.style.getPropertyValue("--name-fit")))).toBeGreaterThanOrEqual(0.85);
  await expect(row).not.toHaveAttribute("data-breaks");
  const lines = await row.locator(".ph-item-title").evaluate((el) => {
    const word = document.createRange();
    word.setStart(el.firstChild!, 0);
    word.setEnd(el.firstChild!, "Wiederherstellungsphrase".length);
    return word.getClientRects().length;
  });
  expect(lines).toBe(1);
});
