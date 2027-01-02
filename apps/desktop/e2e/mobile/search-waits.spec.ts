import { expect, test } from "./base";
import { appReady, justStarted, searches, WAITS } from "../searchWaits";
import { addUsernames } from "../usernames";
import { openPhone } from "./phone";

// The same on a phone: a username searched before the app is ready is found once it is (e2e/search-waits.spec.ts).
for (const place of ["Send", "Contacts"] as const)
  test(`${place}: a search before the app is ready waits, and finds the names by itself`, async ({ page }, info) => {
    await openPhone(page, "dashpay-registered", "light", "", info.project.name.startsWith("android") ? "android" : "ios");
    await addUsernames(page, ["asdfred", "asdwilma"]);
    await justStarted(page);
    if (place === "Send") {
      await page.getByTestId("tab-money").tap();
      await page.getByTestId("money-send").tap();
      await page.getByTestId("pay-address").fill("asd");
    } else {
      await page.getByTestId("tab-contacts").tap();
      await page.getByRole("searchbox", { name: "Search", exact: true }).fill("asd");
    }
    const area = page.getByTestId(place === "Send" ? "pay-recipient-popover" : "contacts-network");
    await expect(area).toContainText(WAITS);
    await expect(area).not.toContainText("Could not search");
    const asked = await searches(page);
    if (place === "Send") {
      await page.getByTestId("pay-address").blur();
      await expect(page.getByTestId("pay-scan")).toHaveText(WAITS);
    }
    await appReady(page);
    if (place === "Send") {
      await expect(page.getByTestId("pay-scan")).toHaveText("Choose a recipient from the list.");
      await page.getByTestId("pay-address").tap();
    }
    await expect(page.getByTestId("network-row")).toHaveCount(2);
    expect(await searches(page)).toBe(asked + 1);
  });
