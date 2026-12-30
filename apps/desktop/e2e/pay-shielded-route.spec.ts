import { expect, test, type Page } from "@playwright/test";
import { authorize, fixtureUrl, sendFromDash } from "./helpers";

// Pay ▸ From Shielded: a Shielded address in Pay to is paid from the Shielded balance in Pay's own
// form (#1959), and a Dash address is paid from it when Shielded is picked in From. Review opens the
// Shielded confirm; there is no separate window.

const SHIELDED_ADDRESS = "tdash1zq0k8yv6m2e3x9n4c5w7a8s0d2f4g6h8j0k2l4m6n8p0q2r4s6t8u0v2w4x6y8z0a2c4e6g8j0m2";
const DASH_ADDRESS = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";

async function payTo(page: Page, scenario: string, address: string, amount = "") {
  await page.goto(fixtureUrl(scenario, "light"));
  await page.getByTestId("hero-amount").waitFor();
  await page.getByTestId("sidebar-pay").click();
  if (amount) await page.getByTestId("pay-amount").fill(amount);
  await page.getByTestId("pay-address").fill(address);
  // The recipient is checked first: until then the footer asks for it.
  await expect(page.getByText("Checking recipient…")).toHaveCount(0);
}

/** The text that describes `testId` (a disabled button's reason). */
async function reasonOf(page: Page, testId: string) {
  const button = page.getByTestId(testId);
  await expect(button).toBeDisabled();
  const id = await button.getAttribute("aria-describedby");
  expect(id, `${testId} is described`).toBeTruthy();
  return (await page.locator(`[id="${id}"]`).textContent())!.trim();
}

