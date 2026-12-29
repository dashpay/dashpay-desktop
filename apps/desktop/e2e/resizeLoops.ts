import { expect, test, type Page } from "@playwright/test";

const LOOP = /ResizeObserver loop/;
const seen = new WeakMap<Page, string[]>();

/** What the page has reported of a ResizeObserver loop since the last call: from the console, as a
 * page error, or as a window "error" event. */
export async function resizeLoops(page: Page): Promise<string[]> {
  const logged = seen.get(page) ?? [];
  const fired = page.isClosed()
    ? []
    : await page
        .evaluate(() => {
          const w = window as unknown as { __dwResizeLoops?: string[] };
          const all = w.__dwResizeLoops ?? [];
          w.__dwResizeLoops = [];
          return all;
        })
        .catch(() => [] as string[]);
  seen.set(page, []);
  return [...logged, ...fired.map((m) => `window error: ${m}`)];
}

/** Fails every test in the file whose page reported a ResizeObserver loop. */
export function failOnResizeLoops() {
  test.beforeEach(async ({ page }) => {
    seen.set(page, []);
    const note = (m: string) => LOOP.test(m) && seen.get(page)!.push(m);
    page.on("console", (m) => note(`console: ${m.text()}`));
    page.on("pageerror", (e) => note(`page error: ${e.message}`));
    await page.addInitScript(() =>
      addEventListener("error", (e) => {
        if (!/ResizeObserver loop/.test(e.message)) return;
        const w = window as unknown as { __dwResizeLoops?: string[] };
        (w.__dwResizeLoops ??= []).push(e.message);
      }),
    );
  });
  test.afterEach(async ({ page }) => {
    expect(await resizeLoops(page), "ResizeObserver loop").toEqual([]);
  });
}
