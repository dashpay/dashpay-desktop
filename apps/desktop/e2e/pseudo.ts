import { expect, type Locator, type Page, type TestInfo } from "@playwright/test";
import { seriousAxeViolations } from "./axe";
import { artifactPath, fontsReady, type Theme } from "./helpers";
import { spacingIssues } from "./spacing";

// The pseudo-locale checks (MP-14) every converted area runs: `en-XA` brackets, accents and
// lengthens every catalog string, so text that bypasses the catalog stays plain ASCII and a cut-off
// string loses its bracket; `ar-XB` turns the window right to left.

export type PseudoKind = "long" | "rtl";

export const PSEUDO = [
  ["en-XA", "long"],
  ["ar-XB", "rtl"],
] as const;

export const SIZES = [
  { width: 1280, height: 820 },
  // The window's minimum (dw-app tauri.conf.json).
  { width: 920, height: 600 },
];

/** Text that is data, not copy: the fixture's username, its avatar initial and wallet name, units,
 * a figure that is only an amount, and paths. */
export const DATA = [
  /^@[\w.-]+$/,
  /^\p{Lu}$/u,
  /^Main$/,
  /^(?:t?DASH|mtDASH|mDASH|μtDASH|μDASH|tduffs|duffs)$/,
  /^\u2066?[+\u2212-]?[\p{Nd}.,٫٬\s<\u2060\u2069]+(?: (?:t?DASH|mtDASH|mDASH|μtDASH|μDASH|tduffs|duffs))?$/u,
  /^\/[\w./-]+$/,
];

/** Directional marks the layout wraps around an amount. They are not copy. */
const BIDI = /[\u200E\u200F\u202A-\u202E\u2066-\u2069]/g;

function matchesData(text: string, regs: RegExp[]): boolean {
  if (regs.some((re) => re.test(text))) return true;
  const plain = text.replace(BIDI, "");
  return plain !== text && regs.some((re) => re.test(plain));
}

/** The visible text in `areas` that bypasses the catalog: plain Latin text that is no catalog
 * string's and is not data. A root that is not on the page is reported, so a check never passes
 * by scanning nothing. */
export async function untranslated(page: Page, areas: string[], kind: PseudoKind, data: RegExp[] = []): Promise<string[]> {
  const found = await page.evaluate(
    ({ areas, kind }) => {
      const out: { text: string; also: string[] }[] = [];
      for (const testId of areas) {
        const root = document.querySelector(`[data-testid="${testId}"]`);
        if (!root) {
          out.push({ text: `missing root [data-testid="${testId}"]`, also: [] });
          continue;
        }
        const walk = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
        for (let n = walk.nextNode(); n; n = walk.nextNode()) {
          const el = n.parentElement!;
          const text = n.textContent!.trim();
          if (!text || !/[A-Za-z]/.test(text)) continue;
          if (el.closest("option") && !(el.closest("option") as HTMLOptionElement).selected) continue;
          if (!el.checkVisibility({ visibilityProperty: true, opacityProperty: false })) continue;
          const catalog = kind === "long" ? /[⟦⟧]/.test(text) : text.includes("‮");
          if (catalog) continue;
          // An identifier shows `middleTruncate(id) + suffix` and keeps `id + suffix` for the
          // screen reader. Either text is data when one of the id's two forms is, but only for a
          // single-token id and a suffix with no letters, so no copy rides along with it.
          const ident = el.closest(".identifier");
          const also: string[] = [];
          if (ident) {
            const shown = ident.querySelector("[aria-hidden]")?.textContent?.trim() ?? "";
            const full = ident.querySelector(".sr-only")?.textContent?.trim() ?? "";
            const cut = shown.indexOf("…");
            const suffix = cut === 8 ? shown.slice(cut + 8) : null;
            const id = suffix !== null && full.endsWith(suffix) ? full.slice(0, full.length - suffix.length) : "";
            const short = id.length > 16 ? `${id.slice(0, 8)}…${id.slice(-7)}` : "";
            if (/^\S+$/.test(id) && short + suffix === shown && !/[A-Za-z]/.test(suffix ?? "") && (text === shown || text === full)) also.push(id, short);
          }
          // An address on one line (AddressLine) is two text nodes, its head and its tail: either is
          // data when the whole is.
          const line = el.closest(".address-line");
          if (line) also.push(line.textContent!.trim());
          out.push({ text, also });
        }
      }
      return out;
    },
    { areas, kind },
  );
  const regs = [...DATA, ...data];
  return found
    .filter((item) => item.text.startsWith("missing root ") || (!matchesData(item.text, regs) && !item.also.some((alt) => matchesData(alt, regs))))
    .map((item) => item.text);
}

/** The panes whose descendants must stay inside them: the shell, the page and the lock column. */
export const PANES = ['[data-testid="toolbar"]', '[data-testid="sidebar"]', '[data-testid="status-bar"]', "main.page", '[data-testid="lock-column"]'];

/** What scrolls sideways or sticks out of the window or its pane. A `scrollers` element and its
 * descendants may scroll sideways, and its descendants may stick out of their pane. */
