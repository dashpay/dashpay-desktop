import { expect, test, type Page } from "@playwright/test";
import { IDENTITY } from "../src/fixture/dashpay";
import { fixtureUrl } from "./helpers";
import { PAYEE } from "./wallet";

// What is typed while Send still looks up where a username is paid is in the amount in full, or not at all.
const LINK = `dashpay://user?id=${IDENTITY.mallory}&username=mallory`;
const AMOUNT = "0.0125";
type Holding = { __free: () => void };

const field = (page: Page) => page.getByRole("combobox", { name: "Send to" });
const amount = (page: Page) => page.getByTestId("pay-amount");
const note = (page: Page) => page.getByTestId("pay-recipient-note");
const hold = (page: Page) => page.evaluate(() => void ((window as unknown as Holding).__free = window.__dwFixture!.hold("dashpay_tip_addresses", undefined, true)));
const free = (page: Page) => page.evaluate(() => (window as unknown as Holding).__free());
const type = async (page: Page, text: string) => {
  for (const key of text) await page.keyboard.press(key === "." ? "Period" : `Digit${key}`);
};

async function open(page: Page, publishes: "all" | "nothing" = "all", scenario = "dashpay-registered") {
  await page.goto(fixtureUrl(scenario, "light"));
  await page.getByTestId("toolbar").waitFor();
  if (publishes === "nothing") await page.evaluate((id) => void delete window.__dwFixture!.world.dashpay.tips![id], IDENTITY.mallory);
  await page.getByTestId("sidebar-pay").click();
}
/** The username is found, and what they publish is still being read. */
async function checking(page: Page) {
  await hold(page);
  await field(page).fill(LINK);
  await expect(page.getByTestId("pay-payee-name")).toHaveText("Mallory");
}

test("while a username is looked up the form stays, says so, and offers no Review", async ({ page }) => {
  await open(page);
  await checking(page);
  await expect(page.getByTestId("pay-scan")).toHaveText("Checking recipient…");
  await expect(page.getByTestId("pay-found")).toHaveCount(0);
  await expect(amount(page)).toBeFocused();
  await expect(page.getByTestId("pay-footer")).toContainText("Enter an amount");
  await type(page, AMOUNT);
  await expect(page.getByTestId("pay-footer")).toContainText("Checking");
  await expect(page.getByTestId("pay-continue")).toBeDisabled();
  await page.keyboard.press("Enter");
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await free(page);
  await expect(page.getByTestId("pay-continue")).toBeEnabled();
});

for (let typed = 0; typed <= AMOUNT.length; typed++)
  test(`every key typed while a username is looked up stays: the answer comes after ${typed}`, async ({ page }) => {
    await open(page);
    await checking(page);
    await type(page, AMOUNT.slice(0, typed));
    await free(page);
    await type(page, AMOUNT.slice(typed));
    await expect(note(page)).toHaveText(/^@mallory receives this/);
    await expect(amount(page)).toHaveValue(AMOUNT);
    await expect(amount(page)).toBeFocused();
    await expect(page.getByTestId("pay-continue")).toBeEnabled();
  });

test("a link pasted and the amount typed at once: the name is found and read while the keys come", async ({ page }) => {
  await open(page);
  await field(page).fill(LINK);
  await amount(page).click();
  await page.keyboard.type(AMOUNT, { delay: 100 });
  await expect(note(page)).toHaveText(/^@mallory receives this/);
  await expect(amount(page)).toHaveValue(AMOUNT);
  await expect(amount(page)).toBeFocused();
});

test("a digit put in the middle stays in the middle when the answer comes", async ({ page }) => {
  await open(page);
  await checking(page);
  await type(page, "0.25");
  await page.keyboard.press("ArrowLeft");
  await page.keyboard.press("ArrowLeft");
  await free(page);
  await expect(note(page)).toHaveText(/^@mallory receives this/);
  await type(page, "01");
  await expect(amount(page)).toHaveValue("0.0125");
});

