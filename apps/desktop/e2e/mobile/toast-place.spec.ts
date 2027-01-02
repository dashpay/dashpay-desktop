import { expect, test, type Page } from "./base";
import { deliverConnect, quoted } from "../connect";
import { fromMore, openPhone, tab } from "./phone";

// A toast covers nothing the user is reading or pressing: not the header's logo, title or buttons, not the
// tab bar or a pinned action. On iOS as on Android it is a pill above the tab bar (or the pinned action),
// clear of the home indicator, with the notch / Dynamic Island inset at the top left alone.

const ISLAND = "&safeTop=59&safeBottom=34";

async function receive(page: Page) {
  await page.evaluate(() => window.__dwFixture!.receivePayment(150_000_000));
}

async function clearOf(page: Page) {
  const toast = page.locator(".toast").first();
  await expect(toast).toBeVisible();
  // Its 200 ms entrance starts 6 px low, and a sheet just opened is still rising: measured where both rest.
  await page.evaluate(() => Promise.allSettled(document.getAnimations().filter((a) => a.effect?.getComputedTiming().endTime !== Infinity).map((a) => a.finished)));
  const t = (await toast.boundingBox())!;
  const blocks = await page.evaluate(() =>
    [...document.querySelectorAll('[data-testid="compact-topbar"] :is(button, a, h1, h2, img, svg, .compact-topbar-title), .tab-bar, .action-bar, .pay-footer, .sheet :is(button, h1, h2, input, [role="button"])')]
      // Behind an open sheet the page is dimmed and inert: what is there is not being read or pressed.
      .filter((e) => !e.closest('[aria-hidden="true"], [inert]') && getComputedStyle(e).visibility !== "hidden" && !(document.querySelector(".sheet-scrim") && !e.closest(".sheet")))
      .map((e) => {
        // What a sheet's body has scrolled out of view is not covered: only the part it shows counts.
        const r = e.getBoundingClientRect();
        const clip = getComputedStyle(e).position === "fixed" ? undefined : e.closest(".sheet-body")?.getBoundingClientRect();
        const top = clip ? Math.max(r.top, clip.top) : r.top;
        const bottom = clip ? Math.min(r.bottom, clip.bottom) : r.bottom;
        return { id: e.getAttribute("data-testid") ?? e.className.toString(), left: r.left, right: r.right, top, bottom, width: r.width, height: bottom - top };
      })
      .filter((b) => b.width > 1 && b.height > 1),
  );
  const over = blocks.filter((b) => t.x < b.right && t.x + t.width > b.left && t.y < b.bottom && t.y + t.height > b.top).map((b) => b.id);
  expect(over).toEqual([]);
  const view = page.viewportSize()!;
  expect(t.y + t.height).toBeLessThanOrEqual(view.height - 34);
}

/** With a sheet open the toast is a banner on the header row: every part of the header behind it is covered whole
 * or not at all (never a logo, title or button half under it), and the sheet under the banner loses its grabber at
 * most, never its title or close button. */
async function bannerOverHeader(page: Page) {
  const toast = page.locator(".toast").first();
  await expect(toast).toBeVisible();
  await page.evaluate(() => Promise.allSettled(document.getAnimations().filter((a) => a.effect?.getComputedTiming().endTime !== Infinity).map((a) => a.finished)));
  const t = (await toast.boundingBox())!;
  const parts = await page.evaluate(() =>
    [...document.querySelectorAll('[data-testid="compact-topbar"] *:not(.compact-topbar-start, .compact-topbar-centre, .compact-topbar-end)')]
      .filter((e) => getComputedStyle(e).visibility !== "hidden")
      .map((e) => ({ id: (e as HTMLElement).dataset?.testid ?? e.getAttribute("class") ?? e.tagName, ...JSON.parse(JSON.stringify(e.getBoundingClientRect())) as DOMRect }))
      .filter((b) => b.width > 1 && b.height > 1),
  );
  expect(parts.length).toBeGreaterThan(0);
  const half = parts
    .filter((b) => t.x < b.right && t.x + t.width > b.left && t.y < b.bottom && t.y + t.height > b.top)
    .filter((b) => b.left < t.x - 0.5 || b.right > t.x + t.width + 0.5 || b.top < t.y - 0.5 || b.bottom > t.y + t.height + 0.5)
    .map((b) => b.id);
  expect(half).toEqual([]);
  const sheet = (await page.locator(".sheet").last().boundingBox())!;
  expect(t.y + t.height).toBeLessThanOrEqual(sheet.y + 12.5);
  await clearOf(page);
  return { toast: t, sheet };
}

for (const os of ["ios", "android"] as const)
  for (const theme of ["light", "dark"] as const)
    test(`the Received toast covers no header, tab bar or pinned action (${os}, ${theme})`, async ({ page }, info) => {
      test.skip(info.project.name !== (os === "ios" ? "iphone-webkit" : "android-chromium"));
      await openPhone(page, "funded", theme, ISLAND, os);
      await page.getByTestId("hero").waitFor();
      await receive(page);
      await clearOf(page);
      if (process.env.DW_WRITE_SCREENSHOTS) await page.waitForTimeout(400).then(() => page.screenshot({ path: `test-results/toast-home-${os}-${theme}.png` }));
      await tab(page, "activity");
      await receive(page);
      await clearOf(page);
      await tab(page, "home");
      await page.getByTestId("shortcut-send").tap();
      await page.getByTestId("pay-address").waitFor();
      await receive(page);
      await clearOf(page);
      if (process.env.DW_WRITE_SCREENSHOTS) await page.waitForTimeout(400).then(() => page.screenshot({ path: `test-results/toast-send-${os}-${theme}.png` }));
    });

