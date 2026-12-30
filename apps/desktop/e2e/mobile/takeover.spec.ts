import { authorize } from "../helpers";
import { expect, test } from "./base";
import { horizontalOverflow, openPhone, settle, tab } from "./phone";

// "Already have a username?" on a phone: Contacts ▸ Join DashPay ▸ its first row.

for (const extra of ["", "&lang=de", "&lang=ar"]) {
  test(`the usernames come here from the Join page, and every step fits${extra}`, async ({ page }) => {
    await openPhone(page, "dashpay-no-identity", "light", extra);
    await tab(page, "contacts");
    await page.getByTestId("join-takeover").tap();
    await page.getByTestId("takeover-key").fill("fixture-key-high");
    await page.getByTestId("takeover-find").tap();
    await expect(page.getByTestId("takeover-problem")).not.toBeEmpty();
    expect(await horizontalOverflow(page)).toEqual([]);
    await page.getByTestId("takeover-key").fill("fixture-key-friends");
    await page.getByTestId("takeover-find").tap();
    await expect(page.getByTestId("takeover-contacts")).toBeVisible();
    expect(await horizontalOverflow(page)).toEqual([]);
    await authorize(page, page.getByTestId("takeover-confirm"));
    await expect(page.getByTestId("takeover-done")).toBeVisible();
    await settle(page);
    expect(await horizontalOverflow(page)).toEqual([]);
    await page.getByTestId("takeover-finish").tap();
    await expect(page.getByTestId("takeover-sheet")).toHaveCount(0);
    await expect(page.getByTestId("join-takeover")).toHaveCount(0);
  });
}
