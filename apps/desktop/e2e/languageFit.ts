import { expect, type Page } from "@playwright/test";
import { SHIPPED_LOCALES } from "../src/i18n/locales";

// One screen in every shipped language (languages-fit.spec.ts, for the window and for the phone): it is opened in
// English, then the language is switched in place and its text measured. A fault counts where English has none in the
// same element, so what a screen cuts on purpose (an address, a name) stays its own spec's business.

/** The languages measured: every shipped one, or DW_LANGS' (`de,ru`). */
export const LANGS: readonly string[] = process.env.DW_LANGS?.split(",") ?? SHIPPED_LOCALES.map((l) => l.tag);

type Fault = { at: string; says: string };

/** What is wrong with the drawn text, by element: cut by its own or a parent's box, past the block that holds it, out
 * of its button or chip, broken inside a word, or drawn over another text. */
function textFaults(page: Page): Promise<Fault[]> {
  return page.evaluate(() => {
    const out: { at: string; says: string }[] = [];
    const path = (el: Element): string => {
      const steps: string[] = [];
      for (let e: Element | null = el; e && e !== document.body; e = e.parentElement) steps.unshift(`${e.tagName}:${[...(e.parentElement?.children ?? [])].indexOf(e)}`);
      return steps.join("/");
    };
    const name = (el: Element) => {
      const named = el.closest("[data-testid]");
      return `${named?.getAttribute("data-testid") ?? "?"} ${el.tagName.toLowerCase()}.${(el.getAttribute("class") ?? "").split(" ").join(".")}`;
    };
    const round = Math.round;
    const fault = (kind: string, el: Element, text: string, detail: string) => out.push({ at: `${kind} ${path(el)}`, says: `${kind}: ${name(el)} “${text.trim().slice(0, 90)}” ${detail}` });

    if (document.documentElement.scrollWidth > innerWidth + 1) out.push({ at: "page", says: `the page scrolls sideways: ${document.documentElement.scrollWidth} in ${innerWidth}` });
    for (const box of document.querySelectorAll<HTMLElement>("main, .sheet-body, [role=dialog], [role=menu]"))
      if (box.scrollWidth > box.clientWidth + 1 && box.clientWidth > 0) fault("scrolls sideways", box, "", `${box.scrollWidth} in ${box.clientWidth}`);

    const dialogs = [...document.querySelectorAll("[role=dialog], [role=menu], [role=listbox]")].filter((d) => d.getClientRects().length > 0);
    const top = dialogs.at(-1);
    const seen: { el: Element; text: string; rects: DOMRect[]; stuck: Element | null; home: Element | null }[] = [];
    const walk = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
    for (let t = walk.nextNode(); t; t = walk.nextNode()) {
      const text = t.textContent!;
      const el = t.parentElement!;
      if (!text.trim() || el.closest("script, style, option, .sr-only, [inert]")) continue;
      if (top && !top.contains(el)) continue;
      if (!el.checkVisibility({ visibilityProperty: true, opacityProperty: true, contentVisibilityAuto: true })) continue;
      const range = document.createRange();
      range.selectNodeContents(t);
      const rects = [...range.getClientRects()].filter((r) => r.width > 1 && r.height > 1);
      if (rects.length === 0) continue;
      const left = Math.min(...rects.map((r) => r.left));
      const right = Math.max(...rects.map((r) => r.right));
      const topmost = Math.min(...rects.map((r) => r.top));
      const bottom = Math.max(...rects.map((r) => r.bottom));

      let hidden = false;
      let held = false;
      for (let e: HTMLElement | null = el; e && e !== document.body; e = e.parentElement) {
        const s = getComputedStyle(e);
        if (e.getAttribute("aria-hidden") === "true" && !e.closest("button, a")) hidden = true;
        if (s.position === "absolute" && e.offsetWidth <= 1) hidden = true;
        if (hidden || held) break;
        const b = e.getBoundingClientRect();
        const clips = (v: string) => v === "hidden" || v === "clip";
        const scrolls = (v: string) => v === "auto" || v === "scroll";
        if (scrolls(s.overflowX) && e.scrollWidth > e.clientWidth + 1) held = true;
        if (s.textOverflow === "ellipsis" && clips(s.overflowX) && e.scrollWidth > e.clientWidth + 1) {
          fault("cut", e, text, `${e.scrollWidth} in ${e.clientWidth}`);
          held = true;
        } else if (clips(s.overflowX) && b.width > 0 && (right > b.right + 1.5 || left < b.left - 1.5)) {
          fault("cut", e, text, `${round(left)}–${round(right)} in ${round(b.left)}–${round(b.right)}`);
          held = true;
        }
        if (s.webkitLineClamp !== "none" && s.webkitLineClamp !== "" && e.scrollHeight > e.clientHeight + 2) fault("cut lines", e, text, `${e.scrollHeight} in ${e.clientHeight}`);
        else if (clips(s.overflowY) && !e.matches("main, .sheet, [role=dialog]") && (topmost > b.bottom - 4 || bottom > b.bottom + 6) && bottom - topmost < 400) fault("cut below", e, text, `ends at ${round(bottom)}, the box at ${round(b.bottom)}`);
      }
      if (hidden) continue;

      let block: Element = el;
      while (block !== document.body && getComputedStyle(block).display.startsWith("inline") && !block.matches("button, a.button, .chip")) block = block.parentElement!;
      const own = block.getBoundingClientRect();
      if (!held && own.width > 0 && (right > own.right + 1.5 || left < own.left - 1.5)) fault("past its box", block, text, `${round(left)}–${round(right)} in ${round(own.left)}–${round(own.right)}`);
      // The status bar is one line high.
      if (el.closest("[data-testid=status-bar]") && bottom - topmost > rects[0].height * 1.6) fault("two lines in the status bar", el, text, "");
      const control = el.closest("button, [role=tab], [role=radio], .chip, .badge, select");
      if (control) {
        const c = control.getBoundingClientRect();
        if (right > c.right + 1 || left < c.left - 1 || bottom > c.bottom + 3 || topmost < c.top - 3) fault("out of its control", control, text, `text ${round(left)},${round(topmost)}–${round(right)},${round(bottom)} control ${round(c.left)},${round(c.top)}–${round(c.right)},${round(c.bottom)}`);
      }
      if (!el.closest(".address-line, .mono, .verbatim, code"))
      for (const m of text.matchAll(/[\p{Script=Latin}\p{Script=Cyrillic}\p{Script=Arabic}\p{M}’']{2,40}/gu)) {
        range.setStart(t, m.index);
        range.setEnd(t, m.index + m[0].length);
        const lines = [...range.getClientRects()].filter((r) => r.width > 0.5);
        // After a soft hyphen a line broke at, the hyphen drawn there is a box of this word's first letter.
        if (text[m.index - 1] === "\u00ad" && lines.length > 1) lines.shift();
        if (lines.length > 1 && Math.max(...lines.map((r) => r.top)) - Math.min(...lines.map((r) => r.top)) > 6) out.push({ at: `word ${m[0]}`, says: `broken word: ${name(el)} “${m[0]}” in “${text.trim().slice(0, 90)}”` });
      }
      // Only what is in sight can lie over another text: what a scrolled pane or a bar stuck to its edge covers can't.
      let stuck: Element | null = null;
      const sight = { left: 0, right: innerWidth, top: 0, bottom: innerHeight };
      for (let e: Element | null = el; e && e !== document.body; e = e.parentElement) {
        const s = getComputedStyle(e);
        if (!stuck && (s.position === "sticky" || s.position === "fixed")) stuck = e;
        if (s.overflowX === "visible" && s.overflowY === "visible") continue;
        const b = e.getBoundingClientRect();
        Object.assign(sight, { left: Math.max(sight.left, b.left), right: Math.min(sight.right, b.right), top: Math.max(sight.top, b.top), bottom: Math.min(sight.bottom, b.bottom) });
      }
      const inSight = rects.filter((r) => r.left < sight.right && r.right > sight.left && r.top < sight.bottom && r.bottom > sight.top);
      if (!held) seen.push({ el, text, rects: inSight, stuck, home: el.closest("[role=dialog], main, [data-testid=toolbar], [data-testid=sidebar], [data-testid=status-bar], [data-testid=tab-bar]") });
    }
    for (let i = 0; i < seen.length; i++)
      for (let j = i + 1; j < seen.length; j++) {
        const [a, b] = [seen[i], seen[j]];
        if (a.home !== b.home || a.stuck !== b.stuck || a.el === b.el || a.el.contains(b.el) || b.el.contains(a.el)) continue;
        if (a.rects.some((r) => b.rects.some((q) => Math.min(r.right, q.right) - Math.max(r.left, q.left) > 2 && Math.min(r.bottom, q.bottom) - Math.max(r.top, q.top) > Math.min(r.height, q.height) * 0.45)))
          out.push({ at: `over ${path(a.el)} ${path(b.el)}`, says: `drawn over another text: ${name(a.el)} “${a.text.trim().slice(0, 50)}” and ${name(b.el)} “${b.text.trim().slice(0, 50)}”` });
      }
    return out;
  });
}

const settled = (page: Page) =>
  page.evaluate(async () => {
    await document.fonts.ready;
    await new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done)));
    // A language drawn for the first time asks for its script's font only now.
    await document.fonts.ready;
  });

/** Measures the screen now open, in each language: nothing its text does that its English does not. `shot` is asked to
 * keep a picture of each; a fault `known` matches is let pass. */
export async function expectLanguagesFit(page: Page, shot?: (lang: string) => Promise<unknown>, known?: RegExp) {
  await settled(page);
  const english = new Set((await textFaults(page)).map((f) => f.at));
  await shot?.("en");
  const found: string[] = [];
  for (const lang of LANGS) {
    await page.evaluate((tag) => window.__dwFixture!.setLanguage(tag), lang);
    await expect(page.locator("html")).toHaveAttribute("lang", lang);
    await settled(page);
    for (const f of await textFaults(page)) if (!english.has(f.at) && !known?.test(f.says)) found.push(`${lang} ${f.says}`);
    await shot?.(lang);
  }
  expect([...new Set(found)]).toEqual([]);
}
