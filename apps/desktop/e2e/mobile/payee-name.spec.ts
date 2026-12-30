import { expect, test, type Page } from "./base";
import { IDENTITY } from "../../src/fixture/dashpay";
import { bareBob, BOB, expectStill, holdLookup, LONG, loseBob, lookups, moveName, paid, watchPlaces } from "../payeeName";
import { openPhone, settle, tab, tapPin } from "./phone";
import { armed, sendFromDash } from "../helpers";

// The contact a phone's review pays, as Platform answers for their username (DP3-06 D26): while it
// is on screen and while its PIN step shows. The window's spec has the rest (e2e/payee-name.spec.ts).

type From = "core" | "platform";
const os = (project: string) => (project.startsWith("android") ? "android" as const : "ios" as const);
const byId = (bare: boolean) => (bare ? BOB : `Bob Builder${BOB}`);
/** A balance's review writes the id under a username that is the name. */
const byName = (bare: boolean, from: From) => (!bare ? "Bob Builder@bob" : from === "core" ? `@${LONG}` : `@${LONG}${BOB}`);
const who = (page: Page, from: From) => from === "core" ? page.getByTestId("pay-confirm-contact").locator(".pay-payee-names") : page.getByTestId("pay-balance-payee");

async function toReview(page: Page, from: From, bare: boolean) {
  await tab(page, "contacts");
  expect(await lookups(page), "the list asks for nothing").toBe(0);
  await page.getByTestId("contacts-group-contacts").getByTestId("contact-row").filter({ hasText: bare ? LONG.slice(0, 12) : "Bob Builder" }).first().tap();
  await page.getByTestId("contact-pay").tap();
  if (from === "platform") {
    await page.getByTestId("pay-from-fold").tap();
    await page.getByTestId("pay-from-platform").tap();
  }
  await sendFromDash(page);
  await page.getByTestId("pay-amount").tap();
  for (const k of "0.1") await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
  await page.getByTestId("pay-continue").tap();
  await who(page, from).waitFor();
  await settle(page);
}

for (const from of ["core", "platform"] as const)
  for (const bare of [false, true])
    for (const answer of ["theirs", "another's"] as const)
      for (const [w, h, scale] of [[360, 640, "1.3"], [390, 844, "1"]] as const)
        test(`an answer under the review moves nothing: ${from}, ${bare ? "63 characters" : "a display name"}, ${answer}, ${w} × ${h}`, async ({ page }, info) => {
          await page.setViewportSize({ width: w, height: h });
          await openPhone(page, "dashpay-registered", "light", `&unlock=pin-nobio&textScale=${scale}`, os(info.project.name));
          if (bare) await bareBob(page);
          if (answer === "another's") await moveName(page, bare ? LONG : "bob");
          const release = await holdLookup(page);
          await toReview(page, from, bare);
          await expect(who(page, from)).toHaveText(byId(bare));
          const places = await watchPlaces(page, from === "core" ? "pay-confirm" : "pay-balance-sheet");
          await release();
          await expect(who(page, from)).toHaveText(answer === "theirs" ? byName(bare, from) : byId(bare));
          await expect(page.getByTestId("pay-payee")).toContainText(answer === "theirs" ? (bare ? `@${LONG}` : "@bob") : BOB);
          await expectStill(places);
          expect(await lookups(page)).toBe(1);
        });

test("the Dash wallet's PIN digits stay typed under either answer, and pay the same contact", async ({ page }, info) => {
  for (const answer of ["theirs", "another's"] as const) {
    await openPhone(page, "dashpay-registered", "light", "&unlock=pin-nobio", os(info.project.name));
    if (answer === "another's") await moveName(page, "bob");
    const release = await holdLookup(page);
    await toReview(page, "core", false);
    await expect(page.getByTestId("pay-confirm-pin-key-1")).toBeEnabled();
    await tapPin(page, "pay-confirm-pin", "123");
    await release();
    await expect(page.getByTestId("pay-payee")).toContainText(answer === "theirs" ? "@bob" : BOB);
    await expect(who(page, "core")).toHaveText(answer === "theirs" ? byName(false, "core") : byId(false));
    await tapPin(page, "pay-confirm-pin", "456");
    await page.getByTestId("pay-result-sent").waitFor();
    expect(await paid(page, "core")).toBe(IDENTITY.bob);
  }
});

for (const answer of ["theirs", "another's", "none"] as const) test(`the phone's own prompt names the contact as the review does: the username is ${answer}`, async ({ page }, info) => {
  await openPhone(page, "dashpay-registered", "light", "&prompt=hold", os(info.project.name));
  if (answer === "another's") await moveName(page, "bob");
  if (answer === "none") await page.evaluate(() => (window.__dwFixture!.world.dashpay!.searchOffline = true));
  await toReview(page, "core", false);
  await expect(who(page, "core")).toHaveText(answer === "theirs" ? byName(false, "core") : byId(false));
  await armed(page.getByTestId("pay-confirm-send"));
  await page.getByTestId("pay-confirm-send").tap();
  const prompt = page.getByTestId("fixture-system-prompt");
  await expect(prompt).toHaveAttribute("aria-label", "Send 0.10 tDASH");
  // Face ID's own prompt shows no text.
  if (os(info.project.name) === "android") await expect(prompt).toContainText(`to ${answer === "theirs" ? "@bob" : BOB}`);
  await page.evaluate(() => window.__dwFixture!.answerPrompt("ok"));
  await page.getByTestId("pay-result-sent").waitFor();
  expect(await paid(page, "core")).toBe(IDENTITY.bob);
});

