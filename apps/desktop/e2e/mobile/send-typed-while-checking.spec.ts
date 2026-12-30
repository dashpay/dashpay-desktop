import { expect, test, type Page } from "./base";
import { IDENTITY } from "../../src/fixture/dashpay";
import { openPhone } from "./phone";

// The phone's keypad stays up while Send looks up where a username is paid, and every key counts.
const LINK = `dashpay://user?id=${IDENTITY.mallory}&username=mallory`;
const AMOUNT = "0.0125";
type Holding = { __free: () => void };

const os = (name: string) => (name.startsWith("android") ? "android" : "ios");
const amount = (page: Page) => page.getByTestId("pay-amount");
const tapKeys = async (page: Page, text: string) => {
  for (const key of text) await page.getByTestId(`amount-key-${key === "." ? "point" : key}`).tap();
};

for (let typed = 0; typed <= AMOUNT.length; typed++)
  test(`every key tapped while a username is looked up stays: the answer comes after ${typed}`, async ({ page }, info) => {
    await openPhone(page, "dashpay-registered", "light", "", os(info.project.name));
    await page.getByTestId("tab-money").tap();
    await page.getByTestId("money-send").tap();
    await page.evaluate(() => void ((window as unknown as Holding).__free = window.__dwFixture!.hold("dashpay_tip_addresses", undefined, true)));
    await page.getByTestId("pay-address").fill(LINK);
    await expect(page.getByTestId("pay-payee-name")).toHaveText("Mallory");
    await tapKeys(page, AMOUNT.slice(0, typed));
    await expect(page.getByTestId("pay-continue")).toBeDisabled();
    await page.evaluate(() => (window as unknown as Holding).__free());
    await tapKeys(page, AMOUNT.slice(typed));
    await expect(page.getByTestId("pay-recipient-note")).toHaveText(/^@mallory receives this/);
    await expect(amount(page)).toHaveValue(AMOUNT);
    await expect(page.getByTestId("amount-keypad")).toBeVisible();
    await expect(page.getByTestId("pay-continue")).toBeEnabled();
  });
