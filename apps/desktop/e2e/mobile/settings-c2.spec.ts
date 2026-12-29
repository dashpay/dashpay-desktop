import { expect, test, type Locator, type Page } from "./base";
import { fromMore, openPhone, settle, tab } from "./phone";

// The re-audit's Settings, More and Masternodes entries (C2-12, C2-14, C2-28, C2-32) on both phones.

const CASES = [
  { project: "iphone-webkit", os: "ios" as const, extra: "&safeTop=47&safeBottom=34" },
  { project: "android-chromium", os: "android" as const, extra: "&safeTop=24&safeBottom=16" },
];

const box = async (l: Locator) => (await l.boundingBox())!;

/** WCAG contrast of two `rgb(…)` colours, the second taken as opaque. */
async function contrast(page: Page, fg: string, bg: string): Promise<number> {
  return page.evaluate(
    ([fg, bg]) => {
      // Any CSS colour (rgb, hex, color(srgb …) from color-mix) as its sRGB bytes, drawn opaque.
      const rgb = (c: string) => {
        const pen = document.createElement("canvas").getContext("2d")!;
        pen.fillStyle = "#000";
        pen.fillRect(0, 0, 1, 1);
        pen.fillStyle = c;
        pen.fillRect(0, 0, 1, 1);
        return [...pen.getImageData(0, 0, 1, 1).data.slice(0, 3)];
      };
      const lum = ([r, g, b]: number[]) => {
        const f = (x: number) => ((x /= 255) <= 0.03928 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4);
        return 0.2126 * f(r) + 0.7152 * f(g) + 0.0722 * f(b);
      };
      const [a, b] = [lum(rgb(fg)), lum(rgb(bg))].sort((x, y) => y - x);
      return (a + 0.05) / (b + 0.05);
    },
    [fg, bg],
  );
}

for (const c of CASES)
  for (const scale of [1, 1.3])
    test(`${c.os}, text ×${scale}: Language's value is never cut; beside its title or whole under it (C2-32)`, async ({ page }, info) => {
      test.skip(info.project.name !== c.project, `${c.project} only`);
      await openPhone(page, "fiat", "light", `${c.extra}${scale === 1 ? "" : `&textScale=${scale}`}`, c.os);
      await fromMore(page, "settings-general");
      await settle(page);
      const row = page.getByTestId("settings-language-row");
      const value = row.locator(".ph-item-value");
      expect(await value.evaluate((el) => el.scrollWidth <= el.clientWidth + 0.5), "the value is whole").toBe(true);
      const title = await box(row.locator(".ph-item-title"));
      const shown = await box(value);
      // Where the value's text starts (its box may carry the glyph's indent).
      const textLeft = await value.evaluate((el) => {
        const r = document.createRange();
        r.selectNodeContents(el);
        return r.getBoundingClientRect().left;
      });
      if (await row.evaluate((r) => r.hasAttribute("data-value-under"))) {
        expect(shown.y).toBeGreaterThanOrEqual(title.y + title.height - 0.5);
        expect(Math.abs(textLeft - title.x), "under the title's start").toBeLessThanOrEqual(1);
      } else expect(title.x + title.width).toBeLessThanOrEqual(shown.x + 0.5);
      const words = await value.innerText();
      await row.tap();
      await expect(page.getByTestId("settings-language-system")).toHaveText(words);
    });

for (const c of CASES)
  test(`${c.os}, text ×1.3: a row whose title wraps keeps its glyph on the title's first line (C2-32)`, async ({ page }, info) => {
    test.skip(info.project.name !== c.project, `${c.project} only`);
    await openPhone(page, "funded", "light", `${c.extra}&textScale=1.3&unlock=pin-nobio`, c.os);
    await fromMore(page, "settings-security");
    await settle(page);
    const rows = page.locator(".page-settings .ph-item:has(> .more-row-icon)");
    let tall = 0;
    for (const row of await rows.all()) {
      if (!(await row.isVisible())) continue;
      const title = row.locator("> .ph-item-title");
      const line = await title.evaluate((e) => parseFloat(getComputedStyle(e).lineHeight));
      const t = await box(title);
      if (t.height < line * 1.5) continue;
      tall++;
      const icon = await box(row.locator("> .more-row-icon"));
      expect(Math.abs(icon.y + icon.height / 2 - (t.y + line / 2)), "the glyph on the first line").toBeLessThanOrEqual(2);
    }
    expect(tall, "a row that wraps at ×1.3").toBeGreaterThan(0);
  });

for (const c of CASES)
  test(`${c.os}: Reset options asks once, its × the only close, Reset the one full-width button (C2-14)`, async ({ page }, info) => {
    test.skip(info.project.name !== c.project, `${c.project} only`);
    await openPhone(page, "funded", "light", c.extra, c.os);
    await fromMore(page, "settings-advanced");
    await page.getByTestId("settings-reset").tap();
    const sheet = page.getByTestId("settings-reset-sheet");
    await sheet.waitFor();
    await settle(page);
    await expect(sheet.getByRole("button", { name: "Cancel", exact: true })).toBeHidden();
    await expect(sheet.locator(".sheet-close")).toBeVisible();
    const go = await box(page.getByTestId("settings-reset-confirm"));
    const body = await box(sheet.locator(".sheet-body"));
    expect(go.width, "full width").toBeGreaterThanOrEqual(body.width - 2 * 16 - 1);
    expect(go.height).toBeGreaterThanOrEqual(50);
  });

