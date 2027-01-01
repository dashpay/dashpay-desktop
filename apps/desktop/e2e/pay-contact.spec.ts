import { expect, test, type Page } from "@playwright/test";
import { seriousAxeViolations } from "./axe";
import { artifactPath, authorize, expectNoCreateUnsigned, fixtureUrl, fontsReady, FUNCTIONAL_THEMES, makeWalletWatchOnly, trackPageErrors, type Theme, openPaySection, sendFromDash } from "./helpers";

// DP3-06: Pay ▸ To a contact on the fixture backend, whose contact payments follow DP3-01's
// engine rules (src/fixture/payContact.test.ts): the frequent strip and the picker, U-03's confirm
// and result sheets with the contact, "Accept and pay" under one passphrase, the lock banner, and
// the contact pane's hand-off. Tests are named by parity ID: IOS-050 (pay a contact), IOS-074 (the
// pane's Pay and Accept and pay).

const world = <T>(page: Page, fn: (w: NonNullable<Window["__dwFixture"]>["world"]) => T) =>
  page.evaluate(`(${fn.toString()})(window.__dwFixture.world)`) as Promise<T>;

const GRACE = "Grace Hopper";

async function openPay(page: Page, scenario = "dashpay-registered", theme: Theme = "light") {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl(scenario, theme));
  await page.getByTestId("toolbar").waitFor();
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "pay" }));
  await page.getByTestId("pay-contacts").click();
  return errors;
}

const pickerRow = (page: Page, name: string) => page.getByTestId("pay-picker-row").filter({ has: page.locator(".contact-row-name", { hasText: name }) });

async function fillAmount(page: Page, amount: string) {
  await sendFromDash(page);
  await page.getByTestId("pay-amount").fill(amount);
  await page.getByTestId("pay-fee-line").waitFor();
  const review = page.getByTestId("pay-continue");
  await review.and(page.locator(":enabled")).waitFor();
  await review.click();
  await page.getByTestId("pay-confirm").waitFor();
}

async function send(page: Page) {
  await page.getByTestId("pay-confirm-passphrase").fill("demo");
  await page.getByTestId("pay-confirm-send").click();
}

test("PAY-MIX Available and the over-balance refusal follow the coin source here too", async ({ page }) => {
  const errors = await openPay(page);
  // Unmixed 0.5 and one fully mixed 0.100001 coin (re-smoke 2 §3b): a contact is paid from the former.
  await world(page, (w) => {
    const wallet = w.wallets[0];
    const c = wallet.coins[0];
    const coin = (vout: number, amount: number, extra: object) => ({ ...c, outpoint: { ...c.outpoint, vout }, amount, spendable: true, confirmations: 10, ...extra });
    wallet.coins = [coin(1, 50_000_000, { coinjoinDenominated: false, coinjoinRounds: null }), coin(2, 10_000_100, { coinjoinDenominated: true, coinjoinRounds: 4 })];
    w.coinjoin.settings.targetAmountDash = 0.01;
    w.coinjoin.settings.enabled = true;
    w.coinjoin.mixers[wallet.summary.walletId] = {
      state: "mixing",
      stopReason: null,
      status: { kind: "mixingInProgress" },
      progress: { overallPercent: 10, denominatedPercent: 10, partiallyMixedPercent: 10, mixedPercent: 10, averageRounds: 4 },
      sessions: [],
      queueSize: 0,
    };
  });
  await page.evaluate(`(() => { const f = window.__dwFixture; f.emit({ kind: "coinJoin", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId }); })()`);
  await page.getByTestId("pay-frequent-chip").first().click();
  await sendFromDash(page);
  await expect(page.getByText("Available: 0.50 tDASH")).toBeVisible();
  await page.getByTestId("pay-amount").fill("0.8");
  const reason =
    "The amount exceeds the 0.50 tDASH a normal payment can spend. To spend fully mixed coins, choose Advanced ▸ Fully mixed funds only (CoinJoin).";
  await expect(page.locator(".field-error")).toHaveText(reason);
  await expect(page.getByTestId("pay-problem")).toHaveText(reason);
  await expect(page.getByTestId("pay-continue")).toBeDisabled();
  expect(await seriousAxeViolations(page)).toEqual([]);
  await expect(page.getByTestId("pay-from-mixed-balance")).toHaveText("0.10 tDASH");
  await page.getByTestId("pay-from-mixed").getByRole("radio").check();
  await page.getByTestId("pay-amount").fill("0.05");
  await expect(page.getByText("Available (fully mixed): 0.10 tDASH")).toBeVisible();
  await expect(page.getByTestId("pay-continue")).toBeEnabled();
  expect(errors).toEqual([]);
});

