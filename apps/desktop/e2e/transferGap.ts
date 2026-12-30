import { expect, type Page } from "@playwright/test";

/** From's caption is drawn, no part of it cut or past its box, and clear of the swap where they share a line. */
export async function expectCaptionWhole(page: Page, lang: string) {
  const at = await page.getByTestId("transfer-from-gap").evaluate(async (el) => {
    await document.fonts.ready;
    await new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done)));
    const range = document.createRange();
    range.selectNodeContents(el);
    const swap = el.closest(".transfer-ends")!.querySelector(".transfer-swap")!.getBoundingClientRect();
    const row = el.closest(".transfer-end")!.getBoundingClientRect();
    const lines = [...range.getClientRects()].filter((r) => r.width > 0.5);
    const outside = lines.some((r) => r.left < row.left - 0.5 || r.right > row.right + 0.5 || r.bottom > row.bottom + 0.5);
    const clear = lines.filter((r) => r.bottom > swap.top && r.top < swap.bottom).map((r) => Math.max(r.left - swap.right, swap.left - r.right));
    return { drawn: lines.length > 0, cut: el.scrollWidth > el.clientWidth + 1, outside, clear: Math.min(99, ...clear) };
  });
  expect({ ...at, clear: at.clear >= 3 }, lang).toEqual({ drawn: true, cut: false, outside: false, clear: true });
}
