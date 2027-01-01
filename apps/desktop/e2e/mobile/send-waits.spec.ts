import { expect, test } from "@playwright/test";
import { sendWaits } from "../sendWaits";
import { openPhone, settle } from "./phone";

sendWaits(test, true);

for (const lang of ["de", "fr", "ru"])
  test(`the longest reason is whole on the smallest phone, Review stays where it is, and From can be reached: ${lang}`, async ({ page }) => {
    await page.setViewportSize({ width: 320, height: 568 });
    await openPhone(page, "funded", "light", `&lang=${lang}`, "ios");
    await page.getByTestId("hero-amount").waitFor();
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "pay" }));
    await page.getByTestId("pay-address").fill("yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf");
    await page.getByTestId("pay-amount").fill("0.5");
    const review = page.getByTestId("pay-continue");
    await expect(review).toBeEnabled();
    await settle(page);
    const place = await review.boundingBox();
    await page.evaluate(() => {
      const f = window.__dwFixture!;
      Object.assign(f.world.pending.shielded!, { refreshUntil: Date.now() + 3_600_000, unseenCredits: f.world.pending.shielded!.balance });
      f.emit({ kind: "platform", network: "testnet", walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } });
    });
    await expect(review).toBeDisabled();
    const reason = page.getByTestId("pay-incomplete");
    const short = await reason.innerText();
    await expect(reason).not.toHaveText(short, { timeout: 15_000 });
    await expect(reason).toBeInViewport({ ratio: 1 });
    const [said, bar] = [(await reason.boundingBox())!, (await page.getByTestId("compact-topbar").boundingBox())!];
    expect(said.y).toBeGreaterThan(bar.y + bar.height);
    expect(said.y + said.height).toBeLessThanOrEqual(place!.y);
    expect(await review.boundingBox()).toEqual(place);
    await page.getByTestId("pay-from").locator(".fold-row").tap();
    await page.getByTestId("pay-from-core").tap();
    await expect(review).toBeEnabled();
  });
