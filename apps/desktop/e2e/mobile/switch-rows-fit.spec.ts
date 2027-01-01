import { LANGS } from "../languageFit";
import { expect, test, type Page } from "./base";
import { fromMore, horizontalOverflow, openPhone, settle } from "./phone";

// A switch or a stepper keeps its place at the end of its row, and no page of Settings moves sideways: a name whose longest
// word is wider than the room beside it is drawn a little smaller, and only one far too long breaks.

const WORDS = /[\p{Script=Latin}\p{Script=Cyrillic}\p{Script=Arabic}\p{M}’]{2,}/gu;
/** The words on two lines in the rows with a switch or a stepper, and how many of the rows' names are drawn smaller. */
const names = (page: Page) =>
  page.locator("main .checkbox-row, main .stepper-row").evaluateAll(
    (rows, words) => ({
      smaller: rows.filter((row) => (row as HTMLElement).style.getPropertyValue("--name-fit") !== "").length,
      broken: rows.flatMap((row) =>
        [...row.querySelectorAll(".ph-item-title:not(.ph-stack), .stepper-row-title, .stepper-row-note")].flatMap((line) =>
          [...line.textContent!.matchAll(new RegExp(words, "gu"))].flatMap((word) => {
            const range = document.createRange();
            range.setStart(line.firstChild!, word.index);
            range.setEnd(line.firstChild!, word.index + word[0].length);
            const tops = [...range.getClientRects()].filter((r) => r.width > 0.5).map((r) => r.top);
            return Math.max(...tops) - Math.min(...tops) > 6 ? [word[0]] : [];
          }),
        ),
      ),
    }),
    WORDS.source,
  );

for (const tab of ["general", "security", "wallets", "coinjoin", "backups", "advanced"])
  test(`Settings ▸ ${tab}: every switch and stepper stays in its row at the largest text size`, async ({ page }, info) => {
    test.slow();
    await page.setViewportSize({ width: 320, height: 740 });
    await openPhone(page, "funded", "light", "&textScale=1.5", info.project.name.startsWith("android") ? "android" : "ios");
    await fromMore(page, `settings-${tab}`);
    for (const lang of ["en", ...LANGS]) {
      await page.evaluate((tag) => window.__dwFixture!.setLanguage(tag), lang);
      await expect(page.locator("html")).toHaveAttribute("lang", lang);
      await settle(page);
      expect(await horizontalOverflow(page), lang).toEqual([]);
      const out = await page.locator("main .checkbox-row, main .stepper-row").evaluateAll((rows) =>
        rows.flatMap((row) => {
          const r = row.getBoundingClientRect();
          return [...row.children].filter((el) => {
            const b = el.getBoundingClientRect();
            return b.left < r.left - 1 || b.right > r.right + 1 || el.scrollWidth > el.clientWidth + 1;
          }).map((el) => `${row.textContent!.slice(0, 40)}: ${el.className || el.tagName}`);
        }),
      );
      expect(out, lang).toEqual([]);
    }
  });

test("a word a little too long stays whole in a smaller name, and at the normal size the names keep theirs", async ({ page }, info) => {
  test.slow();
  const os = info.project.name.startsWith("android") ? "android" : "ios";
  let smaller = 0;
  for (const [width, scale] of [[360, 1], [390, 1], [360, 1.3]] as const) {
    await page.setViewportSize({ width, height: 740 });
    for (const tab of ["security", "advanced", "coinjoin"]) {
      await openPhone(page, "funded", "light", `&textScale=${scale}`, os);
      await fromMore(page, `settings-${tab}`);
      for (const lang of ["en", "de", "fr", "pl", "ru", "uk", "ja", "ar"]) {
        await page.evaluate((tag) => window.__dwFixture!.setLanguage(tag), lang);
        await expect(page.locator("html")).toHaveAttribute("lang", lang);
        await settle(page);
        const where = `${tab} ${lang} ${width} x${scale}`;
        await expect.poll(async () => (await names(page)).broken, { message: where }).toEqual([]);
        if (scale === 1) expect((await names(page)).smaller, where).toBe(0);
        else smaller += (await names(page)).smaller;
      }
    }
  }
  expect(smaller).toBeGreaterThan(0);
});

test("a page of switches open while its width changes fits its names again, without an error", async ({ page }, info) => {
  await page.addInitScript(() => {
    const w = window as unknown as { __errors: string[] };
    w.__errors = [];
    window.addEventListener("error", (e) => w.__errors.push(e.message));
  });
  await page.setViewportSize({ width: 430, height: 740 });
  await openPhone(page, "funded", "light", "&textScale=1.5", info.project.name.startsWith("android") ? "android" : "ios");
  await fromMore(page, "settings-security");
  const rows = () =>
    page.locator("main .checkbox-row, main .stepper-row").evaluateAll((all) =>
      (all as HTMLElement[]).map((row) => {
        const name = row.querySelector<HTMLElement>(":scope > .ph-item-title")!;
        const end = row.getBoundingClientRect().right;
        // The longest word at the size drawn, against the room it has.
        name.style.cssText = "flex: none; width: min-content; overflow-wrap: normal; hyphens: manual";
        const word = name.getBoundingClientRect().width;
        name.removeAttribute("style");
        return {
          fit: Number(row.style.getPropertyValue("--name-fit") || 1),
          breaks: row.hasAttribute("data-breaks"),
          size: getComputedStyle(name).fontSize,
          whole: word <= name.getBoundingClientRect().width + 0.5,
          inside: [...row.children].every((part) => part.getBoundingClientRect().right <= end + 1),
        };
      }),
    );
  for (const lang of ["pl", "uk"]) {
    await page.evaluate((tag) => window.__dwFixture!.setLanguage(tag), lang);
    await expect(page.locator("html")).toHaveAttribute("lang", lang);
    for (const width of [430, 320, 430, 320]) {
      await page.setViewportSize({ width, height: 740 });
      await settle(page);
      // Every row is fitted to this width: its words whole, or marked as too long; and wide again, no name is smaller.
      const state = async () => {
        const all = await rows();
        return {
          astray: all.filter((row) => !row.inside || row.whole === row.breaks),
          fitted: all.some((row) => row.fit < 1 || row.breaks),
          sizes: width === 430 ? new Set(all.map((row) => row.size)).size : 1,
          // A name too long even at its smallest breaks instead.
          breaks: lang === "uk" && all.some((row) => row.breaks),
        };
      };
      const narrow = width === 320;
      await expect.poll(state, { message: `${lang} ${width}` }).toEqual({ astray: [], fitted: narrow, sizes: 1, breaks: narrow && lang === "uk" });
    }
  }
  expect(await page.evaluate(() => (window as unknown as { __errors: string[] }).__errors)).toEqual([]);
});
