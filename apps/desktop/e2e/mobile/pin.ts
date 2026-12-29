import { expect, type Page } from "@playwright/test";

/** The fixture PIN wallet's PIN (src/fixture/phone.ts `FIXTURE_PIN`). */
export const FIXTURE_PIN_DIGITS = "123456";

/** Its PIN with `pinDigits=4` (`FIXTURE_SHORT_PIN`). */
export const FIXTURE_SHORT_PIN_DIGITS = "1234";

/** Taps `digits` on the pad whose test id prefix is `pad` (`<pad>-key-<d>`). */
export async function enterPin(page: Page, pad: string, digits: string) {
  for (const d of digits) await page.getByTestId(`${pad}-key-${d}`).tap();
}

/** Taps a wrong PIN and waits for its shake, which is over within 400 ms: noted as it starts, a slow test can't miss it. */
export async function refusedPin(page: Page, pad: string, digits: string) {
  await page.evaluate((dots) => {
    const w = window as unknown as { __shook: boolean };
    w.__shook = false;
    // Each refusal draws its dots anew: an earlier one's shake, still running, doesn't count.
    const before = document.querySelector(`[data-testid="${dots}"]`);
    const seen = new MutationObserver(() => {
      const now = document.querySelector(`[data-testid="${dots}"].is-shaking`);
      if (!now || now === before) return;
      w.__shook = true;
      seen.disconnect();
    });
    seen.observe(document.body, { subtree: true, childList: true, attributes: true, attributeFilter: ["class"] });
  }, `${pad}-dots`);
  await enterPin(page, pad, digits);
  await expect.poll(() => page.evaluate(() => (window as unknown as { __shook: boolean }).__shook), { message: "a refused PIN's dots shake" }).toBe(true);
}
