import { expect, test, type Page } from "./base";
import { fromMore, openPhone } from "./phone";

// iOS's one-tap Paste: the system's Paste button (UIPasteControl) over the app's own, its text back as the
// shell event `pasted`, with no clipboard read and so no "Allow Paste" prompt. The fixture's phone records
// each placement (`&pasteButton=1`).

const ADDRESS = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";
type Place = { x: number; y: number; width: number; height: number; mode?: string; clear?: boolean } | null;

async function countReads(page: Page) {
  await page.addInitScript(() => {
    const w = window as unknown as { __reads: number };
    w.__reads = 0;
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: { readText: async () => (w.__reads++, "nothing"), writeText: async () => {} },
    });
  });
}

async function openSend(page: Page) {
  await countReads(page);
  await openPhone(page, "funded", "light", "&pasteButton=1");
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await expect(page.getByTestId("pay-paste")).toBeVisible();
}

const places = (page: Page) => page.evaluate(() => (window as unknown as { __dwPastePlaces: Place[] }).__dwPastePlaces);
const last = async (page: Page) => (await places(page)).at(-1);

async function over(page: Page, testId: string) {
  await expect.poll(async () => {
    const box = (await page.getByTestId(testId).boundingBox())!;
    const p = await last(page);
    return p ? [p.x, p.y, p.width, p.height].map((v, i) => Math.abs(v - [box.x, box.y, box.width, box.height][i]) < 1) : null;
  }).toEqual([true, true, true, true]);
}

const shell = (page: Page, event: unknown) => page.evaluate((e) => window.__dwFixture!.shellEvent(e as never), event);

test("Send: the system Paste lies over Paste and pastes a link in one tap, reading no clipboard", async ({ page }) => {
  await openSend(page);
  await over(page, "pay-paste");
  await shell(page, { kind: "pasted", text: `dash:${ADDRESS}?amount=0.1` });
  await expect(page.getByTestId("pay-recipient-chip")).toBeVisible();
  await expect(page.getByTestId("pay-amount")).toHaveValue(/^0\.10?$/);
  // The recipient chosen, Paste is gone, and the system button with it.
  await expect(page.getByTestId("pay-paste")).toHaveCount(0);
  await expect.poll(() => last(page)).toBeNull();
  expect(await page.evaluate(() => (window as unknown as { __reads: number }).__reads)).toBe(0);
});

test("an empty clipboard: Paste is not offered and no system button shows", async ({ page }) => {
  await page.addInitScript(() => ((window as unknown as { __dwPasteHint: boolean }).__dwPasteHint = false));
  await openSend(page);
  await expect(page.getByTestId("pay-paste")).toBeDisabled();
  await page.waitForTimeout(300);
  expect((await places(page)).filter(Boolean)).toEqual([]);
});

test("the scanner's Paste takes the system button over, and gives it back on close", async ({ page }) => {
  await openSend(page);
  await over(page, "pay-paste");
  await page.getByTestId("pay-scan-open").tap();
  await over(page, "pay-scanner-paste");
  expect((await last(page))!.mode).toBe("icon");
  await shell(page, { kind: "pasted", text: "hello there" });
  await expect(page.getByTestId("pay-scanner-status")).toHaveAttribute("role", "alert");
  await page.goBack();
  await expect(page.getByTestId("pay-scanner")).toHaveCount(0);
  await over(page, "pay-paste");
});

test("back in front, the system Paste is placed again (the shell removed it in the background)", async ({ page }) => {
  await openSend(page);
  await over(page, "pay-paste");
  const before = (await places(page)).length;
  await shell(page, { kind: "presence", state: "away" });
  await shell(page, { kind: "presence", state: "front" });
  await expect.poll(async () => (await places(page)).length).toBeGreaterThan(before);
  await over(page, "pay-paste");
});

test("without the system button (Android), Paste reads the clipboard itself", async ({ page }) => {
  await countReads(page);
  await openPhone(page, "funded", "light", "", "android");
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await page.getByTestId("pay-paste").tap();
  expect(await page.evaluate(() => (window as unknown as { __reads: number }).__reads)).toBe(1);
  expect(await page.evaluate(() => (window as unknown as { __dwPastePlaces?: unknown }).__dwPastePlaces)).toBeUndefined();
});

