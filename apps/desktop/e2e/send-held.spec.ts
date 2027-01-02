import { expect, test, type Page } from "@playwright/test";
import { seriousAxeViolations } from "./axe";
import { fixtureUrl, FUNCTIONAL_THEMES, sendFromDash, trackPageErrors } from "./helpers";
import { dashWalletHolds } from "./sendFunds";
import { HELD, holdsMore, placesOf, pressAsHeldChanges, pressesThroughChanges, pressesAsSendOpens, pressWithoutFinger, setCore, shot, takesPresses } from "./sendHeld";
import { PAYEE } from "./wallet";

// Part of the Dash wallet is held until its payment confirms: Send names it where it names what is pending, with
// Home's word and figure, and Max leaves it out as before.

const openSend = async (page: Page, query = "", theme: "light" | "dark" = "light") => {
  await page.goto(`${fixtureUrl("pending-unproven", theme)}${query}`);
  await expect(page.getByTestId("breakdown-core")).toContainText(HELD);
  await page.getByTestId("sidebar-pay").click();
  await page.getByTestId("pay-address").fill(PAYEE);
  await page.getByTestId("pay-available").waitFor();
};
const line = (page: Page) => page.locator(".pay-amount-main .field-hint", { has: page.getByTestId("pay-available") });

for (const theme of FUNCTIONAL_THEMES)
  test(`the held part is named beside what is pending, and where an amount is too much (${theme})`, async ({ page }) => {
    const errors = trackPageErrors(page);
    await openSend(page, "", theme);
    await expect(line(page)).toContainText("Available: 31.44 tDASH · 0.20 tDASH pending · 0.7499 tDASH held");
    await shot(page, `window-any-${theme}`);
    await page.getByTestId("pay-amount").fill("32");
    const footer = page.locator(".pay-footer");
    await expect(footer).toContainText("You can send up to 31.44223094 tDASH now. The rest: 0.20 tDASH pending · 0.7499 tDASH held · 0.40 tDASH in Platform balance.");
    await shot(page, `window-any-too-much-${theme}`);

    await page.getByTestId("pay-amount").fill("");
    await sendFromDash(page);
    await expect(page.getByTestId("pay-from-core-detail")).toHaveText("0.20 tDASH pending · 0.7499 tDASH held");
    await expect(line(page)).toContainText("Available: 30.19 tDASH · 0.20 tDASH pending · 0.7499 tDASH held");
    await page.getByTestId("pay-max").click();
    await expect(page.getByTestId("pay-amount")).toHaveValue(/^30[.]19/);
    await shot(page, `window-dash-${theme}`);
    // More than can go now, and less than what is held would bring: the sentence says where the rest is.
    await page.getByTestId("pay-amount").fill("30.9");
    await expect(footer).toContainText(/You can send up to 30[.]19\d* tDASH now[.] The rest: 0[.]20 tDASH pending · 0[.]7499 tDASH held[.]/);
    await expect(footer).not.toContainText("exceeds your balance");
    await shot(page, `window-dash-too-much-${theme}`);
    expect(await seriousAxeViolations(page)).toEqual([]);
    expect(errors).toEqual([]);
  });

test("with nothing held, Send says nothing of it", async ({ page }) => {
  await openSend(page);
  await setCore(page, { withheld: 0 });
  await expect(line(page)).toHaveText(/0[.]20 tDASH pending$/);
  await sendFromDash(page);
  await expect(page.getByTestId("pay-from-core-detail")).toHaveText("0.20 tDASH pending");
  await page.getByTestId("pay-amount").fill("999");
  await expect(page.locator(".pay-footer")).toContainText("The amount exceeds your balance.");
  await expect(page.locator(".pay-form")).not.toContainText("held");
});

test("an amount hidden on Home stays hidden here", async ({ page }) => {
  await openSend(page);
  await page.getByTestId("toolbar-discreet").click();
  await expect(line(page)).toContainText("held");
  await expect(line(page)).not.toContainText(HELD);
});

for (const lang of ["en", "de", "ru"])
  test(`the line is whole in the smallest window, and nothing moves as the held part comes (${lang})`, async ({ page }) => {
    await page.setViewportSize({ width: 920, height: 600 });
    await openSend(page, `&lang=${lang}`);
    await setCore(page, { withheld: 0 });
    await expect(line(page)).not.toContainText(HELD.slice(2));
    const from = page.getByTestId("pay-from");
    const before = (await from.boundingBox())!.y;
    await setCore(page, { withheld: 74_999_774 });
    await expect(line(page)).toContainText(HELD.slice(2));
    expect(Math.abs((await from.boundingBox())!.y - before), "From stays where it is").toBeLessThanOrEqual(0.5);
    const cut = await line(page).evaluate((e) => e.scrollWidth - e.clientWidth);
    expect(cut, "the line is whole").toBeLessThanOrEqual(0);
    await shot(page, `window-narrow-${lang}`);
  });

