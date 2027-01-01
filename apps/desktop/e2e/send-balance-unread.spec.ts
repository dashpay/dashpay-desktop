import { expect, test, type Page } from "@playwright/test";
import { IDENTITY } from "../src/fixture/dashpay";
import { fixtureUrl, openPaySection } from "./helpers";
import { dashWalletHolds, made } from "./sendFunds";

// Where the Shielded balance can't be checked, a username is paid from the balance the user picks for them: the form
// says why, how to go on and, where another read may help, offers it. What was typed stays.

const user = (name: "mallory" | "bob") => `dashpay://user?id=${IDENTITY[name]}&username=${name}`;
const ADDRESS = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";
const WHY = "Your Shielded balance couldn't be checked.";
const review = (page: Page) => page.getByTestId("pay-continue");
const note = (page: Page) => page.getByTestId("pay-recipient-note");
const missing = (page: Page) => page.getByTestId("shielded-missing");
const core = (page: Page) => page.getByTestId("pay-from-core").getByRole("radio");

type Read = "fails" | "is closed";
const news = (page: Page, closed: boolean) => page.evaluate((closed) => {
  const f = window.__dwFixture!;
  if (closed) {
    f.fail("shielded_status", null);
    Object.assign(f.world.pending.shielded!, { closed: "failed" });
  }
  f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } });
}, closed);
async function open(page: Page, read: Read | "answers", duffs = 500_000_000) {
  await page.goto(fixtureUrl("dashpay-registered", "light", read === "answers" ? "" : "&fail=shielded_status:feature"));
  await page.getByTestId("shortcut-send").waitFor();
  if (read === "is closed") await news(page, true);
  await dashWalletHolds(page, duffs);
  await page.getByTestId("shortcut-send").click();
}
const enter = (page: Page, who: string) => page.getByTestId("pay-address").fill(who);
const sends = async (page: Page) => {
  await page.getByTestId("pay-confirm-passphrase").fill("demo");
  await page.getByTestId("pay-confirm-send").click();
  await expect.poll(() => made(page, ["draft_broadcast"])).toHaveLength(1);
};
const confirms = async (page: Page) => {
  await review(page).click();
  await expect(page.getByTestId("pay-confirm")).toBeVisible();
};

// Main's words are about whom to pay, ours about the balance: only one of the two can be what is missing.
for (const picked of [false, true])
  test(`a name typed, then picked from the list, the Shielded balance unread${picked ? ", the Dash wallet picked before" : ""}: Send says what is missing now`, async ({ page }) => {
    await open(page, "fails");
    if (picked) await page.getByTestId("pay-from-core").click();
    const why = async (text: string) => expect(page.getByTestId("pay-create-psbt")).toHaveAccessibleDescription(text);
    await enter(page, "mallor");
    await expect(page.getByTestId("network-row")).toHaveCount(1);
    await page.getByRole("heading", { name: "Send", exact: true }).click();
    await page.getByTestId("pay-amount").fill("0.0125");
    await expect(page.getByTestId("pay-scan")).toHaveText("Choose a recipient from the list.");
    await expect(page.getByTestId("pay-incomplete")).toHaveText("Choose a recipient first.");
    await expect(missing(page)).toHaveCount(0);
    await openPaySection(page, "pay-more-options");
    await page.getByTestId("pay-advanced-psbt").locator("summary").click();
    await why("Choose a recipient first.");

    await page.getByTestId("pay-address").click();
    await page.getByTestId("network-row").click();
    await expect(page.getByTestId("pay-payee-name")).toContainText("Mallory");
    await expect(page.getByText(/Choose a recipient/)).toHaveCount(0);
    if (picked) {
      await expect(note(page)).toContainText("at a public Dash address");
      await expect(missing(page)).toHaveCount(0);
      await expect(page.getByTestId("pay-create-psbt")).toBeEnabled();
      return confirms(page);
    }
    await expect(missing(page)).toContainText(WHY);
    await expect(review(page)).toBeDisabled();
    await why(WHY);
    await page.getByTestId("pay-amount").fill("");
    await why("Enter an amount first.");
  });