test.describe("a Shielded address in Pay to", () => {
  test("is paid from Shielded in Pay's own form, with the amount typed and a memo field", async ({ page }) => {
    await payTo(page, "funded", SHIELDED_ADDRESS, "0.2");
    const field = page.getByTestId("pay-address-form").locator(".form-field").first();
    await expect(field.locator(".field-hint")).toHaveText("This is a Shielded address.");
    await expect(field.locator(".field-error")).toHaveCount(0);
    await expect(page.getByTestId("pay-address")).toHaveAttribute("aria-invalid", "false");
    await expect(page.getByText(/cannot send to shielded addresses/)).toHaveCount(0);
    await expect(page.getByTestId("pay-from-auto").getByRole("radio")).toBeChecked();
    await expect(page.getByTestId("pay-from-auto-detail")).toHaveText("Comes from your Shielded balance.");
    await expect(page.getByTestId("pay-from-shielded-balance")).toHaveText("1.25 tDASH");
    await expect(page.getByTestId("pay-amount")).toHaveValue("0.2");
    await expect(page.getByTestId("pay-max")).toBeVisible();
    await expect(page.getByTestId("pay-shielded-memo")).toBeVisible();
    await expect(page.getByText("Up to 32 bytes. DashPay Desktop doesn't show incoming memos.")).toBeVisible();
    // Nothing of a Core payment, and no second window or link.
    await expect(page.getByTestId("pay-add-note-toggle")).toHaveCount(0);
    await expect(page.getByTestId("pay-more-options-toggle")).toHaveCount(0);
    await expect(page.getByTestId("pay-add-recipient")).toHaveCount(0);
    await expect(page.getByTestId("shielded-send")).toHaveCount(0);
    await expect(page.getByTestId("pay-shielded-route")).toHaveCount(0);
    await expect(page.getByText("Send from Shielded")).toHaveCount(0);
  });

  test("the footer reads the fee, and Review opens the confirm with the address and amount (#1720)", async ({ page }) => {
    await payTo(page, "funded", SHIELDED_ADDRESS, "0.2");
    await expect(page.getByTestId("pay-fee-line")).toBeVisible();
    await expect(page.getByTestId("pay-continue")).toBeEnabled();
    await page.getByTestId("pay-continue").click();
    const sheet = page.getByTestId("shielded-sheet");
    await expect(sheet).toBeVisible();
    await expect(sheet.getByRole("heading", { name: "Send from Shielded" })).toBeVisible();
    await expect(page.getByTestId("shielded-quote-to")).toHaveText(SHIELDED_ADDRESS);
    await expect(page.getByTestId("shielded-quote-amount")).toContainText("0.2");
    // Back is Pay's form again, as it was.
    await page.getByTestId("shielded-back").click();
    await expect(sheet).toHaveCount(0);
    await expect(page.getByTestId("pay-address")).toHaveValue(SHIELDED_ADDRESS);
    await expect(page.getByTestId("pay-amount")).toHaveValue("0.2");
  });

  test("keeps an x between digits as typed in Pay to and on the confirm", async ({ page }) => {
    const ligatures = (testId: string) => page.getByTestId(testId).evaluate((el) => getComputedStyle(el).fontVariantLigatures);
    await payTo(page, "funded", SHIELDED_ADDRESS, "0.2");
    expect(await ligatures("pay-address")).toContain("no-contextual");
    await page.getByTestId("pay-continue").click();
    await expect(page.getByTestId("shielded-quote-to")).toHaveText(SHIELDED_ADDRESS);
    await expect(page.getByTestId("shielded-quote-to").getByRole("button", { name: "Copy address" })).toBeVisible();
    expect(await ligatures("shielded-quote-to")).toContain("no-contextual");
  });

  test("sends the memo with the payment, and holds Review while it is too long", async ({ page }) => {
    await payTo(page, "funded", SHIELDED_ADDRESS, "0.2");
    const memo = page.getByTestId("pay-shielded-memo");
    await memo.fill("x".repeat(33));
    await expect(memo).toHaveAttribute("aria-invalid", "true");
    await expect.poll(() => reasonOf(page, "pay-continue")).toBe("The memo is too long.");
    await memo.fill("Lunch");
    await expect(page.getByTestId("pay-continue")).toBeEnabled();
    await page.getByTestId("pay-continue").click();
    await expect(page.getByTestId("shielded-quote-memo")).toHaveText("Lunch");
    await authorize(page, page.getByTestId("shielded-go"));
    await expect(page.getByTestId("shielded-outcome-title")).toHaveText("Sent");
    await expect.poll(() => page.evaluate(() => window.__dwFixture!.world.pending.shielded!.activity[0])).toMatchObject({ kind: "sent", counterparty: SHIELDED_ADDRESS, memo: "Lunch" });
    // A sent payment clears the form once its result is seen.
    await page.getByTestId("shielded-done").click();
    await expect(page.getByTestId("pay-address")).toHaveValue("");
    await expect(page.getByTestId("pay-amount")).toHaveValue("");
  });

  test("as an added recipient, says to pay it on its own from the Shielded balance", async ({ page }) => {
    await payTo(page, "funded", DASH_ADDRESS);
    await page.getByTestId("pay-add-recipient").click();
    await page.getByTestId("pay-more-2-address").fill(SHIELDED_ADDRESS);
    await expect(page.getByTestId("pay-more-2").locator(".field-error").first()).toHaveText("A shielded address can't be one of several recipients. Send to it on its own.");
  });

  test("still says it cannot be paid when Shielded is not on", async ({ page }) => {
    await payTo(page, "shielded-inactive", SHIELDED_ADDRESS);
    const field = page.getByTestId("pay-address-form").locator(".form-field").first();
    await expect(field.locator(".field-error")).toHaveText("This is a shielded address. This wallet cannot send to shielded addresses yet.");
    await expect(page.getByTestId("pay-shielded-memo")).toHaveCount(0);
  });

  test("Review waits, and says why, while Shielded syncs", async ({ page }) => {
    await payTo(page, "shielded-syncing", SHIELDED_ADDRESS, "0.2");
    await expect.poll(() => reasonOf(page, "pay-continue")).toBe("Shielded is still syncing. Try again when it finishes.");
  });

  // MG: when the vault's lock or a watch-only wallet holds the account, the line names it.
  for (const [scenario, line] of [
    ["shielded-locked", "Unlock the wallet to sync Shielded, then try again."],
    ["shielded-mixing-only", "Unlock the wallet fully to sync Shielded, then try again."],
    ["shielded-watch-only", "Shielded isn't available in a watch-only wallet."],
  ])
    test(`Review waits, and names the cause, in ${scenario}`, async ({ page }) => {
      await payTo(page, scenario, SHIELDED_ADDRESS, "0.2");
      await expect.poll(() => reasonOf(page, "pay-continue")).toBe(line);
    });
});

