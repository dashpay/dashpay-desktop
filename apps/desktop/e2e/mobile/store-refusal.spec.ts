// The screens instead of the wallet on a phone: removing the app deletes the wallet data there and no
// earlier version can be installed, so none sends the person back to one; Report a problem opens the
// report with the app's log, which the share sheet takes.

import { fixtureUrl } from "../helpers";
import { LANGS } from "../languageFit";
import { expect, test, type Page } from "./base";
import { fromMore, openPhone } from "./phone";

const BACK = /reinstall|earlier version|version you used before/i;
const KEEP = "Don't remove the app: that deletes the wallet data on this phone";
const osOf = (project: string) => (project.startsWith("android") ? "android" : "ios");

const SCREENS = [
  ["refusedPrevious", "&openRefused=refusedPrevious", "store-refused"],
  ["refusedSupport", "&openRefused=refusedSupport", "store-refused"],
  ["refusedRestore", "&openRefused=refusedRestore&restoreAvailable=yes", "store-refused"],
  ["retiredBackup", "&openRefused=retiredBackup", "store-refused"],
  ["damaged", "&openRefused=damaged", "store-refused"],
  ["unreadValue", "&openRefused=unreadValue", "store-refused"],
  ["eitherWayOut", "&openRefused=eitherWayOut", "store-refused"],
  ["notPrivate", "&notPrivate=otherWritable", "store-not-private"],
  ["retry", "&openRetry=yes", "store-retry"],
  ["incomplete", "&openRestore=incomplete:other", "store-restore"],
  ["notStarted", "&openRestore=notStarted:fileVanished", "store-restore"],
  ["foreign", "&openRestore=foreign:otherLineage", "store-restore"],
] as const;

async function open(page: Page, project: string, extra: string, testId: string) {
  await page.goto(fixtureUrl("funded", "light", `&device=${osOf(project)}${extra}`));
  await page.getByTestId(testId).waitFor();
}

type Share = { supportLog?: boolean; text?: string };
const recordShares = (page: Page) =>
  page.addInitScript(() => {
    const w = window as unknown as { __shared: unknown[] };
    w.__shared = [];
    navigator.share = async (data) => void w.__shared.push(data);
  });
const shares = (page: Page) => page.evaluate(() => (window as unknown as { __shared: Share[] }).__shared);

for (const [name, extra, testId] of SCREENS)
  test(`${name}: says to keep the app, and every button can be reached on a small phone with large text`, async ({ page }, info) => {
    await page.setViewportSize({ width: 320, height: 568 });
    await open(page, info.project.name, `${extra}&textScale=1.5`, testId);
    const text = page.getByTestId(testId);
    await expect(text).toContainText("Don't remove the app");
    await expect(text).not.toContainText(BACK);
    await expect(text).not.toContainText("DashPay Desktop");
    for (const button of await page.getByTestId(testId).locator("button").all()) {
      await button.scrollIntoViewIfNeeded();
      await expect(button).toBeInViewport({ ratio: 1 });
      await button.click({ trial: true });
    }
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(320);
  });

/** Words drawn past the edge of their button, or of the line they stand in, on the screen or sheet `testId`. */
const pastTheEdge = (page: Page, testId: string) =>
  page.getByTestId(testId).evaluate((shown) =>
    [...shown.querySelectorAll<HTMLElement>("h1, h2, p, button")].flatMap((el) => {
      const words = document.createRange();
      words.selectNodeContents(el);
      const box = el.getBoundingClientRect();
      const over = [...words.getClientRects()].some((r) => r.width > 0 && (r.left < box.left - 1 || r.right > box.right + 1));
      return box.width > 1 && over ? [el.textContent] : [];
    }),
  );

const IN_USE = [
  ["inUse", "&storageInUse=retry", "storage-in-use"],
  ["inUseRestart", "&storageInUse=restart", "storage-in-use"],
] as const;
/** The button that opens a screen's confirmation, and that sheet. */
const CONFIRMS: Partial<Record<string, readonly [string, string]>> = {
  refusedRestore: ["store-refused-button-storeUpgrade.refused.restore", "restore-confirm"],
  retiredBackup: ["store-refused-button-storeUpgrade.refused.recover", "recover-confirm"],
};

for (const [name, extra, testId] of [...SCREENS, ...IN_USE])
  test(`${name}: every word stays on a narrow phone at the largest text size, in every language`, async ({ page }, info) => {
    test.slow();
    const inEach = async (shown: string) => {
      for (const lang of ["en", ...LANGS]) {
        await page.evaluate((tag) => window.__dwFixture!.setLanguage(tag), lang);
        await expect(page.locator("html")).toHaveAttribute("lang", lang);
        await expect.poll(() => pastTheEdge(page, shown), { message: `${shown} ${lang}` }).toEqual([]);
      }
    };
    await page.setViewportSize({ width: 320, height: 568 });
    await open(page, info.project.name, `${extra}&textScale=1.5`, testId);
    await inEach(testId);
    const confirm = CONFIRMS[name];
    if (!confirm) return;
    await page.getByTestId(confirm[0]).click();
    await page.getByTestId(confirm[1]).waitFor();
    await inEach(confirm[1]);
  });