for (const read of ["fails", "is closed"] as const) {
  test(`a username, no balance picked, the Shielded balance ${read}: the form asks for one`, async ({ page }) => {
    await open(page, read);
    await enter(page, user("mallory"));
    await page.getByTestId("pay-amount").fill("0.0125");
    await expect(missing(page)).toContainText(`${WHY} To pay @mallory without it, choose Dash wallet under From.`);
    await expect(page.getByTestId("shielded-missing-again")).toHaveCount(read === "fails" ? 1 : 0);
    await page.waitForTimeout(1_000);
    await expect(note(page)).toHaveCount(0);
    await expect(core(page)).not.toBeChecked();
    await expect(review(page)).toBeDisabled();
    await page.getByTestId("pay-amount").press("Enter");
    await expect(page.getByRole("dialog")).toHaveCount(0);

    await core(page).check();
    await expect(missing(page)).toHaveCount(0);
    await expect(note(page)).toContainText("at a public Dash address");
    await expect(page.getByTestId("pay-amount")).toHaveValue("0.0125");
    await confirms(page);
  });

  test(`the Dash wallet picked before the username, the Shielded balance ${read}: it pays them`, async ({ page }) => {
    await open(page, read);
    // The one the form starts on then: clicked, it is picked.
    await page.getByTestId("pay-from-core").click();
    await enter(page, user("mallory"));
    await expect(note(page)).toContainText("at a public Dash address");
    await page.getByTestId("pay-amount").fill("0.0125");
    await confirms(page);
    await sends(page);
  });

  test(`an address and a contact are paid as ever, the Shielded balance ${read}`, async ({ page }) => {
    await open(page, read);
    for (const who of [ADDRESS, user("bob")]) {
      await enter(page, who);
      await page.getByTestId("pay-amount").fill("0.0125");
      await expect(review(page)).toBeEnabled();
      await expect(missing(page)).toHaveCount(0);
      await confirms(page);
      await page.keyboard.press("Escape");
      await expect(page.getByTestId("pay-confirm")).toHaveCount(0);
      if (who === ADDRESS) await enter(page, "");
    }
  });
}

test("the Dash wallet picked before the username pays them while the first look at Shielded still runs", async ({ page }) => {
  await page.goto(fixtureUrl("dashpay-registered", "light", "&hold=shielded_status"));
  await page.getByTestId("shortcut-send").waitFor();
  await dashWalletHolds(page, 500_000_000);
  await page.getByTestId("shortcut-send").click();
  await page.getByTestId("pay-from-core").click();
  await enter(page, user("mallory"));
  await page.getByTestId("pay-amount").fill("0.0125");
  await confirms(page);
  await sends(page);
});

test("a username who publishes a Dash address alone is paid there, with no question about a balance", async ({ page }) => {
  await open(page, "fails");
  await page.evaluate((who) => {
    Object.assign(window.__dwFixture!.world.dashpay.tips![who]!, { shielded: null, platform: null });
  }, IDENTITY.mallory);
  await enter(page, user("mallory"));
  await page.getByTestId("pay-amount").fill("0.0125");
  await expect(note(page)).toContainText("at a public Dash address");
  await expect(missing(page)).toHaveCount(0);
  await confirms(page);
});

// Shielded holds the first one; the second goes to their Dash address.
for (const [amount, address] of [["0.0125", "privately in Shielded"], ["1.5", "at a public Dash address"]])
test(`a Shielded balance that closes while the form is open asks for another one too: ${amount}`, async ({ page }) => {
  await open(page, "answers");
  await enter(page, user("mallory"));
  await page.getByTestId("pay-amount").fill(amount);
  await expect(note(page)).toContainText(address);
  await expect(review(page)).toBeEnabled();
  await news(page, true);
  await expect(missing(page)).toContainText("choose Dash wallet under From.");
  await expect(review(page)).toBeDisabled();
  await core(page).check();
  await expect(note(page)).toContainText("at a public Dash address");
  await confirms(page);
});

test("another read that answers goes on with what was typed", async ({ page }) => {
  await open(page, "fails");
  await enter(page, user("mallory"));
  await page.getByTestId("pay-amount").fill("0.0125");
  await page.getByTestId("shielded-missing-again").click();
  await expect(missing(page)).toBeVisible();
  await page.evaluate(() => window.__dwFixture!.fail("shielded_status", null));
  await page.getByTestId("shielded-missing-again").click();
  await expect(note(page)).toContainText("privately in Shielded");
  await expect(missing(page)).toHaveCount(0);
  await expect(page.getByTestId("pay-amount")).toHaveValue("0.0125");
  await expect(review(page)).toBeEnabled();
});

test("a closed Shielded balance offers no other read, also while one runs", async ({ page }) => {
  await open(page, "is closed");
  await enter(page, user("mallory"));
  await expect(missing(page)).toBeVisible();
  await page.evaluate(() => {
    const w = window as unknown as { __offered: boolean };
    w.__offered = false;
    new MutationObserver(() => (w.__offered ||= document.querySelector("[data-testid=shielded-missing-again]") !== null)).observe(document.body, { childList: true, subtree: true });
  });
  await page.evaluate(() => void window.__dwFixture!.hold("shielded_status", undefined, true));
  await news(page, true);
  await page.waitForTimeout(500);
  await expect(missing(page)).toBeVisible();
  expect(await page.evaluate(() => (window as unknown as { __offered: boolean }).__offered)).toBe(false);
});

for (const read of ["fails", "is closed"] as const)
test(`a fee rate chosen by hand picks the Dash wallet, the Shielded balance ${read}`, async ({ page }) => {
  await open(page, read);
  await enter(page, user("mallory"));
  await page.getByTestId("pay-amount").fill("0.0125");
  await expect(missing(page)).toBeVisible();
  await openPaySection(page, "pay-more-options");
  // Mixed coins say nothing of an address: the form can start on them by itself.
  await page.getByTestId("coin-choice-mixed").check();
  await page.waitForTimeout(300);
  await expect(missing(page)).toBeVisible();
  await expect(note(page)).toHaveCount(0);
  await page.getByTestId("coin-choice-any").check();
  await page.getByTestId("fee-custom").check();
  await page.getByTestId("fee-rate").fill("0.0001");
  await expect(note(page)).toContainText("at a public Dash address");
  await expect(missing(page)).toHaveCount(0);
  await confirms(page);
  await sends(page);
});