test("PAY-MIX r1 a refusal under Selected coins gives no normal-payment or mixing advice", async ({ page }) => {
  await openPay(page);
  // Normal coins 0.1 and 0.4, a fully mixed 0.100001, a mixer with some of each.
  await world(page, (w) => {
    const wallet = w.wallets[0];
    const c = wallet.coins[0];
    const coin = (vout: number, amount: number, extra: object) => ({ ...c, outpoint: { ...c.outpoint, vout }, amount, spendable: true, confirmations: 10, ...extra });
    wallet.coins = [
      coin(1, 10_000_000, { coinjoinDenominated: false, coinjoinRounds: null }),
      coin(2, 40_000_000, { coinjoinDenominated: false, coinjoinRounds: null }),
      coin(3, 10_000_100, { coinjoinDenominated: true, coinjoinRounds: 4 }),
    ];
    w.coinjoin.settings.enabled = true;
    w.coinjoin.mixers[wallet.summary.walletId] = {
      state: "idle",
      stopReason: null,
      status: { kind: "idle" },
      progress: { overallPercent: 40, denominatedPercent: 100, partiallyMixedPercent: 60, mixedPercent: 10, averageRounds: 1.5 },
      sessions: [],
      queueSize: 0,
    };
  });
  await page.evaluate(`(() => { const f = window.__dwFixture; f.emit({ kind: "coinJoin", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId }); })()`);
  await page.getByTestId("pay-frequent-chip").first().click();
  await page.getByTestId("pay-amount").fill("0.2");
  await openPaySection(page, "pay-more-options");
  await expect(page.getByTestId("pay-continue")).toBeEnabled();
  await page.getByTestId("coin-choice-selected").check();
  await page.getByRole("checkbox", { name: /^Use 0\.10 / }).check();
  const plain = "The amount exceeds your balance.";
  await expect(page.locator(".field-error")).toHaveText(plain);
  await expect(page.getByTestId("pay-problem")).toHaveText(plain);
});

test("IOS-050 pays a frequent contact; the confirm sheet names them and Activity attributes it", async ({ page }) => {
  const errors = await openPay(page);
  await expect(page.getByTestId("pay-frequent-chip").locator(".pay-frequent-name")).toHaveText(["Bob Builder", "@dave"]);
  await page.getByTestId("pay-frequent-chip").first().click();
  await expect(page.getByTestId("pay-payee-name")).toHaveText("Bob Builder");
  await expect(page.getByTestId("pay-payee")).toContainText("@bob");
  await expect(page.getByTestId("pay-banner")).toHaveCount(0);
  await openPaySection(page, "pay-add-note");
  await page.getByTestId("pay-note").fill("Lunch");
  await fillAmount(page, "0.01");
  const sheet = page.getByTestId("pay-confirm");
  await expect(sheet.getByTestId("pay-confirm-contact")).toContainText("Bob Builder");
  await expect(sheet.getByTestId("pay-confirm-contact")).toContainText("@bob");
  await expect(sheet.locator(".contact-avatar")).toHaveText("BB");
  await expect(sheet).toContainText("Lunch");
  // The contact's address exists only once prepared: no unsigned contact payment.
  await expectNoCreateUnsigned(page);
  await expect(sheet.getByTestId("pay-confirm-send")).toHaveText("Send");
  await send(page);
  await expect(page.getByTestId("pay-result-sent")).toBeVisible();
  await page.getByTestId("pay-result-details-toggle").click();
  await page.getByTestId("pay-result-show").click();
  await expect(page.getByTestId("tx-detail-contact")).toContainText("Bob Builder");
  // The fixture recorded the contact's payment at its reserved address, attributed to Bob.
  expect(await world(page, (w) => w.wallets[0].rows[0].counterparty?.username)).toBe("bob");
  expect(errors).toEqual([]);
});

