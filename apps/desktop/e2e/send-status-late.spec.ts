import { expect, test, type Page } from "@playwright/test";
import { IDENTITY } from "../src/fixture/dashpay";
import { fixtureUrl, openPaySection } from "./helpers";
import { dashWalletHolds, pick } from "./sendFunds";
import { PAYEE } from "./wallet";

// A restored wallet's first scan can hold back what the app knows of its Shielded balance. An address and a contact are
// paid from the Dash wallet after three seconds, until there is an answer; a username, a Shielded address and a picked Shielded
// balance wait for it, and the form says so.
const user = (name: "bob" | "mallory") => `dashpay://user?id=${IDENTITY[name]}&username=${name}`;
const WHO = { "an address": PAYEE, "a contact": user("bob"), "a username": user("mallory"), "a Shielded address": "tdash1zq0k8yv6m2e3x9n4c5w7a8s0d2f4g6h8j0k2l4m6n8p0q2r4s6t8u0v2w4x6y8z0a2c4e6g8j0m2" };
type Who = keyof typeof WHO;
const AMOUNT = "0.0125";
const SYNCING = "Syncing Shielded…";
/** What a username is told after three seconds. */
const WAY_OUT = "Your Shielded balance is still syncing. To pay without it, choose Dash wallet under From.";
const amount = (page: Page) => page.getByTestId("pay-amount");
const review = (page: Page) => page.getByTestId("pay-continue");
const from = (page: Page) => page.getByTestId("pay-from");
const footer = (page: Page) => page.getByTestId("pay-footer");
const answer = (page: Page) => page.evaluate(() => window.__dwFixture!.release("shielded_status"));

/** Send for `who`, with the page's clock stopped as it opens, so that `pass` alone moves it. */
async function enter(page: Page, who: Who, extra = "", world?: (mallory: string) => void) {
  await page.clock.install();
  await page.goto(fixtureUrl("dashpay-registered", "light", `&hold=shielded_status${extra}`));
  await page.getByTestId("toolbar").waitFor();
  if (world) await page.evaluate(world, IDENTITY.mallory);
  const field = page.getByRole("combobox", { name: "Send to" });
  // Opened once before, its code is there: opening it again takes none of the seconds below.
  await page.getByTestId("sidebar-pay").click();
  await field.waitFor();
  await page.getByTestId("sidebar-home").click();
  await field.waitFor({ state: "detached" });
  await page.clock.pauseAt((await page.evaluate(() => Date.now())) + 1_000);
  await page.getByTestId("sidebar-pay").click();
  await pass(page, 50);
  await field.fill(WHO[who]);
  await amount(page).fill(AMOUNT);
}
const pass = (page: Page, ms: number) => page.clock.runFor(ms);
async function waits(page: Page, source: "auto" | "core" | "shielded" = "auto", says = SYNCING) {
  await expect(footer(page)).toContainText(says);
  await expect(page.getByTestId("pay-from-shielded")).toContainText("Syncing…");
  await expect(from(page)).toHaveAttribute("data-source", source);
  await expect(review(page)).toBeDisabled();
  await expect(amount(page)).toHaveValue(AMOUNT);
}
async function pays(page: Page, source: "auto" | "core" | "shielded") {
  await expect(review(page)).toBeEnabled();
  await expect(from(page)).toHaveAttribute("data-source", source);
  await expect(amount(page)).toHaveValue(AMOUNT);
}

for (const who of Object.keys(WHO) as Who[]) {
  const steps = who === "an address" || who === "a contact";
  const later = who === "a username" ? WAY_OUT : SYNCING;

  test(`${who}, an answer after one second: Shielded pays first, as always`, async ({ page }) => {
    await enter(page, who);
    await pass(page, 1_000);
    await waits(page);
    await answer(page);
    await page.clock.resume();
    await pays(page, "auto");
    await expect(from(page)).toContainText("Comes from your Shielded balance.");
  });

  test(`${who}, no answer: ${steps ? "the Dash wallet pays after three seconds" : "it is waited for"}`, async ({ page }) => {
    await enter(page, who);
    await pass(page, 2_800);
    await waits(page);
    await pass(page, 400);
    await page.clock.resume();
    if (!steps) {
      await pass(page, 30_000);
      return waits(page, "auto", later);
    }
    await pays(page, "core");
    await expect(page.getByTestId("pay-from-shielded")).toContainText("Syncing…");
  });

  test(`${who}, an answer after five seconds, with an amount typed: Shielded pays`, async ({ page }) => {
    await enter(page, who);
    await pass(page, 5_000);
    await page.clock.resume();
    await (steps ? pays(page, "core") : waits(page, "auto", later));
    await answer(page);
    await expect(page.getByTestId("pay-from-shielded")).not.toContainText("Syncing…");
    await pays(page, "auto");
  });

  test(`${who}, Shielded picked: it is waited for, and the Dash wallet doesn't step in`, async ({ page }) => {
    await enter(page, who);
    await pick(page, "shielded");
    await pass(page, 5_000);
    await page.clock.resume();
    await waits(page, "shielded");
    await amount(page).press("Enter");
    await expect(page.getByRole("dialog")).toHaveCount(0);
    await answer(page);
    await pays(page, "shielded");
  });
}

for (const who of ["an address", "a contact"] as const)
  test(`${who}, more than the Dash wallet holds: not said to be too much before Shielded has answered`, async ({ page }) => {
    await enter(page, who);
    await dashWalletHolds(page, 1_000_000);
    await pass(page, 5_000);
    await page.clock.resume();
    await expect(from(page)).toHaveAttribute("data-source", "core");
    await expect(footer(page)).toContainText(SYNCING);
    await expect(review(page)).toBeDisabled();
    await expect(page.locator(".field-error:visible")).toHaveCount(0);
    await pick(page, "core");
    await expect(footer(page)).not.toContainText(SYNCING);
    await expect(review(page)).toBeDisabled();
  });

