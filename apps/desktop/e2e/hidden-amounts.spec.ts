import { hiddenForms } from "./hiddenForms";
import { hiddenRefusals } from "./hiddenRefusals";
import { expect, test, type Locator, type Page } from "@playwright/test";
import { FIXTURE_PASSPHRASE } from "../src/fixture/scenarios";
import { shieldAsksForFinish } from "./dashpay";
import { authorize, fixtureUrl, openTransfer, trackPageErrors } from "./helpers";
import { amountsInClear, FEE_IN_CLEAR, hold, release } from "./transfer";

// Discreet mode (DASHPAY DP1-10, D7) hides what the wallet holds: no form, refusal or result gives a balance
// away, and nothing asks to approve a hidden amount.

const MASK = "#.##";
const CLEAR = /\d+\.\d+ tDASH/;
const PLATFORM_PAYEE = "tdash1kq7r3m9x2v5c8n4z6w0e2t4y6u8p0s2a4d6f8h";

async function openHidden(page: Page, scenario: string, route?: string) {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl(scenario, "light"));
  await page.getByTestId("toolbar").waitFor();
  await toggle(page);
  await expect(page.getByTestId("hero-amount")).toContainText(MASK);
  if (route) await page.evaluate((r) => window.__dwFixture!.shellCommand({ kind: "navigate", route: r as never }), route);
  return errors;
}

/** The menu's and the tray's Discreet Mode, which work over an open sheet. */
const toggle = (page: Page) => page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "toggleDiscreet" }));

async function clear(at: Locator) {
  await expect(at).toHaveText(CLEAR);
  await expect(at).not.toContainText(MASK);
}

/** Presses `go` and reads what the passphrase step names, then gives the passphrase. */
async function approves(page: Page, go: Locator) {
  await go.click();
  await expect(page.getByTestId("grant-sheet")).toBeVisible();
  const said = await page.getByTestId("grant-sheet").innerText();
  await authorize(page, "pending", FIXTURE_PASSPHRASE);
  return said;
}

