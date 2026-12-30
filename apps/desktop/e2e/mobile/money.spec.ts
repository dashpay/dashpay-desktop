import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { expect, test, type Page, type TestInfo } from "./base";
import { fontsReady, trackPageErrors, type Theme, sendFromDash } from "../helpers";
import { confirmSend, fromMore, horizontalOverflow, openPhone } from "./phone";

// The money flows on a phone: Send (one recipient field with Paste and Scan, suggestions on focus,
// the amount keypad, From and Options as sheets, one confirm, the sent state), the full-screen
// scanner, Receive with Share and Request an amount, Transfer and paying a contact.
// DW_MONEY_SHOTS=<dir> writes <dir>/<theme>/NN-name.png from one project (DW_SHOT_PROJECT).

const ADDRESS = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";
const SHOTS = process.env.DW_MONEY_SHOTS;

/** The phone's clipboard and share sheet, as a native shell gives them; `clip` is what Paste reads. */
async function phoneApis(page: Page, clip = "") {
  await page.addInitScript((text) => {
    const w = window as unknown as { __clip: string; __shared: unknown[] };
    w.__clip = text;
    w.__shared = [];
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: { readText: async () => w.__clip, writeText: async (t: string) => void (w.__clip = t) },
    });
    navigator.share = async (data) => void w.__shared.push(data);
  }, clip);
}

async function shot(page: Page, info: TestInfo, theme: Theme, name: string) {
  if (!SHOTS || info.project.name !== (process.env.DW_SHOT_PROJECT ?? "iphone-webkit")) return;
  await fontsReady(page);
  // Every finite animation ends; a spinner (Transfer's Max) never does.
  await page.evaluate(() => Promise.all(document.getAnimations().filter((a) => a.effect?.getTiming().iterations !== Infinity).map((a) => a.finished.catch(() => undefined))));
  const dir = join(SHOTS, theme);
  mkdirSync(dir, { recursive: true });
  await page.screenshot({ path: join(dir, `${name}.png`), animations: "disabled", caret: "hide" });
}

async function openSend(page: Page, scenario = "dashpay-registered", theme: Theme = "light", clip = "") {
  await phoneApis(page, clip);
  await openPhone(page, scenario, theme);
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await expect(page.getByTestId("compact-title")).toHaveText("Send");
}

async function key(page: Page, keys: string) {
  for (const k of keys) await page.getByTestId(`amount-key-${k === "." ? "point" : k === "<" ? "delete" : k}`).tap();
}

async function filled(page: Page) {
  await page.getByTestId("pay-address").fill(ADDRESS);
  // A recipient docks the keypad on the amount by itself.
  await expect(page.getByTestId("amount-keypad")).toBeVisible();
  await expect(page.getByTestId("pay-amount")).toBeFocused();
  await sendFromDash(page);
  await page.getByTestId("pay-amount").tap();
  await key(page, "0.25");
  await page.getByTestId("pay-fee-line").waitFor();
  await expect(page.getByTestId("pay-continue")).toBeEnabled();
}