export function overflow(page: Page, panes: string[] = PANES, scrollers: string[] = []) {
  return page.evaluate(([panes, scrollers]) => {
    const found: string[] = [];
    const doc = document.scrollingElement!;
    if (doc.scrollWidth > doc.clientWidth) found.push(`document ${doc.scrollWidth} > ${doc.clientWidth}`);
    const name = (el: Element) => `${el.tagName.toLowerCase()}${el.getAttribute("data-testid") ? `[${el.getAttribute("data-testid")}]` : ""}.${[...el.classList].join(".")}`;
    const scroller = scrollers.join(", ");
    const inScroller = (el: Element | null) => scroller !== "" && el?.closest(scroller) != null;
    for (const el of document.querySelectorAll<HTMLElement>("body *")) {
      const x = getComputedStyle(el).overflowX;
      if (!inScroller(el) && (x === "auto" || x === "scroll") && el.scrollWidth > el.clientWidth + 1) found.push(`${name(el)} scrolls ${el.scrollWidth} > ${el.clientWidth}`);
    }
    for (const area of document.querySelectorAll(panes.join(", "))) {
      const box = area.getBoundingClientRect();
      for (const el of area.querySelectorAll("*")) {
        if (inScroller(el.parentElement)) continue;
        const b = el.getBoundingClientRect();
        if (b.width > 0 && (b.right > box.right + 1 || b.left < box.left - 1)) found.push(`${name(el)} ${Math.round(b.left)}..${Math.round(b.right)} outside ${name(area)} ${Math.round(box.left)}..${Math.round(box.right)}`);
      }
    }
    return found;
  }, [panes, scrollers]);
}

export interface AreaCheck {
  /** Opens the state under `lang` (pass it as `&lang=` to `fixtureUrl`) and waits until it is drawn. */
  open: (lang: string) => Promise<void>;
  /** `data-testid`s of the roots whose text is checked. */
  roots: string[];
  /** Screenshot file name stem: `i18n-<name>-<lang>-<theme>.png`. */
  name: string;
  /** Text in these roots that is data, not copy. */
  data?: RegExp[];
  /** Selectors of further panes (a sheet, a dialog) whose descendants must stay inside them, on top
   * of `PANES`. */
  panes?: string[];
  /** Selectors of elements that scroll sideways inside their pane in English too (a wide table's
   * card): what is inside them may overflow them; they themselves must still fit. */
  scrollers?: string[];
}

/** The dialogs and forms in or at `roots`: what the spacing check measures. */
const formsIn = (roots: string[]) =>
  roots.flatMap((r) => [`[data-testid="${r}"]:is([role=dialog], form, .form-stack)`, `[data-testid="${r}"] :is([role=dialog], form, .form-stack)`]).join(", ");

/** Runs `check.open` at both window sizes under `lang`, and fails on text that bypasses the catalog,
 * on sideways overflow, on a dialog's or form's blocks stacked closer than the form rhythm allows
 * (e2e/spacing.ts), and (at 1280×820, where it also takes the screenshot) on serious axe violations. */
export async function checkArea(page: Page, info: TestInfo, theme: Theme, [lang, kind]: (typeof PSEUDO)[number], check: AreaCheck) {
  for (const size of SIZES) {
    await page.setViewportSize(size);
    await check.open(lang);
    await expect(page.locator("html")).toHaveAttribute("dir", kind === "rtl" ? "rtl" : "ltr");
    await fontsReady(page);
    expect(await untranslated(page, check.roots, kind, check.data), `${lang} at ${size.width}`).toEqual([]);
    for (const pane of check.panes ?? []) await expect(page.locator(pane).first(), `pane ${pane} at ${size.width}`).toBeVisible();
    expect(await overflow(page, [...PANES, ...(check.panes ?? [])], check.scrollers), `${lang} at ${size.width}`).toEqual([]);
    expect(await spacingIssues(page, formsIn(check.roots)), `spacing, ${lang} at ${size.width}`).toEqual([]);
    if (size.width === 1280) {
      await page.screenshot({ path: artifactPath(info, `i18n-${check.name}-${lang}-${theme}.png`) });
      expect(await seriousAxeViolations(page)).toEqual([]);
    }
  }
}

/** Under a right-to-left language a number is read before the word after it: it sits right of
 * it. `re`'s first group is the number's first digit, its second the word. */
export async function readFirst(root: Locator, what: string, re: RegExp) {
  await expect(root).toContainText(re);
  const at = await root.evaluate(
    (el, [source, flags]) => {
      const re = new RegExp(source, flags);
      const walker = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
      const nodes: Text[] = [];
      for (let n = walker.nextNode(); n; n = walker.nextNode()) nodes.push(n as Text);
      const text = nodes.map((n) => n.data).join("");
      const m = re.exec(text);
      if (!m?.indices) return null;
      const left = (g: number) => {
        let i = m.indices![g]![0];
        for (const n of nodes) {
          if (i < n.data.length) {
            const r = document.createRange();
            r.setStart(n, i);
            r.setEnd(n, i + 1);
            return r.getBoundingClientRect().left;
          }
          i -= n.data.length;
        }
        return 0;
      };
      return [left(1), left(2)] as [number, number];
    },
    [re.source, `${re.flags}d`] as const,
  );
  expect(at, what).not.toBeNull();
  expect(at![0], what).toBeGreaterThan(at![1]);
}

const MARKS = "[⁦-⁩‪-‮]*";
export const counted = (word: string, reversed: string) => new RegExp(`(\\p{Nd})[\\p{Nd}.,٫٬]*${MARKS} ?${MARKS}(${word}|${reversed})`, "u");