for (const theme of FUNCTIONAL_THEMES) {
  for (const payee of ["Bob Builder", GRACE]) {
    test(`IOS-050 #97 a watch-only wallet keeps the payment details for ${payee} without asking to send (${theme})`, async ({ page }, info) => {
      const errors = await openPay(page, "dashpay-registered", theme);
      await pickerRow(page, payee).click();
      await fillAmount(page, "0.01");
      const sheet = page.getByTestId("pay-confirm");
      await expect(sheet.getByTestId("pay-confirm-send")).toBeVisible();
      const question = sheet.locator(".confirm-question");
      await (payee === GRACE ? expect(question).toHaveText(`Accept ${GRACE}'s contact request and send this payment?`) : expect(question).toHaveCount(0));
      await expect(sheet.getByTestId("pay-confirm-accept")).toHaveCount(payee === GRACE ? 1 : 0);
      // The status region is there, empty, before the wallet changes, so the reason is announced when it fills.
      const status = sheet.getByTestId("pay-confirm-watch-only-status");
      await expect(status).toHaveAttribute("role", "status");
      await expect(status).toHaveText("");
      await makeWalletWatchOnly(page);
      await expect(sheet.getByTestId("pay-confirm-send")).toHaveCount(0);
      await expect(sheet).not.toContainText("send this payment?");
      await expect(sheet).not.toContainText("Accepted with this payment");
      await expect(sheet.getByTestId("pay-confirm-accept")).toHaveCount(0);
      await expect(sheet.getByTestId("pay-confirm-contact")).toContainText(payee);
      await expect(sheet.getByTestId("pay-confirm-total")).toBeVisible();
      await expect(sheet.getByRole("heading", { name: "Confirm payment" })).toBeVisible();
      await expect(sheet).not.toContainText("Unsigned transaction");
      await expect(sheet).not.toContainText("PSBT");
      await expect(status).toHaveText("A watch-only wallet cannot pay contacts.");
      await expect(sheet.getByTestId("pay-confirm-watch-only")).toHaveText("A watch-only wallet cannot pay contacts.");
      await expectNoCreateUnsigned(page);
      await expect(sheet.getByTestId("pay-confirm-passphrase")).toHaveCount(0);
      await expect(sheet.getByTestId("pay-confirm-cancel")).toBeVisible();
      expect(await seriousAxeViolations(page)).toEqual([]);
      await fontsReady(page);
      await page.screenshot({ path: artifactPath(info, `${theme}-pay-contact-watch-only${payee === GRACE ? "-request" : ""}-confirm.png`) });
      await sheet.getByTestId("pay-confirm-cancel").click();
      await expect(sheet).toHaveCount(0);
      expect(errors).toEqual([]);
    });
  }
}

test("a picked contact with no amount asks only for an amount; To an address still asks for both", async ({ page }) => {
  await openPay(page);
  await page.getByTestId("pay-frequent-chip").first().click();
  await expect(page.getByTestId("pay-payee-name")).toHaveText("Bob Builder");
  await expect(page.getByTestId("pay-incomplete")).toHaveText("Enter an amount first.");
  await expect(page.getByTestId("pay-continue")).toBeDisabled();
  await page.getByTestId("pay-payee-change").click();
  await expect(page.getByTestId("pay-incomplete")).toHaveText("Enter an address and an amount first.");
});

