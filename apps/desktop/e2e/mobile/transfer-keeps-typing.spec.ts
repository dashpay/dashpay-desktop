import { expect, test } from "./base";
import { coreSyncs } from "../transferSync";
import { openPhone, settle } from "./phone";

// A phone's keypad stays up in Transfer while the wallet catches up, and every key counts.
const AMOUNT = "0.0125";
const os = (name: string) => (name.startsWith("android") ? "android" : "ios");

for (const typed of [0, 3])
  test(`a sync that starts after ${typed} keys takes none of the rest`, async ({ page }, info) => {
    await openPhone(page, "funded", "light", "", os(info.project.name));
    await page.getByTestId("shortcut-transfer").tap();
    await expect(page.getByTestId("transfer-body")).toHaveAttribute("data-route", "coreToShielded");
    const amount = page.getByTestId("transfer-amount");
    if (!(await page.getByTestId("amount-keypad").isVisible())) await amount.tap();
    await expect(page.getByTestId("amount-keypad")).toBeVisible();
    await settle(page);
    const keys = async (text: string) => {
      for (const key of text) await page.getByTestId(`amount-key-${key === "." ? "point" : key}`).tap();
    };
    await keys(AMOUNT.slice(0, typed));
    await coreSyncs(page, true);
    await expect(page.getByTestId("transfer-unavailable")).toBeAttached();
    await keys(AMOUNT.slice(typed));
    await expect(amount).toHaveValue(AMOUNT);
    await expect(page.getByTestId("transfer-continue")).toBeDisabled();
    await coreSyncs(page, false);
    await expect(page.getByTestId("transfer-continue")).toBeEnabled();
    await expect(amount).toHaveValue(AMOUNT);
  });