test("a file only the earlier version opens offers the report with the app's log, and the share sheet takes it", async ({ page }, info) => {
  await recordShares(page);
  await open(page, info.project.name, "&openRefused=refusedPrevious", "store-refused");
  await expect(page.getByTestId("store-refused-text")).toContainText(KEEP);
  await expect(page.getByTestId("store-refused").locator("button")).toHaveText(["Report a problem", "Quit"]);
  await page.getByTestId("store-refused-button-storeUpgrade.refused.report").tap();
  await expect(page.getByTestId("contact-support-diagnostics")).toContainText("Logs: attached.");
  await page.getByTestId("contact-support-share").tap();
  await expect.poll(async () => (await shares(page)).map((s) => s.supportLog)).toEqual([true]);
});

test("Restore earlier data says the app closes and the data is upgraded again", async ({ page }, info) => {
  await open(page, info.project.name, "&openRefused=refusedRestore&restoreAvailable=yes", "store-refused");
  await page.getByTestId("store-refused-button-storeUpgrade.refused.restore").tap();
  const text = page.getByTestId("restore-confirm-text");
  await expect(text.first()).toContainText("DashPay closes. Open it again: it puts back the wallet data it saved before the upgrade and upgrades it again");
  await expect(text.first()).toContainText("Don't remove the app: that deletes it");
  for (const paragraph of await text.all()) await expect(paragraph).not.toContainText(BACK);
});

test("a phone app can't start itself again: its buttons say Close, and a stopped restore has one of them", async ({ page }, info) => {
  await open(page, info.project.name, "&openRestore=notStarted:fileVanished", "store-restore");
  await expect(page.getByTestId("store-restore").locator("button")).toHaveText(["Close DashPay", "Cancel restore", "Report a problem"]);
  await expect(page.getByTestId("store-restore")).not.toContainText(/restart/i);
  await open(page, info.project.name, "&openRefused=refusedRestore&restoreAvailable=yes", "store-refused");
  await page.getByTestId("store-refused-button-storeUpgrade.refused.restore").tap();
  await expect(page.getByTestId("restore-confirm-confirm")).toHaveText("Close and restore");
  await expect(page.getByTestId("restore-confirm")).not.toContainText(/restart/i);
});

test("the app says that it closes, and nothing else can be tapped", async ({ page }, info) => {
  await open(page, info.project.name, "&openRefused=refusedSupport", "store-refused");
  await page.getByTestId("store-refused-button-storeUpgrade.refused.quit").tap();
  await expect(page.getByTestId("app-closing")).toContainText("DashPay is still closing your wallet data");
  await expect(page.locator("button:visible")).toHaveCount(0);
});

test("Shielded that couldn't open asks to close the app and open it again", async ({ page }, info) => {
  await page.goto(fixtureUrl("shielded-closed-failed", "light", `&device=${osOf(info.project.name)}`));
  await page.getByTestId("shielded-closed-open").tap();
  await expect(page.getByTestId("shielded-closed-text")).toContainText("Close DashPay and open it again");
  await expect(page.getByTestId("shielded-closed-restart")).toHaveText("Close DashPay");
});

test("Shielded that couldn't open reports with the app's log too", async ({ page }, info) => {
  await recordShares(page);
  await page.goto(fixtureUrl("shielded-closed-failed", "light", `&device=${osOf(info.project.name)}`));
  await page.getByTestId("shielded-closed-open").tap();
  await page.getByTestId("shielded-closed-report").tap();
  await page.getByTestId("contact-support-share").tap();
  await expect.poll(async () => (await shares(page)).map((s) => s.supportLog)).toEqual([true]);
});

test("a network whose data is damaged is the one the report names, not the one still open", async ({ page }, info) => {
  await recordShares(page);
  await openPhone(page, "funded", "light", "", osOf(info.project.name));
  await fromMore(page, "settings-advanced");
  await page.getByTestId("settings-network-choice-row").tap();
  await page.evaluate(() => void (window.__dwFixture!.world.networkSwitch = { damaged: "mainnet" }));
  await page.getByTestId("settings-network-choice-mainnet").tap();
  await page.getByTestId("network-switch-confirm").tap();
  await page.getByTestId("store-refused-button-storeUpgrade.refused.report").tap();
  const report = page.getByTestId("contact-support-diagnostics");
  await expect(report).toContainText("Network: mainnet");
  await expect(report).toContainText("Sync: unavailable");
});
