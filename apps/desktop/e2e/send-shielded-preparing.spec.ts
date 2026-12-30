import { expect, test, type Page } from "@playwright/test";
import { IDENTITY } from "../src/fixture/dashpay";
import { fixtureUrl } from "./helpers";
import { pick } from "./sendFunds";
import { PAYEE } from "./wallet";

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

// A restored wallet's first scan can hold back the first answer about its Shielded account for long.
const BOB = `dashpay://user?id=${IDENTITY.bob}&username=bob`;
const SHIELDED = "tdash1zq0k8yv6m2e3x9n4c5w7a8s0d2f4g6h8j0k2l4m6n8p0q2r4s6t8u0v2w4x6y8z0a2c4e6g8j0m2";
const LONG = 4_000;
const answer = (page: Page) => page.evaluate(() => window.__dwFixture!.release("shielded_status"));
async function unanswered(page: Page) {
  await page.goto(fixtureUrl("dashpay-registered", "light", "&hold=shielded_status"));
  await page.getByTestId("toolbar").waitFor();
  await page.getByTestId("sidebar-pay").click();
}

test("no answer about Shielded: a username is paid at no address until it comes, then in Shielded, with every digit", async ({ page }) => {
  await unanswered(page);
  await page.getByRole("combobox", { name: "Send to" }).fill(MALLORY);
  await waits(page);
  await type(page, "0.0");
  await page.waitForTimeout(LONG);
  await waits(page);
  await answer(page);
  await type(page, "125");
  await expect(note(page)).toContainText("privately in Shielded");
  await expect(amount(page)).toHaveValue(AMOUNT);
  await expect(review(page)).toBeEnabled();
});

test("no answer about Shielded: the Dash wallet picked for a username pays their Dash address at once", async ({ page }) => {
  await unanswered(page);
  await page.getByRole("combobox", { name: "Send to" }).fill(MALLORY);
  await waits(page);
  await type(page, "0.0");
  await pick(page, "core");
  await expect(note(page)).toContainText("at a public Dash address");
  await amount(page).focus();
  await type(page, "125");
  await expect(amount(page)).toHaveValue(AMOUNT);
  await expect(review(page)).toBeEnabled();
  await answer(page);
  await page.waitForTimeout(700);
  await expect(note(page)).toContainText("at a public Dash address");
  await expect(amount(page)).toHaveValue(AMOUNT);
});

test("no answer about Shielded: picked for a username, Shielded is waited for, never their public address", async ({ page }) => {
  await unanswered(page);
  await page.getByRole("combobox", { name: "Send to" }).fill(MALLORY);
  await waits(page);
  await type(page, AMOUNT);
  await pick(page, "shielded");
  await page.waitForTimeout(LONG);
  await waits(page);
  await answer(page);
  await expect(note(page)).toContainText("privately in Shielded");
  await expect(amount(page)).toHaveValue(AMOUNT);
  await expect(review(page)).toBeEnabled();
});

for (const again of [true, false])
  test(`no answer about Shielded, the Dash wallet picked before the username: ${again ? "picked again, it pays at once" : "it pays once the answer comes"}`, async ({ page }) => {
    await unanswered(page);
    await pick(page, "core");
    await page.getByRole("combobox", { name: "Send to" }).fill(MALLORY);
    await waits(page);
    await type(page, "0.0");
    await page.waitForTimeout(700);
    await waits(page);
    if (again) await pick(page, "core");
    else await answer(page);
    await expect(note(page)).toContainText("at a public Dash address");
    await amount(page).focus();
    await type(page, "125");
    await expect(amount(page)).toHaveValue(AMOUNT);
    await expect(review(page)).toBeEnabled();
  });

for (const [who, to] of [["an address", PAYEE], ["a contact", BOB]] as const)
  test(`no answer about Shielded: ${who} is paid from the Dash wallet, and stays so once an amount is typed`, async ({ page }) => {
    await unanswered(page);
    await page.getByRole("combobox", { name: "Send to" }).fill(to);
    await amount(page).fill(AMOUNT);
    await expect(review(page)).toBeEnabled({ timeout: 8_000 });
    await expect(page.getByTestId("pay-from")).toHaveAttribute("data-source", "core");
    await answer(page);
    await page.waitForTimeout(700);
    await expect(page.getByTestId("pay-from")).toHaveAttribute("data-source", "core");
    await expect(amount(page)).toHaveValue(AMOUNT);
    await expect(review(page)).toBeEnabled();
  });

test("an answer about Shielded that comes late, before an amount is typed: Shielded pays first again", async ({ page }) => {
  await unanswered(page);
  await page.getByRole("combobox", { name: "Send to" }).fill(PAYEE);
  await expect(page.getByTestId("pay-from")).toHaveAttribute("data-source", "core", { timeout: 8_000 });
  await answer(page);
  await expect(page.getByTestId("pay-from")).toHaveAttribute("data-source", "auto");
  await amount(page).fill(AMOUNT);
  await expect(review(page)).toBeEnabled();
});

test("no answer about Shielded: the Dash wallet, then Shielded picked for a username: never their public address", async ({ page }) => {
  await unanswered(page);
  await page.getByRole("combobox", { name: "Send to" }).fill(MALLORY);
  await waits(page);
  await type(page, AMOUNT);
  await pick(page, "core");
  await expect(note(page)).toContainText("at a public Dash address");
  await pick(page, "shielded");
  await waits(page);
  await answer(page);
  await expect(note(page)).toContainText("privately in Shielded");
  await expect(amount(page)).toHaveValue(AMOUNT);
  await expect(review(page)).toBeEnabled();
});

test("no answer about Shielded: a Shielded address waits for it", async ({ page }) => {
  await unanswered(page);
  await page.getByRole("combobox", { name: "Send to" }).fill(SHIELDED);
  await amount(page).fill(AMOUNT);
  await page.waitForTimeout(LONG);
  await expect(review(page)).toBeDisabled();
  await answer(page);
  await expect(page.getByTestId("pay-from")).toHaveAttribute("data-source", "auto");
  await expect(review(page)).toBeEnabled();
});

test("no answer about Shielded: the Dash wallet tapped where it already pays is the user's choice, and stays", async ({ page }) => {
  await unanswered(page);
  await page.getByRole("combobox", { name: "Send to" }).fill(PAYEE);
  await expect(page.getByTestId("pay-from")).toHaveAttribute("data-source", "core", { timeout: 8_000 });
  await pick(page, "core");
  await answer(page);
  await page.waitForTimeout(700);
  await expect(page.getByTestId("pay-from")).toHaveAttribute("data-source", "core");
});

test("an amount typed before anybody is entered, and a late answer about Shielded: Shielded still pays first", async ({ page }) => {
  await unanswered(page);
  await amount(page).fill(AMOUNT);
  await page.waitForTimeout(LONG);
  await answer(page);
  await page.getByRole("combobox", { name: "Send to" }).fill(PAYEE);
  await expect(page.getByTestId("pay-from")).toHaveAttribute("data-source", "auto");
  await expect(review(page)).toBeEnabled();
  await expect(amount(page)).toHaveValue(AMOUNT);
});

test("no answer about Shielded, and Any tapped before an address is entered: the Dash wallet pays it", async ({ page }) => {
  await unanswered(page);
  await pick(page, "auto");
  await page.getByRole("combobox", { name: "Send to" }).fill(PAYEE);
  await amount(page).fill(AMOUNT);
  await expect(review(page)).toBeEnabled({ timeout: 8_000 });
  await expect(page.getByTestId("pay-from")).toHaveAttribute("data-source", "core");
});