// Where the same lines stand beside another payment, they name the held part too.
test("a payment request the Dash wallet can't pay now says where the rest is", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("hero").waitFor();
  await dashWalletHolds(page, 10_000_000);
  await setCore(page, { confirmed: 10_000_000, unconfirmed: 0, withheld: 50_000_000 });
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "openUri" }));
  await page.getByTestId("open-uri-input").fill("dash:?r=https://shop.example/pr/1042");
  await page.getByTestId("open-uri-open").click();
  await page.getByTestId("pay-from-core").click();
  await expect(page.getByTestId("pay-request")).toContainText(/You can send up to 0[.]1\d* tDASH now[.] The rest: .*0[.]50 tDASH held/);
  await expect(page.getByTestId("pay-request-review")).toBeDisabled();
});

// The figure is what Max sends, with its fee taken out of it: typed, it needs the fee on top.
test("exactly what can go now, typed, is refused for the fee and not with the same sentence again", async ({ page }) => {
  await openSend(page);
  await setCore(page, { unconfirmed: 0 });
  await sendFromDash(page);
  const footer = page.locator(".pay-footer");
  await page.getByTestId("pay-amount").fill("30.19698288");
  await expect(footer).toContainText("You can send up to 30.19698287 tDASH now. The rest: 0.7499 tDASH held.");
  for (const amount of ["30.19698287", "30.19698286"]) {
    await page.getByTestId("pay-amount").fill(amount);
    await expect(footer).toContainText(/^The total exceeds your balance when the 0[.]000\d* tDASH transaction fee is included[.]/);
    await expect(footer).not.toContainText("up to");
  }
  await page.getByTestId("pay-max").click();
  await expect(page.getByTestId("pay-amount")).toHaveValue("30.19698287");
  await expect(page.getByTestId("pay-continue")).toBeEnabled();
});

test("a payment request of exactly what can go now is refused for the fee", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("hero").waitFor();
  await dashWalletHolds(page, 15_000_000);
  await setCore(page, { confirmed: 15_000_000, unconfirmed: 0, withheld: 50_000_000 });
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "openUri" }));
  await page.getByTestId("open-uri-input").fill("dash:?r=https://shop.example/pr/1042");
  await page.getByTestId("open-uri-open").click();
  await page.getByTestId("pay-from-core").click();
  await expect(page.getByTestId("pay-request")).toContainText(/The total exceeds your balance when the 0[.]000\d* tDASH transaction fee is included[.]/);
  await expect(page.getByTestId("pay-request")).not.toContainText("up to");
});

test("Swap and a payment to another coin name it in their Available line", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light", "&network=mainnet"));
  await page.getByTestId("hero").waitFor();
  await setCore(page, { withheld: 50_000_000 });
  await page.getByTestId("sidebar-swap").click();
  await page.getByTestId("dex-start-sell").click();
  const swap = page.getByTestId("dex-sell-external-available");
  await expect(swap).toContainText("0.50 DASH held");
  await page.getByTestId("pay-from-shielded").click();
  await expect(swap).not.toContainText("held");
  await page.getByTestId("sidebar-pay").click();
  await page.getByTestId("pay-address").fill("0x52908400098527886E0F7030069857D2E4169EE7");
  await expect(page.getByTestId("pay-external-available")).toContainText("0.50 DASH held");
});

test("Transfer and a top-up name it under the Dash wallet", async ({ page }) => {
  await page.goto(fixtureUrl("pending-unproven", "light"));
  await page.getByTestId("hero").waitFor();
  await page.getByTestId("shortcut-transfer").click();
  await expect(page.getByTestId("transfer-from-gap")).toContainText("0.7499 tDASH held");
  await page.goto(fixtureUrl("dashpay-registered", "light"));
  await page.getByTestId("toolbar").waitFor();
  await setCore(page, { withheld: 50_000_000 });
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "profile" }));
  await page.getByTestId("profile-top-up").click();
  await expect(page.getByTestId("topup-source-core")).toContainText("0.50 tDASH held");
});

// A block can settle or hold an amount at any moment: nothing under the pointer moves, or it takes no press just then.
const SEND = ["pay-amount", "pay-max", "pay-from", "pay-more-options-toggle", "pay-continue"];
for (const lang of ["en", "de", "ru"])
  test(`on Send nothing moves as the held part comes or goes, or as an amount gets too much (${lang})`, async ({ page }) => {
    await openSend(page, `&lang=${lang}`);
    for (const from of ["any", "dash"]) {
      if (from === "dash") {
        await page.getByTestId("pay-amount").fill("");
        await sendFromDash(page);
      }
      await setCore(page, { withheld: 0 });
      await expect(line(page)).not.toContainText("7499");
      const before = await placesOf(page, SEND);
      expect(Object.values(before)).not.toContain(null);
      await setCore(page, { withheld: 74_999_774 });
      await expect(line(page)).toContainText("7499");
      expect(await placesOf(page, SEND), `${from}: it comes`).toEqual(before);
      await page.getByTestId("pay-amount").fill("999");
      await expect(page.locator(".pay-footer")).toContainText("7499");
      expect(await placesOf(page, SEND), `${from}: too much`).toEqual(before);
      await setCore(page, { withheld: 0 });
      await expect(page.locator(".pay-footer")).not.toContainText("7499");
      expect(await placesOf(page, SEND), `${from}: it goes`).toEqual(before);
    }
  });