test("IOS-050 the picker searches the contacts and requests, and Change goes back to it", async ({ page }) => {
  await openPay(page);
  await expect(page.getByTestId("pay-picker-contacts").locator(".contact-row-name")).toContainText(["Bob Builder", "Carol"]);
  await expect(page.getByTestId("pay-picker-requests").locator(".contact-row-name")).toHaveText(["@heidi", GRACE]);
  // Requests are newest first (the engine's order); Pending and Hidden are not payable from here.
  await expect(pickerRow(page, "Frank")).toHaveCount(0);
  await expect(pickerRow(page, "Judy")).toHaveCount(0);
  await expect(pickerRow(page, "dave")).toContainText("Payments cannot be sent right now");
  await page.getByTestId("pay-address").fill("car");
  await expect(page.getByTestId("pay-picker-row")).toHaveCount(1);
  // A search hides the frequent strip.
  await expect(page.getByTestId("pay-frequent")).toHaveCount(0);
  await pickerRow(page, "Carol").click();
  // Carol's channel is still being set up, which a payment finishes: no banner.
  await expect(page.getByTestId("pay-banner")).toHaveCount(0);
  await expect(page.getByTestId("pay-amount")).toBeVisible();
  await page.getByTestId("pay-payee-change").click();
  await expect(page.getByTestId("pay-address")).toBeVisible();
  await page.getByTestId("pay-address").fill("zzz");
  await expect(page.getByTestId("pay-picker-none")).toBeVisible();
});

