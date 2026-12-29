import { expect, test } from "./base";
import { openPhone, tab } from "./phone";

// A Shielded row with no date of its own is under "Date unknown" at the end of Activity, as the phone wallets have
// it: no heading dates it (its window is in its details). A spend a restore found that moved only change says its
// amount is not known, never "0.00".

for (const theme of ["light", "dark"] as const)
  test(`undated Shielded rows are under Date unknown, last, and an unknown amount is never 0.00 (${theme})`, async ({ page }) => {
    await openPhone(page, "shielded-bounded", theme);
    await tab(page, "activity");
    const groups = page.locator('[data-testid^="tx-group-"]');
    await expect(groups.last()).toHaveAccessibleName("Date unknown");
    await expect(page.getByText(/On or after|On or before/)).toHaveCount(0);
    const spend = groups.last().locator('[data-txid="shielded:spend:sh-change-spend"]');
    await expect(spend).toContainText("Paid from Shielded");
    await expect(spend).toContainText("Amount not known");
    await expect(spend).not.toContainText("0.00");
    await expect(groups.last().locator('[data-txid="shielded:sent:sh-bounded-sent"]')).toBeVisible();
    await spend.tap();
    await expect(page.getByTestId("source-detail-amount-unknown")).toBeVisible();
    await expect(page.getByTestId("source-detail-amount")).toHaveCount(0);
    await expect(page.getByTestId("source-detail-when")).toContainText("Oct 5, 2026");
  });
