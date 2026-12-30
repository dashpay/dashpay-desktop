import { expect, test, type Page } from "@playwright/test";
import { fixtureUrl } from "./helpers";
import { addUsernames, searchOffline } from "./usernames";

// A name typed into Send pays nobody until a row of its list is picked. Once the list has closed, Send says that,
// and never asks for an address and an amount that are both on screen (#3170).
const ADDRESS = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";
const SHIELDED = "tdash1zq0k8yv6m2e3x9n4c5w7a8s0d2f4g6h8j0k2l4m6n8p0q2r4s6t8u0v2w4x6y8z0a2c4e6g8j0m2";
const field = (page: Page) => page.getByTestId("pay-address");
const amount = (page: Page) => page.getByTestId("pay-amount");
const under = (page: Page) => page.getByTestId("pay-scan");
const footer = (page: Page) => page.getByTestId("pay-incomplete");
const list = (page: Page) => page.getByTestId("pay-recipient-popover");

async function send(page: Page, before?: () => Promise<unknown>, scenario = "dashpay-registered", extra = "") {
  await page.goto(fixtureUrl(scenario, "light", extra));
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
  await expect(field(page)).toBeFocused();
  await expect(page.getByTestId("network-row")).toHaveCount(2);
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

test("while DashPay starts, a name that can't be a username says what it waits for", async ({ page }) => {
  await send(page, undefined, "dashpay-starting");
  await field(page).fill("Fred Flint");
  await expect(list(page)).toContainText("Starting DashPay…");
  await field(page).press("Escape");
  await expect(under(page)).toHaveText("Starting DashPay…");
  await field(page).click();
  await expect(list(page)).toContainText("Starting DashPay…");
});

test("an amount typed in dollars counts as entered, also one that is no amount", async ({ page }) => {
  await send(page, undefined, "fiat-testnet-dashpay");
  await page.getByTestId("pay-amount-toggle").click();
  await amount(page).fill("5");
  await expect(footer(page)).toHaveText("Choose a recipient first.");
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    f.world.rates.cached = f.world.rates.cached.map((r) => ({ ...r, rateAt: r.rateAt - 3600 }));
    f.world.rates.serves = null;
    f.emit({ kind: "rates" });
  });
  await expect(amount(page)).toHaveValue("5");
  await page.waitForTimeout(500);
  await expect(page.getByTestId("pay-footer")).not.toContainText("Enter an address");
});

test("an address this wallet can't pay is no recipient yet", async ({ page }) => {
  await send(page, undefined, "trezor");
  await field(page).fill(SHIELDED);
  await expect(under(page).locator(".field-error")).toBeVisible();
  await amount(page).fill("1");
  await expect(page.getByTestId("pay-footer")).toContainText("Choose a recipient first.");
});

test("a name nobody has says so, and an exact match is still picked by hand", async ({ page }) => {
  await send(page);
  await amount(page).fill("1");
  await field(page).fill("qqqnobody");
  await expect(list(page)).toContainText("No one found");
  await field(page).press("Escape");
  await expect(under(page)).toHaveText("The recipient address is not valid. Please recheck.");
  await field(page).fill("asdfred");
  await expect(page.getByTestId("network-row")).toHaveCount(1);
  await field(page).press("Escape");
  await expect(under(page)).toHaveText("Choose a recipient from the list.");
  await expect(page.getByTestId("pay-payee-name")).toHaveCount(0);
  await expect(page.getByTestId("pay-continue")).toBeDisabled();
});

test("typing a name key by key changes neither the footer nor the line under the field", async ({ page }) => {
  await send(page);
  await amount(page).fill("1");
  await expect(footer(page)).toHaveText("Choose a recipient first.");
  await field(page).click();
  await page.keyboard.type("as");
  await expect(page.getByTestId("network-row")).toHaveCount(2);
  await page.evaluate(() => {
    const seen = ((window as unknown as { __seen: string[] }).__seen = [] as string[]);
    const read = () => {
      const under = document.querySelector('[data-testid="pay-scan"]')!;
      const line = [...under.children].filter((e) => getComputedStyle(e).opacity !== "0").map((e) => e.textContent).join(" ");
      const now = `${line}|${document.querySelector('[data-testid="pay-incomplete"]')?.textContent}`;
      if (seen.at(-1) !== now) seen.push(now);
    };
    read();
    new MutationObserver(read).observe(document.querySelector('[data-testid="page-pay"]') ?? document.body, { subtree: true, childList: true, characterData: true, attributes: true });
  });
  for (const key of ["d", "w", "i", "l"]) {
    await page.keyboard.press(key);
    await page.waitForTimeout(450);
  }
  await expect(page.getByTestId("network-row")).toHaveCount(1);
  expect(await page.evaluate(() => (window as unknown as { __seen: string[] }).__seen)).toEqual(["|Choose a recipient first."]);
});
