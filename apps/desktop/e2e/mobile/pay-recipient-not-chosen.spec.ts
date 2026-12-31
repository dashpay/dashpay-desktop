import { expect, test } from "./base";
import { addUsernames, searchOffline } from "../usernames";
import { openPhone } from "./phone";

// A name typed into Send and not picked: once its list has closed, the line under the field says what to do (#3170).
for (const offline of [false, true])
  test(`a name typed and not picked says so under the field${offline ? ", and that the search failed" : ""}`, async ({ page }, info) => {
    await openPhone(page, "dashpay-registered", "light", "", info.project.name.startsWith("android") ? "android" : "ios");
    await page.getByTestId("tab-money").tap();
    await page.getByTestId("money-send").tap();
    await addUsernames(page, ["asdfred", "asdwilma"]);
    await searchOffline(page, offline);
    const field = page.getByTestId("pay-address");
    const popover = page.getByTestId("pay-recipient-popover");
    await field.fill("asd");
    await expect(popover).toContainText(offline ? "Could not search" : "asdfred");
    await field.blur();
    await expect(popover).toHaveCount(0);
    const under = page.getByTestId("pay-scan");
    if (offline) {
      await expect(page.getByTestId("pay-recipient-search-failed")).toHaveText("Could not search");
      await searchOffline(page, false);
      await page.getByTestId("pay-recipient-search-again").tap();
    }
    await expect(under).toHaveText("Choose a recipient from the list.");
    await field.tap();
    await expect(page.getByTestId("network-row")).toHaveCount(2);
    await page.getByTestId("network-row").first().tap();
    await expect(page.getByTestId("pay-payee-name")).toContainText("asdfred");
  });
