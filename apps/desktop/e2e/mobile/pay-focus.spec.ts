import { expect, test } from "./base";
import { openPhone } from "./phone";

test("#2359 an address-only link lands on Pay after the keypad focuses the amount", async ({ page }) => {
  await openPhone(page);
  await page.getByTestId("hero").waitFor();
  const release = await page.evaluateHandle(() => {
    const raf = window.requestAnimationFrame;
    let resume = () => {};
    const gate = new Promise<void>((resolve) => { resume = resolve; });
    window.requestAnimationFrame = (callback) => raf.call(window, (time) => void gate.then(() => callback(time)));
    window.__dwFixture!.deliverLinks([{
      kind: "pay",
      uri: { address: "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf", amount: null, label: null, message: null, memo: null },
      username: null,
    }]);
    return () => {
      window.requestAnimationFrame = raf;
      resume();
    };
  });
  try {
    await expect(page.getByTestId("pay-amount")).toBeFocused();
  } finally {
    await release.evaluate((land) => land());
    await release.dispose();
  }
  await expect(page.getByTestId("page-pay").locator("h1")).toBeFocused();
  await expect(page.getByTestId("amount-key-1")).toBeHidden();
});