for (const theme of ["light", "dark"] as Theme[]) {
  test.describe(theme, () => {
    test("send: one field with Paste and Scan; the desktop's sources stay off the phone", async ({ page }, info) => {
      const errors = trackPageErrors(page);
      await openSend(page, "dashpay-registered", theme);
      await expect(page.getByTestId("pay-paste")).toBeVisible();
      await expect(page.getByTestId("pay-scan-open")).toBeVisible();
      for (const id of ["pay-contacts", "pay-address-book", "pay-myself", "pay-scan-screen", "pay-scan-image", "pay-subtract-fee"]) await expect(page.getByTestId(id)).toBeHidden();
      await expect(page.getByTestId("pay-from-fold")).toContainText("Any balance");
      await expect(page.getByTestId("pay-options-fold")).toBeVisible();
      const scan = (await page.getByTestId("pay-scan-open").boundingBox())!;
      expect(Math.min(scan.width, scan.height)).toBeGreaterThanOrEqual(44);
      expect(await horizontalOverflow(page)).toEqual([]);
      await shot(page, info, theme, "01-send");
      expect(errors).toEqual([]);
    });

    test("send: focus offers Address book, Myself and recent contacts", async ({ page }, info) => {
      await openSend(page, "dashpay-registered", theme);
      await page.getByTestId("pay-address").tap();
      await expect(page.getByTestId("pay-shortcut-address-book")).toBeVisible();
      await expect(page.getByTestId("pay-shortcut-myself")).toBeVisible();
      await expect(page.getByTestId("pay-frequent")).toBeVisible();
      await shot(page, info, theme, "02-send-suggestions");
      await page.getByTestId("pay-shortcut-myself").tap();
      await expect(page.getByTestId("transfer-sheet")).toBeVisible();
    });

    test("send: the keypad types the amount and Review stays above it", async ({ page }, info) => {
      await openSend(page, "dashpay-registered", theme);
      await page.getByTestId("pay-address").fill(ADDRESS);
      const amount = page.getByTestId("pay-amount");
      await expect(page.getByTestId("amount-keypad")).toBeVisible();
      await expect(amount).toBeFocused();
      await sendFromDash(page);
      await amount.tap();
      await expect(amount).toHaveAttribute("inputmode", "none");
      await key(page, "0.255<");
      await expect(amount).toHaveValue("0.25");
      await page.getByTestId("pay-fee-line").waitFor();
      const review = (await page.getByTestId("pay-continue").boundingBox())!;
      const pad = (await page.getByTestId("amount-keypad").boundingBox())!;
      expect(review.y + review.height).toBeLessThanOrEqual(pad.y + 1);
      expect(await horizontalOverflow(page)).toEqual([]);
      await shot(page, info, theme, "03-send-keypad");
      await page.getByTestId("compact-title").tap();
      await expect(page.getByTestId("amount-keypad")).toHaveCount(0);
      await shot(page, info, theme, "04-send-filled");
    });

    test("send: From is one row that opens the balances in a sheet", async ({ page }, info) => {
      await openSend(page, "dashpay-registered", theme);
      await page.getByTestId("pay-address").fill(ADDRESS);
      await page.getByTestId("pay-from-fold").tap();
      await expect(page.getByTestId("pay-from-fold-sheet")).toBeVisible();
      await shot(page, info, theme, "05-from-sheet");
      await page.getByTestId("pay-from-shielded").tap();
      await expect(page.getByTestId("pay-from-fold-sheet")).toHaveCount(0);
      await expect(page.getByTestId("pay-from-value")).toContainText("Shielded");
    });

    test("send: Options holds subtract fee, the note, more recipients and Advanced", async ({ page }, info) => {
      await openSend(page, "dashpay-registered", theme);
      await page.getByTestId("pay-options-fold").tap();
      const sheet = page.getByTestId("pay-options-fold-sheet");
      await expect(sheet.getByTestId("pay-add-note-toggle")).toBeVisible();
      await expect(sheet.getByTestId("pay-add-recipient")).toBeVisible();
      await expect(sheet.getByTestId("pay-more-options-toggle")).toBeVisible();
      await sheet.getByTestId("pay-options-subtract-fee").check();
      await shot(page, info, theme, "06-options");
      await page.goBack();
      await expect(sheet).toHaveCount(0);
      await expect(page.getByTestId("pay-options-fold")).toContainText("Fee from amount");
    });

    test("send: review states the full address, fee and total with one confirm; sent names the recipient", async ({ page }, info) => {
      const errors = trackPageErrors(page);
      await openSend(page, "dashpay-registered", theme);
      await filled(page);
      await page.getByTestId("pay-continue").tap();
      await expect(page.getByTestId("pay-confirm-address")).toContainText(ADDRESS);
      await expect(page.getByTestId("pay-confirm-fee")).toBeVisible();
      await expect(page.getByTestId("pay-confirm-total")).toBeVisible();
      await expect(page.getByTestId("pay-confirm-cancel")).toBeHidden();
      await expect(page.getByTestId("pay-confirm-unsigned")).toBeHidden();
      await shot(page, info, theme, "07-review");
      await confirmSend(page);
      await expect(page.getByTestId("pay-result-sent")).toBeVisible();
      await expect(page.getByTestId("pay-result-to")).toHaveText(`To ${ADDRESS.slice(0, 8)}…${ADDRESS.slice(-7)}`);
      await shot(page, info, theme, "08-sent");
      await page.getByTestId("pay-result-view").tap();
      await expect(page.getByTestId("page-activity")).toBeVisible();
      expect(errors).toEqual([]);
    });

    test("send: Paste fills a payment link's address and amount", async ({ page }) => {
      await openSend(page, "dashpay-registered", theme, `dash:${ADDRESS}?amount=0.1&label=Coffee`);
      await page.getByTestId("pay-paste").tap();
      await expect(page.getByTestId("pay-recipient-chip")).toBeVisible();
      await expect(page.getByTestId("pay-amount")).toHaveValue(/^0\.10*$/);
    });

    test("send: a link's label shows in Options ▸ Note, where it can be cleared", async ({ page }) => {
      await openSend(page, "dashpay-registered", theme, `dash:${ADDRESS}?amount=0.1&label=Coffee`);
      await page.getByTestId("pay-paste").tap();
      await expect(page.getByTestId("pay-recipient-chip")).toBeVisible();
      await page.getByTestId("pay-options-fold").tap();
      const row = page.getByTestId("pay-add-note-toggle");
      await expect(row).toContainText("Coffee");
      await row.tap();
      const label = page.getByTestId("pay-add-note").getByTestId("pay-label");
      await expect(label).toHaveValue("Coffee");
      await label.fill("");
      await expect(label).toBeVisible();
      await page.getByTestId("pay-add-note-done").tap();
      await expect(row).not.toContainText("Coffee");
    });

    test("scan: a full-screen scanner over the page; back returns to it", async ({ page }, info) => {
      await phoneApis(page);
      await openPhone(page, "funded", theme);
      await page.getByTestId("tab-money").tap();
      await page.getByTestId("money-scan").tap();
      const scanner = page.getByTestId("scan-screen");
      await expect(scanner).toBeVisible();
      await expect(page.getByTestId("scan-screen-paste")).toBeVisible();
      await expect(page.getByTestId("scan-screen-image")).toBeVisible();
      expect(await horizontalOverflow(page)).toEqual([]);
      await shot(page, info, theme, "09-scanner");
      await page.goBack();
      await expect(scanner).toHaveCount(0);
      await expect(page.getByTestId("page-home")).toBeVisible();
    });

    test("scan: a payment link with an amount goes straight to its review", async ({ page }, info) => {
      await phoneApis(page, `dash:${ADDRESS}?amount=0.1&label=Coffee`);
      await openPhone(page, "funded", theme);
      await page.getByTestId("tab-money").tap();
      await page.getByTestId("money-scan").tap();
      await page.getByTestId("scan-screen-paste").tap();
      await expect(page.getByTestId("scan-screen")).toHaveCount(0);
      await expect(page.getByTestId("pay-confirm-address")).toContainText(ADDRESS);
      await expect(page.getByTestId("pay-confirm-address")).toContainText("Coffee");
      await shot(page, info, theme, "10-scan-review");
    });

    test("scan: a code that is not a payment says so and keeps scanning", async ({ page }) => {
      await phoneApis(page, "hello there");
      await openPhone(page, "funded", theme);
      await page.getByTestId("shortcut-scan").tap();
      await page.getByTestId("scan-screen-paste").tap();
      await expect(page.getByTestId("scan-screen-status")).toHaveAttribute("role", "alert");
      await expect(page.getByTestId("scan-screen")).toBeVisible();
    });

    test("receive: a large code, the username, Copy and Share; Request an amount in a sheet", async ({ page }, info) => {
      const errors = trackPageErrors(page);
      await phoneApis(page);
      await openPhone(page, "dashpay-registered", theme);
      await page.getByTestId("shortcut-receive").tap();
      const qr = page.getByTestId("receive-qr");
      await expect(qr).toBeVisible();
      expect((await qr.boundingBox())!.width).toBeGreaterThanOrEqual(0.68 * page.viewportSize()!.width);
      // The username shows only where the wallet puts it in its requests (Settings ▸ Privacy).
      await expect(page.getByTestId("receive-username")).toHaveCount(0);
      await expect(page.getByTestId("receive-copy-address")).toBeVisible();
      // The card has the code's room without the code: it never grows while a code is being drawn.
      const card = await page.getByTestId("receive-card").evaluate((el) => {
        const code = el.querySelector<SVGElement>("[data-testid=receive-qr]")!;
        const drawn = el.getBoundingClientRect().height;
        code.style.display = "none";
        const without = el.getBoundingClientRect().height;
        code.style.display = "";
        return { drawn, without };
      });
      expect(card.without).toBe(card.drawn);
      await page.getByTestId("receive-share").tap();
      expect(await page.evaluate(() => (window as unknown as { __shared: unknown[] }).__shared.length)).toBe(1);
      expect(await horizontalOverflow(page)).toEqual([]);
      await shot(page, info, theme, "11-receive");
      await page.getByTestId("request-fold").tap();
      await page.getByTestId("request-amount").tap();
      await expect(page.getByTestId("amount-keypad")).toBeVisible();
      await key(page, "1.5");
      await shot(page, info, theme, "12-request-amount");
      await page.getByTestId("request-create").tap();
      await expect(page.getByTestId("request-sheet")).toBeVisible();
      await expect(page.getByTestId("request-qr")).toBeVisible();
      await expect(page.getByTestId("request-share")).toBeVisible();
      await shot(page, info, theme, "13-request-qr");
      expect(errors).toEqual([]);
    });

    test("receive: the username under the code once the wallet includes it in requests", async ({ page }, info) => {
      await phoneApis(page);
      await openPhone(page, "dashpay-registered", theme);
      await fromMore(page, "settings-advanced");
      await page.getByTestId("settings-username-in-requests").check();
      await page.getByTestId("compact-back").tap();
      await page.getByTestId("tab-home").tap();
      await page.getByTestId("shortcut-receive").tap();
      await expect(page.getByTestId("receive-username")).toHaveText(/^@\S+$/);
      await shot(page, info, theme, "11b-receive-username");
    });

    test("transfer: the money sheet's Transfer types its amount on the keypad", async ({ page }, info) => {
      await phoneApis(page);
      await openPhone(page, "funded", theme);
      await page.getByTestId("tab-money").tap();
      await shot(page, info, theme, "14-money-sheet");
      await page.getByTestId("money-transfer").tap();
      await expect(page.getByTestId("transfer-sheet")).toBeVisible();
      await page.getByTestId("transfer-amount").tap();
      await expect(page.getByTestId("amount-keypad")).toBeVisible();
      await key(page, "0.5");
      await expect(page.getByTestId("transfer-amount")).toHaveValue("0.5");
      await shot(page, info, theme, "15-transfer");
    });

    test("pay a contact: picked from the suggestions, then the same amount entry", async ({ page }, info) => {
      await openSend(page, "dashpay-registered", theme);
      await page.getByTestId("pay-address").tap();
      // Bob is a recent contact: listed once, under Recent contacts.
      await page.getByRole("option").filter({ hasText: "Bob Builder" }).first().tap();
      await expect(page.getByTestId("pay-payee-name")).toHaveText("Bob Builder");
      await page.getByTestId("pay-amount").tap();
      await key(page, "0.1");
      await expect(page.getByTestId("pay-amount")).toHaveValue("0.1");
      await page.getByTestId("pay-fee-line").waitFor();
      await expect(page.getByTestId("pay-payee-change")).toBeVisible();
      expect(await horizontalOverflow(page)).toEqual([]);
      await shot(page, info, theme, "16-pay-contact");
    });
  });
}