for (const pin of ["123456", "1234"]) test(`the Dash wallet's PIN digits are cleared when the username they were typed for is lost: ${pin.length} digits`, async ({ page }, info) => {
  await openPhone(page, "dashpay-registered", "light", `&unlock=pin-nobio&pinDigits=${pin.length}`, os(info.project.name));
  await toReview(page, "core", false);
  await expect(who(page, "core")).toHaveText(byName(false, "core"));
  await expect(page.getByTestId("pay-confirm-pin-key-1")).toBeEnabled();
  await tapPin(page, "pay-confirm-pin", pin.slice(0, -1));
  await loseBob(page);
  await expect(who(page, "core")).toHaveText(byId(false));
  // The last digit is a first one now: nothing is sent.
  await tapPin(page, "pay-confirm-pin", pin.slice(-1));
  await settle(page);
  expect(await page.evaluate(() => window.__dwFixture!.calls.includes("draft_broadcast"))).toBe(false);
  await page.getByTestId("pay-confirm-pin-delete").tap();
  await tapPin(page, "pay-confirm-pin", pin);
  await page.getByTestId("pay-result-sent").waitFor();
  expect(await paid(page, "core")).toBe(IDENTITY.bob);
});

const goPin = async (page: Page) => {
  await armed(page.getByTestId("pay-balance-go"));
  await page.getByTestId("pay-balance-go").tap();
  await page.getByTestId("grant-sheet-pin-keys").waitFor();
  await settle(page);
};
const stepSays = (page: Page) => page.getByTestId("pay-balance-sheet").or(page.getByTestId("grant-sheet"));

for (const bare of [false, true]) test(`a username confirmed while the PIN is typed leaves the PIN step as it is: ${bare ? "63 characters" : "a display name"}`, async ({ page }, info) => {
  await openPhone(page, "dashpay-registered", "light", "&unlock=pin-nobio", os(info.project.name));
  if (bare) await bareBob(page);
  const release = await holdLookup(page);
  await toReview(page, "platform", bare);
  await goPin(page);
  await tapPin(page, "grant-sheet-pin", "123");
  await release();
  await expect(who(page, "platform")).toHaveText(byName(bare, "platform"));
  await expect(page.getByTestId("grant-sheet-pin-keys")).toBeVisible();
  await expect(stepSays(page).first()).toContainText(BOB);
  await tapPin(page, "grant-sheet-pin", "456");
  await expect(page.getByTestId("pay-balance-outcome-title")).toHaveText("Payment sent");
  expect(await paid(page, "platform")).toBe(IDENTITY.bob);
});

test("a username lost while the PIN is typed goes back to the review, which says the id", async ({ page }, info) => {
  await openPhone(page, "dashpay-registered", "light", "&unlock=pin-nobio", os(info.project.name));
  await toReview(page, "platform", false);
  await expect(who(page, "platform")).toHaveText(byName(false, "platform"));
  await goPin(page);
  await tapPin(page, "grant-sheet-pin", "123");
  // Another screen's lookup finds the name with someone else.
  await loseBob(page);
  await expect(page.getByTestId("grant-sheet-pin-keys")).toHaveCount(0);
  await expect(who(page, "platform")).toHaveText(byId(false));
  await expect(page.locator("body")).not.toContainText("@bob");
  expect(await page.evaluate(() => window.__dwFixture!.calls.includes("contact_pay"))).toBe(false);
  // The user reads it and pays the same contact.
  await goPin(page);
  await tapPin(page, "grant-sheet-pin");
  await expect(page.getByTestId("pay-balance-outcome-title")).toHaveText("Payment sent");
  expect(await paid(page, "platform")).toBe(IDENTITY.bob);
});

test("a username found with someone else while the step says the id leaves the PIN step as it is", async ({ page }, info) => {
  await openPhone(page, "dashpay-registered", "light", "&unlock=pin-nobio", os(info.project.name));
  await moveName(page, "bob");
  const release = await holdLookup(page);
  await toReview(page, "platform", false);
  await goPin(page);
  await tapPin(page, "grant-sheet-pin", "123");
  await release();
  await expect(page.getByTestId("pay-payee")).toContainText(BOB);
  await expect(page.getByTestId("grant-sheet-pin-keys")).toBeVisible();
  await tapPin(page, "grant-sheet-pin", "456");
  await expect(page.getByTestId("pay-balance-outcome-title")).toHaveText("Payment sent");
  expect(await paid(page, "platform")).toBe(IDENTITY.bob);
});
