import { test, expect } from "@playwright/test";
import { fixtureUrl, fontsReady } from "./helpers";

for (const theme of ["light", "dark"] as const) {
  test(`username funding choice shows the estimated payment beside the balance (${theme})`, async ({ page }) => {
    await page.goto(fixtureUrl("dashpay-no-identity", theme, "&network=mainnet"));
    await page.getByTestId("toolbar").waitFor();
    await fontsReady(page);
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "joinDashPay" }));
    await page.getByTestId("join-create").click();

    const source = page.getByTestId("registration-pay-with");
    await expect(source).toBeVisible();
    await source.getByTestId("pay-with-core").getByRole("radio").check();
    await expect(source.getByTestId("pay-with-core")).toContainText("Dash");
    await expect(source.getByTestId("pay-with-core-balance")).toContainText("30.19 DASH");
    await expect(page.getByTestId("registration-source-cost")).toContainText("Total");
    await expect(page.getByTestId("registration-source-total")).toHaveText("0.0300226 DASH");
    if (process.env.DW_ISSUE_SCREENSHOTS) await source.screenshot({ path: `${process.env.DW_ISSUE_SCREENSHOTS}/after-${theme}-username.png`, animations: "disabled" });
  });

  test(`identity funding choice shows the estimated payment beside the balance (${theme})`, async ({ page }) => {
    await page.goto(fixtureUrl("dashpay-no-identity", theme, "&network=mainnet"));
    await page.getByTestId("toolbar").waitFor();
    await fontsReady(page);
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "joinDashPay" }));
    await page.getByTestId("join-advanced").click();
    await page.getByTestId("join-identity-only").click();

    const source = page.getByTestId("registration-pay-with");
    await expect(source).toBeVisible();
    await source.getByTestId("pay-with-core").getByRole("radio").check();
    await expect(source.getByTestId("pay-with-core")).toContainText("Dash");
    await expect(page.getByTestId("registration-source-cost")).toContainText("Total payment");
    await expect(page.getByTestId("registration-source-total")).toHaveText("0.0300226 DASH");
    if (process.env.DW_ISSUE_SCREENSHOTS) await source.screenshot({ path: `${process.env.DW_ISSUE_SCREENSHOTS}/after-${theme}-identity.png`, animations: "disabled" });
  });
}

test("shielded funding shows its denomination when it is preselected", async ({ page }) => {
  await page.goto(fixtureUrl("coinjoin-enabled", "light", "&network=testnet"));
  await page.getByTestId("toolbar").waitFor();
  await fontsReady(page);
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "joinDashPay" }));
  await page.getByTestId("join-create").click();

  const source = page.getByTestId("registration-pay-with");
  await expect(source).toHaveAttribute("data-kind", "sources");
  await expect(source.getByTestId("pay-with-shielded").getByRole("radio")).toBeChecked();
  await expect(page.getByTestId("registration-source-total")).toHaveText("0.03 tDASH");
});

test("platform funding shows its debit when selected", async ({ page }) => {
  await page.goto(fixtureUrl("coinjoin-enabled", "light", "&network=testnet"));
  await page.getByTestId("toolbar").waitFor();
  await fontsReady(page);
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "joinDashPay" }));
  await page.getByTestId("join-create").click();
  await page.getByTestId("privacy-advanced").click();

  const source = page.getByTestId("registration-pay-with");
  await source.getByTestId("pay-with-platform").getByRole("radio").check();
  await expect(page.getByTestId("registration-source-total")).toHaveText("0.024815 tDASH");
  if (process.env.DW_ISSUE_SCREENSHOTS) await source.screenshot({ path: `${process.env.DW_ISSUE_SCREENSHOTS}/after-light-platform.png`, animations: "disabled" });
});
