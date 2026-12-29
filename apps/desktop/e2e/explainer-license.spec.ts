import { expect, test } from "@playwright/test";
import { seriousAxeViolations, settleAnimations } from "./axe";
import { artifactPath, fixtureUrl, fontsReady, FUNCTIONAL_THEMES, trackPageErrors } from "./helpers";
import { showSettingsView } from "./settings";

// QT-018, QT-153: dash-qt's CoinJoin information as "How CoinJoin works" on the CoinJoin page, and
// the license on Settings ▸ About (UX-SPEC §4.18).

for (const theme of FUNCTIONAL_THEMES) {
  test(`QT-153 How CoinJoin works opens from the CoinJoin page and closes, ${theme}`, async ({ page }, info) => {
    const errors = trackPageErrors(page);
    await page.goto(fixtureUrl("coinjoin-enabled", theme));
    await page.getByTestId("toolbar").waitFor();
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "coinJoin" }));
    await page.getByTestId("coinjoin-status-title").waitFor();
    await fontsReady(page);
    await settleAnimations(page);
    await page.screenshot({ path: artifactPath(info, `${theme}-coinjoin-page.png`) });
    await page.getByTestId("coinjoin-explainer-open").click();
    const sheet = page.getByTestId("coinjoin-explainer");
    await expect(sheet).toBeVisible();
    await expect(sheet).toContainText("CoinJoin mixes your Dash with other people's");
    await expect(sheet).toContainText("choose Fully mixed funds only when you send.");
    expect(await seriousAxeViolations(page)).toEqual([]);
    await fontsReady(page);
    await sheet.screenshot({ path: artifactPath(info, `${theme}-coinjoin-explainer.png`) });
    await page.getByTestId("coinjoin-explainer-close").click();
    await expect(sheet).toHaveCount(0);
    await expect(page.getByTestId("coinjoin-explainer-open")).toBeFocused();
    // WebKit on macOS does not focus a button it clicks: focus still comes back to it.
    const opener = page.getByTestId("coinjoin-explainer-open");
    await opener.blur();
    await opener.dispatchEvent("click");
    await expect(sheet).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(sheet).toHaveCount(0);
    await expect(opener).toBeFocused();
    expect(errors).toEqual([]);
  });

  test(`QT-153 Settings ▸ About shows the MIT License, ${theme}`, async ({ page }, info) => {
    const errors = trackPageErrors(page);
    await showSettingsView(page, "about", theme);
    const card = page.getByTestId("settings-about-license");
    await expect(card).toContainText("MIT License");
    const text = page.getByTestId("settings-about-license-text");
    await expect(text).toContainText("Copyright (c) Dash Wallet Desktop contributors");
    await expect(text).toContainText('THE SOFTWARE IS PROVIDED "AS IS"');
    expect(await seriousAxeViolations(page)).toEqual([]);
    await settleAnimations(page);
    await page.screenshot({ path: artifactPath(info, `${theme}-settings-about.png`) });
    await card.scrollIntoViewIfNeeded();
    await card.screenshot({ path: artifactPath(info, `${theme}-settings-about-license.png`) });
    expect(errors).toEqual([]);
  });

  test(`Settings ▸ About opens the third-party licenses, ${theme}`, async ({ page }, info) => {
    // The accessibility check reads the whole long notice: 12 s on a quick machine.
    test.setTimeout(120_000);
    const errors = trackPageErrors(page);
    await showSettingsView(page, "about", theme);
    const row = page.getByTestId("settings-third-party-licenses");
    await row.click();
    const sheet = page.getByTestId("third-party-licenses");
    const text = page.getByTestId("third-party-licenses-text");
    await expect(text).toContainText("License of: Inter typeface");
    await expect(text).toContainText("SIL OPEN FONT LICENSE Version 1.1");
    await expect(text).toContainText("5. Linux AppImage: WebKitGTK");
    expect(await seriousAxeViolations(page)).toEqual([]);
    await settleAnimations(page);
    await sheet.screenshot({ path: artifactPath(info, `${theme}-third-party-licenses.png`) });
    // The end of it is reachable, and the notice scrolls down only.
    const last = text.locator("section").last();
    await last.scrollIntoViewIfNeeded();
    await expect(last).toBeInViewport();
    expect(await sheet.locator(".sheet-body").evaluate((el) => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(0);
    await page.keyboard.press("Escape");
    await expect(sheet).toHaveCount(0);
    await expect(row).toBeFocused();
    expect(errors).toEqual([]);
  });
}
