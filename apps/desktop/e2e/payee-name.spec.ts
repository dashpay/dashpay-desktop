import { expect, test, type Page } from "@playwright/test";
import { IDENTITY } from "../src/fixture/dashpay";
import { FIXTURE_PASSPHRASE } from "../src/fixture/scenarios";
import { authorize, fixtureUrl, trackPageErrors, sendFromDash } from "./helpers";
import { bareBob, BOB, expectStill, HEIDI, holdLookup, LONG, lookups, loseBob, moveName, paid, watchPlaces } from "./payeeName";

// Review writes a contact's `@username` only while Platform says it is theirs, else their short
// identity id in the same place (DP3-06 D26): picking the payee asks, nothing waits for the answer,
// nothing moves when it comes, and the payment goes to the same identity whatever it says.

type From = "core" | "platform" | "shielded";
const FROM: From[] = ["core", "platform", "shielded"];
const at = (from: From) => from === "core"
  ? { sheet: "pay-confirm", who: "pay-confirm-contact", send: "pay-confirm-send", sent: "pay-result-sent" }
  : { sheet: "pay-balance-sheet", who: "pay-balance-payee", send: "pay-balance-go", sent: "pay-balance-outcome-title" };

async function openPay(page: Page, before?: () => Promise<unknown>) {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl("dashpay-registered", "light"));
  await page.getByTestId("toolbar").waitFor();
  await before?.();
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "pay" }));
  await page.getByTestId("pay-contacts").click();
  await page.getByTestId("pay-picker-row").first().waitFor();
  return errors;
}

const pick = (page: Page, name: string) => page.getByTestId("pay-picker-row").filter({ hasText: name }).first().click();

async function review(page: Page, from: From) {
  if (from !== "core") await page.getByTestId(`pay-from-${from}`).locator("input").check();
  await sendFromDash(page);
  await page.getByTestId("pay-amount").fill("0.1");
  await page.getByTestId("pay-fee-line").waitFor();
  await page.getByTestId("pay-continue").and(page.locator(":enabled")).click();
  await page.getByTestId(at(from).who).waitFor();
}

/** Who the review says is paid, as a screen reader and a person read it. */
const who = (page: Page, from: From) => page.getByTestId(at(from).who).locator(from === "core" ? ".pay-payee-names" : "xpath=.");

async function send(page: Page, from: From) {
  if (from === "core") {
    await page.getByTestId("pay-confirm-passphrase").fill("demo");
    await page.getByTestId("pay-confirm-send").click();
  } else await authorize(page, page.getByTestId("pay-balance-go"));
  await page.getByTestId(at(from).sent).waitFor();
  expect(await paid(page, from)).toBe(IDENTITY.bob);
}

for (const from of FROM) {
  test(`a username that is still theirs is on the review (${from})`, async ({ page }) => {
    const errors = await openPay(page);
    expect(await lookups(page), "the list asks for nothing").toBe(0);
    await pick(page, "Bob Builder");
    await review(page, from);
    await expect(who(page, from)).toHaveText("Bob Builder@bob");
    expect(await lookups(page)).toBe(1);
    await send(page, from);
    expect(errors).toEqual([]);
  });

  test(`no answer: the short id, and Send is ready (${from})`, async ({ page }) => {
    const errors = await openPay(page);
    await holdLookup(page);
    await pick(page, "Bob Builder");
    await review(page, from);
    await expect(who(page, from)).toHaveText(`Bob Builder${BOB}`);
    await send(page, from);
    expect(errors).toEqual([]);
  });

  test(`offline: the short id, and each review asks again (${from})`, async ({ page }) => {
    const errors = await openPay(page, () => page.evaluate(() => void (window.__dwFixture!.world.dashpay!.searchOffline = true)));
    await pick(page, "Bob Builder");
    await review(page, from);
    await expect.poll(() => lookups(page)).toBe(2);
    await expect(who(page, from)).toHaveText(`Bob Builder${BOB}`);
    // The name is not lost: the form still says whom was picked.
    await expect(page.getByTestId("pay-payee")).toContainText("@bob");
    await send(page, from);
    expect(errors).toEqual([]);
  });

  test(`a username another identity has now is on nothing here, nor after a restart (${from})`, async ({ page }) => {
    const errors = await openPay(page, () => moveName(page, "bob"));
    await pick(page, "Bob Builder");
    await expect(page.getByTestId("pay-payee")).toContainText(`Bob Builder${BOB}`);
    await review(page, from);
    await expect(who(page, from)).toHaveText(`Bob Builder${BOB}`);
    await expect(page.getByTestId(at(from).sheet)).not.toContainText("@bob");
    await send(page, from);
    await expect(page.locator("body")).not.toContainText("@bob");
    await page.evaluate(() => window.__dwFixture!.relaunch());
    await page.getByTestId("lock-field").fill(FIXTURE_PASSPHRASE);
    await page.keyboard.press("Enter");
    await expect(page.getByTestId("lock-screen")).toHaveCount(0);
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "contacts" }));
    const row = page.getByTestId("contact-row").filter({ hasText: "Bob Builder" });
    await expect(row).toContainText(BOB);
    await expect(page.locator("body")).not.toContainText("@bob");
    expect(errors).toEqual([]);
  });

  for (const bare of [false, true])
    for (const answer of ["theirs", "another's"] as const)
      test(`an answer under the open review moves nothing: ${bare ? "63 characters" : "a display name"}, ${answer} (${from})`, async ({ page }) => {
        const errors = await openPay(page, async () => {
          if (bare) await bareBob(page);
          if (answer === "another's") await moveName(page, bare ? LONG : "bob");
        });
        const release = await holdLookup(page);
        await pick(page, bare ? `@${LONG}` : "Bob Builder");
        await review(page, from);
        const byId = bare ? BOB : `Bob Builder${BOB}`;
        // A balance's review writes the id under a username that is the name.
        const byName = !bare ? "Bob Builder@bob" : from === "core" ? `@${LONG}` : `@${LONG}${BOB}`;
        await expect(who(page, from)).toHaveText(byId);
        const places = await watchPlaces(page, at(from).sheet);
        await release();
        await expect(who(page, from)).toHaveText(answer === "theirs" ? byName : byId);
        if (answer === "another's") await expect(page.getByTestId("pay-payee")).toContainText(byId);
        await expectStill(places);
        if (answer === "theirs") {
          // And back: Platform tells the wallet of the move by another way (a sync).
          await loseBob(page, bare ? LONG : "bob");
          await expect(who(page, from)).toHaveText(byId);
          await expectStill(places);
        }
        await send(page, from);
        expect(errors).toEqual([]);
      });
}

