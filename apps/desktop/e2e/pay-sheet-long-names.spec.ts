import { expect, test, type Page } from "@playwright/test";
import { authorize, fixtureUrl, sendFromDash } from "./helpers";
import { LONG_MALLORY_LINK, LONG_NAME, longBob, longBobNamed, longGrace, longMallory, namesCut, sheetOverruns } from "./sheetFits";

// In a window, as on a phone: a contact shown by a 63-character username keeps it inside every pay sheet that names it.

async function openPay(page: Page, width: number, height: number) {
  await page.setViewportSize({ width, height });
  await page.goto(fixtureUrl("dashpay-registered", "light"));
  await page.getByTestId("toolbar").waitFor();
  await longBob(page);
  // Contacts reads its list afresh: the contact's page, then its Pay.
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "contacts" }));
  await page.getByTestId("contact-row").filter({ hasText: LONG_NAME.slice(0, 12) }).first().click();
  await page.getByTestId("contact-pay").click();
  await page.getByTestId("pay-from").waitFor();
}

/** Send to someone found by that username, paid from `from`. */
async function payUsername(page: Page, width: number, height: number, from: "core" | "shielded" | "platform") {
  await page.setViewportSize({ width, height });
  await page.goto(fixtureUrl("dashpay-registered", "light"));
  await page.getByTestId("toolbar").waitFor();
  await longMallory(page);
  await page.getByTestId("sidebar-pay").click();
  await page.getByRole("combobox", { name: "Send to" }).fill(LONG_MALLORY_LINK);
  await page.getByTestId("pay-recipient-note").waitFor();
  await page.getByTestId("pay-from-" + from).getByRole("radio").check();
  await sendFromDash(page);
  await page.getByTestId("pay-amount").fill("0.01");
  await page.getByTestId("pay-continue").and(page.locator(":enabled")).click();
}

/** Nothing past the sheet, the payee's name and @username lines not cut, and where the sheet names the payee (`named`),
 * the whole name in its text. A window's result for a payment from the Dash wallet names no one. */
async function fits(page: Page, where: string, named = true) {
  await page.evaluate(() => document.fonts.ready);
  expect(await sheetOverruns(page), where).toEqual([]);
  expect(await namesCut(page), where).toEqual([]);
  if (named) expect(await page.locator(".sheet").last().innerText(), where).toContain(LONG_NAME);
}

/** Accept and pay for a contact request from Grace, shown by that username: its review, the passphrase typed. */
async function acceptReview(page: Page, width: number, height: number, lang = "en") {
  await page.setViewportSize({ width, height });
  await page.goto(fixtureUrl("dashpay-registered", "light", lang === "en" ? "" : `&lang=${lang}`));
  await page.getByTestId("toolbar").waitFor();
  await longGrace(page);
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "pay" }));
  await page.getByTestId("pay-contacts").click();
  await page.getByTestId("pay-picker-row").filter({ hasText: LONG_NAME.slice(0, 12) }).first().click();
  await sendFromDash(page);
  await page.getByTestId("pay-amount").fill("0.02");
  await page.getByTestId("pay-fee-line").waitFor();
  await page.getByTestId("pay-continue").and(page.locator(":enabled")).click();
  await page.getByTestId("pay-confirm-accept").waitFor();
  await page.getByTestId("pay-confirm-passphrase").fill("demo");
}

