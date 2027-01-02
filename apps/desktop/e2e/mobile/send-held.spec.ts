import { sendFromDash } from "../helpers";
import { LANGS } from "../languageFit";
import { HELD, placesOf, pressAsHeldChanges, pressesThroughChanges, pressesAsSendOpens, pressWithoutFinger, setCore, shot, takesPresses, tapsAsFromGrows } from "../sendHeld";
import { expect, test, type Page } from "./base";
import { PAYEE } from "../wallet";
import { horizontalOverflow, openPhone, settle } from "./phone";

// Part of the Dash wallet is held until its payment confirms: on a phone From's row names it under the Dash wallet's
// figure, and an amount that is too much says under Options where the rest is.
const open = async (page: Page, project: string, extra = "", theme: "light" | "dark" = "light") => {
  await openPhone(page, "pending-unproven", theme, extra, project.startsWith("android") ? "android" : "ios");
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await page.getByTestId("pay-address").fill(PAYEE);
};
const caption = (page: Page) => page.getByTestId("pay-from-fold").getByTestId("pay-from-core-detail");
const type = async (page: Page, amount: string) => {
  await page.getByTestId("pay-amount").fill(amount);
  await page.getByTestId("compact-title").tap();
  await expect(page.getByTestId("amount-keypad")).toHaveCount(0);
  await settle(page);
};

for (const theme of ["light", "dark"] as const)
  test(`From names the held part, and too much says where the rest is (${theme})`, async ({ page }, info) => {
    await open(page, info.project.name, "", theme);
    await type(page, "32");
    await expect(page.locator(".pay-amount-row .field-error")).toHaveText("More than you can send");
    const notice = page.getByTestId("pay-amount-notice");
    await expect(notice).toHaveText(/^You can send up to 31[.]44\d* tDASH now[.] The rest: 0[.]20 pending · 0[.]7499 held · 0[.]40 tDASH in Platform balance[.]$/);
    await shot(page, `${info.project.name}-any-too-much-${theme}`);
    await page.getByTestId("pay-amount").fill("");
    await sendFromDash(page);
    await expect(caption(page)).toHaveText("0.20 pending · 0.7499 held");
    await type(page, "1");
    await shot(page, `${info.project.name}-dash-${theme}`);
    await type(page, "30.9");
    await expect(page.locator(".pay-amount-row .field-error")).toHaveText("More than you can send");
    await expect(notice).toHaveText(/^You can send up to 30[.]19\d* tDASH now[.] The rest: 0[.]20 pending · 0[.]7499 held[.]$/);
    await shot(page, `${info.project.name}-dash-too-much-${theme}`);
    expect(await horizontalOverflow(page)).toEqual([]);
  });

for (const [width, height, scale] of [[360, 740, "1"], [360, 780, "1.3"]] as const)
  test(`From's caption and the sentence are whole in every language, and a caption of one line moves nothing as the held part comes: ${width}×${height} at text size ${scale}`, async ({ page }, info) => {
    test.slow();
    await page.setViewportSize({ width, height });
    await open(page, info.project.name, `&textScale=${scale}`);
    await sendFromDash(page);
    for (const lang of ["en", ...LANGS]) {
      await page.evaluate((tag) => window.__dwFixture!.setLanguage(tag), lang);
      await expect(page.locator("html")).toHaveAttribute("lang", lang);
      await type(page, "");
      const row = page.getByTestId("pay-from-fold");
      await setCore(page, { withheld: 0 });
      await expect(caption(page)).not.toContainText(HELD.slice(2));
      await settle(page);
      const before = (await row.boundingBox())!;
      await setCore(page, { withheld: 74_999_774 });
      await expect(caption(page)).toContainText(/7499|٧٤٩٩|۷۴۹۹/);
      await settle(page);
      const after = (await row.boundingBox())!;
      const lines = await caption(page).evaluate((e) => Math.round(e.getBoundingClientRect().height / parseFloat(getComputedStyle(e).lineHeight)));
      expect(lines, `${lang}: at most two lines`).toBeLessThanOrEqual(2);
      const broken = await caption(page).locator("span").evaluateAll((parts) => parts.filter((p) => p.getBoundingClientRect().height > 1.5 * parseFloat(getComputedStyle(p).lineHeight)).map((p) => p.textContent));
      expect(broken, `${lang}: each part stays on one line`).toEqual([]);
      expect(Math.abs(after.y - before.y), `${lang}: From stays where it is`).toBeLessThanOrEqual(0.5);
      if (lines === 1) expect(Math.abs(after.height - before.height), `${lang}: and as high`).toBeLessThanOrEqual(0.5);
      if (lang === "en") expect(lines, "one line in English").toBe(1);
      expect(await caption(page).evaluate((e) => e.scrollWidth - e.clientWidth), `${lang}: the caption is whole: ${await caption(page).innerText()}`).toBeLessThanOrEqual(1);
      await type(page, "30.9");
      await expect(page.getByTestId("pay-amount-notice")).toContainText(/7499|٧٤٩٩|۷۴۹۹/);
      expect(await horizontalOverflow(page), lang).toEqual([]);
      if (["de", "ru"].includes(lang)) await shot(page, `${info.project.name}-${width}-${scale}-${lang}`);
    }
  });

