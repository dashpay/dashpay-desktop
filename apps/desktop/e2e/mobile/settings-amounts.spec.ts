import { said } from "../../src/i18n/testing";
import { expect, test, type Page } from "./base";
import { fixtureUrl } from "../helpers";
import { FIXTURE_PASSPHRASE } from "../../src/fixture/scenarios";
import { fromMore, horizontalOverflow, openPhone, settle, startPaintedTops, stopPaintedTops, tab } from "./phone";

// A phone's General keeps the look and the language. How amounts look, their unit and decimal places,
// is Settings ▸ Advanced's first card, "Amounts": the same settings a window's General holds, kept
// where they were, and found by their own names from More's search.

const amounts = (page: Page) => page.getByTestId("settings-amounts");

for (const [name, size, extra] of [
  ["360 × 640", { width: 360, height: 640 }, ""],
  ["360 × 640, text ×1.3", { width: 360, height: 640 }, "&textScale=1.3"],
  ["390 × 844", { width: 390, height: 844 }, ""],
] as const)
  for (const theme of ["light", "dark"] as const)
    test(`${name}, ${theme}: Advanced opens with Amounts, its Unit and Decimal places; General has neither`, async ({ page }) => {
      await page.setViewportSize(size);
      await openPhone(page, "funded", theme, extra);
      await fromMore(page, "settings-general");
      await expect(page.getByTestId("settings-display")).toBeVisible();
      for (const id of ["settings-unit-row", "settings-decimals-row"]) await expect(page.getByTestId(id)).toHaveCount(0);
      await page.getByTestId("compact-back").tap();
      await fromMore(page, "settings-advanced");
      const first = await page.getByTestId("page-settings").locator(".settings-card").first().getAttribute("data-testid");
      expect(first).toBe("settings-amounts");
      await expect(amounts(page).locator(".settings-card-title")).toHaveText("Amounts");
      for (const id of ["settings-unit-row", "settings-decimals-row"]) await expect(amounts(page).getByTestId(id)).toBeVisible();
      await settle(page);
      expect(await horizontalOverflow(page)).toEqual([]);
    });

test("a unit and decimal places chosen in a window's General are the phone's Amounts, and the phone's choice stays across a relaunch", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("sidebar-settings").click();
  await page.getByTestId("settings-unit-milliDash").click();
  await expect(page.getByTestId("settings-unit-milliDash")).toHaveAttribute("aria-pressed", "true");
  await page.getByTestId("settings-decimals-4").click();
  await expect(page.getByTestId("settings-decimals-4")).toHaveAttribute("aria-pressed", "true");
  await page.setViewportSize({ width: 390, height: 844 });
  await expect(page.locator("html")).toHaveAttribute("data-layout", "compact");
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "home" }));
  await fromMore(page, "settings-advanced");
  await expect(page.getByTestId("settings-unit-row")).toContainText("mDASH");
  await expect(page.getByTestId("settings-decimals-row")).toContainText("4");
  await page.getByTestId("settings-unit-row").tap();
  await page.getByTestId("settings-unit-duffs").tap();
  await expect(page.getByTestId("settings-unit-row")).toContainText("duffs");
  // Quit and relaunch: the choice is on disk, read once the wallet is unlocked again.
  await page.evaluate(() => window.__dwFixture!.relaunch());
  await page.getByTestId("lock-field").fill(FIXTURE_PASSPHRASE);
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("lock-screen")).toHaveCount(0);
  await expect(page.getByTestId("compact-topbar")).toBeVisible();
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "home" }));
  await fromMore(page, "settings-advanced");
  await expect(page.getByTestId("settings-unit-row")).toContainText("duffs");
});

