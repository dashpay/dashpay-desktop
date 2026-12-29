import { expect, type Locator } from "@playwright/test";

// The acceptance tests for the money specs (styles/compact-amount.css). An amount row keeps its
// digits and unit inside the middle track, clear of Max (D-01); its box and baseline hold across the
// two sizes (B-23); and a sheet's named parts keep their boxes from one state to the next (audit B
// pattern 1, audit D rule 2).

export type Box = { x: number; y: number; width: number; height: number };

export type AmountRowBoxes = {
  row: Box;
  track: Box;
  display: Box;
  digits: Box;
  unit: Box | null;
  max: Box | null;
  /** The digits' baseline, from the input's computed font metrics. */
  baseline: number;
  size: string | null;
  /** The digits' field: how far it is scrolled, and its text's width against its own. */
  field: { scrollLeft: number; scrollWidth: number; clientWidth: number };
};

/** The boxes of the amount row under `root` (`.ph-amount-row`). */
export async function amountRowBoxes(root: Locator): Promise<AmountRowBoxes> {
  return root.evaluate((el) => {
    const row = el.matches(".ph-amount-row") ? el : el.querySelector<HTMLElement>(".ph-amount-row");
    if (!row) throw new Error("no .ph-amount-row");
    const box = (e: Element | null) => {
      if (!e) return null;
      const r = e.getBoundingClientRect();
      return { x: r.x, y: r.y, width: r.width, height: r.height };
    };
    const display = row.querySelector(".amount-display");
    const sizer = row.querySelector(".amount-sizer");
    const input = row.querySelector<HTMLInputElement>(".amount-sizer > input");
    if (!display || !sizer || !input) throw new Error("no amount display");
    // The baseline: the strut's, which the digits sit on (a canvas measures the font's ascent).
    const style = getComputedStyle(input);
    const ctx = document.createElement("canvas").getContext("2d")!;
    ctx.font = `${style.fontWeight} ${style.fontSize} ${style.fontFamily}`;
    const m = ctx.measureText(input.value || input.placeholder || "0");
    const ir = input.getBoundingClientRect();
    const ascent = m.fontBoundingBoxAscent ?? m.actualBoundingBoxAscent;
    const descent = m.fontBoundingBoxDescent ?? m.actualBoundingBoxDescent;
    const baseline = ir.top + (ir.height - (ascent + descent)) / 2 + ascent;
    return {
      row: box(row)!,
      track: box(row.querySelector(".ph-amount-track"))!,
      display: box(display)!,
      digits: box(sizer)!,
      unit: box(row.querySelector(".amount-display > .amount-unit")),
      max: box(row.querySelector(".ph-amount-max")),
      baseline,
      size: display.getAttribute("data-size"),
      field: { scrollLeft: input.scrollLeft, scrollWidth: input.scrollWidth, clientWidth: input.clientWidth },
    };
  });
}

const right = (b: Box) => b.x + b.width;

/** The digits and the unit inside the track; nothing of them reaches Max (D-01: "no ink may enter
 * Max"). `tolerance` in CSS px. */
export function expectAmountInTrack(b: AmountRowBoxes, tolerance = 0.5) {
  expect(b.digits.x, "digits start inside the track").toBeGreaterThanOrEqual(b.track.x - tolerance);
  const end = b.unit ? right(b.unit) : right(b.digits);
  expect(end, "digits and unit end inside the track").toBeLessThanOrEqual(right(b.track) + tolerance);
  if (b.unit) expect(b.unit.x, "the unit follows the digits").toBeGreaterThanOrEqual(right(b.digits) - tolerance);
  if (b.max) expect(b.max.x, "Max starts after the track").toBeGreaterThanOrEqual(right(b.track) - tolerance);
}

/** The digits whole in their field: nothing scrolled out of view. A field's widths are whole pixels, so the
 * tolerance is one. */
export function expectAmountWhole(b: AmountRowBoxes, tolerance = 1) {
  expect(b.field.scrollWidth, `the digits fit their field (${b.field.scrollWidth} in ${b.field.clientWidth})`).toBeLessThanOrEqual(b.field.clientWidth + tolerance);
}

/** Two measurements of one amount row: within the row, the same track, the display's top and
 * height, the same baseline and Max in the same place. (Whether the row itself stays put is the sheet's test:
 * `expectSameParts`.) */
export function expectSameAmountFrame(a: AmountRowBoxes, b: AmountRowBoxes, tolerance = 0.5) {
  const rel = (m: AmountRowBoxes, k: Box) => ({ x: k.x - m.row.x, y: k.y - m.row.y, width: k.width, height: k.height });
  // The display is as wide as its digits and centred in the track: its top and height hold.
  const parts: [keyof AmountRowBoxes & ("track" | "display"), readonly ("x" | "y" | "width" | "height")[]][] = [
    ["track", ["x", "y", "width", "height"]],
    ["display", ["y", "height"]],
  ];
  for (const [k, props] of parts) {
    const x = rel(a, a[k]);
    const y = rel(b, b[k]);
    for (const p of props) expect(Math.abs(x[p] - y[p]), `${k}.${p}: ${x[p]} → ${y[p]}`).toBeLessThanOrEqual(tolerance);
  }
  for (const p of ["width", "height"] as const) expect(Math.abs(a.row[p] - b.row[p]), `row.${p}`).toBeLessThanOrEqual(tolerance);
  expect(Math.abs(a.baseline - a.row.y - (b.baseline - b.row.y)), `baseline: ${a.baseline - a.row.y} → ${b.baseline - b.row.y}`).toBeLessThanOrEqual(tolerance);
  if (a.max && b.max) {
    const x = rel(a, a.max);
    const y = rel(b, b.max);
    expect(Math.abs(x.x - y.x) + Math.abs(x.y - y.y), "Max stays put").toBeLessThanOrEqual(tolerance);
  }
}

/** The boxes of named parts of a sheet (a selector each, under `root`), for comparing two states. */
export async function partBoxes(root: Locator, parts: Record<string, string>): Promise<Record<string, Box | null>> {
  return root.evaluate((el, parts) => {
    const out: Record<string, { x: number; y: number; width: number; height: number } | null> = {};
    for (const [name, sel] of Object.entries(parts)) {
      const e = el.matches(sel) ? el : el.querySelector(sel);
      const r = e?.getBoundingClientRect();
      out[name] = r && r.height > 0 ? { x: r.x, y: r.y, width: r.width, height: r.height } : null;
    }
    return out;
  }, parts);
}

/** Every named part has the same box in `a` and `b` (the owner: "Avoid layout shifts between these
 * two states"). */
export function expectSameParts(a: Record<string, Box | null>, b: Record<string, Box | null>, tolerance = 0.5) {
  for (const name of Object.keys(a)) {
    const x = a[name];
    const y = b[name];
    expect(!!y, `${name} present in both states`).toBe(!!x);
    if (!x || !y) continue;
    for (const p of ["x", "y", "width", "height"] as const) expect(Math.abs(x[p] - y[p]), `${name}.${p}: ${x[p]} → ${y[p]}`).toBeLessThanOrEqual(tolerance);
  }
}
