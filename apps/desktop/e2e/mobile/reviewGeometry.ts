import { expect, type Locator } from "@playwright/test";

// The one review layout (audit B-27, B-31), checked the same way wherever money leaves the wallet: one
// marked Total with its label and figure, a centred headline, and a card of rows that each read as their
// label at the start and their value at the end of one line, every label on one start edge and every value
// on one end edge.

export interface ReviewRow {
  label: string;
  labelStart: number;
  /** The centre of what the label draws, and of everything the value draws (all its lines, or a person's avatar). */
  labelCentre: number;
  valueEnd: number;
  valueCentre: number;
  /** How far the row's text runs past the card's text end (0: none). */
  overflow: number;
  /** A row whose value is an address (who is paid, a transaction id) and whose label sits on its own line over it,
   * as main: the address takes the card's width. */
  stacked: boolean;
  valueStart: number;
}

export interface ReviewLayout {
  /** The marked Totals (`.review-summary-total`): what the authorisation binds. */
  totals: { label: string; figure: string }[];
  /** Totals shown unmarked (`.review-summary-sum`): an estimate Platform may pass. */
  sums: number;
  hero: { centre: number } | null;
  box: { start: number; end: number; centre: number };
  card: { textStart: number; textEnd: number };
  rows: ReviewRow[];
}

/** The review's parts as laid out, in its writing direction: `start` and `end` are physical x. */
export function reviewLayout(review: Locator): Promise<ReviewLayout> {
  return review.evaluate((root) => {
    const rtl = getComputedStyle(root).direction === "rtl";
    const start = (r: DOMRect) => (rtl ? r.right : r.left);
    const end = (r: DOMRect) => (rtl ? r.left : r.right);
    // The vertical centre of the text an element draws, on all its lines (a person's avatar is taken apart
    // below); a button's tap box around an icon is not drawn and does not count.
    const drawnCentre = (el: Element) => {
      const rects: DOMRect[] = [];
      const walker = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
      for (let node = walker.nextNode(); node; node = walker.nextNode()) {
        // Words for a screen reader only are not drawn.
        if (node.parentElement?.closest(".sr-only") || getComputedStyle(node.parentElement!).visibility === "hidden") continue;
        const range = document.createRange();
        range.selectNodeContents(node);
        rects.push(...[...range.getClientRects()].filter((r) => r.width > 0 && r.height > 0));
      }
      const own = el.getBoundingClientRect();
      const top = rects.length ? Math.min(...rects.map((r) => r.top)) : own.top;
      const bottom = rects.length ? Math.max(...rects.map((r) => r.bottom)) : own.bottom;
      return (top + bottom) / 2;
    };
    // Where what an element draws ends, clipped to its own box (a truncated value draws no further).
    const drawnEnd = (el: Element) => {
      const range = document.createRange();
      range.selectNodeContents(el);
      const own = el.getBoundingClientRect();
      const rects = [...range.getClientRects()].filter((r) => r.width > 0 && r.height > 0);
      if (!rects.length) return end(own);
      return rtl ? Math.max(own.left, Math.min(...rects.map((r) => r.left))) : Math.min(own.right, Math.max(...rects.map((r) => r.right)));
    };
    const box = root.getBoundingClientRect();
    const hero = root.querySelector(".review-summary-amount, .confirm-amount");
    const card = root.querySelector(".review-summary-rows, [data-testid='pay-confirm-facts'], [data-testid='route-sheet-facts'], [data-testid='pay-result-facts'], .result-error, [data-testid='pay-route-confirm']")!;
    const cardBox = card.getBoundingClientRect();
    const pad = getComputedStyle(card);
    const padStart = parseFloat(rtl ? pad.paddingRight : pad.paddingLeft);
    const padEnd = parseFloat(rtl ? pad.paddingLeft : pad.paddingRight);
    const rows = [...card.querySelectorAll(":scope > .detail-row")]
      .filter((row) => (row as HTMLElement).offsetParent !== null)
      .map((row) => {
        const label = row.querySelector(":scope > .detail-label")!;
        const value = row.querySelector(":scope > .detail-value")!;
        // A person's row leads with their avatar: its value is the person, avatar and names.
        const person = value.querySelector(".pay-payee");
        const centre = (r: DOMRect) => r.top + r.height / 2;
        return {
          label: label.textContent ?? "",
          labelStart: start(label.getBoundingClientRect()),
          labelCentre: drawnCentre(label),
          valueEnd: drawnEnd(value),
          valueStart: start(value.getBoundingClientRect()),
          stacked: !!value.querySelector(".address-line:not(.is-ends)") && label.getBoundingClientRect().bottom <= value.getBoundingClientRect().top + 0.5,
          overflow: (() => {
            // Each text as drawn: cut at the nearest box that clips it (an elided value draws no further).
            const far: number[] = [];
            const walker = document.createTreeWalker(row, NodeFilter.SHOW_TEXT);
            for (let node = walker.nextNode(); node; node = walker.nextNode()) {
              let clip: DOMRect | null = null;
              for (let el = node.parentElement; el && el !== row; el = el.parentElement)
                if (getComputedStyle(el).overflowX !== "visible") {
                  clip = el.getBoundingClientRect();
                  break;
                }
              const range = document.createRange();
              range.selectNodeContents(node);
              for (const r of range.getClientRects()) {
                if (r.width === 0) continue;
                const right = clip ? Math.min(r.right, clip.right) : r.right;
                const left = clip ? Math.max(r.left, clip.left) : r.left;
                far.push(rtl ? cardBox.left + padEnd - left : right - (cardBox.right - padEnd));
              }
            }
            return Math.max(0, ...far);
          })(),
          valueCentre: person ? centre(person.getBoundingClientRect()) : drawnCentre(value),
        };
      });
    const heroBox = hero?.getBoundingClientRect();
    return {
      totals: [...root.querySelectorAll(".review-summary-total")].map((row) => ({
        label: row.querySelector(".detail-label")?.textContent ?? "",
        figure: row.querySelector(".detail-value")?.textContent ?? "",
      })),
      sums: root.querySelectorAll(".review-summary-sum").length,
      hero: heroBox ? { centre: heroBox.left + heroBox.width / 2 } : null,
      box: { start: start(box), end: end(box), centre: box.left + box.width / 2 },
      card: { textStart: rtl ? cardBox.right - padStart : cardBox.left + padStart, textEnd: rtl ? cardBox.left + padEnd : cardBox.right - padEnd },
      rows,
    };
  });
}

