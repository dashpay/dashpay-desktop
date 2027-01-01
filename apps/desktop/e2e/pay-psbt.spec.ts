import { expect, test, type Page } from "@playwright/test";
import { seriousAxeViolations } from "./axe";
import { expectNoCreateUnsigned, fixtureUrl, openConfirmDetails, fontsReady, FUNCTIONAL_THEMES, trackPageErrors, selectWallet, type Theme, openPaySection } from "./helpers";
import { SECOND_WALLET_ID } from "../src/fixture/scenarios";
import { PAYEE } from "./wallet";

// P15 on the fixture backend: Pay ▸ To an address holds Advanced ▸ Unsigned transaction (PSBT),
// closed by default, which reviews the payment as entered as a PSBT only and opens it in Tools ▸
// PSBT to copy or save. A watch-only wallet starts with it open, and its Review makes the PSBT.

test.describe.configure({ timeout: 90_000 });

async function open(page: Page, scenario: string, theme: Theme) {
  await page.addInitScript(() => {
    Object.defineProperty(navigator, "clipboard", {
      value: { writeText: async (t: string) => void ((window as unknown as { __copied: string }).__copied = t) },
    });
  });
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl(scenario, theme));
  await page.getByTestId("toolbar").waitFor();
  await page.getByTestId("sidebar-pay").click();
  await fontsReady(page);
  return errors;
}

const copied = (page: Page) => page.evaluate(() => (window as unknown as { __copied?: string }).__copied);
const callCount = (page: Page) => page.evaluate(() => window.__dwFixture!.calls.length);
const callsSince = (page: Page, from: number) => page.evaluate((n) => window.__dwFixture!.calls.slice(n), from);
const SIGNS_OR_SENDS = ["authorize", "draft_prepare", "draft_broadcast", "sign_psbt", "trezor_sign_psbt", "broadcast_psbt"];
/** A Mainnet address, which the Testnet fixture wallet cannot pay. */
const MAINNET_PAYEE = "XXdjeVZqmWp4ZcVJ2Hh8hcFhUzFE8wD1Cd";

/** Holds the next call of `cmd` until the returned function is called (a late reply). */
async function hold(page: Page, cmd: "analyze_psbt") {
  const release = await page.evaluateHandle((c) => window.__dwFixture!.hold(c), cmd);
  return () => release.evaluate((r) => r());
}

async function enter(page: Page) {
  await page.getByTestId("pay-address").fill(PAYEE);
  await page.getByTestId("pay-amount").fill("0.5");
  await expect(page.getByTestId("pay-continue")).toBeEnabled();
}

/** Tools ▸ PSBT shows the payment's PSBT, and the unsigned action from `from` on made it without
 * signing or sending anything. */
async function landsInPsbt(page: Page, from: number) {
  await expect(page.getByTestId("tools-tabs-psbt")).toHaveAttribute("aria-selected", "true");
  await expect(page.getByTestId("psbt-message")).toHaveText("The PSBT has been copied to the clipboard. You can also save it.");
  await expect(page.getByTestId("psbt-lines")).toContainText(`Sends 0.50 tDASH to ${PAYEE}`);
  await expect(page.getByTestId("psbt-copy")).toBeEnabled();
  await expect(page.getByTestId("psbt-save")).toBeEnabled();
  expect(await copied(page)).toMatch(/^[A-Za-z0-9+/]+=*$/);
  const calls = await callsSince(page, from);
  expect(calls).toEqual(expect.arrayContaining(["draft_create_unsigned", "analyze_psbt"]));
  expect(calls.filter((c) => SIGNS_OR_SENDS.includes(c))).toEqual([]);
  expect(await seriousAxeViolations(page)).toEqual([]);
}