test("the keypad moves from one amount to the next and keeps its room", async ({ page }) => {
  await openSend(page);
  await page.getByTestId("pay-options-fold").tap();
  await page.getByTestId("pay-add-recipient").tap();
  await page.getByTestId("pay-amount").tap();
  await expect(page.getByTestId("amount-keypad")).toBeVisible();
  await page.getByTestId("pay-more-2-amount").tap();
  await key(page, "3");
  await expect(page.getByTestId("pay-more-2-amount")).toHaveValue("3");
  await expect(page.getByTestId("amount-keypad")).toHaveCount(1);
  await page.waitForTimeout(500);
  expect(await page.evaluate(() => document.documentElement.style.getPropertyValue("--keyboard-inset"))).not.toBe("");
});

test("Send's controls take at least a 44 pt press", async ({ page }) => {
  await openSend(page);
  for (const id of ["pay-paste", "pay-scan-open", "pay-from-fold", "pay-options-fold", "pay-continue", "pay-max"]) {
    const box = (await page.getByTestId(id).boundingBox())!;
    expect(box.height, id).toBeGreaterThanOrEqual(44);
  }
});

test("an amount typed from 0 (0, 0., 0.0) is on its way to 0.01, not refused", async ({ page }) => {
  await openSend(page);
  await page.getByTestId("pay-address").fill(ADDRESS);
  await sendFromDash(page);
  await page.getByTestId("pay-amount").tap();
  for (const step of ["0", ".", "0"]) {
    await key(page, step);
    await page.waitForTimeout(400);
    await expect(page.getByText("The amount to pay must be larger than 0.")).toHaveCount(0);
  }
  await key(page, "1");
  await expect(page.getByTestId("pay-continue")).toBeEnabled();
});

