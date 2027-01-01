import { expect, test, type Page } from "@playwright/test";
import { IDENTITY } from "../src/fixture/dashpay";
import { fixtureUrl } from "./helpers";
import { dashWalletHolds, made, pick } from "./sendFunds";
import { PAYEE } from "./wallet";

// A balance picked while the username in the field is still being found is picked for them, as one picked afterwards is.
const user = (name: "mallory" | "bob") => `dashpay://user?id=${IDENTITY[name]}&username=${name}`;
const AMOUNT = "0.0125";
type Holding = { __find: () => void };

const field = (page: Page) => page.getByRole("combobox", { name: "Send to" });
const note = (page: Page) => page.getByTestId("pay-recipient-note");
const from = (page: Page) => page.getByTestId("pay-from");
const find = (page: Page) => page.evaluate(() => (window as unknown as Holding).__find());

async function open(page: Page, extra = "") {
  await page.goto(fixtureUrl("dashpay-registered", "light", extra));
  await page.getByTestId("toolbar").waitFor();
  await page.getByTestId("sidebar-pay").click();
}
/** `who` is entered and still being found, and `source` is picked. */
async function pickedEarly(page: Page, who: "mallory" | "bob", source: "core" | "shielded") {
  await page.evaluate(() => void ((window as unknown as Holding).__find = window.__dwFixture!.hold("dashpay_verify_scanned", undefined, true)));
  await field(page).fill(user(who));
  await pick(page, source);
  await expect(from(page)).toHaveAttribute("data-source", source);
  await expect(note(page)).toHaveCount(0);
}
async function paidAt(page: Page, address: RegExp, source: "core" | "shielded") {
  await expect(note(page)).toContainText(address);
  await page.getByTestId("pay-amount").fill(AMOUNT);
  await expect(page.getByTestId("pay-continue")).toBeEnabled();
  await expect(from(page)).toHaveAttribute("data-source", source);
  await page.waitForTimeout(700);
  await expect(note(page)).toContainText(address);
}

for (const reads of ["answer", "wait", "fail"] as const)
  test(`the Dash wallet picked while a username is found pays their Dash address: other reads ${reads}`, async ({ page }) => {
    await open(page, reads === "wait" ? "&hold=shielded_status" : "");
    if (reads === "fail") await page.evaluate(() => window.__dwFixture!.fail("earlier_payments", "feature"));
    await pickedEarly(page, "mallory", "core");
    await find(page);
    if (reads !== "fail") return paidAt(page, /at a public Dash address/, "core");
    await expect(note(page)).toContainText("at a public Dash address");
    await expect(from(page)).toHaveAttribute("data-source", "core");
  });

test("Shielded picked while a username is found pays them privately", async ({ page }) => {
  await open(page);
  await pickedEarly(page, "mallory", "shielded");
  await find(page);
  await paidAt(page, /privately in Shielded/, "shielded");
});

test("the Dash wallet picked while a contact is found pays them", async ({ page }) => {
  await open(page);
  await pickedEarly(page, "bob", "core");
  await find(page);
  await expect(page.getByTestId("pay-payee-name")).toBeVisible();
  await page.getByTestId("pay-amount").fill(AMOUNT);
  await expect(page.getByTestId("pay-continue")).toBeEnabled();
  await expect(from(page)).toHaveAttribute("data-source", "core");
});

for (const when of ["before they are found", "once they are found"] as const)
  test(`the pick goes with the username: another recipient entered ${when}`, async ({ page }) => {
    await open(page);
    await pickedEarly(page, "mallory", "core");
    if (when === "once they are found") {
      await find(page);
      await expect(note(page)).toContainText("at a public Dash address");
      await page.getByTestId("pay-recipient-clear").click();
    }
    await field(page).fill(PAYEE);
    await expect(from(page)).toHaveAttribute("data-source", "auto");
    if (when === "before they are found") await find(page);
    await page.getByTestId("pay-amount").fill(AMOUNT);
    await expect(page.getByTestId("pay-continue")).toBeEnabled();
    await expect(from(page)).toHaveAttribute("data-source", "auto");
  });

// The page changes several times as a username is found: the pick stands at each of them.
for (let change = 1; change <= 6; change++)
  test(`the Dash wallet picked just as a username is found pays their Dash address: change ${change}`, async ({ page }) => {
    await open(page);
    await dashWalletHolds(page, 500_000_000);
    await expect(page.getByTestId("pay-from-core")).toBeVisible();
    await page.waitForTimeout(300);
    await page.evaluate((change) => {
      let seen = 0;
      const looks = new MutationObserver(() => {
        const typed = document.querySelector<HTMLInputElement>('[data-testid="pay-address"]')?.value || document.querySelector('[data-testid="pay-payee-name"]');
        if (!typed || ++seen < change) return;
        looks.disconnect();
        document.querySelector<HTMLInputElement>('[data-testid="pay-from-core"] input')!.click();
      });
      looks.observe(document.body, { subtree: true, childList: true, attributes: true, characterData: true });
    }, change);
    await field(page).fill(user("mallory"));
    await paidAt(page, /at a public Dash address/, "core");
    await page.getByTestId("pay-continue").click();
    await page.getByTestId("pay-confirm-passphrase").fill("demo");
    await page.getByTestId("pay-confirm-send").click();
    await expect(page.getByTestId("pay-result-sent")).toBeVisible();
    expect(await made(page, ["draft_broadcast", "shield_payment", "shielded_send", "unshield_to_core"])).toEqual(["draft_broadcast"]);
  });