test("nobody to pay: half an amount doesn't come back with the next recipient, one typed before does", async ({ page }) => {
  await open(page, "nothing");
  await checking(page);
  await type(page, "0.0");
  await free(page);
  await expect(page.getByTestId("pay-found-name")).toBeFocused();
  await expect(amount(page)).toHaveCount(0);
  await type(page, "125");
  await page.getByTestId("pay-found-back").click();
  await expect(field(page)).toBeFocused();
  await expect(amount(page)).toHaveValue("");

  await amount(page).fill(AMOUNT);
  await checking(page);
  await free(page);
  await expect(page.getByTestId("pay-found-name")).toBeVisible();
  await page.getByTestId("pay-found-back").click();
  await expect(amount(page)).toHaveValue(AMOUNT);
});

test("nobody to pay: an amount typed meanwhile doesn't wait for the next recipient, also when the user had gone on from it", async ({ page }) => {
  await open(page, "nothing");
  await checking(page);
  await type(page, AMOUNT);
  await page.getByTestId("pay-from-core").getByRole("radio").check();
  await free(page);
  await expect(page.getByTestId("pay-found-name")).toBeVisible();
  await page.getByTestId("pay-found-back").click();
  await expect(field(page)).toBeFocused();
  await expect(amount(page)).toHaveValue("");
});

test("nobody to pay: an amount typed before stays though it is shown in USD since, and one typed anew goes though it reads the same", async ({ page }) => {
  await open(page, "nothing", "fiat-contacts");
  const back = async () => {
    await free(page);
    await expect(page.getByTestId("pay-found-name")).toBeVisible();
    await page.getByTestId("pay-found-back").click();
  };
  await amount(page).fill("0.25");
  await checking(page);
  await page.getByTestId("pay-amount-toggle").click();
  await expect(amount(page)).not.toHaveValue("0.25");
  await back();
  await expect(page.getByTestId("pay-amount-other")).toContainText("0.25");
  await page.getByTestId("pay-amount-toggle").click();
  await expect(amount(page)).toHaveValue("0.25");
  await checking(page);
  await amount(page).fill("0.2");
  await amount(page).fill("0.25");
  await back();
  await expect(amount(page)).toHaveValue("");
});

test("nobody to pay: what was typed in USD goes too when it is no amount", async ({ page }) => {
  await open(page, "nothing", "fiat-contacts");
  await checking(page);
  await page.getByTestId("pay-amount-toggle").click();
  await amount(page).fill("1.234");
  await free(page);
  await expect(page.getByTestId("pay-found-name")).toBeVisible();
  await page.getByTestId("pay-found-back").click();
  await expect(amount(page)).toHaveValue("");
});

test("mixed funds picked for a username don't stay picked for the next recipient", async ({ page }) => {
  await open(page);
  await checking(page);
  await page.getByTestId("pay-from-mixed").getByRole("radio").check();
  await free(page);
  await expect(page.getByTestId("pay-from")).toHaveAttribute("data-source", "mixed");
  await page.getByTestId("pay-recipient-clear").click();
  await field(page).fill(PAYEE);
  await expect(page.getByTestId("pay-from")).toHaveAttribute("data-source", "auto");
});

for (const [source, balance] of [["core", "the Dash wallet"], ["mixed", "mixed funds"]] as const)
  test(`the next recipient: ${balance} picked before the first one is gone, and the amount stays in its currency`, async ({ page }) => {
    await open(page, "all", "fiat-testnet-dashpay");
    await page.getByTestId(`pay-from-${source}`).getByRole("radio").check();
    await page.getByTestId("pay-amount-toggle").click();
    await amount(page).fill("5.00");
    const stays = async () => {
      await expect(page.getByRole("textbox", { name: "Amount (USD)" })).toHaveValue("5.00");
      await expect(amount(page)).toHaveValue("5.00");
    };
    await field(page).fill(LINK);
    await expect(note(page)).toBeVisible();
    await expect(page.getByTestId("pay-from")).toHaveAttribute("data-source", source);
    await stays();
    await page.getByTestId("pay-recipient-clear").click();
    await field(page).fill(PAYEE);
    await expect(page.getByTestId("pay-recipient-chip")).toBeVisible();
    await expect(page.getByTestId("pay-from")).toHaveAttribute("data-source", "auto");
    await stays();
  });

