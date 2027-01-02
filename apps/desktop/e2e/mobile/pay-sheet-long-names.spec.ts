import { expect, test, type Page } from "./base";
import { authorize, sendFromDash } from "../helpers";
import { LONG_MALLORY_LINK, LONG_NAME, longBob, longBobNamed, longGrace, longMallory, namesCut, reachedByScroll, sheetOverruns } from "../sheetFits";
import { openPhone, settle, tab } from "./phone";

// A contact shown by a username of 63 characters, which has nowhere to break: every pay sheet that names it, its title
// and its words, wraps the name inside the sheet and draws it whole. Nothing runs past the sheet or scrolls sideways.

const os = (n: string) => (n.startsWith("android") ? "android" : "ios");
const key = (k: string) => `amount-key-${k === "." ? "point" : k}`;

async function openPay(page: Page, width: number, height: number, scale: string, project: string) {
  await page.setViewportSize({ width, height });
  await openPhone(page, "dashpay-registered", "light", scale === "1" ? "" : `&textScale=${scale}`, os(project));
  await longBob(page);
  await tab(page, "contacts");
  await page.getByTestId("contacts-group-contacts").getByTestId("contact-row").filter({ hasText: LONG_NAME.slice(0, 12) }).first().tap();
  await page.getByTestId("contact-pay").tap();
}

async function typeAmount(page: Page, amount: string) {
  await sendFromDash(page);
  await page.getByTestId("pay-amount").tap().catch(() => undefined);
  for (const k of amount) await page.getByTestId(key(k)).tap();
}

/** Nothing past the sheet, the payee's name and @username lines not cut, and where the sheet names the payee (`named`),
 * the whole name in its text (`where` names a place it shows). */
async function fits(page: Page, where: string, named = true) {
  await settle(page);
  expect(await sheetOverruns(page), where).toEqual([]);
  expect(await namesCut(page), where).toEqual([]);
  if (named) expect(await page.locator(".sheet").last().innerText(), where).toContain(LONG_NAME);
}

/** Send to someone found by that username, paid from `from` (the From list's row). */
async function payUsername(page: Page, width: number, height: number, scale: string, project: string, from: "core" | "shielded" | "platform") {
  await page.setViewportSize({ width, height });
  await openPhone(page, "dashpay-registered", "light", scale === "1" ? "" : `&textScale=${scale}`, os(project));
  await longMallory(page);
  await page.getByTestId("shortcut-send").tap();
  await page.getByTestId("pay-address").fill(LONG_MALLORY_LINK);
  await page.getByTestId("pay-recipient-note").waitFor();
  await page.getByTestId("pay-from-fold").tap();
  const list = page.getByRole("dialog", { name: "From" });
  await page.getByTestId("pay-from-" + from).tap();
  // Picking the row already picked leaves the list open.
  if (!(await list.waitFor({ state: "detached", timeout: 2_000 }).then(() => true, () => false))) await list.getByRole("button", { name: "Close" }).tap();
  await expect(list).toHaveCount(0);
  await typeAmount(page, "0.01");
  await page.getByTestId("pay-continue").tap();
}

/** Accept and pay for a contact request from Grace, shown by that username: its review. */
async function acceptReview(page: Page, width: number, height: number, scale: string, project: string, lang = "en") {
  await page.setViewportSize({ width, height });
  await openPhone(page, "dashpay-registered", "light", `${scale === "1" ? "" : `&textScale=${scale}`}${lang === "en" ? "" : `&lang=${lang}`}`, os(project));
  await longGrace(page);
  await page.getByTestId("shortcut-send").tap();
  await page.getByTestId("pay-address").tap();
  await page.getByTestId("pay-picker-row").filter({ hasText: LONG_NAME.slice(0, 12) }).first().tap();
  await typeAmount(page, "0.02");
  await page.getByTestId("pay-fee-line").waitFor();
  await page.getByTestId("pay-continue").tap();
  await page.getByTestId("pay-confirm-accept").waitFor({ timeout: 20_000 });
  await expect(page.getByTestId("pay-confirm-send")).toBeEnabled({ timeout: 15_000 });
}

