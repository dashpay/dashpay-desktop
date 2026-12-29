import { expect, test, type Locator, type Page } from "@playwright/test";

// Shared acceptance checks for layout, in CSS px, from the design audit's own measurements: one
// helper per kind of check (a box, centres on one line, a target's size, one look on many pads).

export type Box = { x: number; y: number; w: number; h: number; cx: number; cy: number; right: number; bottom: number };

/** The element's border box. */
export async function box(target: Locator): Promise<Box> {
  const b = await target.boundingBox();
  expect(b, "has a box").not.toBeNull();
  const { x, y, width: w, height: h } = b!;
  return { x, y, w, h, cx: x + w / 2, cy: y + h / 2, right: x + w, bottom: y + h };
}

/** The box of an element's first line of text (a wrapped label's first line). */
export async function firstLine(target: Locator): Promise<Box> {
  const r = await target.evaluate((el) => {
    const range = document.createRange();
    const text = [...el.childNodes].find((n) => n.nodeType === Node.TEXT_NODE && (n.textContent ?? "").trim() !== "") ?? el;
    range.selectNodeContents(text);
    const first = range.getClientRects()[0] ?? el.getBoundingClientRect();
    return { x: first.left, y: first.top, w: first.width, h: first.height };
  });
  return { ...r, cx: r.x + r.w / 2, cy: r.y + r.h / 2, right: r.x + r.w, bottom: r.y + r.h };
}

/** `a` and `b` share a centre line (`axis` "y": side by side; "x": one above the other). */
export function expectSameCentre(a: Box, b: Box, axis: "x" | "y", what: string, tolerance = 1) {
  const [p, q] = axis === "y" ? [a.cy, b.cy] : [a.cx, b.cx];
  expect(Math.abs(p - q), `${what}: centres ${p.toFixed(1)} and ${q.toFixed(1)}`).toBeLessThanOrEqual(tolerance);
}

/** A tap target the OS asks for: 44 pt on iOS, 48 dp on Android. */
export async function expectTarget(target: Locator, os: "ios" | "android", what: string) {
  const b = await box(target);
  const min = os === "android" ? 48 : 44;
  expect(b.h, `${what}: ${b.w.toFixed(1)} × ${b.h.toFixed(1)}`).toBeGreaterThanOrEqual(min - 0.5);
}

/** Boxes that must not overlap (text scale 1.3), top to bottom. */
export function expectStacked(boxes: [string, Box][]) {
  for (let i = 1; i < boxes.length; i++) {
    const [above, a] = boxes[i - 1];
    const [below, b] = boxes[i];
    expect(b.y, `${below} starts below ${above}'s end (${a.bottom.toFixed(1)})`).toBeGreaterThanOrEqual(a.bottom - 0.5);
  }
}

export type PadKey = { key: string; x: number; y: number; w: number; h: number; radius: string; ring: string; fill: string; font: number };

/** Every key of the PIN pad `<pad>-keys`: digits, Delete and the bottom-left key. */
export async function padKeys(page: Page, pad: string): Promise<PadKey[]> {
  return page.getByTestId(`${pad}-keys`).evaluate((keys) =>
    [...keys.querySelectorAll<HTMLElement>(".pin-key, .pin-key-blank")].map((k) => {
      const r = k.getBoundingClientRect();
      const s = getComputedStyle(k);
      const id = k.dataset.testid ?? "";
      return {
        key: k.classList.contains("pin-key-blank") ? "blank" : id.endsWith("-delete") ? "delete" : id.endsWith("-biometric") ? "biometric" : id.slice(id.lastIndexOf("-") + 1),
        x: r.left,
        y: r.top,
        w: r.width,
        h: r.height,
        radius: s.borderRadius,
        ring: s.boxShadow,
        fill: s.backgroundColor,
        font: parseFloat(s.fontSize),
      };
    }),
  );
}

/** The one pad: ten digit keys of one size, shape and fill in three even columns, 0 under 8 and
 * Delete on its right (never mirrored), a target of at least 44 pt (48 dp on Android) with its half
 * gaps, digits at most 32 px. */