test("mixed funds picked before a typed address stay for a corrected one, and for no username", async ({ page }) => {
  await open(page);
  await page.getByTestId("pay-from-mixed").getByRole("radio").check();
  for (const address of [PAYEE, "yXdjeVZqmWp4ZcVJ2Hh8hcFhUzFE8wD1Cd"]) {
    await field(page).fill(address);
    await expect(page.getByTestId("pay-recipient-chip")).toBeVisible();
    await expect(page.getByTestId("pay-from")).toHaveAttribute("data-source", "mixed");
  }
  await page.getByTestId("pay-recipient-clear").click();
  await field(page).fill(LINK);
  await expect(note(page)).toBeVisible();
  await expect(page.getByTestId("pay-from")).toHaveAttribute("data-source", "auto");
});

test("a read that fails says so, and reading again from there keeps the card until the answer", async ({ page }) => {
  await open(page);
  const fails = (on: boolean) => page.evaluate((on) => window.__dwFixture!.fail("dashpay_tip_addresses", on ? "feature" : null), on);
  await fails(true);
  await checking(page);
  await type(page, "0.0");
  await free(page);
  await expect(page.getByTestId("pay-found-line")).toHaveText("Could not verify this profile. Check your connection and try again.");
  await fails(false);
  await hold(page);
  await page.getByTestId("pay-found-reread").click();
  await expect(page.getByTestId("pay-found-reread")).toHaveCount(0);
  await expect(page.getByTestId("pay-found-card")).toBeVisible();
  await expect(amount(page)).toHaveCount(0);
  await free(page);
  await expect(note(page)).toHaveText(/^@mallory receives this/);
  await expect(amount(page)).toHaveValue("");
  await expect(amount(page)).toBeFocused();
});

test("an answer about a recipient changed since moves neither the form nor the focus", async ({ page }) => {
  await open(page);
  await checking(page);
  await page.getByTestId("pay-recipient-clear").click();
  await expect(field(page)).toBeFocused();
  await field(page).fill(PAYEE);
  await amount(page).click();
  await type(page, "0.0");
  await free(page);
  await page.waitForTimeout(300);
  await type(page, "125");
  await expect(amount(page)).toHaveValue(AMOUNT);
  await expect(amount(page)).toBeFocused();
  await expect(field(page)).toHaveValue(PAYEE);
  await expect(note(page)).toHaveCount(0);
  await expect(page.getByTestId("pay-continue")).toBeEnabled();
});

test("a frame that comes late takes the focus from no field the user went to", async ({ page }) => {
  await open(page);
  await field(page).fill(PAYEE);
  await page.evaluate(() => {
    const now = window.requestAnimationFrame.bind(window);
    window.requestAnimationFrame = (run) => now(() => setTimeout(() => run(performance.now()), 400));
  });
  await page.getByTestId("pay-recipient-clear").click();
  await amount(page).focus();
  await type(page, "0.0");
  await page.waitForTimeout(600);
  await type(page, "125");
  await expect(amount(page)).toHaveValue(AMOUNT);
  await expect(field(page)).toHaveValue("");
});

for (const [source, kind] of [["core", "at a public Dash address"], ["shielded", "privately in Shielded"]] as const)
  test(`the ${source} balance picked while a username is looked up pays them, and Review says so`, async ({ page }) => {
    await open(page);
    await checking(page);
    await type(page, AMOUNT);
    await page.getByTestId(`pay-from-${source}`).getByRole("radio").check();
    await free(page);
    await expect(note(page)).toHaveText(new RegExp(`^@mallory receives this ${kind}`));
    await expect(page.getByTestId(`pay-from-${source}`).getByRole("radio")).toBeChecked();
    await expect(amount(page)).toHaveValue(AMOUNT);
    await expect(page.getByTestId("pay-continue")).toBeEnabled();
  });

