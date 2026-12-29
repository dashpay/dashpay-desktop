import { expect, test, type Locator, type Page } from "./base";
import { LANGS } from "../languageFit";
import { fromMore, openPhone, settle } from "./phone";
import { FIXTURE_PIN_DIGITS } from "./pin";

// A choice sheet's title on the narrowest phone, at the usual and the largest text size, left to right
// and right to left: one line, or lines of balanced length, never one word left alone on the last line
// (a title of two words may put one on each).

const PAGES = ["settings-general", "settings-security", "settings-coinjoin", "settings-backups", "settings-advanced"];

/** The words of `title` grouped by the line they sit on. */
async function titleLines(title: Locator): Promise<string[][]> {
  return title.evaluate((el) => {
    const lines: { top: number; words: string[] }[] = [];
    const walker = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
    for (let node = walker.nextNode(); node; node = walker.nextNode()) {
      const text = node.textContent ?? "";
      for (const m of text.matchAll(/\S+/g)) {
        const range = document.createRange();
        range.setStart(node, m.index!);
        range.setEnd(node, m.index! + m[0].length);
        const top = Math.round(range.getClientRects()[0]?.top ?? 0);
        const line = lines.find((l) => Math.abs(l.top - top) < 4);
        if (line) line.words.push(m[0]);
        else lines.push({ top, words: [m[0]] });
      }
    }
    return lines.sort((a, b) => a.top - b.top).map((l) => l.words);
  });
}

/** Security's spending limit is offered once "Confirm every payment" is off, which asks the PIN. */
async function showSpendLimit(page: Page) {
  await page.getByTestId("settings-payment-auth").scrollIntoViewIfNeeded();
  await page.getByTestId("settings-payment-auth").tap();
  const pad = page.locator('[data-testid$="-pin-keys"]').first();
  await expect(pad.or(page.getByTestId("settings-spend-limit").first())).toBeVisible();
  if (await pad.isVisible()) for (const d of FIXTURE_PIN_DIGITS) await page.locator(`[data-testid$="-pin-key-${d}"]`).first().tap();
  await expect(page.getByTestId("settings-spend-limit").first()).toBeEnabled();
  await settle(page);
}

/** Opens every choice sheet on the page and returns the rows it opened. */
async function expectEveryChoiceTitle(page: Page, id: string): Promise<string[]> {
  const rows = page.getByTestId("page-settings").locator('button.choice-row[aria-haspopup="dialog"]:not([disabled])');
  const count = await rows.count();
  const opened: string[] = [];
  for (let i = 0; i < count; i++) {
    const row = rows.nth(i);
    if (!(await row.isVisible())) continue;
    await row.scrollIntoViewIfNeeded();
    await row.tap();
    const sheet = page.locator(".sheet").last();
    await sheet.waitFor();
    await settle(page);
    const title = sheet.locator(".sheet-title");
    const lines = await titleLines(title);
    const name = lines.flat().join(" ");
    if (lines.length > 1 && lines.flat().length > 2) expect(lines.at(-1)!.length, `${id}: "${name}" leaves "${lines.at(-1)!.join(" ")}" alone on its last line`).toBeGreaterThan(1);
    opened.push((await row.getAttribute("data-testid")) ?? `row ${i}`);
    await sheet.locator(".sheet-close").tap();
    await expect(page.locator(".sheet")).toHaveCount(0);
  }
  expect(opened.length, `${id}: choice sheets opened`).toBeGreaterThan(0);
  return opened;
}

for (const scale of [1, 1.5])
  for (const dir of ["ltr", "rtl"] as const)
    for (const id of PAGES)
      test(`${dir}, text size ${scale}: every choice sheet's title on Settings ▸ ${id.slice(9)} at 360 wide`, async ({ page }, info) => {
        test.setTimeout(90_000);
        await page.setViewportSize({ width: 360, height: 740 });
        // A PIN wallet's Backups has no choices: that page is read with a passphrase wallet.
        const extra = `&textScale=${scale}${dir === "rtl" ? "&lang=ar" : ""}${id === "settings-backups" ? "&unlock=passphrase" : ""}`;
        await openPhone(page, "funded", "light", extra, info.project.name.startsWith("android") ? "android" : "ios");
        await fromMore(page, id);
        await page.getByTestId("page-settings").waitFor();
        await settle(page);
        if (id === "settings-security") await showSpendLimit(page);
        const opened = await expectEveryChoiceTitle(page, id);
        if (id === "settings-security") expect(opened).toContain("settings-spend-limit");
      });

// The question before fewer backups has a long title: its last two words stay together where they fit the
// sheet, and where they don't the title breaks between them, never inside a word.
test("a long title breaks inside no word at 360 wide, and leaves one alone only where two don't fit, in every language", async ({ page }, info) => {
  test.slow();
  await page.setViewportSize({ width: 360, height: 740 });
  await openPhone(page, "funded", "light", "&unlock=passphrase", info.project.name.startsWith("android") ? "android" : "ios");
  await fromMore(page, "settings-backups");
  await page.getByTestId("settings-backup-keep").tap();
  await page.getByTestId("settings-backup-keep-1").tap();
  await page.getByTestId("settings-backup-keep-confirm").waitFor();
  await settle(page);
  const title = page.getByTestId("settings-backup-keep-sheet").locator(".sheet-title");
  const wrong: string[] = [];
  for (const lang of ["en", ...LANGS]) {
    await page.evaluate((tag) => window.__dwFixture!.setLanguage(tag), lang);
    await expect(page.locator("html")).toHaveAttribute("lang", lang);
    for (const scale of [1, 1.15, 1.3, 1.5]) {
      await page.evaluate((s) => document.documentElement.style.setProperty("--compact-text-scale", String(s)), scale);
      const lines = await titleLines(title);
      const says = await title.evaluate((h) => {
        const broken: string[] = [];
        const walker = document.createTreeWalker(h, NodeFilter.SHOW_TEXT);
        for (let node = walker.nextNode(); node; node = walker.nextNode())
          for (const m of node.textContent!.matchAll(/[\p{L}\p{M}]+/gu)) {
            const range = document.createRange();
            range.setStart(node, m.index);
            range.setEnd(node, m.index + m[0].length);
            const tops = [...range.getClientRects()].filter((r) => r.width > 0.5).map((r) => r.top);
            // Japanese and Chinese break between any two signs.
            if (Math.max(...tops) - Math.min(...tops) > 6 && !/[\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}]/u.test(m[0])) broken.push(m[0]);
          }
        const end = h.querySelector<HTMLElement>(".sheet-title-end");
        if (!end) return { broken, fits: false };
        end.style.whiteSpace = "nowrap";
        const fits = end.getBoundingClientRect().width <= h.clientWidth - parseFloat(getComputedStyle(h).paddingInlineStart) - parseFloat(getComputedStyle(h).paddingInlineEnd);
        end.style.whiteSpace = "";
        return { broken, fits };
      });
      for (const word of says.broken) wrong.push(`${lang} ${scale}: "${word}" is broken`);
      if (lines.length > 1 && lines.flat().length > 2 && lines.at(-1)!.length === 1 && says.fits) wrong.push(`${lang} ${scale}: "${lines.at(-1)![0]}" is alone on the last line`);
    }
  }
  expect(wrong).toEqual([]);
});