test("a username who publishes a Dash address alone is paid like an address: after three seconds, from the Dash wallet", async ({ page }) => {
  await enter(page, "a username", "", (id) => void (window.__dwFixture!.world.dashpay.tips![id].shielded = null));
  await pass(page, 2_800);
  await expect(review(page)).toBeDisabled();
  await pass(page, 400);
  await page.clock.resume();
  await expect(page.getByTestId("pay-recipient-note")).toContainText("at a public Dash address");
  await pays(page, "core");
});

test("an answer behind the open review changes nothing of it", async ({ page }) => {
  await enter(page, "an address");
  await pass(page, 5_000);
  await page.clock.resume();
  await pays(page, "core");
  await review(page).click();
  const dialog = page.getByRole("dialog", { name: "Confirm payment" });
  await expect(dialog).toContainText(AMOUNT);
  const said = await dialog.innerText();
  await answer(page);
  await page.waitForTimeout(700);
  expect(await dialog.innerText()).toBe(said);
  await page.keyboard.press("Escape");
  await pays(page, "auto");
});

test("three seconds answer nothing about payments under way to the address: Review waits until those are read", async ({ page }) => {
  await enter(page, "an address", "&hold=send_routes");
  await pass(page, 5_000);
  await page.clock.resume();
  await expect(from(page)).toHaveAttribute("data-source", "core");
  await expect(review(page)).toBeDisabled();
  await page.evaluate(() => window.__dwFixture!.release("send_routes"));
  await pays(page, "core");
});

test("nor about a contact: Review waits until their details are read", async ({ page }) => {
  await enter(page, "a contact", "&hold=dashpay_contact");
  await pass(page, 5_000);
  await page.clock.resume();
  await expect(review(page)).toBeDisabled();
  await page.evaluate(() => window.__dwFixture!.release("dashpay_contact"));
  await pays(page, "core");
});

test("a Shielded address, the Dash wallet picked: it is waited for too", async ({ page }) => {
  await enter(page, "a Shielded address");
  await pick(page, "core");
  await pass(page, 5_000);
  await page.clock.resume();
  await waits(page, "core");
  await answer(page);
  await pays(page, "core");
});

const OTHER = "yTsGq4wV8WySdQTYgGqmiUKMxb8RBr6wc6";
const field = (page: Page) => page.getByRole("combobox", { name: "Send to" });
/** Send with nobody entered, and the clock running. */
async function openSend(page: Page) {
  await page.clock.install();
  await page.goto(fixtureUrl("dashpay-registered", "light", "&hold=shielded_status"));
  await page.getByTestId("toolbar").waitFor();
  await page.getByTestId("sidebar-pay").click();
}

for (const source of ["core", "shielded"] as const)
  test(`a pick made for one address (${source}) decides nothing for the next`, async ({ page }) => {
    await openSend(page);
    await field(page).fill(PAYEE);
    await pick(page, source);
    await page.clock.fastForward(4_000);
    await expect(from(page)).toHaveAttribute("data-source", source);
    await page.getByTestId("pay-recipient-clear").click();
    await field(page).fill(OTHER);
    await page.clock.fastForward(4_000);
    await expect(from(page)).toHaveAttribute("data-source", "core");
    if (source === "shielded") {
      await amount(page).fill(AMOUNT);
      return pays(page, "core");
    }
    await answer(page);
    await expect(from(page)).toHaveAttribute("data-source", "auto");
  });

test("a balance picked before an address on another chain is no pick for the username entered next", async ({ page }) => {
  await openSend(page);
  await pick(page, "core");
  await field(page).fill("bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4");
  await expect(page.getByTestId("pay-external-footer")).toBeVisible();
  await page.getByTestId("pay-recipient-clear").click();
  await field(page).fill(WHO["a username"]);
  await expect(page.getByTestId("pay-scan")).toHaveText(SYNCING);
  await amount(page).fill(AMOUNT);
  await waits(page);
  await expect(page.getByTestId("pay-recipient-note")).toHaveCount(0);
});

test("chosen coins too small for the amount say so: Shielded's answer wouldn't help", async ({ page }) => {
  await openSend(page);
  await dashWalletHolds(page, 1_000_000);
  await openPaySection(page, "pay-more-options");
  await page.getByTestId("coin-choice-selected").check();
  await page.getByTestId("coin-table").locator("tbody input:enabled").first().check();
  await page.getByTestId("coins-done").click();
  await field(page).fill(PAYEE);
  await amount(page).fill("5");
  await page.clock.fastForward(4_000);
  await expect(review(page)).toBeDisabled();
  await expect(footer(page).getByTestId("pay-problem")).toBeVisible();
  await expect(footer(page)).not.toContainText(SYNCING);
});

test("with nothing in the Dash wallet, no other balance takes its place before Shielded has answered", async ({ page }) => {
  await openSend(page);
  await dashWalletHolds(page, 0);
  await field(page).fill(WHO["a contact"]);
  await page.clock.fastForward(4_000);
  await expect(from(page)).toHaveAttribute("data-source", "core");
  await amount(page).fill(AMOUNT);
  await expect(footer(page)).toContainText(SYNCING);
  await expect(review(page)).toBeDisabled();
});

test("Shielded picked asks for no quote before it has answered", async ({ page }) => {
  await enter(page, "an address");
  await pick(page, "shielded");
  await pass(page, 5_000);
  await page.clock.resume();
  await waits(page, "shielded");
  const quotes = () => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c.includes("quote")).length);
  expect(await quotes()).toBe(0);
  await answer(page);
  await pays(page, "shielded");
  expect(await quotes()).toBeGreaterThan(0);
});
