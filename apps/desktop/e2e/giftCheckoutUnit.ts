import { expect, type Locator } from "@playwright/test";

// Each gift card checkout states the Dash it asks for in the unit chosen in Settings: the Dash mark for a
// whole Dash only; any smaller unit is written out by its name, drawn, never only spoken.

export type CheckoutKind = "piggy" | "ctx" | "ctx-request" | "bitrefill";
export const CHECKOUT_KINDS: readonly CheckoutKind[] = ["piggy", "ctx", "ctx-request", "bitrefill"];
export const UNIT_NAMES = { dash: "DASH", milliDash: "mDASH", microDash: "μDASH", duffs: "duffs" } as const;
export type Unit = keyof typeof UNIT_NAMES;

/** What the checkout's amount draws: the mark, a written unit, a name for screen readers only, and
 * whether it sits whole on one line inside its quote. */
export const drawnAmount = (amount: Locator) =>
  amount.evaluate((el) => {
    const visible = (e: Element | null) => {
      if (!e) return false;
      const r = e.getBoundingClientRect();
      const s = getComputedStyle(e);
      return r.width > 0 && r.height > 0 && s.visibility !== "hidden" && s.display !== "none";
    };
    const unit = el.querySelector(".amount-unit");
    const quote = el.closest(".gift-quote")!.getBoundingClientRect();
    const box = el.getBoundingClientRect();
    const number = el.querySelector(".amount-number")!.getBoundingClientRect();
    const unitBox = unit?.getBoundingClientRect();
    return {
      mark: visible(el.querySelector(".glyph")),
      unit: unit && visible(unit) ? (unit as HTMLElement).innerText.trim() : null,
      spokenOnly: el.querySelector(".sr-only")?.textContent?.trim() ?? null,
      figure: el.querySelector(".amount-number")!.textContent,
      lines: el.getClientRects().length,
      inside: box.left >= quote.left - 0.5 && box.right <= quote.right + 0.5,
      oneLine: !unitBox || Math.abs(unitBox.top - number.top) <= 1,
    };
  });

/** The checkout's amount drawn as its unit has it. */
export async function expectCheckoutUnit(amount: Locator, unit: Unit) {
  await expect(amount).toBeVisible();
  const d = await drawnAmount(amount);
  if (unit === "dash") {
    expect(d.mark, "a whole Dash wears the mark").toBe(true);
    expect(d.unit).toBeNull();
  } else {
    expect(d, `${unit}: no mark; the unit's name written and visible`).toMatchObject({ mark: false, unit: UNIT_NAMES[unit], spokenOnly: null });
  }
  expect(d.figure).toMatch(/\d/);
  expect(d, `"${d.figure} ${d.unit ?? "Đ"}": whole on one line inside its quote`).toMatchObject({ lines: 1, inside: true, oneLine: true });
}