/** One review layout: exactly one Total with its label and figure, marked when it is what the authorisation
 * binds (`binds`), else shown unmarked; the headline on the review's centre; every row's label on the centre
 * of its value, however many lines the value takes (B2-02), labels on the card's text start, values on its
 * text end (±0.5 px; ±1 px for the centres). */
export async function expectOneReviewLayout(review: Locator, { binds = true }: { binds?: boolean } = {}): Promise<ReviewLayout> {
  const m = await reviewLayout(review);
  if (binds) {
    expect(m.totals, "one marked Total").toHaveLength(1);
    expect(m.sums, "no unmarked Total beside it").toBe(0);
    expect(m.totals[0].label.trim(), "the Total's label").not.toBe("");
    expect(m.totals[0].figure, "the Total's figure").toMatch(/\d/);
  } else {
    expect(m.totals, "no marked Total: Platform may take more than the cap").toHaveLength(0);
    expect(m.sums, "one Total, unmarked").toBe(1);
  }
  if (m.hero) expect(Math.abs(m.hero.centre - m.box.centre), "the headline on the review's centre").toBeLessThanOrEqual(1);
  expect(m.rows.length, "the card's rows").toBeGreaterThan(1);
  for (const row of m.rows) {
    const at = `"${row.label}"`;
    expect(Math.abs(row.labelStart - m.card.textStart), `${at}: label on the card's start`).toBeLessThanOrEqual(0.5);
    expect(row.overflow, `${at}: nothing runs past the card`).toBeLessThanOrEqual(0.5);
    expectRowReads(row, m);
  }
  return m;
}

/** A row reads as its label at the card's start and its value at the card's end, the label on the value's centre
 * (B2-02); a row whose value is an address has its label over it and the address from the card's start, as main. */
export function expectRowReads(row: ReviewRow, m: ReviewLayout) {
  const at = `"${row.label}"`;
  if (row.stacked) {
    expect(Math.abs(row.valueStart - m.card.textStart), `${at}: the address from the card's start`).toBeLessThanOrEqual(0.5);
    return;
  }
  expect(Math.abs(row.valueEnd - m.card.textEnd), `${at}: value on the card's end`).toBeLessThanOrEqual(0.5);
  expect(Math.abs(row.valueCentre - row.labelCentre), `${at}: label on its value's centre`).toBeLessThanOrEqual(1);
}