for (const os of ["ios", "android"] as const)
  test(`with a sheet open, the toast covers none of the sheet's title or controls (${os})`, async ({ page }, info) => {
    test.skip(info.project.name !== (os === "ios" ? "iphone-webkit" : "android-chromium"));
    await openPhone(page, "funded", "light", ISLAND, os);
    await page.getByTestId("shortcut-transfer").tap();
    await page.getByTestId("transfer-from").waitFor();
    await receive(page);
    await bannerOverHeader(page);
    if (process.env.DW_WRITE_SCREENSHOTS) await page.waitForTimeout(400).then(() => page.screenshot({ path: `test-results/toast-sheet-${os}.png` }));
    await page.getByTestId("transfer-sheet").getByRole("button", { name: "Close" }).first().tap();
    await page.getByTestId("tab-activity").tap();
    await page.locator("[data-txid]").first().tap();
    await page.getByTestId("tx-detail").waitFor();
    await receive(page);
    await bannerOverHeader(page);
  });

for (const os of ["ios", "android"] as const)
  for (const size of ["390", "se"] as const)
    test.describe(`${os} ${size}`, () => {
      if (size === "se") test.use({ viewport: { width: 375, height: 667 } });
      test(`over Send's back and title and a sheet at its full height, the banner covers the header whole and the grabber at most (${os}, ${size})`, async ({ page }, info) => {
        test.skip(info.project.name !== (os === "ios" ? "iphone-webkit" : "android-chromium"));
        await openPhone(page, "dashpay-registered", "dark", `${size === "se" ? "&safeTop=20&safeBottom=0" : ISLAND}&prompt=cancel`, os);
        // App Connect's PIN step: its review sheet is at the screen's full height. (Send from Shielded's
        // step no longer is: its pad takes the review's place in a sheet of the review's height.)
        await deliverConnect(page, "ok");
        await page.getByTestId("connect-sheet").waitFor();
        await page.locator("[data-testid=connect-body]:not([data-phase=loading])").waitFor();
        await quoted(page);
        await page.getByTestId("connect-approve").tap();
        await expect(page.getByTestId("grant-sheet-pin-keys")).toBeVisible();
        await receive(page);
        const { toast, sheet } = await bannerOverHeader(page);
        // The sheet is at its full height here: the banner reaches into it, by its grabber's band and no more.
        expect(toast.y + toast.height).toBeGreaterThan(sheet.y);
      });
    });

for (const os of ["ios", "android"] as const)
  for (const small of [false, true])
    test.describe(`${os} ${small ? "320" : "390"}`, () => {
      if (small) test.use({ viewport: { width: 320, height: 568 } });
      test(`on Welcome, a toast covers neither the title nor a way in (${os}, ${small ? "small" : "usual"} phone)`, async ({ page }, info) => {
        test.skip(info.project.name !== (os === "ios" ? "iphone-webkit" : "android-chromium"));
        for (const [scenario, lang] of [["no-wallet", "en"], ["no-wallet", "de"], ["funded", "en"], ["funded", "uk"]] as const) {
          await openPhone(page, scenario, "light", `${small ? "&safeTop=20&safeBottom=0" : ISLAND}&lang=${lang}`, os);
          if (scenario === "funded") {
            await fromMore(page, "settings-wallets");
            await page.getByTestId("settings-add-wallet").tap();
          }
          await page.getByTestId("onboarding-welcome").waitFor();
          await page.evaluate(() => window.__dwFixture!.deliverLinks([{ kind: "rejected", reason: { kind: "notSaved" } }]));
          const toast = page.locator(".toast").first();
          await expect(toast).toBeVisible();
          await page.evaluate(() => Promise.allSettled(document.getAnimations().filter((a) => a.effect?.getComputedTiming().endTime !== Infinity).map((a) => a.finished)));
          const over = await toast.evaluate((el) => {
            const t = el.getBoundingClientRect();
            return [...document.querySelectorAll(".onboarding :is(button, summary, h1, h2, .network-capsule)")]
              .filter((e) => { const b = e.getBoundingClientRect(); return b.width > 1 && t.left < b.right && t.right > b.left && t.top < b.bottom && t.bottom > b.top; })
              .map((e) => e.getAttribute("data-testid") ?? e.className);
          });
          expect(over, `${scenario} ${lang}`).toEqual([]);
          const box = (await toast.boundingBox())!;
          expect(box.y).toBeGreaterThanOrEqual(small ? 20 : 59);
          if (process.env.DW_WRITE_SCREENSHOTS) await page.screenshot({ path: `test-results/toast-welcome-${os}-${small ? "320" : "390"}-${scenario}-${lang}.png` });
        }
      });
    });

test("over a tall sheet at a large text size, a long toast stays one line on the header row, on screen", async ({ page }, info) => {
  test.skip(info.project.name !== "android-chromium");
  // A payment to the other wallet, named in the toast: at a larger text size its words are wider than the screen.
  await openPhone(page, "two-wallets", "light", `${ISLAND}&textScale=1.6`, "android");
  await page.getByTestId("shortcut-transfer").tap();
  await page.getByTestId("transfer-from").waitFor();
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    const other = f.world.wallets[1].summary;
    other.name = "Savings for the summer holidays";
    f.receivePayment(123_456_789_012, other.walletId);
  });
  const { toast: box } = await bannerOverHeader(page);
  const toast = page.locator(".toast").first();
  const view = page.viewportSize()!;
  expect(box.x).toBeGreaterThanOrEqual(0);
  expect(box.x + box.width).toBeLessThanOrEqual(view.width);
  const line = await toast.evaluate((el) => parseFloat(getComputedStyle(el).lineHeight));
  expect(box.height).toBeLessThanOrEqual(Math.max(48, line + 12) + 1);
  expect(await toast.evaluate((el) => el.scrollWidth > el.clientWidth)).toBe(true);
});
