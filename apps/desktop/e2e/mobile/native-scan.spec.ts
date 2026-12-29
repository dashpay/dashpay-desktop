import { expect, test, type Page } from "./base";
import { leaveAndReturn, openPhone } from "./phone";

// The phone shell's own scanner: its camera preview is a native view behind the web view, so the page
// must paint nothing in the viewfinder, and codes arrive as `scanned` events.

const scanned = (page: Page, text: string) => page.evaluate((t) => window.__dwFixture!.shellEvent({ kind: "scanned", texts: [t] }), text);
const counts = (page: Page) => page.evaluate(() => (window as { __dwScanner?: { starts: number; stops: number } }).__dwScanner!);
const refuse = (page: Page, denied: boolean) => page.evaluate((d) => void ((window as { __dwScanner?: { denied: boolean } }).__dwScanner!.denied = d), denied);

/** The highest alpha (0–255) the page paints in the middle of the viewfinder. */
async function paintedInViewfinder(page: Page) {
  const box = (await page.locator(".scan-frame").boundingBox())!;
  const inset = 40;
  const png = await page.screenshot({
    omitBackground: true,
    clip: { x: box.x + inset, y: box.y + inset, width: box.width - 2 * inset, height: box.height - 2 * inset },
  });
  return page.evaluate(async (data) => {
    const image = new Image();
    image.src = `data:image/png;base64,${data}`;
    await image.decode();
    const canvas = document.createElement("canvas");
    canvas.width = image.width;
    canvas.height = image.height;
    const context = canvas.getContext("2d")!;
    context.drawImage(image, 0, 0);
    const pixels = context.getImageData(0, 0, image.width, image.height).data;
    let most = 0;
    for (let i = 3; i < pixels.length; i += 4) most = Math.max(most, pixels[i]!);
    return most;
  }, png.toString("base64"));
}

for (const theme of ["light", "dark"] as const) {
  test(`the camera shows through the page while the scanner is live, and the page comes back (${theme})`, async ({ page }) => {
    await openPhone(page, "empty-syncing", theme, "&nativeScan=1");
    expect(await page.evaluate(() => getComputedStyle(document.body).backgroundColor)).not.toBe("rgba(0, 0, 0, 0)");
    await page.getByTestId("shortcut-scan").tap();
    await expect(page.getByTestId("scan-screen")).toHaveAttribute("data-state", "live");
    await expect.poll(() => paintedInViewfinder(page)).toBe(0);
    await page.getByTestId("scan-screen-close").tap();
    await expect(page.getByTestId("scan-screen")).toHaveCount(0);
    await expect(page.locator("html")).not.toHaveAttribute("data-native-scan");
    expect(await page.evaluate(() => getComputedStyle(document.body).backgroundColor)).not.toBe("rgba(0, 0, 0, 0)");
    await expect.poll(async () => (await counts(page)).stops).toBeGreaterThan(0);
  });
}

test("the camera shows through a Pay sheet the scanner opened from", async ({ page }) => {
  await openPhone(page, "funded", "light", "&nativeScan=1");
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await page.getByTestId("pay-scan-open").tap();
  await expect(page.locator('.scan-screen[data-state="live"]')).toBeVisible();
  await expect.poll(() => paintedInViewfinder(page)).toBe(0);
});

test("a code it can't use says why and the camera keeps running; the next one pays", async ({ page }) => {
  await openPhone(page, "funded", "light", "&nativeScan=1");
  await page.getByTestId("shortcut-scan").tap();
  await expect(page.getByTestId("scan-screen")).toHaveAttribute("data-state", "live");
  const before = await counts(page);
  await scanned(page, "not a dash code");
  await expect(page.getByTestId("scan-screen-status")).toHaveAttribute("role", "alert");
  await expect(page.getByTestId("scan-screen")).toHaveAttribute("data-state", "live");
  expect(await counts(page)).toEqual(before);
  await scanned(page, "dash:yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf?amount=0.5");
  await expect(page.getByTestId("scan-screen")).toHaveCount(0);
});

test("leaving the app stops the camera and coming back starts it again", async ({ page }) => {
  await openPhone(page, "funded", "light", "&nativeScan=1");
  await page.getByTestId("shortcut-scan").tap();
  await expect(page.getByTestId("scan-screen")).toHaveAttribute("data-state", "live");
  const before = await counts(page);
  await leaveAndReturn(page);
  await expect.poll(async () => (await counts(page)).starts).toBe(before.starts + 1);
  expect((await counts(page)).stops).toBeGreaterThan(before.stops);
  await expect(page.getByTestId("scan-screen")).toHaveAttribute("data-state", "live");
});

test("a refused camera is not asked for again on return, until the settings have been opened", async ({ page }) => {
  await openPhone(page, "funded", "light", "&nativeScan=1&appSettings=1");
  await refuse(page, true);
  await page.getByTestId("shortcut-scan").tap();
  await expect(page.getByTestId("scan-screen")).toHaveAttribute("data-state", "denied");
  const { starts } = await counts(page);
  await leaveAndReturn(page);
  expect((await counts(page)).starts).toBe(starts);
  await page.getByTestId("scan-screen-settings").tap();
  await refuse(page, false);
  await leaveAndReturn(page);
  await expect(page.getByTestId("scan-screen")).toHaveAttribute("data-state", "live");
});

test("a camera another app takes away says so, and Try again brings it back", async ({ page }) => {
  await openPhone(page, "funded", "light", "&nativeScan=1");
  await page.getByTestId("shortcut-scan").tap();
  await expect(page.getByTestId("scan-screen")).toHaveAttribute("data-state", "live");
  await page.evaluate(() => window.__dwFixture!.shellEvent({ kind: "scannerLost" }));
  await expect(page.getByTestId("scan-screen")).toHaveAttribute("data-state", "unavailable");
  await expect(page.locator("html")).not.toHaveAttribute("data-native-scan");
  await page.getByTestId("scan-screen-retry").tap();
  await expect(page.getByTestId("scan-screen")).toHaveAttribute("data-state", "live");
});