test("covered (not away), the system Paste stays placed, so a button gone meanwhile still takes it away", async ({ page }) => {
  await openSend(page);
  await over(page, "pay-paste");
  await shell(page, { kind: "presence", state: "covered" });
  await page.getByTestId("pay-address").fill(ADDRESS);
  await expect(page.getByTestId("pay-paste")).toHaveCount(0);
  await expect.poll(() => last(page)).toBeNull();
});

test("the recovery phrase's system Paste asks the shell to clear the clipboard after; Send's does not", async ({ page }) => {
  await openSend(page);
  await over(page, "pay-paste");
  expect((await last(page))!.clear).toBeUndefined();
  await openPhone(page, "no-wallet", "light", "&pasteButton=1");
  await page.getByTestId("onboarding-restore").tap();
  await over(page, "restore-paste");
  expect((await last(page))!.clear).toBe(true);
});

/** Paste is the clipboard glyph alone, named "Paste", in a square at least `min` px each way. */
async function iconOnly(page: Page, testId: string, min: number) {
  const button = page.getByTestId(testId);
  await expect(button).toHaveAccessibleName("Paste");
  await expect(button.locator(".paste-glyph")).toBeVisible();
  await expect(button.locator(".paste-word")).toBeHidden();
  const box = (await button.boundingBox())!;
  // Layout rounds to a fraction of a pixel.
  expect(box.width).toBeGreaterThanOrEqual(min - 0.5);
  expect(box.height).toBeGreaterThanOrEqual(min - 0.5);
}

test("every system Paste is the icon form over a glyph-only button of 44 pt", async ({ page }) => {
  await openSend(page);
  await over(page, "pay-paste");
  expect((await last(page))!.mode).toBe("icon");
  await iconOnly(page, "pay-paste", 44);
  await page.getByTestId("pay-scan-open").tap();
  await over(page, "pay-scanner-paste");
  await iconOnly(page, "pay-scanner-paste", 44);
  await openPhone(page, "no-wallet", "light", "&pasteButton=1");
  await page.getByTestId("onboarding-restore").tap();
  await over(page, "restore-paste");
  expect((await last(page))!.mode).toBe("icon");
  await iconOnly(page, "restore-paste", 44);
});

test("on Android, Paste is the same glyph in a 48 dp square", async ({ page }) => {
  await openPhone(page, "funded", "light", "", "android");
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await iconOnly(page, "pay-paste", 48);
  await expect(page.getByTestId("pay-scan-open")).toHaveCSS("min-height", "48px");
});

test("PSBT on a phone: Paste is its glyph's square beside Load", async ({ page }) => {
  await openPhone(page, "funded", "light");
  await fromMore(page, "tools-psbt");
  await iconOnly(page, "psbt-paste-button", 44);
  const box = (await page.getByTestId("psbt-paste-button").boundingBox())!;
  expect(box.width).toBeLessThan(box.height + 8);
});

// A page's slide cut short: Send's push held at its start (Paste still off the screen's edge) until the
// app clears `data-nav`, which cancels it and jumps the page into place with no `animationend`. A first
// render so late that the slide never ran, or a mark missed between frames, is tried again.
test("a slide cut short still ends with the system Paste over Paste", async ({ page }) => {
  await countReads(page);
  let held = false;
  for (let attempt = 0; attempt < 3 && !held; attempt++) {
    await openPhone(page, "funded", "light", "&pasteButton=1");
    await page.getByTestId("tab-money").tap();
    await expect.poll(() => page.evaluate(() => document.documentElement.dataset.nav ?? null)).toBeNull();
    await page.evaluate(() => {
      const w = window as unknown as { __held: Promise<boolean> };
      w.__held = new Promise<boolean>((resolve) => {
        let navSeen = false;
        const since = performance.now();
        const hold = () => {
          const nav = document.documentElement.dataset.nav;
          if (nav === "push") navSeen = true;
          const push = document.getAnimations().find((a) => (a as CSSAnimation).animationName === "compact-push");
          if (push) {
            push.pause();
            push.currentTime = 0;
            return resolve(true);
          }
          if ((navSeen && !nav) || performance.now() - since > 3000) return resolve(false);
          requestAnimationFrame(hold);
        };
        hold();
      });
    });
    await page.getByTestId("money-send").tap();
    held = await page.evaluate(() => (window as unknown as { __held: Promise<boolean> }).__held);
  }
  expect(held).toBe(true);
  await expect.poll(() => page.evaluate(() => document.documentElement.dataset.nav ?? null)).toBeNull();
  await over(page, "pay-paste");
});
