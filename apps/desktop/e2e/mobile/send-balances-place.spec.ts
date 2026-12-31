import { expect, test } from "./base";
import { enterHeld, openPending, PENDING, rowsSeen, watchRows } from "../sendAnyPlace";
import { openPhone } from "./phone";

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
    await expect(any).toContainText("Syncing…");
    await expect(any.getByRole("radio")).toBeDisabled();
    const core = page.getByTestId("pay-from-core");
    let last = -1;
    await expect.poll(async () => {
      const { y } = (await core.boundingBox())!;
      const still = y === last;
      last = y;
      return still;
    }).toBe(true);
    await watchRows(page);
    await find();
    // The first scan is not waited for: their Dash address is paid meanwhile.
    if (state === "is in its first scan") await expect(any.getByRole("radio")).toBeDisabled();
    else await expect(any.getByRole("radio")).toBeChecked();
    await page.waitForTimeout(500);
    expect(await rowsSeen(page)).toHaveLength(1);
    await core.tap();
    await expect(page.getByTestId("pay-from")).toHaveAttribute("data-source", "core");
  });
