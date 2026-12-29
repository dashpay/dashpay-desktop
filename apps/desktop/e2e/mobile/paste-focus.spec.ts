import { expect, test, type Page } from "./base";
import { fromMore, openPhone } from "./phone";

// Paste on a phone asks for no keyboard: an address pasted into Send's recipient resolves and the amount's own
// keypad follows, the address field never focused (Android kept its keyboard up over the keypad when it was).
// Only the focus order can be checked here; the keyboard itself is the device's.

const ADDRESS = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";

async function clipboard(page: Page, text: string) {
  await page.addInitScript((t) => {
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { readText: async () => t, writeText: async () => {} } });
    const w = window as unknown as { __focus: string[] };
    w.__focus = [];
    const name = (el: EventTarget | null) => (el instanceof HTMLElement ? (el.dataset?.testid ?? el.tagName) : "nothing");
    document.addEventListener("focusin", (e) => w.__focus.push(name(e.target)), true);
    document.addEventListener("focusout", (e) => w.__focus.push(`${name(e.target)} gave focus to ${name(e.relatedTarget)}`), true);
  }, text);
}

const focusLog = (page: Page) => page.evaluate(() => (window as unknown as { __focus: string[] }).__focus);

for (const os of ["android", "ios"] as const)
  test(`Send: an address pasted resolves with the address field never focused (${os})`, async ({ page }, info) => {
    test.skip(info.project.name !== (os === "android" ? "android-chromium" : "iphone-chromium"));
    await clipboard(page, ADDRESS);
    await openPhone(page, "funded", "light", "", os);
    await page.getByTestId("tab-money").tap();
    await page.getByTestId("money-send").tap();
    await page.getByTestId("pay-paste").waitFor();
    const before = (await focusLog(page)).length;
    await page.getByTestId("pay-paste").tap();
    await expect(page.getByTestId("pay-recipient-chip")).toBeVisible();
    await page.waitForTimeout(300);
    expect((await focusLog(page)).slice(before)).not.toContain("pay-address");
  });

for (const os of ["android", "ios"] as const)
  test(`Send: with the address field focused first, Paste blurs it before the amount takes the focus (${os})`, async ({ page }, info) => {
    test.skip(info.project.name !== (os === "android" ? "android-chromium" : "iphone-chromium"));
    await clipboard(page, ADDRESS);
    await openPhone(page, "funded", "light", "", os);
    await page.getByTestId("tab-money").tap();
    await page.getByTestId("money-send").tap();
    await page.getByTestId("pay-address").tap();
    await expect(page.getByTestId("pay-address")).toBeFocused();
    const before = (await focusLog(page)).length;
    await page.getByTestId("pay-paste").tap();
    await expect(page.getByTestId("pay-recipient-chip")).toBeVisible();
    await expect(page.getByTestId("pay-amount")).toBeFocused();
    // The field lets go at Paste with nothing focused after it, which closes Android's keyboard; handing the
    // focus straight to the amount (inputmode none) left it up.
    const log = (await focusLog(page)).slice(before);
    expect(log).toContain("pay-address gave focus to nothing");
    expect(log).not.toContain("pay-address gave focus to pay-amount");
    expect(log).not.toContain("pay-address");
  });

for (const link of [`dash:${ADDRESS}`, `dash:${ADDRESS}?amount=0.1`])
  test(`Send: a payment link pasted never puts the focus back in the address field (${link.includes("amount") ? "with" : "without"} an amount)`, async ({ page }, info) => {
    test.skip(info.project.name !== "android-chromium");
    await clipboard(page, link);
    await openPhone(page, "funded", "light", "", "android");
    await page.getByTestId("tab-money").tap();
    await page.getByTestId("money-send").tap();
    await page.getByTestId("pay-address").tap();
    await expect(page.getByTestId("pay-address")).toBeFocused();
    const before = (await focusLog(page)).length;
    await page.getByTestId("pay-paste").tap();
    await expect(page.getByTestId("pay-recipient-chip")).toBeVisible();
    if (link.includes("amount")) await expect(page.getByTestId("pay-amount")).toHaveValue(/0[.,]1/);
    else await expect(page.getByTestId("pay-amount")).toBeFocused();
    await page.waitForTimeout(300);
    const log = (await focusLog(page)).slice(before);
    expect(log).toContain("pay-address gave focus to nothing");
    expect(log).not.toContain("pay-address");
  });

test("Send: a link read by the phone's scanner never puts the focus in the address field", async ({ page }, info) => {
  test.skip(info.project.name !== "android-chromium");
  await clipboard(page, `dash:${ADDRESS}`);
  await openPhone(page, "funded", "light", "", "android");
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await page.getByTestId("pay-scan-open").tap();
  const before = (await focusLog(page)).length;
  await page.getByTestId("pay-scanner-paste").tap();
  await expect(page.getByTestId("pay-scanner")).toHaveCount(0);
  await expect(page.getByTestId("pay-recipient-chip")).toBeVisible();
  await expect(page.getByTestId("pay-amount")).toBeFocused();
  await page.waitForTimeout(300);
  expect((await focusLog(page)).slice(before)).not.toContain("pay-address");
});

test("Connect an app: a link pasted leaves the field unfocused on a phone", async ({ page }, info) => {
  test.skip(info.project.name !== "android-chromium");
  await clipboard(page, "dashpay://connect?x=1");
  await openPhone(page, "dashpay-registered", "light", "", "android");
  await fromMore(page, "settings-advanced");
  await page.getByTestId("connected-apps-connect").tap();
  const before = (await focusLog(page)).length;
  await page.getByTestId("connect-app-paste").tap();
  await expect(page.getByTestId("connect-app-input")).toHaveValue(/dashpay:\/\/connect/);
  await page.waitForTimeout(300);
  expect((await focusLog(page)).slice(before)).not.toContain("connect-app-input");
});