for (const theme of FUNCTIONAL_THEMES) {
  test(`P15 ${theme}: Advanced's unsigned transaction reviews the payment as a PSBT and opens it to copy or save`, async ({ page }) => {
    const errors = await open(page, "funded", theme);
    const advanced = page.getByTestId("pay-advanced-psbt");
    await expect(advanced).not.toHaveAttribute("open");
    await expect(page.getByTestId("pay-continue")).toHaveText("Review");
    await openPaySection(page, "pay-more-options");
    await advanced.locator("summary").click();
    await expect(advanced).toHaveAttribute("open", "");
    const create = page.getByTestId("pay-create-psbt");
    await expect(create).toBeDisabled();
    await expect(create).toHaveAttribute("title", "Enter an address and an amount first.");
    await expect(page.getByTestId("pay-psbt-note")).toHaveText(
      "Nothing is signed or sent. Copy or save the PSBT and sign it in another wallet.",
    );
    await enter(page);
    await expect(create).toBeEnabled();
    expect(await seriousAxeViolations(page)).toEqual([]);

    await create.click();
    const sheet = page.getByTestId("pay-confirm");
    await expect(sheet.getByRole("heading", { name: "Unsigned transaction" })).toBeVisible();
    await expect(sheet).toContainText("Nothing is signed or sent: this creates a PSBT");
    await expect(page.getByTestId("pay-confirm-send")).toHaveCount(0);
    await expect(page.getByTestId("pay-confirm-passphrase")).toHaveCount(0);
    await expect(page.getByTestId("pay-confirm-amount")).toContainText("0.50");
    await expect(page.getByTestId("pay-confirm-unsigned")).toHaveClass(/dash-button-filledBlue/);
    expect(await seriousAxeViolations(page)).toEqual([]);

    const from = await callCount(page);
    await page.getByTestId("pay-confirm-unsigned").click();
    await landsInPsbt(page, from);
    expect(errors).toEqual([]);
  });

  test(`P15 ${theme}: a watch-only wallet starts on the unsigned path, and its Review makes the PSBT`, async ({ page }) => {
    const errors = await open(page, "watch-only", theme);
    const advanced = page.getByTestId("pay-advanced-psbt");
    await expect(advanced).toHaveAttribute("open", "");
    await expect(page.getByTestId("pay-psbt-note")).toContainText("Export this payment to sign it in another wallet.");
    await expect(page.getByTestId("pay-create-psbt")).toHaveClass(/dash-button-filledBlue/);
    await expect(page.getByTestId("pay-continue")).toHaveText("Review PSBT");
    await enter(page);
    expect(await seriousAxeViolations(page)).toEqual([]);

    await page.getByTestId("pay-continue").click();
    const sheet = page.getByTestId("pay-confirm");
    await expect(sheet.getByRole("heading", { name: "Unsigned transaction" })).toBeVisible();
    await expect(page.getByTestId("pay-confirm-send")).toHaveCount(0);
    await expect(page.getByTestId("pay-confirm-passphrase")).toHaveCount(0);
    await page.getByTestId("pay-confirm-cancel").click();
    await expect(sheet).toHaveCount(0);

    await page.getByTestId("pay-create-psbt").click();
    const from = await callCount(page);
    await page.getByTestId("pay-confirm-unsigned").click();
    await landsInPsbt(page, from);
    await expect(page.getByTestId("psbt-sign")).toHaveText("Sign on Trezor");
    if (theme === "light") {
      await page.evaluate(() => { window.__dwFixture!.world.settings.trezor = { pin: "79", passphrase: true }; });
    }
    await page.getByTestId("psbt-sign").click();
    const password = page.getByTestId("grant-sheet").locator("input[type=password]");
    await password.fill("demo");
    await password.press("Enter");
    if (theme === "light") {
      await page.getByTestId("trezor-pin-1-1").click();
      await page.getByTestId("trezor-pin-1-3").click();
      await page.getByTestId("trezor-pin-submit").click();
      await expect(page.getByTestId("trezor-passphrase")).toHaveAttribute("data-kind", "passphrase");
      await page.getByTestId("trezor-passphrase-standard").click();
    }
    await expect(page.getByTestId("psbt-broadcast")).toBeEnabled();
    expect((await callsSince(page, from)).filter((cmd) => SIGNS_OR_SENDS.includes(cmd))).toEqual(["authorize", "trezor_sign_psbt"]);
    expect(errors).toEqual([]);
  });
}

test("switching tools during Trezor payment reanalysis cancels authorization", async ({ page }) => {
  const errors = await open(page, "watch-only", "light");
  await enter(page);
  await page.getByTestId("pay-continue").click();
  await page.getByTestId("pay-confirm-unsigned").click();
  await expect(page.getByTestId("psbt-sign")).toHaveText("Sign on Trezor");
  const release = await hold(page, "analyze_psbt");
  const from = await callCount(page);
  await page.getByTestId("psbt-sign").click();
  await expect.poll(() => callsSince(page, from)).toContain("analyze_psbt");
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "tools", tab: "information" }));
  await expect(page.getByTestId("tools-information")).toBeVisible();
  await release();
  await page.evaluate(() => new Promise<void>((resolve) => requestAnimationFrame(() => requestAnimationFrame(() => resolve()))));
  await expect(page.getByTestId("grant-sheet")).toHaveCount(0);
  await expect(page.getByTestId("trezor-prompt")).toHaveCount(0);
  expect((await callsSince(page, from)).filter((cmd) => SIGNS_OR_SENDS.includes(cmd))).toEqual([]);
  expect(errors).toEqual([]);
});

