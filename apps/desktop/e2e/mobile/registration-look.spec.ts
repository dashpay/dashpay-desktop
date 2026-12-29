import { expect, test, type Page } from "./base";
import { artifactPath, authorize, fontsReady, network, trackPageErrors } from "../helpers";
import { foundElsewhere } from "../dashpay";
import { horizontalOverflow, openPhone, settle, tab } from "./phone";

// Before a registration pays, the wallet looks for an identity made in another app from the same
// phrase: it shows the one it finds, and pays nothing while it cannot tell.

const locks = (page: Page) => page.evaluate(() => window.__dwFixture!.world.dashpay.assetLocks);

async function payFor(page: Page, label: string) {
  await tab(page, "contacts");
  await page.getByTestId("join-create").tap();
  await page.getByTestId("registration-name-field").fill(label);
  await expect(page.getByTestId("registration-next")).toBeEnabled();
  await page.getByTestId("registration-next").tap();
  await expect(page.getByTestId("registration-cost-details")).toBeVisible();
  await page.getByTestId("registration-source").tap();
  await page.getByTestId("registration-source-sheet").getByTestId("pay-with-core").tap();
  await expect(page.getByTestId("registration-source-sheet")).toHaveCount(0);
  await authorize(page, page.getByTestId("registration-pay"));
}

for (const theme of ["light", "dark"] as const)
  test(`the look before paying says when it cannot tell, then shows the identity it finds, ${theme}`, async ({ page }, info) => {
    const errors = trackPageErrors(page);
    const shoot = async (name: string) => {
      await fontsReady(page);
      await settle(page);
      if (process.env.DW_WRITE_SCREENSHOTS === "1") await page.screenshot({ path: artifactPath(info, `${name}-phone-${theme}.png`) });
    };
    await openPhone(page, "dashpay-no-identity", theme);
    await page.evaluate(() => {
      window.__dwFixture!.world.dashpay.elsewhere = "unreachable";
    });
    await payFor(page, "satoshi42");
    await expect(page.getByTestId("registration-error")).toHaveText("Couldn't check whether this wallet already has a DashPay identity. Try again.");
    expect(await horizontalOverflow(page)).toEqual([]);
    await shoot("look-unchecked");
    await page.evaluate(() => {
      window.__dwFixture!.world.dashpay.elsewhere = "outOfReach";
    });
    await authorize(page, page.getByTestId("registration-pay"));
    await expect(page.getByTestId("registration-error")).toContainText("you'll pay again");
    expect(await horizontalOverflow(page)).toEqual([]);
    await shoot("look-out-of-reach");
    await foundElsewhere(page);
    await authorize(page, page.getByTestId("registration-pay"));
    const result = page.getByTestId("registration-screen");
    await expect(result).toHaveAttribute("data-kind", "found");
    await expect(result).toContainText("Your username is @alice-phone.");
    await expect(result).toContainText("It was created in another app or before this wallet was restored.");
    await expect(result).not.toContainText("Nothing was paid");
    expect(await horizontalOverflow(page)).toEqual([]);
    expect(await locks(page)).toBe(0);
    await shoot("look-found");
    await page.getByTestId("registration-profile").tap();
    await expect(page.getByTestId("page-profile")).toContainText("alice-phone");
    expect(errors).toEqual([]);
  });

test("a registration confirmed with no network fails then, and does not start when the network is back", async ({ page }) => {
  const starts = () => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "start_registration").length);
  await openPhone(page, "dashpay-no-identity");
  await page.evaluate(() => {
    window.__dwFixture!.world.dashpay.elsewhere = "unreachable";
  });
  await network(page, false);
  await payFor(page, "satoshi42");
  await expect(page.getByTestId("registration-error")).toHaveText("Couldn't check whether this wallet already has a DashPay identity. Try again.");
  expect(await starts()).toBe(1);
  await page.evaluate(() => {
    window.__dwFixture!.world.dashpay.elsewhere = undefined;
  });
  await network(page, true);
  await settle(page);
  await page.waitForTimeout(500);
  expect(await starts()).toBe(1);
  expect(await locks(page)).toBe(0);
});
