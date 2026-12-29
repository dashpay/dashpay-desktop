import type { Locator, Page } from "@playwright/test";

// What a PIN step's line is checked against: the grant the app asked the engine for, and a review
// that changes under the press that asks.

/** Records every grant the app asks the engine for, with what it asks (never the credential). */
export async function recordGrants(page: Page) {
  await page.evaluate(() => {
    const w = window as unknown as { __TAURI_INTERNALS__: { invoke: (c: string, a: unknown, o: unknown) => unknown }; __grantAsks: unknown[] };
    w.__grantAsks = [];
    const invoke = w.__TAURI_INTERNALS__.invoke;
    w.__TAURI_INTERNALS__.invoke = (c, a, o) => {
      if (c.startsWith("authorize")) w.__grantAsks.push({ command: c, args: JSON.parse(JSON.stringify(a, (k, v) => (k === "credential" ? undefined : v))) });
      return invoke(c, a, o);
    };
  });
}
export type Purpose = { kind: string; maxDuffs?: number; maxCredits?: string };
export const grantAsks = (page: Page) => page.evaluate(() => (window as unknown as { __grantAsks: { command: string; args: { purpose?: Purpose; purposes?: Purpose[]; operation?: string } }[] }).__grantAsks);
/** A grant's cap in duffs (credits are a thousandth of a duff). */
export const capOf = (p: Purpose) => (p.maxDuffs ?? 0) + Number(p.maxCredits ?? 0) / 1000;
/** What a grant ask caps, in duffs: its purposes' caps, or for a Platform send (which names its quoted
 * operation) that quote's `credits`, the cap the engine binds to it; `null` for an ask that names none. */
export async function askCap(page: Page, args: { purpose?: Purpose; purposes?: Purpose[]; operation?: string }): Promise<number | null> {
  if (args.operation)
    return (await page.evaluate((op) => Number(window.__dwFixture!.world.pending.platform!.operations[op].quote.credits), args.operation)) / 1000;
  const purposes = args.purposes ?? (args.purpose ? [args.purpose] : []);
  return purposes.length > 0 ? purposes.reduce((n, p) => n + capOf(p), 0) : null;
}
/** A line's figure in duffs ("Total, up to 1.845 tDASH" → 184_500_000). */
export const lineDuffs = (line: string) => {
  const [whole, frac = ""] = line.match(/(\d[\d,]*(?:\.\d+)?)\s*t?DASH/)![1].replace(/,/g, "").split(".");
  return Number(whole) * 1e8 + Number(frac.padEnd(8, "0").slice(0, 8));
};

/** Changes the pressed sheet's total figure from inside the press that asks, after the press is noted and
 * before its own handler builds the grant: what a quote read landing in that moment would do. */
export const changeAtPress = (target: Locator, figure: string) =>
  target.evaluate((button, figure) => {
    button.addEventListener(
      "click",
      () => {
        const value = button.closest(".sheet")!.querySelector(".review-summary-total .detail-value bdi")!;
        value.firstChild!.nodeValue = figure;
      },
      { once: true },
    );
  }, figure);