for (const lang of ["en", "es", "pt-BR", "de", "fr", "it", "pl", "uk", "ru", "tr", "zh-Hans", "ja", "ko", "ar"])
  test(`${lang}: More's search finds Amounts, Unit and Decimal places and lands on Amounts, the card in place in every frame it is drawn`, async ({ page }) => {
    await openPhone(page, "funded", "light", `&lang=${lang}`);
    for (const [key, result] of [
      ["amounts", "more-find-amounts"],
      ["unit", "more-find-unit"],
      ["decimals", "more-find-decimals"],
    ] as const) {
      const query = said(lang, `settings.general.${key}`);
      await tab(page, "more");
      await page.getByTestId("more-search").fill(query);
      await startPaintedTops(page, "settings-amounts");
      await page.getByTestId("more-results").getByTestId(result).tap();
      await expect(amounts(page)).toBeInViewport();
      await expect(amounts(page).getByTestId("settings-unit-row")).toBeInViewport();
      await settle(page);
      await page.waitForTimeout(500);
      const tops = (await stopPaintedTops(page)).filter((t): t is number => t !== null);
      const bar = (await page.getByTestId("compact-topbar").boundingBox())!;
      const say = `${query}: tops ${tops.join(", ")}`;
      expect(tops.length, say).toBeGreaterThan(3);
      expect([...new Set(tops)], say).toEqual([tops[0]]);
      expect(tops[0], say).toBeGreaterThanOrEqual(bar.y + bar.height - 1);
      await page.getByTestId("compact-back").tap();
    }
  });

/** Every box after the Unit row in Settings ▸ Advanced, read in a task after each painted frame. */
async function startBoxes(page: Page) {
  await page.evaluate(() => {
    const w = window as unknown as { __boxes: number[][]; __on: boolean };
    w.__boxes = [];
    w.__on = true;
    const read = () => {
      const unit = document.querySelector<HTMLElement>('[data-testid="settings-unit-row"]');
      if (!unit) return;
      const after = [...document.querySelectorAll<HTMLElement>(".page-settings .settings-card, .page-settings [data-testid]")].filter((el) => unit.compareDocumentPosition(el) & Node.DOCUMENT_POSITION_FOLLOWING && !unit.contains(el) && !el.closest(".sheet"));
      w.__boxes.push(after.flatMap((el) => {
        const r = el.getBoundingClientRect();
        return [r.top, r.height, r.left, r.width];
      }));
    };
    const tick = () =>
      requestAnimationFrame(() =>
        setTimeout(() => {
          if (!w.__on) return;
          read();
          tick();
        }, 0),
      );
    read();
    tick();
  });
}

async function stopBoxes(page: Page) {
  await settle(page);
  await page.waitForTimeout(150);
  return page.evaluate(() => {
    const w = window as unknown as { __boxes: number[][]; __on: boolean };
    w.__on = false;
    return w.__boxes;
  });
}

async function pickUnit(page: Page, unit: string) {
  await page.getByTestId("settings-unit-row").tap();
  await page.getByTestId(`settings-unit-${unit}`).tap();
  await expect(page.getByTestId("settings-unit-row-sheet")).toHaveCount(0);
}

const decimals = (page: Page) => page.getByTestId("settings-decimals-row");

for (const [name, size, extra] of [
  ["360 × 640", { width: 360, height: 640 }, ""],
  ["360 × 640, text ×1.3", { width: 360, height: 640 }, "&textScale=1.3"],
  ["390 × 844", { width: 390, height: 844 }, ""],
] as const)
  for (const theme of ["light", "dark"] as const)
    test(`${name}, ${theme}: a unit picked moves nothing under it; Decimal places stays, disabled with its unit's places where there is no choice`, async ({ page }) => {
      await page.setViewportSize(size);
      await openPhone(page, "funded", theme, extra);
      await fromMore(page, "settings-advanced");
      await settle(page);
      await expect(decimals(page)).toBeEnabled();
      const before = (await decimals(page).locator(".choice-row-value").textContent()) ?? "";
      await startBoxes(page);
      for (const [unit, state] of [
        ["duffs", "0"],
        ["microDash", "2"],
        ["dash", before],
      ] as const) {
        await pickUnit(page, unit);
        await expect(decimals(page).locator(".choice-row-value")).toHaveText(state);
        if (unit === "dash") await expect(decimals(page)).toBeEnabled();
        else await expect(decimals(page)).toBeDisabled();
      }
      const frames = await stopBoxes(page);
      const first = frames[0];
      expect(first.length).toBeGreaterThan(8);
      for (const f of frames) {
        expect(f.length).toBe(first.length);
        f.forEach((v, i) => expect(Math.abs(v - first[i]), `box ${Math.floor(i / 4)} ${["top", "height", "left", "width"][i % 4]}: ${JSON.stringify(frames.map((x) => x[i]))}`).toBeLessThanOrEqual(0.5));
      }
    });