for (const [width, height] of [[360, 640], [390, 844]] as const)
  for (const scale of ["1", "1.3"]) {
    test(`from the Dash wallet at ${width} × ${height}, text ${scale}: the review and the result keep the name inside`, async ({ page }, info) => {
      await openPay(page, width, height, scale, info.project.name);
      await typeAmount(page, "0.25");
      await page.getByTestId("pay-fee-line").waitFor();
      await page.getByTestId("pay-continue").tap();
      const send = page.getByTestId("pay-confirm-send");
      await expect(send).toBeEnabled({ timeout: 15_000 });
      await fits(page, "review");
      await send.tap();
      await page.getByTestId("pay-result").waitFor();
      await fits(page, "result");
    });
    test(`accepting a contact request with the payment at ${width} × ${height}, text ${scale}: the question keeps the name inside`, async ({ page }, info) => {
      await page.setViewportSize({ width, height });
      await openPhone(page, "dashpay-registered", "light", scale === "1" ? "" : `&textScale=${scale}`, os(info.project.name));
      await longGrace(page);
      await page.getByTestId("shortcut-send").tap();
      await page.getByTestId("pay-address").tap();
      await page.getByTestId("pay-picker-row").filter({ hasText: LONG_NAME.slice(0, 12) }).first().tap();
      await typeAmount(page, "0.02");
      await page.getByTestId("pay-fee-line").waitFor();
      await page.getByTestId("pay-continue").tap();
      await page.getByTestId("pay-confirm-accept").waitFor({ timeout: 20_000 });
      await fits(page, "accept review");
    });
    test(`the result of accepting a contact request with the payment at ${width} × ${height}, text ${scale}: its note keeps the name inside`, async ({ page }, info) => {
      await page.setViewportSize({ width, height });
      await openPhone(page, "dashpay-registered", "light", scale === "1" ? "" : `&textScale=${scale}`, os(info.project.name));
      await longGrace(page);
      await page.getByTestId("shortcut-send").tap();
      await page.getByTestId("pay-address").tap();
      await page.getByTestId("pay-picker-row").filter({ hasText: LONG_NAME.slice(0, 12) }).first().tap();
      await typeAmount(page, "0.02");
      await page.getByTestId("pay-fee-line").waitFor();
      await page.getByTestId("pay-continue").tap();
      await page.getByTestId("pay-confirm-accept").waitFor({ timeout: 20_000 });
      const send = page.getByTestId("pay-confirm-send");
      await expect(send).toBeEnabled({ timeout: 15_000 });
      await send.tap();
      await expect(page.getByTestId("pay-result-note")).toContainText(LONG_NAME);
      await fits(page, "accept result");
    });
    test(`paying a username from the Dash wallet at ${width} × ${height}, text ${scale}: the review, the result and the contact request offered after keep the name inside`, async ({ page }, info) => {
      await payUsername(page, width, height, scale, info.project.name, "core");
      const send = page.getByTestId("pay-confirm-send");
      await expect(send).toBeEnabled({ timeout: 15_000 });
      await fits(page, "review");
      await send.tap();
      await page.getByTestId("pay-result-sent").waitFor();
      await fits(page, "result");
      await page.getByTestId("pay-result-close").tap();
      await page.getByTestId("pay-contact-offer").waitFor();
      await fits(page, "offer");
    });
    test(`the contact request sent from the offer after paying a username at ${width} × ${height}, text ${scale}: its line keeps the name inside`, async ({ page }, info) => {
      await payUsername(page, width, height, scale, info.project.name, "core");
      const send = page.getByTestId("pay-confirm-send");
      await expect(send).toBeEnabled({ timeout: 15_000 });
      await send.tap();
      await page.getByTestId("pay-result-sent").waitFor();
      await page.getByTestId("pay-result-close").tap();
      await page.getByTestId("pay-contact-offer").waitFor();
      await authorize(page, page.getByTestId("pay-found-send"));
      await expect(page.getByTestId("pay-found-line")).toContainText("Contact request sent.");
      await fits(page, "offer, request sent");
    });
    for (const [from, go, outcome] of [["shielded", "shielded-go", "shielded-outcome-title"], ["platform", "platform-send-go", "platform-send-outcome-title"]] as const)
      test(`paying a username from the ${from} balance at ${width} × ${height}, text ${scale}: the review keeps the name inside, and the result too`, async ({ page }, info) => {
        await payUsername(page, width, height, scale, info.project.name, from);
        await expect(page.getByTestId(go)).toBeEnabled({ timeout: 15_000 });
        await fits(page, "review");
        await authorize(page, page.getByTestId(go));
        await page.getByTestId(outcome).waitFor();
        // That result names no one.
        await fits(page, "result", false);
      });
    for (const lang of ["en", "ar"])
    for (const end of ["notSent", "unknown", "changed"] as const)
      test(`accepting a contact request whose payment ${end === "changed" ? "changed" : end === "notSent" ? "was not sent" : "has an unknown outcome"} at ${width} × ${height}, text ${scale}${lang === "ar" ? ", in Arabic" : ""}: the result keeps the name inside`, async ({ page }, info) => {
        await acceptReview(page, width, height, scale, info.project.name, lang);
        await page.evaluate((e) => {
          const w = window.__dwFixture!.world;
          if (e === "changed") w.wallets[0].coins.filter((u) => u.spendable).toSorted((a, b) => b.amount - a.amount)[0].spendable = false;
          else w.send.broadcast = e === "notSent" ? "noPeers" : "unknown";
        }, end);
        await page.getByTestId("pay-confirm-send").tap();
        await expect(page.getByTestId("pay-result-text")).toContainText(LONG_NAME);
        await fits(page, "accept result " + end);
      });
    test(`a contact shown by a display name over a 63-character username at ${width} × ${height}, text ${scale}: the Platform-balance confirm keeps both inside`, async ({ page }, info) => {
      await page.setViewportSize({ width, height });
      await openPhone(page, "dashpay-registered", "light", scale === "1" ? "" : `&textScale=${scale}`, os(info.project.name));
      await longBobNamed(page);
      await tab(page, "contacts");
      await page.getByTestId("contacts-group-contacts").getByTestId("contact-row").filter({ hasText: "Bob Builder" }).first().tap();
      await page.getByTestId("contact-pay").tap();
      await page.getByTestId("pay-from-fold").tap();
      await page.getByTestId("pay-from-platform").tap();
      await typeAmount(page, "0.1");
      await page.getByTestId("pay-continue").tap();
      await page.getByTestId("pay-balance-go").waitFor();
      await expect(page.getByTestId("pay-balance-payee")).toContainText("Bob Builder");
      await fits(page, "confirm");
    });
    for (const end of ["sent", "notSent", "pending"] as const)
      test(`from the Platform balance, ${end}, at ${width} × ${height}, text ${scale}: the confirm and the result keep the name inside`, async ({ page }, info) => {
        await openPay(page, width, height, scale, info.project.name);
        await page.getByTestId("pay-from-fold").tap();
        await page.getByTestId("pay-from-platform").tap();
        await typeAmount(page, "0.1");
        await page.getByTestId("pay-continue").tap();
        await page.getByTestId("pay-balance-go").waitFor();
        await fits(page, "confirm");
        // At 360 × 640, text 1.3 the confirm is taller than the screen: its body scrolls to Cancel and Send.
        if (width === 360 && scale === "1.3")
          expect(await reachedByScroll(page, ["pay-balance-cancel", "pay-balance-go"])).toEqual({
            "pay-balance-cancel": { scrolls: true, hit: true },
            "pay-balance-go": { scrolls: true, hit: true },
          });
        await page.evaluate((e) => (window.__dwFixture!.world.pending.platform!.nextPayout = e), end);
        await authorize(page, page.getByTestId("pay-balance-go"));
        await page.getByTestId("pay-balance-outcome-title").waitFor();
        await fits(page, end);
      });
  }