test("another read leaves the focus where it goes on", async ({ page }) => {
  await open(page, "fails");
  await enter(page, user("mallory"));
  await page.getByTestId("pay-amount").fill("0.0125");
  const again = page.getByTestId("shielded-missing-again");
  await again.focus();
  await page.keyboard.press("Enter");
  await expect(again).toBeEnabled();
  await expect(again).toBeFocused();
  await page.evaluate(() => window.__dwFixture!.fail("shielded_status", null));
  await page.keyboard.press("Enter");
  await expect(missing(page)).toHaveCount(0);
  await expect(page.getByTestId("pay-amount")).toBeFocused();
});

test("the balance read again by itself leaves the focus on the button, which can be pressed meanwhile", async ({ page }) => {
  await open(page, "fails");
  await enter(page, user("mallory"));
  await page.getByTestId("pay-amount").fill("0.0125");
  const again = page.getByTestId("shielded-missing-again");
  // The form moves the focus to the amount a frame after they are found, which a slow machine draws late.
  await page.waitForTimeout(700);
  await expect(page.getByTestId("earlier-text")).toHaveCount(0);
  await expect(again).toBeEnabled();
  const reads = () => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "shielded_status").length);
  const before = await reads();
  const release = await page.evaluateHandle(() => window.__dwFixture!.hold("shielded_status", undefined, true));
  await again.focus();
  await expect.poll(reads, { timeout: 20_000 }).toBeGreaterThan(before);
  await expect(again).toBeEnabled();
  await expect(again).toBeFocused();
  // Pressed now, it waits for the read that runs, which fails too.
  await page.keyboard.press("Enter");
  await expect(again).toBeDisabled();
  await release.evaluate((go) => go());
  await expect(again).toBeEnabled();
  await expect(again).toBeFocused();
  await page.evaluate(() => window.__dwFixture!.fail("shielded_status", null));
  await page.keyboard.press("Enter");
  await expect(missing(page)).toHaveCount(0);
  await expect(page.getByTestId("pay-amount")).toBeFocused();
});

test("a balance read by itself after all takes the button away, and the focus goes on to the amount, also in a form opened for them", async ({ page }) => {
  await page.goto(fixtureUrl("dashpay-registered", "light", "&fail=shielded_status:feature"));
  await page.getByTestId("shortcut-send").waitFor();
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "contacts" }));
  await page.getByTestId("contact-row").filter({ hasText: "Bob Builder" }).first().click();
  await page.getByTestId("send-tip").click();
  await page.getByTestId("pay-amount").fill("0.0125");
  const again = page.getByTestId("shielded-missing-again");
  await expect(again).toBeEnabled();
  await page.waitForTimeout(300);
  await again.focus();
  await page.evaluate(() => window.__dwFixture!.fail("shielded_status", null));
  await expect(missing(page)).toHaveCount(0, { timeout: 20_000 });
  await expect(page.getByTestId("pay-amount")).toBeFocused();
});

test("Shielded picked for them is waited for, and with an empty Dash wallet no other way is named", async ({ page }) => {
  await open(page, "fails", 0);
  await enter(page, user("mallory"));
  await page.getByTestId("pay-amount").fill("0.0125");
  await expect(missing(page).locator("p")).toHaveText(WHY);
  await page.getByTestId("pay-from-shielded").click();
  await expect(note(page)).toHaveCount(0);
  await expect(missing(page).locator("p")).toHaveText(WHY);
  await expect(review(page)).toBeDisabled();
});

for (const next of ["a username", "a contact", "an address"] as const)
  test(`a balance picked before anybody is entered pays the first one, and is no pick for the next: ${next}`, async ({ page }) => {
    const who = { "a username": user("mallory"), "a contact": user("bob"), "an address": ADDRESS }[next];
    await open(page, "answers");
    await core(page).check();
    await enter(page, who);
    await page.getByTestId("pay-amount").fill("0.0125");
    await expect(core(page)).toBeChecked();
    if (next === "a username") await expect(note(page)).toContainText("at a public Dash address");
    await expect(review(page)).toBeEnabled();
    if (next === "an address") await enter(page, "");
    else await page.getByRole("button", { name: "Clear recipient" }).click();
    await enter(page, next === "a username" ? ADDRESS : user("mallory"));
    if (next !== "a username") await expect(note(page)).toContainText("privately in Shielded");
    await expect(page.getByTestId("pay-from-auto").getByRole("radio")).toBeChecked();
  });

test("a balance the wallet started on is no pick for a username", async ({ page }) => {
  await open(page, "answers");
  await enter(page, ADDRESS);
  await page.getByTestId("pay-amount").fill("0.0125");
  await expect(review(page)).toBeEnabled();
  await enter(page, "");
  await enter(page, user("mallory"));
  await expect(note(page)).toContainText("privately in Shielded");
});
