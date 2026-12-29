import { expect, test } from "./base";
import { fixtureUrl } from "../helpers";
import { PAYEE } from "../wallet";

// A tablet draws the regular layout, but its review's field takes no focus by itself: a review too long for its screen
// opens at its top, who is paid and how much first, and is read down to the PIN pad or the passphrase.

// A WebKit just started takes most of 30 s to get to a review.
test.slow();

for (const [name, extra, credential] of [
  ["PIN", "&unlock=pin-nobio", "pay-confirm-pin-key-1"],
  ["passphrase", "&unlock=passphrase", "pay-confirm-passphrase"],
] as const)
  test(`on a tablet, the payment review of a wallet with a ${name} opens at its top`, async ({ page }, info) => {
    await page.setViewportSize({ width: 960, height: 600 });
    await page.goto(fixtureUrl("funded", "light", `&device=${info.project.name.startsWith("android") ? "android" : "ios"}${extra}`));
    await page.getByTestId("sidebar-pay").tap();
    await page.getByTestId("pay-address").fill(PAYEE);
    await page.getByTestId("pay-amount").fill("0.5");
    await page.getByTestId("pay-add-recipient").tap();
    await page.getByTestId("pay-more-2-address").fill("yMsgnH1xKGa85n4bq2imrZbG2KgrmGttAV");
    await page.getByTestId("pay-more-2-amount").fill("1");
    await page.getByTestId("pay-fee-line").waitFor();
    await page.getByTestId("pay-continue").tap();
    await expect(page.getByTestId(credential)).toBeEnabled({ timeout: 15_000 });
    const body = page.locator('[data-testid="pay-confirm"] .sheet-body');
    const at = () => body.evaluate((b) => ({ long: b.scrollHeight - b.clientHeight > 20, top: b.scrollTop }));
    expect(await at()).toEqual({ long: true, top: 0 });
    await page.waitForTimeout(1000);
    expect(await at(), "and stays there").toEqual({ long: true, top: 0 });
    await expect(page.getByTestId("pay-confirm-amount")).toBeInViewport({ ratio: 1 });
    await body.evaluate((b) => b.scrollTo(0, b.scrollHeight));
    await expect(page.getByTestId("pay-confirm-send").or(page.getByTestId("pay-confirm-pin-key-0")).first()).toBeInViewport({ ratio: 1 });
  });