test("IOS-050 Accept and pay accepts the request and pays it under one passphrase", async ({ page }) => {
  const errors = await openPay(page);
  await pickerRow(page, GRACE).click();
  await expect(page.getByTestId("pay-banner")).toContainText("Accept and pay accepts it and pays in one step.");
  await fillAmount(page, "0.02");
  const sheet = page.getByTestId("pay-confirm");
  await expect(sheet).toContainText(`Accept ${GRACE}'s contact request and send this payment?`);
  await expect(sheet.getByTestId("pay-confirm-accept")).toContainText("Accepted with this payment");
  await expect(sheet.getByTestId("pay-confirm-send")).toHaveText("Accept and pay");
  await send(page);
  await expect(page.getByTestId("pay-result-sent")).toBeVisible();
  await expect(page.getByTestId("pay-result-note")).toHaveText(`You and ${GRACE} are now contacts.`);
  // One credential: no grant sheet asked again; the lease ended with the broadcast.
  await expect(page.getByTestId("grant-sheet")).toHaveCount(0);
  expect(await world(page, (w) => w.dashpay.contacts.find((c) => c.summary.username === "grace")?.summary.relation)).toBe("contact");
  expect(await world(page, (w) => w.leases.filter((l) => l.flow === "acceptAndPay").map((l) => l.state.kind))).toEqual(["ended"]);
  await page.getByTestId("pay-result-close").click();
  // Paying again is a plain payment (D11).
  await fillAmount(page, "0.01");
  await expect(page.getByTestId("pay-confirm-send")).toHaveText("Send");
  await expect(page.getByTestId("pay-confirm-accept")).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("IOS-050 C8: an accept that went through with a payment that did not says both; Back pays without accepting again", async ({ page }) => {
  await openPay(page);
  await world(page, (w) => (w.send.broadcast = "noPeers"));
  await pickerRow(page, GRACE).click();
  await fillAmount(page, "0.02");
  await send(page);
  await expect(page.getByTestId("pay-result-failed")).toBeVisible();
  await expect(page.getByTestId("pay-result-text")).toHaveText(`You and ${GRACE} are now contacts. No connection to the Dash network. Try again once connected.`);
  expect(await world(page, (w) => w.leases.filter((l) => l.flow === "acceptAndPay").map((l) => l.state.kind))).toEqual(["ended"]);
  await page.getByTestId("pay-result-back").click();
  await world(page, (w) => (w.send.broadcast = "ok"));
  await expect(page.getByTestId("pay-amount")).toHaveValue(/^0\.02/);
  const review = page.getByTestId("pay-continue");
  await review.and(page.locator(":enabled")).waitFor();
  await review.click();
  // Only the accept needed the Dash wallet: this one is paid as any other, from Shielded first.
  await expect(page.getByTestId("pay-balance-confirm")).toContainText("from your Shielded balance");
  await authorize(page, page.getByTestId("pay-balance-go"));
  await expect(page.getByTestId("pay-balance-outcome-title")).toHaveAttribute("data-state", "sent");
  expect(await world(page, (w) => w.leases.filter((l) => l.flow === "acceptAndPay"))).toHaveLength(1);
});

test("an accept whose payment may have gone through holds the next one until that is checked", async ({ page }) => {
  await openPay(page);
  await world(page, (w) => (w.send.broadcast = "unknown"));
  await pickerRow(page, GRACE).click();
  await fillAmount(page, "0.02");
  await send(page);
  await expect(page.getByTestId("pay-result-unknown")).toBeVisible();
  await page.getByTestId("pay-result-close").click();
  const banner = page.getByTestId("pay-banner");
  await expect(banner).toHaveAttribute("data-kind", "paymentLock");
  await expect(banner).toContainText("A payment to this contact may have been sent.");
  await expect(page.getByTestId("pay-amount")).toHaveCount(0);
});

test("an unfunded accept-and-pay offers a top-up and keeps the payment for review", async ({ page }) => {
  await openPay(page);
  await world(page, (w) => (w.dashpay.identities[0].balance = "0"));
  await pickerRow(page, GRACE).click();
  await fillAmount(page, "0.02");
  const rows = await world(page, (w) => w.wallets[0].rows.length);
  await send(page);
  await expect(page.getByTestId("topup-quote")).toBeVisible();
  expect(await world(page, (w) => w.wallets[0].rows.length)).toBe(rows);
  expect(await world(page, (w) => w.dashpay.contacts.find((c) => c.summary.username === "grace")?.summary.relation)).toBe("pendingIncoming");
  expect(await world(page, (w) => w.leases.filter((l) => l.flow === "acceptAndPay").map((l) => l.state.kind))).toEqual(["ended"]);
  await page.getByTestId("topup-back").click();
  await expect(page.getByTestId("topup-sheet")).toHaveCount(0);
  await page.getByTestId("pay-confirm-passphrase").fill("wrong");
  await page.getByTestId("pay-confirm-send").click();
  await expect(page.getByTestId("pay-confirm-error")).toHaveText("The passphrase you entered was incorrect.");
  await send(page);
  await authorize(page, page.getByTestId("topup-pay"));
  await expect(page.getByTestId("topup-body")).toHaveAttribute("data-outcome", "applied");
  await page.getByTestId("topup-done").click();
  await expect(page.getByTestId("pay-confirm")).toHaveCount(0);
  await expect(page.getByTestId("pay-amount")).toHaveValue(/^0\.02/);
  const review = page.getByTestId("pay-continue");
  await review.and(page.locator(":enabled")).waitFor();
  await review.click();
  await send(page);
  await expect(page.getByTestId("pay-result-sent")).toBeVisible();
});

test("IOS-050 Accept and pay when another device accepted first pays under the same lease", async ({ page }) => {
  await openPay(page);
  await pickerRow(page, GRACE).click();
  await fillAmount(page, "0.02");
  await expect(page.getByTestId("pay-confirm-send")).toHaveText("Accept and pay");
  // Accepted elsewhere while the sheet was open: the engine says `contact.already_contact`.
  await world(page, (w) => {
    const grace = w.dashpay.contacts.find((c) => c.summary.username === "grace")!;
    grace.summary = { ...grace.summary, relation: "contact" };
  });
  await send(page);
  await expect(page.getByTestId("pay-result-sent")).toBeVisible();
  await expect(page.getByTestId("pay-result-note")).toHaveText(`You and ${GRACE} are now contacts.`);
  expect(await world(page, (w) => w.leases.filter((l) => l.flow === "acceptAndPay").map((l) => l.state.kind))).toEqual(["ended"]);
});

test("IOS-050 the lock banner: an unknown outcome locks the contact until Check again finds the payment", async ({ page }) => {
  await openPay(page);
  await page.getByTestId("pay-frequent-chip").first().click();
  await world(page, (w) => (w.send.broadcast = "unknown"));
  await fillAmount(page, "0.01");
  await send(page);
  await expect(page.getByTestId("pay-result-unknown")).toBeVisible();
  await page.getByTestId("pay-result-close").click();
  const banner = page.getByTestId("pay-banner");
  await expect(banner).toHaveAttribute("data-kind", "paymentLock");
  await expect(banner).toContainText("A payment to this contact may have been sent.");
  await expect(page.getByTestId("pay-amount")).toHaveCount(0);
  await page.getByTestId("pay-banner-check").click();
  await expect(page.getByTestId("pay-lock-resolve")).toHaveText("The payment was sent. You can pay this contact again.");
  await expect(page.getByTestId("pay-banner")).toHaveCount(0);
  await expect(page.getByTestId("pay-amount")).toBeVisible();
  // A new payment's lock is not answered by the old Check again.
  await fillAmount(page, "0.01");
  await send(page);
  await expect(page.getByTestId("pay-result-unknown")).toBeVisible();
  await page.getByTestId("pay-result-close").click();
  await expect(page.getByTestId("pay-banner")).toHaveAttribute("data-kind", "paymentLock");
  await expect(page.getByTestId("pay-contact-form")).not.toContainText("The payment was sent.");
});

test("IOS-050 an unknown contact payment's Try again: an immediate unknown answer is counted, then it is sent", async ({ page }) => {
  await openPay(page);
  await page.getByTestId("pay-frequent-chip").first().click();
  await world(page, (w) => (w.send.broadcast = "unknown"));
  await fillAmount(page, "0.01");
  await send(page);
  const unknown = page.getByTestId("pay-result-unknown");
  await expect(unknown).toHaveAttribute("data-retries", "0");
  // The retry answers unknown at once: the sheet's counter (the GL's marker, D23) still moves.
  for (const n of ["1", "2"]) {
    await page.getByTestId("pay-result-retry").click();
    await expect(unknown).toHaveAttribute("data-retries", n);
    await expect(page.getByTestId("pay-result-retry")).toBeEnabled();
  }
  await world(page, (w) => (w.send.broadcast = "ok"));
  await page.getByTestId("pay-result-retry").click();
  await expect(page.getByTestId("pay-result-sent")).toHaveAttribute("data-retries", "3");
});

test("IOS-050 a scenario's lock: Check again says unknown, then not sent; the broken channel shows next", async ({ page }) => {
  await openPay(page);
  await pickerRow(page, "dave").click();
  await expect(page.getByTestId("pay-banner")).toHaveAttribute("data-kind", "paymentLock");
  await page.getByTestId("pay-banner-check").click();
  await expect(page.getByTestId("pay-lock-resolve")).toHaveText("Still not known. Check again once the wallet has synced.");
  await world(page, (w) => (w.send.lockEvidence = "notSent"));
  await page.getByTestId("pay-banner-check").click();
  await expect(page.getByTestId("pay-lock-resolve")).toHaveText("The payment was not sent. You can pay this contact again.");
  await expect(page.getByTestId("pay-banner")).toHaveAttribute("data-kind", "broken");
  await page.getByTestId("pay-banner-show").waitFor({ state: "detached" });
});

test("IOS-050 unlocked for mixing only: the banner offers the full unlock", async ({ page }) => {
  await openPay(page, "dashpay-contacts-mixing-only");
  await pickerRow(page, "Bob Builder").click();
  await expect(page.getByTestId("pay-banner")).toHaveAttribute("data-kind", "mixingOnly");
  await page.getByTestId("pay-banner-unlock").click();
  await expect(page.getByTestId("unlock-sheet")).toBeVisible();
});

test("IOS-050 without an identity the tab is one Join DashPay line", async ({ page }) => {
  await openPay(page, "dashpay-no-identity");
  await expect(page.getByTestId("pay-contact-none")).toContainText("Join DashPay");
  await expect(page.getByTestId("pay-contact-join")).toBeVisible();
});

test("IOS-074 the pane's Pay and Accept and pay open the tab on that contact", async ({ page }) => {
  await page.goto(fixtureUrl("dashpay-registered", "light"));
  await page.getByTestId("toolbar").waitFor();
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "contacts" }));
  const row = (name: string) => page.getByTestId("contact-row").filter({ has: page.locator(".contact-row-name", { hasText: name }) });
  await row("Bob Builder").click();
  await page.getByTestId("contact-pay").click();
  await expect(page.getByTestId("page-pay")).toBeVisible();
  await expect(page.getByTestId("pay-payee-name")).toHaveText("Bob Builder");
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "contacts" }));
  await row(GRACE).click();
  await page.getByTestId("contact-accept-pay").click();
  await expect(page.getByTestId("pay-payee-name")).toHaveText(GRACE);
  await expect(page.getByTestId("pay-banner")).toContainText("Accept and pay");
  // dave's lock: the pane says so and Pay leads to the banner.
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "contacts" }));
  await row("dave").click();
  await expect(page.getByTestId("contact-pane-note")).toHaveText("A payment to this contact may have been sent. Send shows it.");
  await page.getByTestId("contact-pay").click();
  await expect(page.getByTestId("pay-banner")).toHaveAttribute("data-kind", "paymentLock");
});