export async function expectOnePad(page: Page, pad: string) {
  const keys = await padKeys(page, pad);
  const at = (k: string) => keys.find((x) => x.key === k)!;
  const digits = keys.filter((k) => /^\d$/.test(k.key));
  expect(digits.map((k) => k.key).sort().join(""), `${pad}: ten digits`).toBe("0123456789");
  const size = digits[0].h;
  for (const k of digits) {
    expect(Math.abs(k.w - digits[0].w) + Math.abs(k.h - size), `${pad} ${k.key}: ${k.w} × ${k.h}`).toBeLessThanOrEqual(0.5);
    expect(k.radius, `${pad} ${k.key}: one shape`).toBe(digits[0].radius);
    expect(k.fill, `${pad} ${k.key}: one fill`).toBe(digits[0].fill);
    expect(k.font, `${pad} ${k.key}: digit size`).toBeLessThanOrEqual(32);
  }
  const col = (k: PadKey) => k.x + k.w / 2;
  const row = (k: PadKey) => k.y + k.h / 2;
  expectSameCentre({ cx: col(at("0")), cy: 0 } as Box, { cx: col(at("8")), cy: 0 } as Box, "x", `${pad}: 0 under 8`);
  expect(row(at("0")), `${pad}: 0 below 8`).toBeGreaterThan(row(at("8")));
  expectSameCentre({ cy: row(at("delete")), cx: 0 } as Box, { cy: row(at("0")), cx: 0 } as Box, "y", `${pad}: Delete beside 0`);
  expect(col(at("delete")), `${pad}: Delete right of 0, in every language`).toBeGreaterThan(col(at("0")));
  expect(col(at("3")), `${pad}: 3 right of 1`).toBeGreaterThan(col(at("1")));
  const across = at("2").x - (at("1").x + at("1").w);
  const down = at("4").y - (at("1").y + at("1").h);
  expect(Math.abs(at("3").x - at("2").x - (at("2").x - at("1").x)), `${pad}: even columns`).toBeLessThanOrEqual(0.5);
  const target = await page.getByTestId(`${pad}-key-5`).evaluate((k) => {
    const a = getComputedStyle(k, "::after");
    const r = k.getBoundingClientRect();
    return { h: r.height - 2 * parseFloat(a.top), w: r.width - 2 * parseFloat(a.left) };
  });
  const min = test.info().project.name === "android-chromium" ? 48 : 44;
  expect(Math.min(target.h, target.w), `${pad}: target ${target.w} × ${target.h}`).toBeGreaterThanOrEqual(min - 0.5);
  return { size, across, down, top: Math.min(...keys.map((k) => k.y)), bottom: Math.max(...keys.map((k) => k.y + k.h)) };
}

/** A PIN step's summary fits: at most two lines, its head (with its figure) whole inside the step,
 * and a cut name or address cut only in its middle, its end whole. */
export async function expectSummaryFits(summary: Locator) {
  const drawn = await summary.evaluate((p) => {
    const textRects = (root: Element | null) => {
      if (!root) return [];
      const out: DOMRect[] = [];
      const walk = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
      for (let n = walk.nextNode(); n; n = walk.nextNode()) {
        const range = document.createRange();
        range.selectNodeContents(n);
        out.push(...[...range.getClientRects()].filter((r) => r.width > 0));
      }
      return out;
    };
    const step = (p.parentElement as HTMLElement).getBoundingClientRect();
    const lh = parseFloat(getComputedStyle(p).lineHeight) || 20;
    // Lines: text boxes whose middles lie within half a line of each other are one line.
    const middles = textRects(p).map((r) => r.top + r.height / 2).sort((a, b) => a - b);
    const lines = middles.reduce((n, m, i) => (i === 0 || m - middles[i - 1] > lh / 2 ? n + 1 : n), 0);
    const head = textRects(p.querySelector(".pin-step-summary-head"));
    const end = textRects(p.querySelector(".middle-cut-end"));
    const outside = (rs: DOMRect[]) => rs.some((r) => r.left < step.left - 0.5 || r.right > step.right + 0.5);
    const h = p.querySelector<HTMLElement>(".pin-step-summary-head");
    return { lines, headOut: outside(head), headClipped: h ? h.scrollWidth > h.clientWidth + 0.5 : false, endOut: outside(end), text: `${h?.textContent ?? ""} | ${p.querySelector(".middle-cut")?.getAttribute("title") ?? ""}` };
  });
  expect(drawn.lines, `at most two lines: ${drawn.text}`).toBeLessThanOrEqual(2);
  expect(drawn.headOut || drawn.headClipped, `the head whole: ${drawn.text}`).toBe(false);
  expect(drawn.endOut, `the end of a cut name whole: ${drawn.text}`).toBe(false);
}
