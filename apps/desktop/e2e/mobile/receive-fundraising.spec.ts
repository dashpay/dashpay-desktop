import { expect, test } from "./base";
import { trackPageErrors } from "../helpers";
import { FUNDRAISING_ADDRESS, FUNDRAISING_KEY } from "../../src/fixture/shielded";
import { horizontalOverflow, openPhone } from "./phone";
import { enterPin, FIXTURE_PIN_DIGITS } from "./pin";

test("a phone's Receive sets up a fundraiser with the PIN, and nothing scrolls sideways", async ({ page }) => {
  const errors = trackPageErrors(page);
  await openPhone(page);
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-receive").tap();
  await page.getByTestId("shielded-receive-open").tap();
  await page.getByTestId("fundraising-open").tap();
  const sheet = page.getByTestId("fundraising");
  await sheet.getByTestId("fundraising-use-wallet").tap();
  await expect(sheet.getByTestId("fundraising-terms").getByRole("listitem")).toHaveCount(5);
  expect(await horizontalOverflow(page)).toEqual([]);
  await sheet.getByTestId("fundraising-continue").tap();
  await enterPin(page, "fundraising-passphrase-pin", FIXTURE_PIN_DIGITS);
  await expect(sheet.getByTestId("fundraising-address")).toHaveText(FUNDRAISING_ADDRESS);
  await expect(sheet.getByTestId("fundraising-key-value")).toHaveText(FUNDRAISING_KEY);
  expect(await horizontalOverflow(page)).toEqual([]);
  await sheet.getByTestId("fundraising-done").tap();
  await expect(sheet).toHaveCount(0);
  expect(errors).toEqual([]);
});