test("P15: after Advanced's unsigned review is cancelled, Review confirms a payment to send again", async ({ page }) => {
  await open(page, "funded", "light");
  await openPaySection(page, "pay-more-options");
  await page.getByTestId("pay-advanced-psbt").locator("summary").click();
  await enter(page);
  await page.getByTestId("pay-create-psbt").click();
  await expect(page.getByTestId("pay-confirm-send")).toHaveCount(0);
  await page.getByTestId("pay-confirm-cancel").click();
  await page.getByTestId("pay-continue").click();
  const sheet = page.getByTestId("pay-confirm");
  await expect(sheet.getByRole("heading", { name: "Confirm payment" })).toBeVisible();
  await expect(page.getByTestId("pay-confirm-send")).toBeVisible();
  await expect(page.getByTestId("pay-confirm-unsigned")).toHaveCount(0);
  await expect((await openConfirmDetails(page)).getByTestId("pay-confirm-unsigned")).toHaveClass(/dash-button-tintedBlue/);
});

test("P15: a PSBT that arrives after the user left Pay is neither copied nor opened in Tools", async ({ page }) => {
  await open(page, "funded", "light");
  await openPaySection(page, "pay-more-options");
  await page.getByTestId("pay-advanced-psbt").locator("summary").click();
  await enter(page);
  await page.getByTestId("pay-create-psbt").click();
  const release = await hold(page, "analyze_psbt");
  await page.getByTestId("pay-confirm-unsigned").click();
  await expect.poll(() => page.evaluate(() => window.__dwFixture!.calls.includes("analyze_psbt"))).toBe(true);
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "activity" }));
  await expect(page.getByTestId("pay-confirm")).toHaveCount(0);
  const leftAt = await page.evaluate(() => location.href);
  await release();
  await page.evaluate(() => new Promise((r) => setTimeout(() => requestAnimationFrame(() => r(null)), 300)));
  expect(await copied(page)).toBeUndefined();
  await expect(page.getByTestId("tools-tabs")).toHaveCount(0);
  expect(await page.evaluate(() => location.href)).toBe(leftAt);
});

test("P15: closing the unsigned review gives the focus back to Advanced, and Return does not start a payment", async ({ page }) => {
  await open(page, "funded", "light");
  await openPaySection(page, "pay-more-options");
  await page.getByTestId("pay-advanced-psbt").locator("summary").click();
  await enter(page);
  await page.getByTestId("pay-create-psbt").focus();
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("pay-confirm")).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("pay-confirm")).toHaveCount(0);
  await expect
    .poll(() => page.evaluate(() => {
      const a = document.activeElement;
      return a?.getAttribute("data-testid") === "pay-create-psbt" || (a?.tagName === "SUMMARY" && !!a.closest('[data-testid="pay-advanced-psbt"]'));
    }))
    .toBe(true);
  await page.keyboard.press("Enter");
  await page.evaluate(() => new Promise((r) => setTimeout(r, 300)));
  await expect(page.getByTestId("pay-confirm-send")).toHaveCount(0);
  await expect(page.getByTestId("pay-confirm-passphrase")).toHaveCount(0);
});

for (const theme of FUNCTIONAL_THEMES) {
  test(`P15 ${theme}: with an address of another network, Create unsigned names the address's problem`, async ({ page }) => {
    await open(page, "funded", theme);
    await openPaySection(page, "pay-more-options");
    await page.getByTestId("pay-advanced-psbt").locator("summary").click();
    await page.getByTestId("pay-address").fill(MAINNET_PAYEE);
    await page.getByTestId("pay-amount").fill("0.5");
    const create = page.getByTestId("pay-create-psbt");
    await expect(create).toBeDisabled();
    await expect(create).toHaveAttribute("title", "This address is not valid on this network.");
    await expect(page.locator(".dash-button-why")).toHaveText("This address is not valid on this network.");
    expect(await seriousAxeViolations(page)).toEqual([]);
  });
}

