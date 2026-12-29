import { expect, test, type Page } from "./base";
import { fromMore, openPhone, settle, tab } from "./phone";

// Send's Options and Receive's rows stand flat on the canvas; other screens' grouped lists keep their card shadow,
// as main: My profile's rows and Registration's Pay with.

const os = (name: string) => (name.startsWith("android") ? "android" : "ios");
const shadow = (page: Page, testId: string) => page.getByTestId(testId).evaluate((el) => getComputedStyle(el.closest(".inset-group")!).boxShadow);

for (const theme of ["light", "dark"] as const) {
  test(`${theme}: My profile's rows keep their card shadow`, async ({ page }, info) => {
    await openPhone(page, "dashpay-registered", theme, "", os(info.project.name));
    await fromMore(page, "profile");
    await page.getByTestId("profile-rows").waitFor();
    await settle(page);
    expect(await shadow(page, "profile-rows")).toMatch(/0px 2px 10px/);
  });

  test(`${theme}: Registration's Pay with keeps its card shadow`, async ({ page }, info) => {
    await openPhone(page, "dashpay-no-identity", theme, "", os(info.project.name));
    await tab(page, "contacts");
    await page.getByTestId("join-create").tap();
    await page.getByTestId("registration-name-field").fill("satoshi42");
    await expect(page.getByTestId("registration-next")).toBeEnabled();
    await page.getByTestId("registration-next").tap();
    const decline = page.getByTestId("instant-offer-decline");
    await expect(decline.or(page.getByTestId("registration-cost-details"))).toBeVisible();
    if (await decline.isVisible()) await decline.tap();
    await page.getByTestId("registration-source").waitFor();
    await settle(page);
    expect(await shadow(page, "registration-source")).toMatch(/0px 2px 10px/);
  });

  test(`${theme}: Send's Options stand flat`, async ({ page }, info) => {
    await openPhone(page, "funded", theme, "", os(info.project.name));
    await page.getByTestId("tab-money").tap();
    await page.getByTestId("money-send").tap();
    await page.getByTestId("pay-options-fold").tap();
    await page.getByTestId("pay-options-rows").waitFor();
    await settle(page);
    expect(await shadow(page, "pay-options-rows")).toBe("none");
  });
}