const notice = (page: Page) => page.getByTestId("pay-amount-notice");
for (const lang of ["en", "de", "ru"])
  test(`the keypad, the amount and Review stay where they are as the held part comes or goes, and as an amount gets too much (${lang})`, async ({ page }, info) => {
    await open(page, info.project.name, `&lang=${lang}`);
    const stay = ["pay-amount", "pay-max", "pay-from-fold", "pay-continue", "amount-key-5"];
    const at = async () => {
      await settle(page);
      const places = await placesOf(page, stay);
      // From takes a second line in a longer language: its top is what stays.
      return { ...places, "pay-from-fold": places["pay-from-fold"]?.[0] };
    };
    for (const from of ["any", "dash"]) {
      await page.getByTestId("pay-amount").fill("");
      if (from === "dash") await sendFromDash(page);
      await page.getByTestId("pay-amount").tap();
      await page.getByTestId("amount-keypad").waitFor();
      await setCore(page, { withheld: 0 });
      const before = await at();
      expect(Object.values(before)).not.toContain(null);
      await setCore(page, { withheld: 74_999_774 });
      expect(await at(), `${from}: it comes`).toEqual(before);
      for (const key of ["9", "9"]) await page.getByTestId(`amount-key-${key}`).tap();
      await expect(notice(page)).toContainText("7499");
      expect(await at(), `${from}: too much`).toEqual(before);
      await setCore(page, { withheld: 0 });
      await expect(page.locator(".pay-form")).not.toContainText("7499");
      expect(await at(), `${from}: it goes`).toEqual(before);
    }
  });

test("Use any balance takes no press while the held part's sentence moves it, and the keypad still does", async ({ page }, info) => {
  await open(page, info.project.name);
  await sendFromDash(page);
  await type(page, "99");
  await expect(notice(page)).toContainText("7499");
  const press = await pressAsHeldChanges(page, "pay-from-use-any", 0);
  expect(press.moved, "it moves with the sentence over it").toBeLessThan(-2);
  expect(press.reached).toEqual([]);
  await expect(page.getByTestId("pay-from")).toHaveAttribute("data-source", "core");
  await takesPresses(page, "pay-from-use-any");
});

test("a tap where Options was, as From grows over it, opens neither, and one on From itself opens it", async ({ page }, info) => {
  await open(page, info.project.name);
  await sendFromDash(page);
  await type(page, "1");
  await page.evaluate(() => window.__dwFixture!.setLanguage("ru"));
  await expect(page.locator("html")).toHaveAttribute("lang", "ru");
  await setCore(page, { withheld: 0 });
  await expect(caption(page)).not.toContainText("7499");
  await settle(page);
  expect(await tapsAsFromGrows(page, 74_999_774)).toEqual({ grew: true, strip: { on: "pay-from-fold", reached: false }, itself: { on: "pay-from-fold", reached: true } });
});

test("exactly what can go now, typed, is refused for the fee and not with the same sentence again", async ({ page }, info) => {
  await open(page, info.project.name);
  await setCore(page, { unconfirmed: 0 });
  await sendFromDash(page);
  await type(page, "30.19698288");
  await expect(notice(page)).toHaveText("You can send up to 30.19698287 tDASH now. The rest: 0.7499 held.");
  await type(page, "30.19698287");
  await expect(page.locator(".pay-amount-row .field-error")).toHaveText(/^Not enough .*fee/i);
  await expect(page.locator(".pay-form")).not.toContainText("up to");
});

test("an amount too much for another coin's address says where the rest is", async ({ page }, info) => {
  await openPhone(page, "funded", "light", "&network=mainnet", info.project.name.startsWith("android") ? "android" : "ios");
  await setCore(page, { withheld: 50_000_000 });
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await page.getByTestId("pay-address").fill("0x52908400098527886E0F7030069857D2E4169EE7");
  await expect(page.getByTestId("pay-recipient-kind")).toHaveText("Ethereum / EVM address");
  await type(page, "99");
  await expect(page.locator(".pay-amount-row .field-error")).toHaveText("More than you can send");
  await expect(notice(page)).toHaveText(/^You can send up to 31[.]4\d* DASH now[.] The rest: 0[.]20 pending · 0[.]50 held[.]$/);
  await page.getByTestId("pay-from-fold").tap();
  await page.getByTestId("pay-from-shielded").tap();
  await expect(notice(page)).toBeHidden();
  await setCore(page, { withheld: 0 });
  await page.getByTestId("pay-from-fold").tap();
  await page.getByTestId("pay-from-auto").tap();
  await expect(page.locator(".pay-amount-row .field-error")).toHaveText("More than you can send");
  await expect(notice(page), "with nothing held, as before").toBeHidden();
  expect(await horizontalOverflow(page)).toEqual([]);
});