const STATES: Record<string, { scenario?: string; go: (page: Page) => Promise<unknown> }> = {
  chooser: { go: (page) => page.getByTestId("pay-frequent").waitFor() },
  form: {
    go: async (page) => {
      await pickerRow(page, "Carol").click();
      await sendFromDash(page);
      await page.getByTestId("pay-amount").fill("0.01");
      await page.getByTestId("pay-fee-line").waitFor();
    },
  },
  lock: { go: async (page) => (await pickerRow(page, "dave").click(), page.getByTestId("pay-banner-check").waitFor()) },
  "accept-confirm": {
    go: async (page) => {
      await pickerRow(page, GRACE).click();
      await fillAmount(page, "0.02");
      await page.getByTestId("pay-confirm-passphrase").waitFor();
    },
  },
  none: { scenario: "dashpay-no-identity", go: (page) => page.getByTestId("pay-contact-none").waitFor() },
};

for (const theme of FUNCTIONAL_THEMES) {
  for (const [name, { scenario, go }] of Object.entries(STATES)) {
    test(`pay-contact ${name} ${theme}: 0 serious axe issues`, async ({ page }, info) => {
      const errors = await openPay(page, scenario, theme);
      await go(page);
      await fontsReady(page);
      await page.screenshot({ path: artifactPath(info, `${theme}-pay-contact-${name}.png`) });
      expect(await seriousAxeViolations(page)).toEqual([]);
      expect(errors).toEqual([]);
    });
  }
}

