import { expect, test, type Page } from "@playwright/test";
import { IDENTITY } from "../src/fixture/dashpay";
import { fixtureUrl } from "./helpers";
import { pick } from "./sendFunds";

// While the app still prepares this wallet's Shielded account, it doesn't know whether an earlier payment to a username
// is open, so it chooses no address of theirs by itself. The form is there all the same, and the user can choose.
const MALLORY = `dashpay://user?id=${IDENTITY.mallory}&username=mallory`;
const AMOUNT = "0.0125";
const amount = (page: Page) => page.getByTestId("pay-amount");
const note = (page: Page) => page.getByTestId("pay-recipient-note");
const review = (page: Page) => page.getByTestId("pay-continue");
const type = async (page: Page, text: string) => {
  for (const key of text) await page.keyboard.press(key === "." ? "Period" : `Digit${key}`);
};
/** The account as the engine says it; `news` tells the page. */
const account = (page: Page, account: "binding" | "bound", news = true) =>
  page.evaluate(([account, news]) => {
    const f = window.__dwFixture!;
    const s = f.world.pending.shielded!;
    s.account = account;
    s.ready = account === "bound";
    if (news) f.emit({ kind: "platform", network: "testnet", walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } });
  }, [account, news] as const);

async function open(page: Page) {
  await page.goto(fixtureUrl("dashpay-registered", "light"));
  await page.getByTestId("hero").waitFor();
  await account(page, "binding");
  await page.getByTestId("shortcut-send").click();
}
async function waits(page: Page) {
  await expect(page.getByTestId("pay-payee-name")).toHaveText("Mallory");
  await expect(page.getByTestId("pay-scan")).toHaveText("Syncing Shielded…");
  await expect(amount(page)).toBeVisible();
  await expect(page.getByTestId("pay-from-core")).toBeVisible();
  await expect(review(page)).toBeDisabled();
  await expect(note(page)).toHaveCount(0);
}

test("a username entered meanwhile: the form says what it waits for, and goes on by itself with every digit", async ({ page }) => {
  await open(page);
  await page.getByRole("combobox", { name: "Send to" }).fill(MALLORY);
  await waits(page);
  await type(page, "0.0");
  await page.waitForTimeout(700);
  await waits(page);
  await account(page, "bound");
  await type(page, "125");
  await expect(note(page)).toContainText("privately in Shielded");
  await expect(amount(page)).toHaveValue(AMOUNT);
  await expect(review(page)).toBeEnabled();
});

test("the Dash wallet picked for them pays their Dash address at once", async ({ page }) => {
  await open(page);
  await page.getByRole("combobox", { name: "Send to" }).fill(MALLORY);
  await waits(page);
  await type(page, AMOUNT);
  await pick(page, "core");
  await expect(note(page)).toContainText("at a public Dash address");
  await expect(amount(page)).toHaveValue(AMOUNT);
  await expect(review(page)).toBeEnabled();
  await account(page, "bound");
  await page.waitForTimeout(700);
  await expect(note(page)).toContainText("at a public Dash address");
});

test("the Dash wallet picked before them doesn't choose their address: picked again, it does", async ({ page }) => {
  await open(page);
  await pick(page, "core");
  await page.getByRole("combobox", { name: "Send to" }).fill(MALLORY);
  await waits(page);
  await type(page, AMOUNT);
  await waits(page);
  await pick(page, "core");
  await expect(note(page)).toContainText("at a public Dash address");
  await expect(amount(page)).toHaveValue(AMOUNT);
  await expect(review(page)).toBeEnabled();
});

test("the Dash wallet picked before them pays them once it is known that no earlier payment is open", async ({ page }) => {
  await open(page);
  await pick(page, "core");
  await page.getByRole("combobox", { name: "Send to" }).fill(MALLORY);
  await waits(page);
  await type(page, "0.0");
  await account(page, "bound");
  await type(page, "125");
  await expect(note(page)).toContainText("at a public Dash address");
  await expect(amount(page)).toHaveValue(AMOUNT);
  await expect(review(page)).toBeEnabled();
});

test("while Shielded's first status is read the form is there too", async ({ page }) => {
  await page.goto(fixtureUrl("dashpay-registered", "light", "&hold=shielded_status"));
  await page.getByTestId("toolbar").waitFor();
  await page.getByTestId("sidebar-pay").click();
  await page.getByRole("combobox", { name: "Send to" }).fill(MALLORY);
  await expect(page.getByTestId("pay-payee-name")).toHaveText("Mallory");
  await type(page, "0.0");
  await page.waitForTimeout(500);
  await expect(review(page)).toBeDisabled();
  await page.evaluate(() => window.__dwFixture!.release("shielded_status"));
  await type(page, "125");
  await expect(note(page)).toContainText("@mallory receives this");
  await expect(amount(page)).toHaveValue(AMOUNT);
  await expect(review(page)).toBeEnabled();
});
