import { expect, test, type Page } from "@playwright/test";
import { fixtureUrl, openTransfer } from "./helpers";
import { coreSyncs } from "./transferSync";

// While an amount is typed into Transfer the wallet can fall a few blocks behind: a move into Shielded waits for it then.
const AMOUNT = "0.0125";
const SYNCING = "Shielded is still syncing. Try again when it finishes.";
const amount = (page: Page) => page.getByTestId("transfer-amount");
const type = async (page: Page, text: string) => {
  for (const key of text) await page.keyboard.press(key === "." ? "Period" : `Digit${key}`);
};

for (const typed of [0, 2, 4])
  test(`a sync that starts after ${typed} keys takes none of the rest, and Continue waits for it`, async ({ page }) => {
    await page.goto(fixtureUrl("funded", "light"));
    await page.getByTestId("hero").waitFor();
    await openTransfer(page, "coreToShielded");
    await expect(amount(page)).toBeFocused();
    await type(page, AMOUNT.slice(0, typed));
    await coreSyncs(page, true);
    await expect(page.getByTestId("transfer-unavailable")).toHaveText(SYNCING);
    await type(page, AMOUNT.slice(typed));
    await expect(amount(page)).toHaveValue(AMOUNT);
    await expect(amount(page)).toBeFocused();
    await expect(page.getByTestId("transfer-continue")).toBeDisabled();
    await expect(page.getByTestId("transfer-max")).toBeDisabled();
    await page.keyboard.press("Enter");
    await expect(page.getByTestId("transfer-body")).toHaveAttribute("data-route", "coreToShielded");
    await expect(amount(page)).toBeVisible();
    await coreSyncs(page, false);
    await expect(page.getByTestId("transfer-unavailable")).toHaveCount(0);
    await expect(page.getByTestId("transfer-continue")).toBeEnabled();
    await expect(amount(page)).toHaveValue(AMOUNT);
    await expect(page.getByTestId("transfer-fee")).not.toHaveText("");
  });

test("another route chosen while the wallet syncs takes its amount too, and Continue waits", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("hero").waitFor();
  await openTransfer(page, "shieldedToCore");
  await coreSyncs(page, true);
  await expect(amount(page)).toBeEnabled();
  await page.getByTestId("transfer-swap").click();
  await expect(page.getByTestId("transfer-body")).toHaveAttribute("data-route", "coreToShielded");
  await amount(page).fill("0.2");
  await expect(amount(page)).toHaveValue("0.2");
  await expect(page.getByTestId("transfer-continue")).toBeDisabled();
});