async function reviewTrezor(page: Page, theme: Theme, addNote = false) {
  const errors = await open(page, "trezor", theme);
  await expect(page.getByTestId("pay-continue")).toHaveText("Review");
  await expect(page.getByTestId("pay-trezor-source")).toContainText("Trezor");
  await expect(page.getByTestId("pay-contacts")).toHaveCount(0);
  await expect(page.getByTestId("pay-myself")).toHaveCount(0);
  await expect(page.getByTestId("pay-address")).toHaveAttribute("placeholder", "Dash address");
  await expect(page.getByTestId("pay-from")).toHaveCount(0);
  await expect(page.getByTestId("pay-more-options")).toBeHidden();
  await enter(page);
  if (addNote) {
    await openPaySection(page, "pay-add-note");
    await page.getByTestId("pay-label").fill("Studio");
    await page.getByTestId("pay-message").fill("December rent");
  }
  await page.getByTestId("pay-continue").click();
  const sheet = page.getByTestId("pay-confirm");
  await expect(sheet).toContainText("Approving on the device sends the payment.");
  await expect(sheet).not.toContainText(/watch-only|unsigned|PSBT/i);
  await expect(page.getByTestId("pay-confirm-address")).toContainText(PAYEE);
  await expectNoCreateUnsigned(page);
  await expect(page.getByTestId("pay-confirm-send")).toHaveText("Confirm on Trezor");
  return errors;
}

async function savedNote(page: Page) {
  return page.evaluate((address) => {
    const { tools, wallets } = window.__dwFixture!.world;
    const id = wallets[0].summary.walletId;
    const label = tools.addressBook[id].find((e) => e.address === address)?.label;
    const messages = Object.entries(tools.messages).filter(([key]) => key.startsWith(id + ":")).map(([, message]) => message);
    return { label, messages };
  }, PAYEE);
}

async function approveTrezor(page: Page) {
  await page.getByTestId("pay-confirm-passphrase").fill("demo");
  await page.getByTestId("pay-confirm-send").click();
}

for (const theme of FUNCTIONAL_THEMES) {
  test(`Trezor Send ${theme}: approve directly from review without exporting or opening Tools`, async ({ page }) => {
    const errors = await reviewTrezor(page, theme, true);
    expect(await seriousAxeViolations(page)).toEqual([]);
    const from = await callCount(page);
    if (theme === "light") {
      await page.evaluate(() => { window.__dwFixture!.world.settings.trezor = { pin: "79", passphrase: true }; });
    }
    await approveTrezor(page);
    if (theme === "light") {
      await page.getByTestId("trezor-pin-1-1").click();
      await page.getByTestId("trezor-pin-1-3").click();
      await page.getByTestId("trezor-pin-submit").click();
      await expect(page.getByTestId("trezor-passphrase")).toBeVisible();
      expect(await callsSince(page, from)).not.toContain("broadcast_psbt");
      await page.getByTestId("trezor-passphrase-standard").click();
    }
    await expect(page.getByTestId("pay-result-sent")).toBeVisible();
    await page.getByTestId("pay-result-details-toggle").click();
    await expect(page.getByTestId("pay-result-txid")).toBeVisible();
    expect(await savedNote(page)).toEqual({ label: "Studio", messages: ["December rent"] });
    expect((await callsSince(page, from)).filter((c) => SIGNS_OR_SENDS.includes(c))).toEqual(["authorize", "trezor_sign_psbt", "broadcast_psbt"]);
    expect(await copied(page)).toBeUndefined();
    expect(errors).toEqual([]);
  });
}

async function openWithSecondWallet(page: Page) {
  const errors = await open(page, "two-wallets", "light");
  await page.evaluate(() => {
    const fixture = window.__dwFixture!;
    const account = fixture.world.wallets[0].summary;
    Object.assign(account, { watchOnly: true, trezor: true, hasMnemonic: false });
    fixture.emit({ kind: "walletLoadChanged", network: "testnet", walletId: account.walletId, loaded: true });
  });
  await expect(page.getByTestId("pay-trezor-source")).toBeVisible();
  return errors;
}

