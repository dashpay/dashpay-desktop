import { expect, test, type Page } from "./base";
import { openPhone } from "./phone";

// Scan with the camera refused: one button to the app's page in the OS settings where the shell
// can open it (the native lanes build `openAppSettings`), else Try again.

async function denyCamera(page: Page) {
  await page.addInitScript(() => {
    Object.defineProperty(navigator, "mediaDevices", {
      configurable: true,
      value: {
        enumerateDevices: async () => [{ kind: "videoinput", deviceId: "back", label: "Back", groupId: "" }],
        getUserMedia: async () => {
          if ((window as { __allowCamera?: boolean }).__allowCamera) {
            const canvas = document.createElement("canvas");
            canvas.getContext("2d")!.fillRect(0, 0, 4, 4);
            return canvas.captureStream();
          }
          throw new DOMException("denied", "NotAllowedError");
        },
      },
    });
  });
}

test("a refused camera offers Open Settings, which opens the app's settings", async ({ page }) => {
  await denyCamera(page);
  await openPhone(page, "funded", "light", "&appSettings=1");
  await page.getByTestId("shortcut-scan").tap();
  const settings = page.getByTestId("scan-screen-settings");
  await expect(settings).toHaveText("Open Settings");
  await expect(page.getByTestId("scan-screen-retry")).toHaveCount(0);
  await settings.tap();
  expect(await page.evaluate(() => (window as { __dwAppSettingsOpened?: number }).__dwAppSettingsOpened)).toBe(1);
});

test("where the shell can't open the settings, Try again stays", async ({ page }) => {
  await denyCamera(page);
  await openPhone(page, "funded", "light");
  await page.getByTestId("shortcut-scan").tap();
  await expect(page.getByTestId("scan-screen-retry")).toBeVisible();
  await expect(page.getByTestId("scan-screen-settings")).toHaveCount(0);
});

test("back from the settings with the camera allowed, the scanner starts", async ({ page }) => {
  await denyCamera(page);
  await openPhone(page, "funded", "light", "&appSettings=1");
  await page.getByTestId("shortcut-scan").tap();
  await page.getByTestId("scan-screen-settings").tap();
  await page.evaluate(() => {
    const flip = (state: "hidden" | "visible") => {
      Object.defineProperty(document, "visibilityState", { configurable: true, get: () => state });
      document.dispatchEvent(new Event("visibilitychange"));
    };
    flip("hidden");
    (window as { __allowCamera?: boolean }).__allowCamera = true;
    flip("visible");
  });
  await expect(page.getByTestId("scan-screen-settings")).toHaveCount(0);
  await expect(page.getByTestId("scan-screen-retry")).toHaveCount(0);
});
