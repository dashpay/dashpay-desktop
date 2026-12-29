import type { Page } from "@playwright/test";

// What a payment screen draws, measured the same way in English and in each locale: its rows, title, buttons, and how
// far anything reaches past its card (review-locales specs, phone and window).

export type Row = { key: string; label: string; labelLines: number; valueLines: number; valueFont: number; shown: number | null; h: number };
export type Button = { id: string; top: number; h: number; lines: number; font: number; text: string };
/** A title, sentence or question outside the rows and buttons (a result's title and its words, a review's question). */
export type Block = { key: string; lines: number; text: string };
export type Sheet = { h: number; titleLines: number; over: number; rows: Row[]; buttons: Button[]; blocks: Block[] } | null;
export type Measured = Record<string, Sheet>;

export async function measure(page: Page, rootId: string): Promise<Sheet> {
  return page.evaluate((id) => {
    const root = document.querySelector<HTMLElement>(`[data-testid="${id}"]`);
    if (!root) return null;
    const sheet = (root.closest(".sheet") ?? root) as HTMLElement;
    const shown = (el: Element) => {
      const r = el.getBoundingClientRect();
      return r.width > 0 && r.height > 0 && getComputedStyle(el).visibility !== "hidden";
    };
    const lines = (el: Element) => {
      const half = parseFloat(getComputedStyle(el).fontSize) / 2;
      const bottoms: number[] = [];
      const r = document.createRange();
      r.selectNodeContents(el);
      for (const b of r.getClientRects()) if (b.width > 0 && b.height > 0 && !bottoms.some((y) => Math.abs(y - b.bottom) < half)) bottoms.push(b.bottom);
      return bottoms.length;
    };
    const texts = (top: Element) => [top, ...top.querySelectorAll("*")].filter((el) => shown(el) && [...el.childNodes].some((n) => n.nodeType === 3 && n.textContent!.trim() !== ""));
    const half = (n: number) => Math.round(n * 2) / 2;
    const rows = [...root.querySelectorAll(".detail-row")].filter(shown).map((row, i) => {
      const label = row.querySelector(".detail-label");
      const value = row.querySelector(".detail-value");
      const line = row.querySelector(".address-line");
      const head = line?.querySelector<HTMLElement>(".address-line-head");
      const values = value ? texts(value) : [];
      return {
        key: row.getAttribute("data-testid") ?? `row${i}`,
        label: label?.textContent?.trim() ?? "",
        labelLines: label ? lines(label) : 0,
        valueLines: value ? lines(value) : 0,
        valueFont: Math.min(99, ...values.map((e) => parseFloat(getComputedStyle(e).fontSize))),
        shown: head ? ((head.dataset.cut ?? head.textContent ?? "") + (line!.querySelector(".address-line-tail")?.textContent ?? "")).replace("…", "").length : null,
        h: half(row.getBoundingClientRect().height),
      };
    });
    const buttons = [...sheet.querySelectorAll(".dash-button")].filter((b) => shown(b) && !b.closest(".detail-row")).map((b, i) => {
      const r = b.getBoundingClientRect();
      return { id: b.getAttribute("data-testid") ?? `button${i}`, top: half(r.top), h: half(r.height), lines: lines(b), font: parseFloat(getComputedStyle(b).fontSize), text: b.textContent!.trim() };
    });
    const seen = new Map<string, number>();
    const blocks = [...sheet.querySelectorAll("p, h1, h2, h3, h4")]
      .filter((el) => shown(el) && !el.closest('.detail-row, .dash-button, .sheet-header, [aria-hidden="true"]') && el.textContent!.trim() !== "")
      .map((el) => {
        const base = el.getAttribute("data-testid") ?? `${el.tagName.toLowerCase()}.${(el.getAttribute("class") ?? "").split(" ")[0]}`;
        const n = seen.get(base) ?? 0;
        seen.set(base, n + 1);
        return { key: n ? `${base}#${n}` : base, lines: lines(el), text: el.textContent!.trim() };
      });
    const title = sheet.querySelector(".sheet-title");
    // How far any row, card or button reaches past the inside of what holds it (its padding box, less its padding).
    const over = Math.max(0, ...[...sheet.querySelectorAll(".detail-row, .card-l1, .dash-button")].filter(shown).map((el) => {
      const holder = el.parentElement!.closest(".card-l1, .sheet-body, .sheet") ?? sheet;
      const h = holder.getBoundingClientRect();
      const cs = getComputedStyle(holder);
      const r = el.getBoundingClientRect();
      return Math.max(r.right - (h.right - parseFloat(cs.borderRightWidth) - parseFloat(cs.paddingRight)), h.left + parseFloat(cs.borderLeftWidth) + parseFloat(cs.paddingLeft) - r.left);
    }));
    return { h: half(sheet.getBoundingClientRect().height), titleLines: title ? lines(title) : 0, over: half(over), rows, buttons, blocks };
  }, rootId);
}

/** What `lang` does to `sheet` that English does not, on the same screen. */
export function grows(where: string, en: Sheet, sheet: Sheet): string[] {
  if (!en || !sheet) return en === sheet ? [] : [`${where}: drawn in one language only`];
  const out: string[] = [];
  if (sheet.h > en.h + 0.5) out.push(`${where}: the sheet ${en.h} → ${sheet.h} px`);
  if (sheet.titleLines > en.titleLines) out.push(`${where}: the title ${en.titleLines} → ${sheet.titleLines} lines`);
  if (sheet.over > en.over + 0.5) out.push(`${where}: a row, card or button ${sheet.over} px past its card's padding (English ${en.over})`);
  const enRows = new Map(en.rows.map((r) => [r.key, r]));
  for (const r of sheet.rows) {
    const e = enRows.get(r.key);
    if (!e) {
      out.push(`${where}: row ${r.key} not drawn in English`);
      continue;
    }
    const at = `${where}: ${r.key} "${r.label}"`;
    if (r.h > e.h + 0.5) out.push(`${at} row ${e.h} → ${r.h} px`);
    if (r.labelLines > e.labelLines) out.push(`${at} label ${e.labelLines} → ${r.labelLines} lines`);
    if (r.valueLines > e.valueLines) out.push(`${at} value ${e.valueLines} → ${r.valueLines} lines`);
    if (r.valueFont < e.valueFont - 0.01) out.push(`${at} value ${e.valueFont} → ${r.valueFont} px`);
    if (r.shown !== null && e.shown !== null && r.shown < e.shown) out.push(`${at} ${e.shown} → ${r.shown} characters shown`);
  }
  const enBlocks = new Map(en.blocks.map((b) => [b.key, b]));
  for (const b of sheet.blocks) {
    const e = enBlocks.get(b.key);
    if (!e) out.push(`${where}: "${b.text}" (${b.key}) not drawn in English`);
    else if (b.lines > e.lines) out.push(`${where}: "${b.text}" (${b.key}) ${e.lines} → ${b.lines} lines`);
  }
  const enButtons = new Map(en.buttons.map((b) => [b.id, b]));
  for (const b of sheet.buttons) {
    const e = enButtons.get(b.id);
    if (!e) continue;
    const at = `${where}: button ${b.id} "${b.text}"`;
    // Never lower or another size; higher only where a shorter sentence above it takes fewer lines than English's.
    if (b.top > e.top + 0.5 || Math.abs(b.h - e.h) > 0.5) out.push(`${at} at ${b.top}+${b.h}, English ${e.top}+${e.h}`);
    if (b.lines > 1) out.push(`${at} ${b.lines} lines`);
    if (b.font < e.font - 0.01) out.push(`${at} ${e.font} → ${b.font} px`);
  }
  return out;
}