for (const [width, height] of [[920, 600], [1280, 820]] as const) {
  test(`from the Dash wallet in a ${width} × ${height} window: the review and the result keep the name inside`, async ({ page }) => {
    await openPay(page, width, height);
    await sendFromDash(page);
    await page.getByTestId("pay-amount").fill("0.25");
    await page.getByTestId("pay-fee-line").waitFor();
    await page.getByTestId("pay-continue").click();
    await page.getByTestId("pay-confirm-passphrase").waitFor();
    await fits(page, "review");
    await page.getByTestId("pay-confirm-passphrase").fill("demo");
    await page.getByTestId("pay-confirm-send").click();
    await page.getByTestId("pay-result").waitFor();
    await fits(page, "result", false);
  });
  test(`accepting a contact request with the payment in a ${width} × ${height} window: the question keeps the name inside`, async ({ page }) => {
    await page.setViewportSize({ width, height });
    await page.goto(fixtureUrl("dashpay-registered", "light"));
    await page.getByTestId("toolbar").waitFor();
    await longGrace(page);
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "pay" }));
    await page.getByTestId("pay-contacts").click();
    await page.getByTestId("pay-picker-row").filter({ hasText: LONG_NAME.slice(0, 12) }).first().click();
    await page.getByTestId("pay-amount").fill("0.02");
    await page.getByTestId("pay-fee-line").waitFor();
    await page.getByTestId("pay-continue").and(page.locator(":enabled")).click();
    await page.getByTestId("pay-confirm-accept").waitFor();
    await fits(page, "accept review");
  });
  test(`the result of accepting a contact request with the payment in a ${width} × ${height} window: its note, under Details, keeps the name inside`, async ({ page }) => {
    await page.setViewportSize({ width, height });
    await page.goto(fixtureUrl("dashpay-registered", "light"));
    await page.getByTestId("toolbar").waitFor();
    await longGrace(page);
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "pay" }));
    await page.getByTestId("pay-contacts").click();
    await page.getByTestId("pay-picker-row").filter({ hasText: LONG_NAME.slice(0, 12) }).first().click();
    await page.getByTestId("pay-amount").fill("0.02");
    await page.getByTestId("pay-fee-line").waitFor();
    await page.getByTestId("pay-continue").and(page.locator(":enabled")).click();
    await page.getByTestId("pay-confirm-accept").waitFor();
    await page.getByTestId("pay-confirm-passphrase").fill("demo");
    await page.getByTestId("pay-confirm-send").click();
    await page.getByTestId("pay-result-sent").waitFor();
    await page.getByTestId("pay-result-details-toggle").click();
    await expect(page.getByTestId("pay-result-note")).toContainText(LONG_NAME);
    await fits(page, "accept result, Details open", false);
  });
  test(`paying a username from the Dash wallet in a ${width} × ${height} window: the review and the contact request offered after keep the name inside`, async ({ page }) => {
    await payUsername(page, width, height, "core");
    await page.getByTestId("pay-confirm-passphrase").waitFor();
    await fits(page, "review");
    await page.getByTestId("pay-confirm-passphrase").fill("demo");
    await page.getByTestId("pay-confirm-send").click();
    await page.getByTestId("pay-result-sent").waitFor();
    await fits(page, "result", false);
    await page.getByTestId("pay-result-close").click();
    await page.getByTestId("pay-contact-offer").waitFor();
    await fits(page, "offer");
  });
  test(`the contact request sent from the offer after paying a username in a ${width} × ${height} window: its line keeps the name inside`, async ({ page }) => {
    await payUsername(page, width, height, "core");
    await page.getByTestId("pay-confirm-passphrase").fill("demo");
    await page.getByTestId("pay-confirm-send").click();
    await page.getByTestId("pay-result-sent").waitFor();
    await page.getByTestId("pay-result-close").click();
    await page.getByTestId("pay-contact-offer").waitFor();
    await authorize(page, page.getByTestId("pay-found-send"));
    await expect(page.getByTestId("pay-found-line")).toContainText("Contact request sent.");
    await fits(page, "offer, request sent");
  });
  for (const [from, go, outcome] of [["shielded", "shielded-go", "shielded-outcome-title"], ["platform", "platform-send-go", "platform-send-outcome-title"]] as const)
    test(`paying a username from the ${from} balance in a ${width} × ${height} window: the review keeps the name inside, and the result too`, async ({ page }) => {
      await payUsername(page, width, height, from);
      await expect(page.getByTestId(go)).toBeEnabled({ timeout: 15_000 });
      await fits(page, "review");
      await authorize(page, page.getByTestId(go));
      await page.getByTestId(outcome).waitFor();
      await fits(page, "result", false);
    });
  for (const lang of ["en", "ar"])
  for (const end of ["notSent", "unknown", "changed"] as const)
    test(`accepting a contact request whose payment ${end === "changed" ? "changed" : end === "notSent" ? "was not sent" : "has an unknown outcome"} in a ${width} × ${height} window${lang === "ar" ? ", in Arabic" : ""}: the result keeps the name inside`, async ({ page }) => {
      await acceptReview(page, width, height, lang);
      await page.evaluate((e) => {
        const w = window.__dwFixture!.world;
        if (e === "changed") w.wallets[0].coins.filter((u) => u.spendable).toSorted((a, b) => b.amount - a.amount)[0].spendable = false;
        else w.send.broadcast = e === "notSent" ? "noPeers" : "unknown";
      }, end);
      await page.getByTestId("pay-confirm-send").click();
      await expect(page.getByTestId("pay-result-text")).toContainText(LONG_NAME);
      await fits(page, "accept result " + end, false);
    });
  test(`a contact shown by a display name over a 63-character username in a ${width} × ${height} window: the Platform-balance confirm keeps both inside`, async ({ page }) => {
    await page.setViewportSize({ width, height });
    await page.goto(fixtureUrl("dashpay-registered", "light"));
    await page.getByTestId("toolbar").waitFor();
    await longBobNamed(page);
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "contacts" }));
    await page.getByTestId("contact-row").filter({ hasText: "Bob Builder" }).first().click();
    await page.getByTestId("contact-pay").click();
    await page.getByTestId("pay-from").waitFor();
    await page.getByTestId("pay-from-platform").locator("input").check();
    await page.getByTestId("pay-amount").fill("0.1");
    await page.getByTestId("pay-fee-line").waitFor();
    await page.getByTestId("pay-continue").click();
    await page.getByTestId("pay-balance-confirm").waitFor();
    await expect(page.getByTestId("pay-balance-payee")).toContainText("Bob Builder");
    await fits(page, "confirm");
  });
  for (const end of ["sent", "notSent", "pending"] as const)
    test(`from the Platform balance, ${end}, in a ${width} × ${height} window: the confirm and the result keep the name inside`, async ({ page }) => {
      await openPay(page, width, height);
      await page.getByTestId("pay-from-platform").locator("input").check();
      await page.getByTestId("pay-amount").fill("0.1");
      await page.getByTestId("pay-fee-line").waitFor();
      await page.getByTestId("pay-continue").click();
      await page.getByTestId("pay-balance-confirm").waitFor();
      await fits(page, "confirm");
      await page.evaluate((e) => (window.__dwFixture!.world.pending.platform!.nextPayout = e), end);
      await authorize(page, page.getByTestId("pay-balance-go"));
      await page.getByTestId("pay-balance-outcome-title").waitFor();
      await fits(page, end);
    });
}