// Owner ruling 2026-12-12 ("let the user spend unconfirmed"): the wallet's own Dash still confirming
// pays, unless Settings ▸ Spend unconfirmed funds is off. Someone else's payment is still confirming
// until it is locked or mined, as in Dash Core.

/** Leaves the wallet only `duffs` of Dash still confirming (neither mined nor InstantSend-locked):
 * the wallet's own change with `own`, else a payment someone sent it a minute ago. */
async function allConfirming(page: Page, duffs: number, own: boolean) {
  await page.evaluate(({ duffs, own }) => {
    const fixture = window.__dwFixture!;
    const wallet = fixture.world.wallets[0];
    const coin = wallet.coins[0]!;
    wallet.coins = [{ ...coin, outpoint: { ...coin.outpoint, vout: 7 }, amount: duffs, confirmations: 0, blockHeight: null, instantLocked: false, chainLocked: false, spendable: false, assetLockSpendable: false, isChange: own }];
    const balances = { ...wallet.summary.balances!, confirmed: 0, unconfirmed: duffs, total: duffs, coinjoin: 0 };
    wallet.summary = { ...wallet.summary, balances };
    fixture.emit({ kind: "balances", walletId: wallet.summary.walletId, network: fixture.world.launch.network.dirName, balances });
  }, { duffs, own });
}