for (const scale of ["1", "1.3", "1.6"])
  test(`for another coin's address nothing moves as the sentence comes, and it is whole in every language: 360×740 at text size ${scale}`, async ({ page }, info) => {
    test.slow();
    await page.setViewportSize({ width: 360, height: 740 });
    await openPhone(page, "funded", "light", `&network=mainnet&textScale=${scale}`, info.project.name.startsWith("android") ? "android" : "ios");
    await setCore(page, { withheld: 0 });
    await page.getByTestId("tab-money").tap();
    await page.getByTestId("money-send").tap();
    await page.getByTestId("pay-address").fill("0x52908400098527886E0F7030069857D2E4169EE7");
    await page.getByTestId("pay-recipient-kind").waitFor();
    for (const lang of ["en", ...LANGS]) {
      await page.evaluate((tag) => window.__dwFixture!.setLanguage(tag), lang);
      await expect(page.locator("html")).toHaveAttribute("lang", lang);
      await type(page, "99");
      await expect(notice(page)).toBeHidden();
      const at = () => placesOf(page, ["pay-amount", "pay-max", "pay-from-fold", "pay-external-evm-select", "pay-external-receive", "pay-continue-dex"]);
      const before = await at();
      expect(Object.values(before), lang).not.toContain(null);
      const wide = await horizontalOverflow(page);
      await setCore(page, { withheld: 50_000_000 });
      await expect(notice(page)).toBeVisible();
      await settle(page);
      expect(await at(), `${lang}: it comes`).toEqual(before);
      // What is under the button's bar can be scrolled to, and no word is cut.
      const end = () => notice(page).evaluate((e, to) => { for (let p: Element | null = e; p; p = p.parentElement) p.scrollTop = to; }, 1e6);
      if (["en", "ru"].includes(lang)) await shot(page, `${info.project.name}-other-coin-${scale}-${lang}`);
      await end();
      const over = await notice(page).evaluate((e) => ({ cut: e.scrollWidth - e.clientWidth > 1 || e.scrollHeight - e.clientHeight > 1, covered: document.elementFromPoint(e.getBoundingClientRect().left + 2, e.getBoundingClientRect().bottom - 3)?.closest("[data-testid]")?.getAttribute("data-testid") }));
      expect(over, `${lang}: ${await notice(page).innerText()}`).toEqual({ cut: false, covered: "pay-amount-notice" });
      expect(await horizontalOverflow(page), `${lang}: it makes nothing wider`).toEqual(wide);
      if (["en", "ru"].includes(lang)) await shot(page, `${info.project.name}-other-coin-${scale}-${lang}-end`);
      await notice(page).evaluate((e) => { for (let p: Element | null = e; p; p = p.parentElement) p.scrollTop = 0; });
      await setCore(page, { withheld: 0 });
      await expect(notice(page)).toBeHidden();
      await settle(page);
      expect(await at(), `${lang}: it goes`).toEqual(before);
    }
  });

test("on Transfer what the held part moves takes no press just then", async ({ page }, info) => {
  await openPhone(page, "pending-unproven", "light", "", info.project.name.startsWith("android") ? "android" : "ios");
  await setCore(page, { withheld: 0 });
  await page.getByTestId("shortcut-transfer").tap();
  await expect(page.getByTestId("transfer-from-gap")).not.toContainText("held");
  await settle(page);
  const press = await pressAsHeldChanges(page, "transfer-max", 74_999_774);
  if (info.project.name.startsWith("android")) {
    expect(Math.abs(press.moved), "the small screen's sheet fits itself anew").toBeGreaterThan(2);
    expect(press.reached).toEqual([]);
  } else expect(press, "the iPhone's sheet grows upwards: Max stays, and its press counts").toEqual({ moved: 0, reached: ["transfer-max"] });
  await takesPresses(page, "transfer-max");
});

test("the first tap while Send opens counts", async ({ page }, info) => {
  await openPhone(page, "pending-unproven", "light", "", info.project.name.startsWith("android") ? "android" : "ios");
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await page.getByTestId("pay-from-fold").tap();
  await expect(page.getByTestId("pay-from-fold-sheet")).toBeVisible();
});

test("no tap is lost while Send opens", async ({ page }, info) => {
  await openPhone(page, "pending-unproven", "light", "", info.project.name.startsWith("android") ? "android" : "ios");
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").waitFor();
  const { frames, lost } = await pressesAsSendOpens(page, "money-send", 1_500);
  expect(frames).toBeGreaterThanOrEqual(20);
  expect(lost).toEqual([]);
});

const tooMuchFromDash = async (page: Page, project: string) => {
  await open(page, project);
  await sendFromDash(page);
  await type(page, "99");
  await expect(notice(page)).toContainText("7499");
};

test("changes in a row hold a moved button back for a moment at most", async ({ page }, info) => {
  await tooMuchFromDash(page, info.project.name);
  const presses = await pressesThroughChanges(page, "pay-from-use-any", 4_000);
  expect(presses.moves, "it moves each time").toBeGreaterThan(5);
  expect(presses.swallowed).toBeLessThan(1_500);
  expect(presses.counted).toBeGreaterThan(5);
});

test("a screen reader presses a moved button at once", async ({ page }, info) => {
  await tooMuchFromDash(page, info.project.name);
  expect(await pressWithoutFinger(page, "pay-from-use-any", 0)).toEqual({ moved: true, key: true, reader: true });
});
