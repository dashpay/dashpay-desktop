import { expect, test, type Page } from "@playwright/test";
import { fixtureUrl } from "./helpers";
import { addUsernames, searchOffline } from "./usernames";

// A name typed into Send pays nobody until a row of its list is picked. Once the list has closed, Send says that,
// and never asks for an address and an amount that are both on screen (#3170).
const ADDRESS = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";
const field = (page: Page) => page.getByTestId("pay-address");
const amount = (page: Page) => page.getByTestId("pay-amount");
const under = (page: Page) => page.getByTestId("pay-scan");
const footer = (page: Page) => page.getByTestId("pay-incomplete");
const list = (page: Page) => page.getByTestId("pay-recipient-popover");

async function send(page: Page, before?: () => Promise<unknown>) {
  await page.goto(fixtureUrl("dashpay-registered", "light"));
  await page.getByTestId("sidebar-pay").click();
  await addUsernames(page, ["asdfred", "asdwilma"]);
  await before?.();
}

async function typeNameThenAmount(page: Page) {
  await field(page).fill("asd");
  await expect(list(page)).toBeVisible();
  const box = await amount(page).boundingBox();
  await page.getByRole("heading", { name: "Send", exact: true }).click();
  await expect(list(page)).toHaveCount(0);
  await amount(page).fill("1");
  return box;
}

test("a name typed and not picked: Send asks to choose from the list, and a click in the field opens it", async ({ page }) => {
  await send(page);
  await field(page).fill("asd");
  await expect(page.getByTestId("network-row")).toHaveCount(2);
  const box = await typeNameThenAmount(page);
  await expect(under(page)).toHaveText("Choose a recipient from the list.");
  await expect(footer(page)).toHaveText("Choose a recipient first.");
  await expect(page.getByTestId("pay-continue")).toBeDisabled();
  expect(await amount(page).boundingBox()).toEqual(box);

  await field(page).click();
  await expect(page.getByTestId("network-row")).toHaveCount(2);
  await expect(page.getByTestId("pay-recipient-choose")).toHaveCount(0);
  await field(page).press("Escape");
  await expect(list(page)).toHaveCount(0);
  await expect(under(page)).toHaveText("Choose a recipient from the list.");
  await field(page).click();
  await page.getByTestId("network-row").first().click();
  await expect(page.getByTestId("pay-payee-name")).toContainText("asdfred");
  await expect(page.getByTestId("pay-recipient-choose")).toHaveCount(0);
});

test("while the names are still looked up, the field says so after its list has closed", async ({ page }) => {
  await send(page, () => page.evaluate(() => {
    (window as unknown as { __go: () => void }).__go = window.__dwFixture!.hold("search_users");
  }));
  const box = await typeNameThenAmount(page);
  await expect(under(page)).toHaveText("Checking recipient…");
  await expect(footer(page)).toHaveText("Choose a recipient first.");
  await page.evaluate(() => (window as unknown as { __go: () => void }).__go());
  await expect(under(page)).toHaveText("Choose a recipient from the list.");
  expect(await amount(page).boundingBox()).toEqual(box);
});

test("a look-up that failed says so under the field, with a way to try again", async ({ page }) => {
  await send(page, () => searchOffline(page, true));
  const box = await typeNameThenAmount(page);
  await expect(page.getByTestId("pay-recipient-search-failed")).toHaveText("Could not search");
  await expect(footer(page)).toHaveText("Choose a recipient first.");
  expect(await amount(page).boundingBox()).toEqual(box);
  await searchOffline(page, false);
  await page.getByTestId("pay-recipient-search-again").click();
  await expect(under(page)).toHaveText("Choose a recipient from the list.");
});

test("the footer asks only for what is missing", async ({ page }) => {
  await send(page);
  await expect(footer(page)).toHaveText("Enter an address and an amount first.");
  await amount(page).fill("1");
  await expect(footer(page)).toHaveText("Choose a recipient first.");
  await amount(page).fill("");
  await expect(footer(page)).toHaveText("Enter an address and an amount first.");
  await field(page).fill(ADDRESS);
  await expect(page.getByTestId("pay-recipient-chip")).toBeVisible();
  await expect(footer(page)).toHaveText("Enter an amount first.");
  await amount(page).fill("1");
  await expect(footer(page)).toHaveCount(0);
  await expect(page.getByTestId("pay-continue")).toBeEnabled();
});
