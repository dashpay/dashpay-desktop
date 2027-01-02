import { expect, test, type Page } from "./base";
import { LANGS } from "../languageFit";
import { expectCaptionWhole } from "../transferGap";
import { openPhone, settle } from "./phone";

// Under Transfer's From on a phone, what of the Dash wallet can't be moved now: whole in every language, at the usual
// size and at a large one (#3224). The sheet is opened anew for each language: it lays out tighter as it needs, never back.
const open = async (page: Page, project: string, scenario: string, extra: string) => {
  await openPhone(page, scenario, "light", extra, project.startsWith("android") ? "android" : "ios");
  await page.getByTestId("shortcut-transfer").tap();
  await page.getByTestId("transfer-from-gap").waitFor({ state: "attached" });
  await settle(page);
};
const sheet = (page: Page) => page.getByTestId("transfer-sheet");

const CASES = [
  ["transfer-max-held-user", 360, 740, "1"], ["transfer-max-held-reserved", 360, 740, "1"], ["transfer-max-arriving-locked", 360, 740, "1"], ["not available now", 360, 740, "1"], ["transfer-max-held-denomination", 360, 740, "1"], ["coinjoin-held", 360, 740, "1"], ["pending-unproven", 360, 740, "1"],
  ["transfer-max-held-user", 360, 780, "1.3"], ["transfer-max-held-reserved", 360, 780, "1.3"], ["transfer-max-arriving-locked", 390, 844, "1.3"],
] as const;
for (const [scenario, width, height, scale] of CASES)
  test(`the caption under From is whole in every language: ${scenario}, ${width}×${height} at text size ${scale}`, async ({ page }, info) => {
    test.slow();
    await page.setViewportSize({ width, height });
    const unknown = scenario === "not available now";
    await open(page, info.project.name, unknown ? "transfer-max-held-user" : scenario, `&textScale=${scale}`);
    // The wallet counts the locked coin as its own already: what is left out has no name.
    if (unknown) await page.evaluate(() => {
      const f = window.__dwFixture!;
      const main = f.world.wallets[0];
      main.summary = { ...main.summary, balances: { ...main.summary.balances!, locked: 10_000_100 } };
      f.emit({ kind: "balances", network: f.world.launch.network.dirName, walletId: main.summary.walletId, balances: main.summary.balances! });
    });
    for (const lang of ["en", ...LANGS]) {
      await sheet(page).locator(".sheet-close").tap();
      await expect(sheet(page)).toHaveCount(0);
      await page.evaluate((tag) => window.__dwFixture!.setLanguage(tag), lang);
      await expect(page.locator("html")).toHaveAttribute("lang", lang);
      await page.getByTestId("shortcut-transfer").tap();
      await settle(page);
      if (unknown && lang === "en") await expect(page.getByTestId("transfer-from-gap")).toHaveText("0.10 not available now");
      await expectCaptionWhole(page, lang);
      expect(["4", "5"], `${lang}: the amount keeps its value in money`).not.toContain(await sheet(page).getAttribute("data-tight"));
    }
  });

for (const lang of ["en", "ru"])
  test(`From's and To's words stay on their row's centre, and nothing moves, as From changes (${lang})`, async ({ page }, info) => {
    await page.setViewportSize({ width: 390, height: 844 });
    await open(page, info.project.name, "transfer-max-held-reserved", `&lang=${lang}`);
    const rows = () =>
      page.evaluate(() =>
        ["from", "to"].map((id) => {
          const row = document.querySelector(`[data-testid="transfer-${id}"]`)!;
          const box = row.getBoundingClientRect();
          const words = [...row.querySelectorAll(":scope > :is(.transfer-end-pool, .transfer-end-balance, .field-hint)")].filter((e) => e.checkVisibility({ visibilityProperty: true })).map((e) => e.getBoundingClientRect());
          const middle = (Math.min(...words.map((w) => w.top)) + Math.max(...words.map((w) => w.bottom))) / 2;
          return { top: box.top, bottom: box.bottom, off: Math.abs(middle - (box.top + box.bottom) / 2) };
        }),
      );
    const before = await rows();
    await page.getByTestId("transfer-swap").tap();
    await expect(page.getByTestId("transfer-body")).toHaveAttribute("data-route", "shieldedToCore");
    await settle(page);
    const after = await rows();
    for (const [i, row] of after.entries()) {
      expect(before[i].off, "centred before").toBeLessThanOrEqual(1);
      expect(row.off, "centred after").toBeLessThanOrEqual(1);
      expect(Math.abs(row.top - before[i].top) + Math.abs(row.bottom - before[i].bottom), "the row does not move").toBeLessThanOrEqual(0.5);
    }
  });

// The tightest layout has no room for a second line: the caption is one line there, and a screen reader gets all of it.
test("in the tightest layout the caption stays on one line, and From is described by the whole of it", async ({ page }, info) => {
  await page.setViewportSize({ width: 360, height: 780 });
  await open(page, info.project.name, "coinjoin-held", "&coinjoin=on&textScale=1.3&lang=ru");
  await expect(sheet(page)).toHaveAttribute("data-caption", "line");
  const caption = page.getByTestId("transfer-from-gap");
  await expect(caption).toBeVisible();
  await expect(caption).toHaveText("0.20 в ожидании");
  await expect(page.getByTestId("transfer-from")).toHaveAccessibleDescription("0.20 в ожидании");
});