for (const c of CASES)
  test(`${c.os}: More's profile chevron is on the list rows' line (C2-28)`, async ({ page }, info) => {
    test.skip(info.project.name !== c.project, `${c.project} only`);
    await openPhone(page, "dashpay-registered", "light", c.extra, c.os);
    await tab(page, "more");
    await page.getByTestId("page-more").waitFor();
    await settle(page);
    const profile = await box(page.getByTestId("more-profile").locator("svg").last());
    const row = await box(page.locator('.more-group :not([data-testid="more-profile"]) > .ph-item-chevron').first());
    expect(Math.abs(profile.x + profile.width - (row.x + row.width))).toBeLessThanOrEqual(0.5);
  });

for (const c of CASES)
  test(`${c.os}, dark: the Masternodes tabs' selected tab stands clear of its track, and a picker's check reads (C2-12)`, async ({ page }, info) => {
    test.skip(info.project.name !== c.project, `${c.project} only`);
    await openPhone(page, "governance", "dark", c.extra, c.os);
    await fromMore(page, "masternodes");
    const tabs = page.getByTestId("masternodes-tabs");
    await tabs.waitFor();
    await settle(page);
    const colours = await tabs.evaluate((t) => ({
      track: getComputedStyle(t).backgroundColor,
      thumb: getComputedStyle(t.querySelector('[aria-selected="true"]')!).backgroundColor,
      card: getComputedStyle(document.body).getPropertyValue("--dw-role-card").trim(),
    }));
    // The same tokens the segmented controls use: a thumb lighter than the canvas the track sits on.
    const thumbVsCanvas = await contrast(page, colours.thumb, "rgb(0, 0, 0)");
    const cardVsCanvas = await contrast(page, colours.card || "rgb(24, 34, 49)", "rgb(0, 0, 0)");
    expect(thumbVsCanvas, `thumb ${colours.thumb} lighter than the card ${colours.card}`).toBeGreaterThan(cardVsCanvas);
    await fromMore(page, "settings-advanced");
    await page.getByTestId("settings-amounts").getByTestId("settings-unit-row").tap();
    const check = page.locator(".choice-option[aria-checked='true'] .choice-option-check").first();
    await check.waitFor();
    const ink = await check.evaluate((e) => getComputedStyle(e).stroke);
    const under = await check.evaluate((e) => {
      for (let a: Element | null = e; a; a = a.parentElement) {
        const bg = getComputedStyle(a).backgroundColor;
        if (bg && bg !== "rgba(0, 0, 0, 0)" && bg !== "transparent") return bg;
      }
      return "rgb(0, 0, 0)";
    });
    expect(await contrast(page, ink, under), `check ${ink} on ${under}`).toBeGreaterThanOrEqual(4.5);
  });

for (const c of CASES)
  test(`${c.os}, light: a picker's check keeps the accent (C2-12 changes dark only)`, async ({ page }, info) => {
    test.skip(info.project.name !== c.project, `${c.project} only`);
    await openPhone(page, "funded", "light", c.extra, c.os);
    await fromMore(page, "settings-advanced");
    await page.getByTestId("settings-amounts").getByTestId("settings-unit-row").tap();
    const check = page.locator(".choice-option[aria-checked='true'] .choice-option-check").first();
    await check.waitFor();
    const [ink, accent] = await check.evaluate((e) => {
      const probe = document.createElement("span");
      probe.style.color = "var(--dw-role-accent)";
      e.parentElement!.append(probe);
      const out = [getComputedStyle(e).stroke, getComputedStyle(probe).color];
      probe.remove();
      return out;
    });
    expect(ink).toBe(accent);
  });

// Removing a wallet is irreversible, and the app cannot tell whether an extra recovery word was added:
// the warning keeps the clause, in the phone's own word for it, never "BIP39" (C2-38, partly, by the
// funds ruling).
for (const c of CASES)
  test(`${c.os}: Remove wallet names the extra recovery word without "BIP39" (C2-38)`, async ({ page }, info) => {
    test.skip(info.project.name !== c.project, `${c.project} only`);
    await openPhone(page, "two-wallets", "light", c.extra, c.os);
    await fromMore(page, "settings-wallets");
    await page.locator(".settings-wallet").first().getByText("Remove wallet").tap();
    const funded = page.getByTestId("settings-remove-sheet").getByTestId("settings-remove-funded");
    await expect(funded).toContainText("Only its recovery phrase (and extra recovery word, if you added one) can bring it back.");
    await expect(page.getByTestId("settings-remove-sheet")).not.toContainText("BIP39");
  });
