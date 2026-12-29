import { expect, type Locator } from "@playwright/test";

// The acceptance test for the shared row rule (styles/compact-rows.css): in each row the icon
// track, the text stack and the trailing stack are centred on the row within 1 CSS px. A stack is
// measured on the union of its visible lines; a line kept blank for later (`ph-hint`, empty or
// whitespace only) and anything with no size are not part of it.

/** How to find a row template's units, each a selector inside the row. A stack's lines are its
 * element's children, or the element itself when it holds only text. */
export type RowUnits = { lead?: string; text?: string; trailing?: string };

export type RowCentres = { id: string; row: number; lead: number | null; text: number | null; trailing: number | null };

/** The centres of every visible row matching `rows` under `root` (`page.locator("body")`, a sheet),
 * and those of its units. */
export async function rowCentres(root: Locator, rows: string, units: RowUnits): Promise<RowCentres[]> {
  return root.evaluate(
    (el, { rows, units }) => {
      const blank = (e: Element) => e.classList.contains("ph-hint") && (e.textContent ?? "").trim() === "";
      const mid = (els: Element[]) => {
        const rects = els.filter((e) => !blank(e)).map((e) => e.getBoundingClientRect()).filter((r) => r.height > 0 && r.width > 0);
        if (rects.length === 0) return null;
        return (Math.min(...rects.map((r) => r.top)) + Math.max(...rects.map((r) => r.bottom))) / 2;
      };
      const lines = (stack: Element) => (stack.children.length > 0 ? [...stack.children] : [stack]);
      return [...el.querySelectorAll<HTMLElement>(rows)]
        .filter((row) => row.getBoundingClientRect().height > 0)
        .map((row, i) => {
          const r = row.getBoundingClientRect();
          const one = (sel?: string) => (sel ? row.querySelector(sel) : null);
          const lead = one(units.lead);
          const text = one(units.text);
          const trailing = one(units.trailing);
          return {
            id: row.dataset.testid ?? `${rows} #${i}`,
            row: r.top + r.height / 2,
            lead: lead ? mid([lead]) : null,
            text: text ? mid(lines(text)) : null,
            trailing: trailing ? mid(lines(trailing)) : null,
          };
        });
    },
    { rows, units },
  );
}

/** Every row's units sit on its centre, within `tolerance` CSS px (1, the audit's bound). */
export function expectRowsCentred(list: RowCentres[], tolerance = 1) {
  expect(list.length, "rows measured").toBeGreaterThan(0);
  for (const r of list)
    for (const unit of ["lead", "text", "trailing"] as const) {
      const at = r[unit];
      if (at === null) continue;
      expect(Math.abs(at - r.row), `${r.id}: ${unit} at ${at.toFixed(1)}, row centre ${r.row.toFixed(1)}`).toBeLessThanOrEqual(tolerance);
    }
}

/** A person's row in Contacts (`contact-row` in its `li`): the avatar, the name stack with its chips,
 * and a request's tick and cross. */
export const CONTACT_ROW: RowUnits = { lead: ".contact-avatar", text: ".contact-row-body", trailing: ".contact-row-actions" };

/** A bell row (`bell-row`): the avatar or glyph, the title with its time, and a request's tick and cross. */
export const BELL_ROW: RowUnits = { lead: ".contact-avatar", text: ".bell-row-text", trailing: ".contact-row-actions" };

/** The history and Activity row template (`tx-row`). */
export const TX_ROW: RowUnits = { lead: ".tx-row-lead > :first-child, :scope > .tx-row-icon", text: ".tx-row-text", trailing: ".tx-row-trailing" };

/** Spend & buy's list rows (Stores, ATMs, Buy Dash): the logo tile, the name and its lines, the
 * trailing distance, star slot and chevron. */
export const EXPLORE_ROW: RowUnits = { lead: ":scope > .explore-logo", text: ".explore-row-text", trailing: ".explore-row-end" };