test("ROW73 coins that change while the confirm sheet is up re-check nothing behind it, and Cancel checks again", async ({ page }) => {
  await openPay(page);
  await page.getByTestId("pay-frequent-chip").first().click();
  await sendFromDash(page);
  const form = page.getByTestId("pay-contact-form");
  const available = page.getByText(/^Available: /);
  await expect(available).toBeVisible();
  const before = await available.textContent();
  await fillAmount(page, "0.25");
  // Every coin goes (another device spent them), and the engine says so.
  await page.evaluate(`(() => {
    const f = window.__dwFixture;
    const w = f.world.wallets[0];
    for (const u of w.coins) u.spendable = false;
    f.emit({ kind: "balances", network: f.world.launch.network.dirName, walletId: w.summary.walletId, balances: w.summary.balances });
  })()`);
  const calls = () => page.evaluate(() => window.__dwFixture!.calls.length);
  let last = -1;
  await expect
    .poll(
      async () => {
        const n = await calls();
        const quiet = n === last;
        last = n;
        return quiet;
      },
      { intervals: [750], timeout: 15_000 },
    )
    .toBe(true);
  await expect(form.locator(".field-error")).toHaveCount(0);
  await expect(page.getByTestId("pay-problem")).toHaveCount(0);
  await expect(available).toHaveText(before!);
  await page.getByTestId("pay-confirm-cancel").click();
  await expect(page.getByTestId("pay-problem")).toContainText("The amount exceeds");
  await expect(page.getByTestId("pay-continue")).toBeDisabled();
});