async function sendAllConfirming(page: Page, spendUnconfirmed: boolean, own = true) {
  await phoneApis(page);
  await openPhone(page, "funded", "light", spendUnconfirmed ? "" : "&spendUnconfirmed=off");
  await allConfirming(page, 28_196_545, own);
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await page.getByTestId("pay-address").fill(ADDRESS);
  await expect(page.getByTestId("amount-keypad")).toBeVisible();
  await sendFromDash(page);
  await page.getByTestId("pay-amount").tap();
  await key(page, "0.02");
}

test("Send pays from the wallet's own Dash that is all still confirming", async ({ page }) => {
  const errors = trackPageErrors(page);
  await sendAllConfirming(page, true);
  await expect(page.getByTestId("pay-from-fold")).toContainText("0.28");
  await page.getByTestId("pay-fee-line").waitFor();
  await expect(page.getByTestId("pay-continue")).toBeEnabled();
  await expect(page.getByText(/still confirming/)).toHaveCount(0);
  await page.getByTestId("pay-continue").tap();
  await expect(page.getByTestId("pay-confirm-address")).toContainText(ADDRESS);
  await confirmSend(page);
  await expect(page.getByTestId("pay-result-sent")).toBeVisible();
  expect(errors).toEqual([]);
});

test("Send with Spend unconfirmed funds off says the Dash is still confirming", async ({ page }) => {
  await sendAllConfirming(page, false);
  await expect(page.getByText(/0\.28196545 tDASH is still confirming/).first()).toBeVisible();
  await expect(page.getByTestId("pay-continue")).toBeDisabled();
});

test("Send says a payment someone sent is still confirming, with Spend unconfirmed funds on", async ({ page }) => {
  await sendAllConfirming(page, true, false);
  await expect(page.getByText(/0\.28196545 tDASH is still confirming/).first()).toBeVisible();
  await expect(page.getByTestId("pay-continue")).toBeDisabled();
});

test("Send's review says a payment from a coin someone sent waits for it, before Send", async ({ page }) => {
  const errors = trackPageErrors(page);
  await phoneApis(page);
  await openPhone(page, "funded");
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await page.getByTestId("pay-address").fill(ADDRESS);
  await expect(page.getByTestId("amount-keypad")).toBeVisible();
  await sendFromDash(page);
  await page.getByTestId("pay-amount").tap();
  await key(page, "0.1");
  await page.getByTestId("pay-options-fold").tap();
  await page.getByTestId("pay-more-options-toggle").tap();
  await page.getByTestId("coin-choice-row").tap();
  await page.getByTestId("coin-choice-selected").tap();
  const pending = page.getByTestId(/^coin-[0-9a-f]{8}-\d+$/).filter({ hasText: "Not locked yet" });
  await expect(pending).toHaveCount(1);
  await pending.locator("input[type=checkbox]").check();
  await page.getByTestId("coins-done").tap();
  await expect(page.getByTestId("coin-choose")).toContainText(/1 coin · /);
  // Back out of the sheets the choice stacked: Send with, then Options.
  const options = page.getByTestId("pay-options-fold-sheet");
  for (let i = 0; i < 3 && (await options.count()) > 0; i++) {
    await page.goBack();
    await page.waitForTimeout(300);
  }
  await expect(options).toHaveCount(0);
  await page.getByTestId("pay-continue").tap();
  await expect(page.getByTestId("pay-confirm-waits")).toHaveText("Waits for the incoming payment to confirm.");
  await confirmSend(page);
  await expect(page.getByTestId("pay-result-waits")).toHaveText("Waits for the incoming payment to confirm.");
  expect(errors).toEqual([]);
});