test("the disabled Decimal places opens by no tap, Enter or scripted click, and is named as any row with its state", async ({ page }) => {
  await openPhone(page);
  await fromMore(page, "settings-advanced");
  await pickUnit(page, "duffs");
  const row = decimals(page);
  await expect(row).toBeDisabled();
  await expect(row).toHaveAccessibleName(/^Decimal places\s*0$/);
  await row.tap({ force: true });
  await row.evaluate((el: HTMLButtonElement) => {
    el.focus();
    el.click();
  });
  await page.keyboard.press("Enter");
  await page.waitForTimeout(400);
  await expect(page.getByTestId("settings-decimals-row-sheet")).toHaveCount(0);
  // It draws no chevron but keeps its column, and its value is dimmed with its name.
  const look = () =>
    row.evaluate((el) => {
      const chevron = el.querySelector<HTMLElement>(".ph-item-chevron")!;
      const value = el.querySelector<HTMLElement>(".choice-row-value")!;
      return { chevron: getComputedStyle(chevron).visibility, chevronWidth: chevron.getBoundingClientRect().width, valueRight: Math.round(value.getBoundingClientRect().right), value: getComputedStyle(value).color, title: getComputedStyle(el.querySelector(".choice-row-title")!).color };
    });
  const off = await look();
  expect(off.chevron).toBe("hidden");
  expect(off.chevronWidth).toBeGreaterThan(0);
  expect(off.value).toBe(off.title);
  await pickUnit(page, "milliDash");
  await expect(row).toBeEnabled();
  const on = await look();
  expect(on.chevron).toBe("visible");
  expect(on.valueRight).toBe(off.valueRight);
  expect(on.value).not.toBe(on.title);
});

test("a unit not saved says so in Amounts, above its rows, and nowhere else", async ({ page }) => {
  await openPhone(page);
  await fromMore(page, "settings-advanced");
  await page.evaluate(() => window.__dwFixture!.fail("set_ui_settings", "none"));
  await page.getByTestId("settings-unit-row").tap();
  await page.getByTestId("settings-unit-milliDash").tap();
  const problem = amounts(page).getByTestId("settings-not-saved");
  await expect(problem).toBeVisible();
  await expect(page.getByTestId("settings-not-saved")).toHaveCount(1);
  const [above, unit] = await Promise.all([problem.boundingBox(), page.getByTestId("settings-unit-row").boundingBox()]);
  expect(above!.y + above!.height).toBeLessThanOrEqual(unit!.y + 1);
  await expect(page.getByTestId("settings-unit-row")).toContainText("DASH");
  await expect(page.getByTestId("settings-unit-row")).not.toContainText("mDASH");
});

for (const lang of ["en", "es", "pt-BR", "de", "fr", "it", "pl", "uk", "ru", "tr", "zh-Hans", "ja", "ko", "ar"])
  test(`${lang}: at 360 wide and text ×1.3 the disabled Decimal places shows its value whole, on the row's line`, async ({ page }) => {
    await page.setViewportSize({ width: 360, height: 640 });
    await openPhone(page, "funded", "light", `&textScale=1.3&lang=${lang}&unit=duffs`);
    await fromMore(page, "settings-advanced");
    await expect(decimals(page)).toBeDisabled();
    const fit = await decimals(page).evaluate((row) => {
      const value = row.querySelector<HTMLElement>(".choice-row-value")!;
      const title = row.querySelector<HTMLElement>(".choice-row-title")!;
      const r = row.getBoundingClientRect();
      const v = value.getBoundingClientRect();
      const range = document.createRange();
      range.selectNodeContents(value);
      const lines = new Set([...range.getClientRects()].map((x) => Math.round(x.top))).size;
      return { text: value.textContent, inside: v.left >= r.left - 0.5 && v.right <= r.right + 0.5, lines, sameLine: Math.abs(v.top + v.height / 2 - (title.getBoundingClientRect().top + title.getBoundingClientRect().height / 2)) < 4 };
    });
    expect(fit).toEqual({ text: "0", inside: true, lines: 1, sameLine: true });
  });