test.describe("a Dash address paid from Shielded", () => {
  test("pays through a wallet address through the same Review and Confirm, with no memo field", async ({ page }) => {
    await payTo(page, "funded", DASH_ADDRESS, "0.5");
    await page.getByTestId("pay-from-shielded").getByRole("radio").check();
    await expect(page.getByTestId("pay-from-shielded").getByRole("radio")).toBeChecked();
    await expect(page.getByTestId("pay-shielded-memo")).toHaveCount(0);
    await expect(page.getByTestId("pay-fee-line")).toBeVisible();
    await expect(page.getByTestId("pay-route-warning")).toHaveCount(0);
    await page.getByTestId("pay-continue").click();
    await expect(page.getByTestId("pay-route-confirm-to")).toHaveText(DASH_ADDRESS);
    await authorize(page, page.getByTestId("pay-route-go"));
    await expect(page.getByTestId("pay-route-progress")).toHaveAttribute("data-state", "sent");
    const withdrawal = await page.evaluate(() => window.__dwFixture!.world.pending.shielded!.activity[0]);
    expect(withdrawal.kind).toBe("withdrawal");
    expect(withdrawal.counterparty).not.toBe(DASH_ADDRESS);
  });

  test("pays several recipients in one payment, and asks for each before Review", async ({ page }) => {
    await payTo(page, "funded", DASH_ADDRESS, "0.5");
    await page.getByTestId("pay-from-shielded").getByRole("radio").check();
    await page.getByTestId("pay-add-recipient").click();
    await expect(page.getByTestId("pay-more-2")).toBeVisible();
    await expect(page.getByTestId("pay-continue")).toBeDisabled();
    await page.getByTestId("pay-more-2-address").fill("yTsGq4wV8WySdQTYgGqmiUKMxb8RBr6wc6");
    await page.getByTestId("pay-more-2-amount").fill("0.2");
    await page.getByTestId("pay-continue").click();
    await expect(page.getByTestId("pay-confirm-from-shielded")).toHaveText("Shielded balance");
    await expect(page.getByTestId("pay-confirm-from-core")).toHaveCount(0);
    await expect(page.getByTestId("pay-confirm-recipient-1")).toContainText("0.20");
    await page.getByTestId("pay-confirm-cancel").click();
    await page.getByTestId("pay-more-2-remove").click();
    await expect(page.getByTestId("pay-continue")).toBeEnabled();
  });

  test("a Dash wallet payment closed while it sends keeps its source: Shielded can't pay the same address meanwhile", async ({ page }) => {
    await payTo(page, "funded", DASH_ADDRESS, "0.5");
    await sendFromDash(page);
    await page.getByTestId("pay-continue").click();
    const sheet = page.getByTestId("pay-confirm");
    await expect(sheet).toBeVisible();
    const release = await page.evaluateHandle(() => window.__dwFixture!.hold("draft_broadcast"));
    await page.getByTestId("pay-confirm-passphrase").fill("demo");
    await page.getByTestId("pay-confirm-send").click();
    await expect.poll(() => page.evaluate(() => window.__dwFixture!.calls.includes("draft_broadcast"))).toBe(true);
    await sheet.getByRole("button", { name: "Close", exact: true }).click();
    await expect(page.getByRole("dialog")).toHaveCount(0);
    await expect(page.getByTestId("pay-from-shielded").getByRole("radio")).toBeDisabled();
    await expect(page.getByTestId("pay-from-shielded").getByRole("radio")).not.toBeChecked();
    await release.evaluate((resume) => resume());
    await expect(page.getByTestId("pay-address")).toHaveValue("");
    await expect(page.getByTestId("pay-from-shielded").getByRole("radio")).toBeEnabled();
  });

  test("a Platform address picked from Shielded says to move to Platform first, and opens that move", async ({ page }) => {
    await payTo(page, "funded", "tdash1kq7r3m9x2v5c8n4z6w0e2t4y6u8p0s2a4d6f8h");
    await page.getByTestId("pay-from-shielded").getByRole("radio").check();
    await expect(page.getByTestId("pay-from-shielded").getByRole("radio")).toBeChecked();
    await expect(page.getByTestId("pay-from-shielded-reason")).toHaveText("Shielded balance can't send to a Platform address directly. Move funds to your Platform balance, then send from there.");
    await page.getByTestId("pay-from-shielded-next").click();
    await expect(page.getByTestId("transfer-sheet")).toBeVisible();
  });
});
