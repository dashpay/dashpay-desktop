import { expect, test, type Page } from "./base";
import { MALLORY } from "../earlierPicks";
import { dashWalletHolds } from "../sendFunds";
import { horizontalOverflow, openPhone, settle } from "./phone";

// On a phone, where the Shielded balance can't be checked, Send asks which balance pays a username, whole and in reach.

const os = (name: string) => (name.startsWith("android") ? "android" : "ios");

async function open(page: Page, project: string, closed: boolean, extra = "") {
  await openPhone(page, "dashpay-registered", "light", `&fail=shielded_status:feature${extra}`, os(project));
  await page.getByTestId("hero").waitFor();
  await page.evaluate((closed) => {
    const f = window.__dwFixture!;
    if (!closed) return;
    f.fail("shielded_status", null);
    Object.assign(f.world.pending.shielded!, { closed: "failed" });
    f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } });
  }, closed);
  await dashWalletHolds(page, 500_000_000);
  await page.getByTestId("shortcut-send").tap();
  await page.getByTestId("pay-address").fill(MALLORY);
  await expect(page.getByTestId("shielded-missing")).toBeVisible();
}

for (const closed of [false, true])
  test(`the Shielded balance ${closed ? "is closed" : "fails"}: the form asks for a balance, and the Dash wallet pays`, async ({ page }, info) => {
    await open(page, info.project.name, closed);
    await expect(page.getByTestId("shielded-missing")).toContainText("Your Shielded balance couldn't be checked. To pay @mallory without it, choose Dash wallet under From.");
    await expect(page.getByTestId("pay-from-fold")).toContainText("From");
    await expect(page.getByTestId("shielded-missing-again")).toHaveCount(closed ? 0 : 1);
    if (!(await page.getByTestId("amount-keypad").isVisible())) await page.getByTestId("pay-amount").tap();
    for (const k of ["0", "point", "0", "1"]) await page.getByTestId(`amount-key-${k}`).tap();
    await expect(page.getByTestId("pay-continue")).toBeDisabled();
    await page.getByTestId("pay-from-fold").tap();
    await page.getByTestId("pay-from-core").tap();
    await expect(page.getByTestId("pay-from-fold-sheet")).toHaveCount(0);
    await expect(page.getByTestId("shielded-missing")).toHaveCount(0);
    await expect(page.getByTestId("pay-recipient-note")).toContainText("at a public Dash address");
    await page.getByTestId("pay-continue").and(page.locator(":enabled")).tap();
    await expect(page.getByTestId("pay-confirm")).toBeVisible();
  });

for (const lang of ["en", "de", "fr", "ru", "ar"])
  test(`the words fit a narrow phone: ${lang}`, async ({ page }, info) => {
    await page.setViewportSize({ width: 320, height: 640 });
    await open(page, info.project.name, false, `&lang=${lang}`);
    await settle(page);
    expect(await horizontalOverflow(page)).toEqual([]);
    for (const id of ["shielded-missing", "shielded-missing-again", "pay-continue"]) await expect(page.getByTestId(id)).toBeInViewport({ ratio: 1 });
    const lines = await page.locator("#shielded-missing-text").evaluate((p) => Math.round(p.getBoundingClientRect().height / parseFloat(getComputedStyle(p).lineHeight)));
    expect(lines).toBeLessThanOrEqual(5);
  });