test("on Transfer a button that the held part moves takes no press just then, and then it does", async ({ page }) => {
  await page.goto(fixtureUrl("pending-unproven", "light"));
  await page.getByTestId("hero").waitFor();
  await page.getByTestId("shortcut-transfer").click();
  await expect(page.getByTestId("transfer-from-gap")).toContainText("held");
  for (const withheld of [0, 74_999_774]) {
    const press = await pressAsHeldChanges(page, "transfer-max", withheld);
    expect(Math.abs(press.moved), "Max moves with From's caption").toBeGreaterThan(2);
    expect(press.reached).toEqual([]);
    await takesPresses(page, "transfer-max");
  }
});

// What can be sent gets less as more is held: a press in that moment goes by the new figure, never by the old one.
test("Max pressed as more is held fills in the lower amount", async ({ page }) => {
  await openSend(page);
  await sendFromDash(page);
  await page.getByTestId("pay-max").click();
  const amount = page.getByTestId("pay-amount");
  await expect(amount).toHaveValue(/^30[.]19/);
  await amount.fill("");
  await holdsMore(page, 500_000_000);
  await page.getByTestId("pay-max").click();
  await expect(amount).toHaveValue(/^25[.]19/);
});

test("Review pressed as more is held sends no more than can go now", async ({ page }) => {
  await openSend(page);
  await sendFromDash(page);
  const review = page.getByTestId("pay-continue");
  await page.getByTestId("pay-amount").fill("29");
  await expect(review).toBeEnabled();
  await holdsMore(page, 500_000_000);
  // In the same moment as the news: the press may open a review, which then goes by what can be sent now.
  await review.click({ force: true, noWaitAfter: true, timeout: 2_000 }).catch(() => undefined);
  await expect(page.locator(".pay-footer")).toContainText(/You can send up to 25[.]19\d* tDASH now[.] The rest: 0[.]20 tDASH pending · 5[.]74\d* tDASH held[.]/);
  await expect(page.getByTestId("pay-confirm-send")).toHaveCount(0);
  await expect(review).toBeDisabled();
});

test("on Transfer Max goes by the lower amount once it takes presses again", async ({ page }) => {
  await page.goto(fixtureUrl("pending-unproven", "light"));
  await page.getByTestId("hero").waitFor();
  await setCore(page, { withheld: 0 });
  await page.getByTestId("shortcut-transfer").click();
  await expect(page.getByTestId("transfer-from")).toContainText("30.19");
  await holdsMore(page, 500_000_000);
  await expect(page.getByTestId("transfer-from")).toContainText("25.19");
  await takesPresses(page, "transfer-max");
  await expect(page.getByTestId("transfer-amount")).toHaveValue(/^25[.]1/);
});

const openTransfer = async (page: Page) => {
  await page.goto(fixtureUrl("pending-unproven", "light"));
  await page.getByTestId("hero").waitFor();
  await page.getByTestId("shortcut-transfer").click();
  await expect(page.getByTestId("transfer-from-gap")).toContainText("held");
};

test("the first press while Send opens counts", async ({ page }) => {
  await page.goto(fixtureUrl("pending-unproven", "light"));
  await page.getByTestId("sidebar-pay").click();
  await page.getByTestId("pay-contacts").click();
  await expect(page.getByTestId("pay-contacts")).toHaveAttribute("aria-expanded", "true");
});

test("no press is lost while Send opens", async ({ page }) => {
  await page.goto(fixtureUrl("pending-unproven", "light"));
  await page.getByTestId("sidebar-pay").waitFor();
  const { frames, lost } = await pressesAsSendOpens(page, "sidebar-pay", 1_500);
  expect(frames).toBeGreaterThanOrEqual(20);
  expect(lost).toEqual([]);
});

test("changes in a row hold a moved button back for a moment at most", async ({ page }) => {
  await openTransfer(page);
  const presses = await pressesThroughChanges(page, "transfer-max", 4_000);
  expect(presses.moves, "it moves each time").toBeGreaterThan(5);
  expect(presses.swallowed).toBeLessThan(1_500);
  expect(presses.counted).toBeGreaterThan(5);
});

test("a key and a screen reader press a moved button at once", async ({ page }) => {
  await openTransfer(page);
  expect(await pressWithoutFinger(page, "transfer-max", 0)).toEqual({ moved: true, key: true, reader: true });
});