test("ROW73 a payment of all the normal funds shows no refusal behind its result, and Close starts a new payment", async ({ page }) => {
  await openPay(page);
  // One unmixed coin and one still being mixed; the fixture's mixing figures are shares of the confirmed balance.
  await world(page, (w) => {
    const wallet = w.wallets[0];
    const c = wallet.coins[0];
    const coin = (vout: number, amount: number, extra: object) => ({ ...c, outpoint: { ...c.outpoint, vout }, amount, spendable: true, confirmations: 10, ...extra });
    wallet.coins = [coin(1, 50_000_000, { coinjoinDenominated: false, coinjoinRounds: null }), coin(2, 100_001_000, { coinjoinDenominated: true, coinjoinRounds: 1 })];
    const b = wallet.summary.balances!;
    wallet.summary = { ...wallet.summary, balances: { ...b, confirmed: 150_001_000, total: b.total - b.confirmed + 150_001_000 } };
    w.coinjoin.settings.targetAmountDash = 0.01;
    w.coinjoin.settings.enabled = true;
    w.coinjoin.mixers[wallet.summary.walletId] = {
      state: "mixing",
      stopReason: null,
      status: { kind: "mixingInProgress" },
      progress: { overallPercent: 20, denominatedPercent: 100, partiallyMixedPercent: 100, mixedPercent: 0, averageRounds: 1 },
      sessions: [],
      queueSize: 0,
    };
  });
  await page.evaluate(`(() => { const f = window.__dwFixture; f.emit({ kind: "coinJoin", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId }); })()`);
  await page.getByTestId("pay-frequent-chip").first().click();
  await page.getByTestId("pay-subtract-fee").check();
  await sendFromDash(page);
  await page.getByTestId("pay-amount").fill("0.5");
  await page.getByTestId("pay-fee-line").waitFor();
  await page.getByTestId("pay-continue").and(page.locator(":enabled")).click();
  await send(page);
  await expect(page.getByTestId("pay-result-sent")).toBeVisible();
  // The payment's events reach the form behind the result: wait until the app is quiet again.
  const calls = () => page.evaluate(() => [...window.__dwFixture!.calls]);
  const at = (await calls()).lastIndexOf("draft_broadcast");
  await expect.poll(async () => (await calls()).length).toBeGreaterThan(at + 1);
  let last = -1;
  await expect
    .poll(
      async () => {
        const n = (await calls()).length;
        const quiet = n === last;
        last = n;
        return quiet;
      },
      { intervals: [750], timeout: 15_000 },
    )
    .toBe(true);
  const form = page.getByTestId("pay-contact-form");
  await expect(form.locator(".field-error")).toHaveCount(0);
  await expect(page.getByTestId("pay-problem")).toHaveCount(0);

  await page.getByTestId("pay-result-close").click();
  await expect(page.getByTestId("pay-result")).toHaveCount(0);
  await expect(page.getByTestId("pay-amount")).toHaveValue("");
  await expect(form.locator(".field-error")).toHaveCount(0);
  await expect(page.getByTestId("pay-continue")).toBeDisabled();
  expect((await calls()).filter((c) => c === "draft_prepare" || c === "draft_broadcast")).toEqual(["draft_prepare", "draft_broadcast"]);
});

for (const theme of FUNCTIONAL_THEMES) {
  test(`private request cannot be paid (${theme})`, async ({ page }, info) => {
    await openPay(page, "dashpay-private-request", theme);
    await pickerRow(page, GRACE).click();
    await page.getByTestId("pay-amount").fill("0.02");
    const refusal = page.getByText("They sent you a private contact request, which this version can't pay. You can ignore it in Contacts.");
    await expect(refusal).toBeVisible();
    await expect(page.getByTestId("pay-continue")).toBeDisabled();
    await refusal.scrollIntoViewIfNeeded();
    await fontsReady(page);
    await page.screenshot({ path: artifactPath(info, `private-request-pay-${theme}.png`) });
  });
}

test("a contact payment whose prepare fails inside the engine reads as a plain not-sent result; its message is under Details only", async ({ page }) => {
  await openPay(page);
  await page.evaluate(() => window.__dwFixture!.fail("draft_prepare", "none"));
  await pickerRow(page, "Bob Builder").click();
  await fillAmount(page, "0.02");
  await send(page);
  await expect(page.getByTestId("pay-result-failed")).toBeVisible();
  // Any failure of a contact payment's prepare sent nothing; the engine's words wait under Details.
  await expect(page.getByTestId("pay-result-text")).toHaveText("No money was sent. Try again.");
  await expect(page.getByTestId("pay-result").getByText(/fixture: an internal error/)).toBeHidden();
  await page.getByTestId("pay-result-error-toggle").click();
  await expect(page.getByTestId("pay-result-error-code")).toContainText("internal: fixture: an internal error with no data");
});