test("Trezor Send: closing the selected wallet lets the remaining account pay", async ({ page }) => {
  const errors = await openWithSecondWallet(page);
  await selectWallet(page, { id: SECOND_WALLET_ID });
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "settings" }));
  await page.getByTestId("settings-tabs-wallets").click();
  const row = `settings-wallet-${SECOND_WALLET_ID.slice(0, 8)}`;
  await page.getByTestId(`${row}-close`).click();
  await expect(page.getByTestId(`${row}-state`)).toHaveText("Closed");
  await page.getByTestId("sidebar-pay").click();
  await expect(page.getByTestId("pay-trezor-source")).toBeVisible();
  await enter(page);
  await page.getByTestId("pay-continue").click();
  await approveTrezor(page);
  await expect(page.getByTestId("pay-result-sent")).toBeVisible();
  expect(errors).toEqual([]);
});

test("Trezor Send: switching wallets during submission warns that the payment may still be sent", async ({ page }) => {
  const errors = await openWithSecondWallet(page);
  await enter(page);
  await page.getByTestId("pay-continue").click();
  const release = await page.evaluateHandle(() => window.__dwFixture!.hold("broadcast_psbt"));
  await approveTrezor(page);
  await expect.poll(() => callsSince(page, 0)).toContain("broadcast_psbt");
  await page.keyboard.press("Escape");
  await selectWallet(page, { id: SECOND_WALLET_ID });
  await expect(page.getByTestId("pay-trezor-source")).toHaveCount(0);
  await release.evaluate((resume) => resume());
  await expect(page.getByTestId("toast")).toContainText("a transaction already signed may still be sent");
  expect(errors).toEqual([]);
});

test("Trezor Send: one that an earlier payment stopped is reviewed again and paid", async ({ page }) => {
  const errors = await reviewTrezor(page, "light");
  await page.evaluate((txid) => window.__dwFixture!.fail("broadcast_psbt", { code: "shielded.earlier_open", message: "an earlier payment", data: { kind: "txid", txid } }), "ab".repeat(32));
  await approveTrezor(page);
  await expect(page.getByTestId("pay-result-text")).toHaveText("An earlier payment may still go through. Review this payment again before sending.");
  await page.evaluate(() => window.__dwFixture!.fail("broadcast_psbt", null));
  await page.getByTestId("pay-result-review").click();
  await expect(page.getByTestId("pay-confirm")).toBeVisible();
  await approveTrezor(page);
  await expect(page.getByTestId("pay-result-sent")).toBeVisible();
  expect(errors).toEqual([]);
});

test("Trezor Send: a local storage refusal allows a new payment after review", async ({ page }) => {
  const errors = await reviewTrezor(page, "light");
  await page.evaluate(() => window.__dwFixture!.fail("broadcast_psbt", "notDispatched"));
  await approveTrezor(page);
  await expect(page.getByTestId("pay-result-failed")).toContainText("could not be recorded");
  await page.getByTestId("pay-result-back").click();
  await page.evaluate(() => window.__dwFixture!.fail("broadcast_psbt", null));
  await page.getByTestId("pay-continue").click();
  await approveTrezor(page);
  await expect(page.getByTestId("pay-result-sent")).toBeVisible();
  expect(errors).toEqual([]);
});

test("Trezor Send: a rescan hold after signing explains how to release the coins", async ({ page }) => {
  const errors = await reviewTrezor(page, "light");
  const release = await page.evaluateHandle(() => window.__dwFixture!.hold("trezor_sign_psbt"));
  await approveTrezor(page);
  await expect.poll(() => callsSince(page, 0)).toContain("trezor_sign_psbt");
  await page.evaluate(() => { window.__dwFixture!.world.send.rescanHold = true; });
  await release.evaluate((resume) => resume());
  await expect(page.getByTestId("pay-result-failed")).toContainText("Run Rescan from the wallet's birth");
  expect(await page.evaluate(() => window.__dwFixture!.world.tools.broadcasts)).toEqual([]);
  expect(errors).toEqual([]);
});

