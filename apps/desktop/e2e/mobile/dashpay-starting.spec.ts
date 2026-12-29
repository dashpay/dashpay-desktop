import { expect, test } from "./base";
import { fromMore, openPhone, settle, tab } from "./phone";

// While DashPay starts (the masternode list still syncing), no screen says a negative it does not
// know yet, and the third tab keeps one name whatever the state.

test("the third tab is DashPay starting, joined or not", async ({ page }) => {
  for (const scenario of ["dashpay-starting", "dashpay-registered", "funded"]) {
    await openPhone(page, scenario);
    await expect(page.getByTestId("tab-contacts"), scenario).toContainText("DashPay");
    await expect(page.getByTestId("tab-contacts"), scenario).not.toContainText("Contacts");
  }
});

test("while DashPay starts, My profile, the DashPay tab, Home's bell and Send's names say they are starting, nothing else", async ({ page }) => {
  await openPhone(page, "dashpay-starting");
  await settle(page);
  const negatives = /no DashPay profile|no contacts|not registered|unverified/i;

  await fromMore(page, "profile");
  await expect(page.getByTestId("profile-body")).toBeVisible();
  await expect(page.getByTestId("profile-body")).not.toHaveAttribute("data-state", "noProfile");
  await expect(page.locator("main")).not.toContainText(negatives);
  await page.getByTestId("compact-back").tap();

  await tab(page, "contacts");
  await expect(page.locator("main")).toContainText("Starting DashPay");
  await expect(page.locator("main")).not.toContainText(negatives);

  await tab(page, "home");
  await page.getByTestId("compact-bell").tap();
  await expect(page.locator("main")).toContainText("Starting DashPay");
  await expect(page.locator("main")).not.toContainText(negatives);
  await page.getByTestId("compact-back").tap();

  await tab(page, "home");
  await page.getByTestId("shortcut-send").tap();
  await page.getByTestId("pay-address").fill("alice");
  const starting = page.getByTestId("pay-contact-starting");
  await expect(starting).toHaveText("Starting DashPay…");
  await expect(starting.locator(".spinner")).toHaveCount(1);
  await expect(page.getByTestId("pay-contact-join")).toHaveCount(0);
});
