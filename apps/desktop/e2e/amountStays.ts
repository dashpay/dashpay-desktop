import { expect, type Page, type test as Test } from "@playwright/test";

import { fixtureUrl } from "./helpers";
import { openPhone } from "./mobile/phone";

const SHIELDED = "tdash1zq0k8yv6m2e3x9n4c5w7a8s0d2f4g6h8j0k2l4m6n8p0q2r4s6t8u0v2w4x6y8z0a2c4e6g8j0m2";

// Send's amount changes from the Dash wallet's to a balance's as the address is read, a moment after it is in, and back
// when it is cleared. A press on Max or an amount half typed just then counts all the same.
export function amountStays(test: typeof Test, phone: boolean) {
  /** The address as if pasted, leaving the focus and the mouse where they are. */
  const address = (page: Page, text: string) =>
    page.getByTestId("pay-address").evaluate((field: HTMLInputElement | HTMLTextAreaElement, text) => {
      Object.getOwnPropertyDescriptor(Object.getPrototypeOf(field), "value")!.set!.call(field, text);
      field.dispatchEvent(new Event("input", { bubbles: true }));
    }, text);
  /** The form as it is for a Shielded address (no figure of the Dash wallet's under the amount), or without one. */
  const formIs = (page: Page, kind: "Shielded" | "Dash wallet") => expect(page.getByTestId("pay-available")).toHaveCount(kind === "Shielded" ? 0 : 1);
  const turn = async (page: Page, to: "Shielded" | "Dash wallet") => {
    await address(page, to === "Shielded" ? SHIELDED : "");
    await formIs(page, to);
  };
  const open = async (page: Page, from: "Shielded" | "Dash wallet") => {
    if (phone) await openPhone(page, "funded", "light", "", "ios");
    else await page.goto(fixtureUrl("funded", "light"));
    await page.getByTestId("hero-amount").waitFor();
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "pay" }));
    await page.getByTestId("pay-amount").waitFor();
    await formIs(page, "Dash wallet");
    if (from === "Shielded") await turn(page, "Shielded");
  };

  for (const [from, to] of [["Dash wallet", "Shielded"], ["Shielded", "Dash wallet"]] as const) {
    test(`Max pressed as the form turns from ${from} to ${to} fills in the amount`, async ({ page }) => {
      await open(page, from);
      const max = page.getByTestId("pay-max");
      await expect(max).toBeEnabled();
      await max.hover();
      await page.mouse.down();
      await turn(page, to);
      await expect(max).toBeEnabled();
      await page.mouse.up();
      const amount = page.getByTestId("pay-amount");
      await expect(amount).toHaveValue(/[1-9]/);
      // What Max gives in the form as it is now, pressed with nothing changing under it.
      await expect(max).toBeEnabled();
      const crossed = await amount.inputValue();
      await amount.fill("");
      await expect(amount).toHaveValue("");
      await max.click();
      await expect(amount).toHaveValue(/[1-9]/);
      await expect(amount).toHaveValue(crossed);
    });

    test(`an amount half typed as the form turns from ${from} to ${to} goes on where it was`, async ({ page }) => {
      await open(page, from);
      const amount = page.getByTestId("pay-amount");
      const type = async (keys: string) => {
        for (const key of keys) await (phone ? page.getByTestId(`amount-key-${key === "." ? "point" : key}`).tap() : page.keyboard.press(key));
      };
      await (phone ? amount.tap() : amount.click());
      await type("0.2");
      await turn(page, to);
      await type("5");
      await expect(amount).toHaveValue("0.25");
      await expect(amount).toBeFocused();
    });
  }
}