test("typing over Max's hidden amount shows no figure of Max's while the new amount is read", async ({ page }) => {
  const errors = await openHidden(page, "funded");
  for (const [route, digit] of [["coreToShielded", "7"], ["shieldedToCore", "8"], ["platformToShielded", "9"]] as const) {
    await openTransfer(page, route);
    await page.getByTestId("transfer-max").click();
    await expect(page.getByTestId("transfer-amount")).toHaveValue(/^[#.,]+$/);
    await expect(page.getByTestId("transfer-continue")).toBeEnabled();
    await hold(page, "parse_amount");
    await page.getByTestId("transfer-amount").press(digit);
    await expect(page.getByTestId("transfer-amount")).toHaveValue(digit);
    expect(await amountsInClear(page), route).toEqual([]);
    await release(page);
    await page.getByTestId("transfer-cancel").click();
    await expect(page.getByTestId("transfer-sheet")).toHaveCount(0);
  }
  expect(errors).toEqual([]);
});

test("hiding balances over an open Transfer hides Max's amount and what arrives, on every route", async ({ page }) => {
  await page.goto(fixtureUrl("coinjoin-enabled", "light"));
  await page.getByTestId("toolbar").waitFor();
  for (const route of ["coreToMixing", "coreToShielded", "coreToPlatform", "shieldedToPlatform"] as const) {
    const amount = page.getByTestId(route === "coreToMixing" ? "mix-amount-amount" : "transfer-amount");
    await openTransfer(page, route);
    await page.getByTestId(route === "coreToMixing" ? "mix-amount-max" : "transfer-max").click();
    await expect(amount).toHaveValue(/\d/);
    await expect(page.getByTestId("transfer-to")).toContainText(/\+\d/);
    await toggle(page);
    await expect(amount).toHaveValue(/^[#.,]+$/);
    await expect(page.getByTestId("transfer-to")).toContainText(`+${MASK}`);
    expect(await amountsInClear(page, FEE_IN_CLEAR), route).toEqual([]);
    await amount.press("End");
    await amount.press("Backspace");
    await expect(amount).toHaveValue("");
    await toggle(page);
    await page.getByTestId("transfer-sheet").getByRole("button", { name: "Close", exact: true }).click();
    await expect(page.getByTestId("transfer-sheet")).toHaveCount(0);
  }
});

test("a move of mixed coins that went in part says what moved, not what is left", async ({ page }) => {
  await openHidden(page, "coinjoin-move-partial", "coinJoin");
  await page.getByTestId("coinjoin-move-open").click();
  await clear(page.getByTestId("move-mixed-total"));
  await authorize(page, page.getByTestId("move-mixed-confirm"));
  await expect(page.getByTestId("move-mixed-body")).toHaveAttribute("data-outcome", "partial");
  await expect(page.getByTestId("move-mixed-outcome-text")).toHaveText(/^\d[\d.]* tDASH is on its way.*fee \d[^#]*#\.## didn't move/);
});

test("returning CoinJoin's coins to the Dash wallet shows and names what it approves", async ({ page }) => {
  await openHidden(page, "coinjoin-held", "coinJoin");
  await page.getByTestId("coinjoin-return-open").click();
  for (const row of ["amount", "fee", "receive"]) await clear(page.getByTestId(`return-to-core-${row}`));
  await expect(page.getByTestId("return-to-core-plan")).toHaveAttribute("data-step-summary", CLEAR);
  await authorize(page, page.getByTestId("return-to-core-confirm"));
  await expect(page.getByTestId("return-to-core-outcome-text")).toHaveText(CLEAR);
});

test("paying a contact from Shielded or Platform shows and names what it approves", async ({ page }) => {
  for (const from of ["shielded", "platform"]) {
    await openHidden(page, "dashpay-registered", "pay");
    await page.getByTestId("pay-contacts").click();
    await page.getByTestId("pay-frequent-chip").first().click();
    await page.getByTestId(`pay-from-${from}`).locator("input").check();
    await page.getByTestId("pay-amount").fill("0.1");
    await expect(page.getByTestId("pay-continue")).toBeEnabled();
    await page.getByTestId("pay-continue").click();
    await expect(page.getByTestId("pay-balance-confirm")).toContainText("Send 0.10 tDASH to Bob Builder");
    await expect(page.getByTestId("pay-balance-body")).not.toContainText("#");
    await expect(page.getByTestId("pay-balance-payee")).toHaveAttribute("data-step-summary", "Send 0.10 tDASH");
  }
});

test("a payment to a Platform address shows and names what it approves, and its result", async ({ page }) => {
  await openHidden(page, "funded", "pay");
  await page.getByTestId("pay-address").fill(PLATFORM_PAYEE);
  await page.getByTestId("pay-amount").fill("0.01");
  await expect(page.getByTestId("pay-continue")).toBeEnabled();
  await page.getByTestId("pay-continue").click();
  await expect(page.getByTestId("platform-send-confirm-amount")).toHaveText("0.01 tDASH");
  await expect(page.getByTestId("platform-send-confirm-total")).toHaveText("0.010715 tDASH");
  await expect(page.getByTestId("platform-send-confirm")).toHaveAttribute("data-step-summary", "Send 0.01 tDASH");
  await authorize(page, page.getByTestId("platform-send-go"));
  await expect(page.getByTestId("platform-send-outcome-text")).toContainText("About 0.010065 tDASH left your Platform balance");
});

test("withdrawing the DashPay balance shows its review and result, not the balance after it", async ({ page }) => {
  await openHidden(page, "dashpay-registered", "profile");
  await page.getByTestId("profile-withdraw").click();
  await page.getByTestId("withdraw-other").click();
  await page.getByTestId("withdraw-amount").fill("0.5");
  await page.getByTestId("withdraw-next").click();
  await expect(page.getByTestId("withdraw-quote-total")).toHaveText("0.504 tDASH");
  await expect(page.getByTestId("withdraw-quote-duffs")).toHaveText("0.4999981 tDASH");
  await authorize(page, page.getByTestId("withdraw-go"));
  await expect(page.getByTestId("withdraw-outcome-text")).toContainText("0.4999981 tDASH is on its way");
  await page.getByTestId("withdraw-details").getByText("Details", { exact: true }).click();
  await expect(page.getByTestId("withdraw-details")).toContainText(`Your DashPay balance is ${MASK}.`);
});

test("a balance with something to finish opens without its figure, and Finish names what it approves", async ({ page }) => {
  await openHidden(page, "two-step-ready");
  await expect(page.getByTestId("breakdown-platform")).not.toHaveAttribute("role");
  await page.getByTestId("breakdown-core").click();
  const sheet = page.getByTestId("balance-info-sheet");
  await expect(sheet.getByTestId("balance-info-exact")).toHaveCount(0);
  await expect(sheet.getByTestId("route-finish-row")).toContainText(MASK);
  await expect(sheet).not.toContainText(CLEAR);
  expect(await approves(page, sheet.getByTestId("route-finish"))).toMatch(CLEAR);
  await expect(sheet).toHaveCount(0);
});

test("a move into Shielded that waits for the user is finished from its hidden balance", async ({ page }) => {
  await openHidden(page, "funded");
  await expect(page.getByTestId("breakdown-shielded")).not.toHaveAttribute("role");
  await shieldAsksForFinish(page);
  await expect(page.getByTestId("breakdown-shielded")).toHaveAttribute("role", "button");
  await page.getByTestId("breakdown-shielded").click();
  const sheet = page.getByTestId("balance-info-sheet");
  await expect(sheet.getByTestId("balance-info-exact")).toHaveCount(0);
  await expect(sheet).not.toContainText(CLEAR);
  await authorize(page, sheet.getByTestId("pending-finish"));
  await expect(page.getByTestId("shielded-outcome-title")).toBeVisible();
});

test("a refused Resume mixing says why with balances hidden", async ({ page }) => {
  await openHidden(page, "coinjoin-resume");
  await page.evaluate(() => {
    const { world } = window.__dwFixture!;
    world.coinjoin.sweeping = [world.wallets[0].summary.walletId];
  });
  await page.getByTestId("breakdown-mixing-resume").click();
  await expect(page.getByTestId("balance-info-resume-problem")).toHaveText("Wait for the move of your mixed coins to finish, then start mixing.");
  await expect(page.getByTestId("balance-info-exact")).toHaveCount(0);
});

test("recovering a restored transfer asks with its amount", async ({ page }) => {
  await openHidden(page, "recovery-recoverable");
  await expect(page.getByTestId("restored-recoverable")).toContainText(MASK);
  await page.getByTestId("restored-recoverable-action").click();
  await expect(page.getByTestId("recover-confirm-text")).toContainText("Move the 0.30 tDASH left");
  await page.getByTestId("recover-confirm-cancel").click();
  await openHidden(page, "recovery-one");
  await page.getByTestId("breakdown-shielded").click();
  await page.getByTestId("unfinished-finish").click();
  await expect(page.getByTestId("restore-destination")).toContainText("0.50 tDASH");
});

test("Finish in Unfinished transfers with balances hidden names the transfer in its own step", async ({ page }) => {
  await page.addInitScript(() => {
    let fixture: typeof window.__dwFixture;
    Object.defineProperty(window, "__dwFixture", {
      configurable: true,
      get: () => fixture,
      set: (f: NonNullable<typeof window.__dwFixture>) => {
        const r = f.world.pending.recovery;
        r.locks.push({ ...r.locks[0], txid: "ab".repeat(32), duffs: 25_000_000 });
        fixture = f;
      },
    });
  });
  await openHidden(page, "paddr-recovery-restored");
  await page.getByTestId("breakdown-platform").click();
  await page.getByTestId("balance-info-sheet").getByTestId("unfinished-details").click();
  const rows = page.getByTestId("unfinished-row");
  await expect(rows.first()).toContainText(MASK);
  await expect(page.getByTestId("unfinished-sheet")).not.toContainText(CLEAR);
  await rows.last().getByTestId("unfinished-row-finish").click();
  await expect(page.getByTestId("grant-sheet-summary")).toHaveText("Finish this transfer of 0.25 tDASH");
});

test("hiding balances closes an open balance that only says its figure", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("breakdown-core").click();
  await expect(page.getByTestId("balance-info-exact")).toBeVisible();
  await toggle(page);
  await expect(page.getByTestId("balance-info-sheet")).toHaveCount(0);
  await toggle(page);
  await expect(page.getByTestId("hero-amount")).not.toContainText(MASK);
  await expect(page.getByTestId("balance-info-sheet")).toHaveCount(0);
});

hiddenRefusals(test, false);
hiddenForms(test, false);