test.describe("a contact", () => {
  const CONTACT = `dashpay://user?id=${IDENTITY.bob}&username=bob`;
  const holdDetails = (page: Page) => page.evaluate(() => void ((window as unknown as Holding).__free = window.__dwFixture!.hold("dashpay_contact", undefined, true)));

  for (const typed of [0, 2, 4, 6])
    test(`every key typed while their details are read stays, and Review waits: the answer comes after ${typed}`, async ({ page }) => {
      await open(page);
      await holdDetails(page);
      await field(page).fill(CONTACT);
      await expect(page.getByTestId("pay-payee-name")).toContainText("Bob");
      await expect(page.getByTestId("pay-scan")).toHaveText("Checking recipient…");
      await type(page, AMOUNT.slice(0, typed));
      await expect(page.getByTestId("pay-continue")).toBeDisabled();
      await page.keyboard.press("Enter");
      await expect(page.getByRole("dialog")).toHaveCount(0);
      await free(page);
      await type(page, AMOUNT.slice(typed));
      await expect(page.getByTestId("pay-continue")).toBeEnabled();
      await expect(amount(page)).toHaveValue(AMOUNT);
    });

  test("chosen from the list, every key typed while their details are read stays too, and the balance picked meanwhile", async ({ page }) => {
    await open(page);
    await holdDetails(page);
    await field(page).fill("bob");
    await page.getByRole("option", { name: /Bob Builder/ }).click();
    await expect(page.getByTestId("pay-payee-name")).toContainText("Bob");
    await expect(amount(page)).toBeFocused();
    await type(page, "0.0");
    await page.getByTestId("pay-from-core").getByRole("radio").check();
    await expect(page.getByTestId("pay-continue")).toBeDisabled();
    await amount(page).focus();
    await free(page);
    await type(page, "125");
    await expect(amount(page)).toHaveValue(AMOUNT);
    await expect(page.getByTestId("pay-from-core").getByRole("radio")).toBeChecked();
    await expect(page.getByTestId("pay-continue")).toBeEnabled();
  });

  test("details that couldn't be read and are read again by themselves don't bring the form back for a moment", async ({ page }) => {
    await open(page);
    await page.evaluate(() => window.__dwFixture!.fail("dashpay_contact", "feature"));
    await field(page).fill(CONTACT);
    await expect(page.getByTestId("pay-payee-name")).toContainText("Bob");
    await expect(amount(page)).toHaveCount(0);
    const reads = () => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "dashpay_contact").length);
    const before = await reads();
    await holdDetails(page);
    await page.evaluate(() => {
      const f = window.__dwFixture!;
      f.emit({ kind: "platform", network: "testnet", walletId: f.world.wallets[0].summary.walletId, change: { domain: "contacts", identity: f.world.dashpay.identities[0].identity } });
    });
    await expect.poll(reads).toBeGreaterThan(before);
    await page.waitForTimeout(300);
    await expect(amount(page)).toHaveCount(0);
    await page.evaluate(() => window.__dwFixture!.fail("dashpay_contact", null));
  });

  test("the form stays while their details are read, and gives way to why they can't be paid", async ({ page }) => {
    await open(page);
    await page.evaluate(() => window.__dwFixture!.fail("dashpay_contact", "feature"));
    await holdDetails(page);
    await field(page).fill(CONTACT);
    await expect(page.getByTestId("pay-payee-name")).toContainText("Bob");
    await expect(page.getByTestId("pay-scan")).toHaveText("Checking recipient…");
    await expect(page.getByTestId("pay-contact-loading")).toHaveCount(0);
    await type(page, "0.0");
    await expect(page.getByTestId("pay-continue")).toBeDisabled();
    await free(page);
    await expect(amount(page)).toHaveCount(0);
    await page.evaluate(() => window.__dwFixture!.fail("dashpay_contact", null));
    await page.getByTestId("pay-payee-change").click();
    await expect(field(page)).toBeFocused();
    await expect(amount(page)).toHaveValue("");
  });
});
