import { expect, test } from "@playwright/test";
import { authorize, fixtureUrl } from "./helpers";

// A window draws a payment's steps as it always has (Sheet's `stepKey` is a phone's): no step travels, none is
// guarded, and Try again takes the first click.

test("Send from Platform in a window: its steps swap with no travel and no guard; Try again takes the first click", async ({ page }) => {
  await page.addInitScript(() => {
    const w = window as unknown as { __marks: string[] };
    w.__marks = [];
    const animate = Element.prototype.animate;
    Element.prototype.animate = function (keyframes, options) {
      if (this instanceof HTMLElement && this.classList.contains("sheet") && Array.isArray(keyframes) && keyframes.some((k) => "height" in k)) w.__marks.push("height animation");
      return animate.call(this, keyframes, options);
    };
    new MutationObserver((records) => {
      for (const r of records) if (r.target instanceof HTMLElement && r.target.classList.contains("sheet") && r.target.hasAttribute(r.attributeName!)) w.__marks.push(r.attributeName!);
    }).observe(document, { subtree: true, attributes: true, attributeFilter: ["data-morph", "data-unarmed", "data-step-travel"] });
  });
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("hero").waitFor();
  await page.getByTestId("sidebar-pay").click();
  await page.getByTestId("pay-address").fill("tdash1kq7r3m9x2v5c8n4z6w0e2t4y6u8p0s2a4d6f8h");
  await page.getByTestId("pay-amount").fill("0.01");
  await page.getByTestId("pay-continue").click();
  await page.evaluate(() => void ((window.__dwFixture!.world as unknown as { pending: { platform: { nextSend: string } } }).pending.platform.nextSend = "failed"));
  await authorize(page, page.getByTestId("platform-send-go"));
  await expect(page.getByTestId("platform-send-outcome-title")).toBeVisible();
  const before = await page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "platform_send_quote").length);
  await page.getByTestId("platform-send-retry").click();
  await expect.poll(() => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "platform_send_quote").length)).toBeGreaterThan(before);
  expect(await page.evaluate(() => (window as unknown as { __marks: string[] }).__marks)).toEqual([]);
});

test("Send from Shielded in a window: while it sends, Send gives its reason as on main", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("hero").waitFor();
  await page.getByTestId("sidebar-pay").click();
  await page.getByTestId("pay-address").fill("tdash1zq0k8yv6m2e3x9n4c5w7a8s0d2f4g6h8j0k2l4m6n8p0q2r4s6t8u0v2w4x6y8z0a2c4e6g8j0m2");
  await page.getByTestId("pay-amount").fill("0.2");
  await page.getByTestId("pay-continue").click();
  const go = page.getByTestId("shielded-go");
  await expect(go).toBeEnabled({ timeout: 20_000 });
  await expect(go).not.toHaveAttribute("data-arming", "");
  await go.click();
  await expect(page.getByTestId("grant-sheet")).toBeVisible();
  await expect(go).toHaveAttribute("title", "Working…");
  await expect(page.locator('[data-testid="shielded-sheet"] .dash-button-why')).toHaveText("Working…");
});