test("Trezor Send: a refusal keeps the review open and retry needs fresh approval", async ({ page }) => {
  const errors = await reviewTrezor(page, "light");
  const from = await callCount(page);
  await page.evaluate(() => { window.__dwFixture!.world.settings.trezor = { passphrase: true, account: "hidden" }; });
  await approveTrezor(page);
  await page.getByTestId("trezor-passphrase-standard").click();
  await expect(page.getByTestId("pay-confirm-error")).toContainText("account");
  await expect(page.getByTestId("pay-confirm-passphrase")).toHaveValue("");
  await expect(page.getByTestId("pay-confirm-address")).toContainText(PAYEE);
  expect(await callsSince(page, from)).not.toContain("broadcast_psbt");
  await approveTrezor(page);
  await page.getByTestId("trezor-passphrase-field").fill("Fixture hidden wallet");
  await page.getByTestId("trezor-passphrase-submit").click();
  await expect(page.getByTestId("pay-result-sent")).toBeVisible();
  expect((await callsSince(page, from)).filter((c) => SIGNS_OR_SENDS.includes(c))).toEqual(["authorize", "trezor_sign_psbt", "authorize", "trezor_sign_psbt", "broadcast_psbt"]);
  expect(errors).toEqual([]);
});

test("Trezor Send: Cancel discards even a late device approval", async ({ page }) => {
  const errors = await reviewTrezor(page, "dark", true);
  const release = await page.evaluateHandle(() => window.__dwFixture!.hold("trezor_sign_psbt"));
  const from = await callCount(page);
  await approveTrezor(page);
  await expect(page.getByTestId("pay-trezor-wait")).toContainText("Waiting for approval");
  await page.getByTestId("pay-trezor-cancel").click();
  await expect(page.getByTestId("pay-confirm-error")).toContainText("cancelled");
  await release.evaluate((r) => r());
  await expect(page.getByTestId("pay-confirm-send")).toBeEnabled();
  expect(await callsSince(page, from)).toContain("trezor_cancel");
  expect(await savedNote(page)).toEqual({ label: undefined, messages: [] });
  expect(await callsSince(page, from)).not.toContain("broadcast_psbt");
  expect(errors).toEqual([]);
});

test("Trezor Send: leaving during preparation prevents the device request", async ({ page }) => {
  const errors = await reviewTrezor(page, "light");
  const release = await hold(page, "analyze_psbt");
  const from = await callCount(page);
  await approveTrezor(page);
  await expect.poll(() => callsSince(page, from)).toContain("analyze_psbt");
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "tools", tab: "information" }));
  await expect(page.getByTestId("tools-information")).toBeVisible();
  await release();
  await expect.poll(() => callsSince(page, from)).toContain("revoke_grant");
  expect((await callsSince(page, from)).filter((c) => SIGNS_OR_SENDS.includes(c))).toEqual(["authorize"]);
  expect(errors).toEqual([]);
});

test("Trezor Send: explicit export still opens Tools without signing", async ({ page }) => {
  await open(page, "trezor", "dark");
  await enter(page);
  await openPaySection(page, "pay-more-options");
  await page.getByTestId("pay-advanced-psbt").locator("summary").click();
  await page.getByTestId("pay-create-psbt").click();
  const from = await callCount(page);
  await page.getByTestId("pay-confirm-unsigned").click();
  await landsInPsbt(page, from);
});

test("Trezor Send: locking during approval discards the request", async ({ page }) => {
  const errors = await reviewTrezor(page, "light");
  const from = await callCount(page);
  await page.evaluate(() => { window.__dwFixture!.world.settings.trezor = { pin: "79" }; });
  await approveTrezor(page);
  await page.getByTestId("trezor-pin-1-1").click();
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }));
  await expect(page.getByTestId("lock-screen")).toBeVisible();
  await expect(page.getByTestId("trezor-prompt")).toHaveCount(0);
  await page.getByTestId("lock-field").fill("demo");
  await page.getByTestId("lock-field").press("Enter");
  await expect(page.getByTestId("lock-screen")).toHaveCount(0);
  await expect(page.getByTestId("pay-confirm")).toHaveCount(0);
  expect(await callsSince(page, from)).not.toContain("broadcast_psbt");
  expect(errors).toEqual([]);
});

test("Trezor Send: a lost network reply shows the payment ID without a second send action", async ({ page }) => {
  const errors = await reviewTrezor(page, "dark");
  const from = await callCount(page);
  await page.evaluate(() => window.__dwFixture!.fail("broadcast_psbt", "none"));
  await approveTrezor(page);
  await expect(page.getByTestId("pay-result-unknown")).toContainText("Check Activity");
  await expect(page.getByTestId("pay-result-txid")).toBeVisible();
  await expect(page.getByTestId("pay-result-retry")).toHaveCount(0);
  expect((await callsSince(page, from)).filter((c) => c === "broadcast_psbt")).toHaveLength(1);
  expect(errors).toEqual([]);
});
