import { expect, test } from "./base";
import { enterHeld, openPending, PENDING, prepared, rowsSeen, watchRows } from "../sendAnyPlace";
import { openPhone, settle } from "./phone";

// "Any balance" has its place in the phone's From sheet too while Shielded is still being prepared (#3244).
for (const state of PENDING)
  test(`the balances in From's sheet keep their place as the username is found: Shielded ${state}`, async ({ page }, info) => {
    await openPending(page, state, "", async () => {
      await page.getByTestId("tab-money").tap();
      await page.getByTestId("money-send").tap();
    }, async (options) => openPhone(page, "dashpay-registered", "light", options, info.project.name.startsWith("android") ? "android" : "ios"));
    const find = await enterHeld(page);
    await page.getByTestId("pay-from-fold").tap();
    const any = page.getByTestId("pay-from-auto");
    if (state === "isn't read yet" || state === "isn't bound yet") await expect(any.getByRole("radio")).toBeChecked();
    else {
      await expect(any).toContainText("Syncing…");
      await expect(any.getByRole("radio")).toBeDisabled();
    }
    const core = page.getByTestId("pay-from-core");
    await settle(page);
    await watchRows(page);
    await find();
    await expect(page.getByTestId("pay-payee-name")).toContainText("Mallory");
    // A scan is not waited for: their Dash address is paid meanwhile.
    if (state.includes("scan")) await expect(any.getByRole("radio")).toBeDisabled();
    else await expect(any.getByRole("radio")).toBeChecked();
    await page.waitForTimeout(500);
    expect(await rowsSeen(page)).toHaveLength(1);
    await core.tap();
    await expect(page.getByTestId("pay-from")).toHaveAttribute("data-source", "core");
  });

test("From's sheet says why Any balance is off once Shielded turned out to be empty", async ({ page }, info) => {
  await openPending(page, "isn't bound yet", "", async () => {
    await page.getByTestId("tab-money").tap();
    await page.getByTestId("money-send").tap();
  }, async (options) => openPhone(page, "dashpay-registered", "light", options, info.project.name.startsWith("android") ? "android" : "ios"));
  await page.getByTestId("pay-from-fold").tap();
  await settle(page);
  await watchRows(page);
  await prepared(page, "isn't bound yet", false);
  const any = page.getByTestId("pay-from-auto");
  await expect(any).toContainText("Your Shielded balance is empty.");
  await expect(any.getByRole("radio")).toBeDisabled();
  await page.waitForTimeout(500);
  expect(await rowsSeen(page)).toHaveLength(1);
});