for (const answer of ["theirs", "another's"] as const)
  test(`the accept question asks about whom the answer says, in its place: ${answer}`, async ({ page }) => {
    const errors = await openPay(page, async () => {
      if (answer === "another's") await moveName(page, "heidi");
    });
    const release = await holdLookup(page);
    await pick(page, "@heidi");
    await review(page, "core");
    const question = page.getByTestId("pay-confirm").locator(".confirm-question");
    const asks = (name: string) => `Accept ${name}'s contact request and send this payment?`;
    await expect(question).toHaveText(asks(HEIDI));
    const places = await watchPlaces(page, "pay-confirm");
    await release();
    await expect(question).toHaveText(asks(answer === "theirs" ? "@heidi" : HEIDI));
    await expect(page.getByTestId("pay-payee")).toContainText(answer === "theirs" ? "@heidi" : HEIDI);
    await expectStill(places);
    if (answer === "another's") await expect(page.locator("body")).not.toContainText("@heidi");
    await page.getByTestId("pay-confirm-passphrase").fill("demo");
    await page.getByTestId("pay-confirm-send").click();
    await expect(page.getByTestId("pay-result-note")).toHaveText(`You and ${answer === "theirs" ? "@heidi" : HEIDI} are now contacts.`);
    expect(await paid(page, "core")).toBe(IDENTITY.heidi);
    expect(errors).toEqual([]);
  });

for (const from of ["platform", "shielded"] as const)
  test(`an answer after the payment was authorized interrupts nothing (${from})`, async ({ page }) => {
    const errors = await openPay(page, () => moveName(page, "bob"));
    const release = await holdLookup(page);
    await pick(page, "Bob Builder");
    await review(page, from);
    const pay = await page.evaluateHandle(() => window.__dwFixture!.hold("contact_pay"));
    await authorize(page, page.getByTestId("pay-balance-go"));
    await expect.poll(() => page.evaluate(() => window.__dwFixture!.calls.includes("contact_pay"))).toBe(true);
    await release();
    await expect(page.getByTestId("pay-payee")).toContainText(BOB);
    await expect(page.getByTestId("pay-balance-body")).toHaveAttribute("data-step", "running");
    await pay.evaluate((r) => r());
    await expect(page.getByTestId("pay-balance-outcome-title")).toHaveText("Payment sent");
    expect(await paid(page, from)).toBe(IDENTITY.bob);
    expect(errors).toEqual([]);
  });

for (const answer of ["theirs", "another's"] as const)
  test(`an answer while the payments before it are read holds neither: ${answer}`, async ({ page }) => {
    const errors = await openPay(page, async () => {
      if (answer === "another's") await moveName(page, "bob");
    });
    const release = await holdLookup(page);
    await pick(page, "Bob Builder");
    await review(page, "platform");
    const calls = () => page.evaluate(() => window.__dwFixture!.calls);
    const pressed = (await calls()).length;
    // Both held: however long the passphrase takes, the payment is still on its way when the answer comes.
    const list = await page.evaluateHandle(() => window.__dwFixture!.hold("platform_activity"));
    const pay = await page.evaluateHandle(() => window.__dwFixture!.hold("contact_pay"));
    await authorize(page, page.getByTestId("pay-balance-go"));
    await expect(page.getByTestId("pay-balance-body")).toHaveAttribute("data-step", "running");
    await expect.poll(async () => (await calls()).slice(pressed)).toContain("platform_activity");
    await release();
    await expect(page.getByTestId("pay-payee")).toContainText(answer === "theirs" ? "@bob" : BOB);
    await expect(page.getByTestId("pay-balance-body")).toHaveAttribute("data-step", "running");
    await list.evaluate((r) => r());
    await pay.evaluate((r) => r());
    await expect(page.getByTestId("pay-balance-outcome-title")).toHaveText("Payment sent");
    expect((await calls()).filter((c) => c === "contact_pay")).toHaveLength(1);
    expect(await paid(page, "platform")).toBe(IDENTITY.bob);
    expect(errors).toEqual([]);
  });
