import { expect, test, type Page } from "@playwright/test";
import { PREVIEW_GIVE_UP_MS } from "../src/components/cameraScan";
import { IDENTITY } from "../src/fixture/dashpay";
import { seriousAxeViolations } from "./axe";
import { artifactPath, fixtureUrl, fontsReady, THEMES, trackPageErrors, type Theme } from "./helpers";

// Scan with Camera beside every QR input (Pay to, Add Contact, Connect an app, Join's invitation).
// The camera is a canvas stream (`getUserMedia` replaced before the app loads); its frames reach the
// fixture's `scan_qr_image`, which reads `fixture-qr:` text, so a frame "shows" a code when the test
// makes the canvas encode to one. Nothing touches a real camera.

const ADDRESS = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";
const LINK = (id: string, username: string) => `dashpay://user?id=${id}&username=${username}`;

type Camera = "live" | "two" | "denied" | "none" | "busy" | "unsupported" | "frozen";

declare global {
  interface Window {
    __camera?: { tracks: MediaStreamTrack[]; requests: MediaStreamConstraints[]; show: (codes: string[] | null) => void };
  }
}

/** Replaces the camera before the app loads. `show(codes)`: the frames from now on hold those codes
 * (`null`: none). */
async function stubCamera(page: Page, camera: Camera) {
  await page.addInitScript((mode: Camera) => {
    const tracks: MediaStreamTrack[] = [];
    const requests: MediaStreamConstraints[] = [];
    let codes: string[] | null = null;
    window.__camera = { tracks, requests, show: (c) => (codes = c) };
    // A frame's bytes are whatever the codes say: the fixture decoder reads `fixture-qr:` text.
    const toBlob = HTMLCanvasElement.prototype.toBlob;
    HTMLCanvasElement.prototype.toBlob = function (callback, type, quality) {
      if (this.dataset.preview === "1") return toBlob.call(this, callback, type, quality);
      callback(new Blob([["fixture-qr:", ...(codes ?? [])].join("\n")], { type: "image/jpeg" }));
    };
    if (mode === "unsupported") {
      Object.defineProperty(navigator, "mediaDevices", { configurable: true, value: undefined });
      return;
    }
    const fail = (name: string) => Promise.reject(new DOMException(name, name));
    const devices = [
      { kind: "videoinput", deviceId: "front", label: "FaceTime HD Camera", groupId: "a" },
      { kind: "audioinput", deviceId: "mic", label: "Built-in Microphone", groupId: "a" },
      ...(mode === "two" ? [{ kind: "videoinput", deviceId: "usb", label: "USB Document Camera", groupId: "b" }] : []),
    ];
    const stream = () => {
      const canvas = document.createElement("canvas");
      canvas.dataset.preview = "1";
      canvas.width = 640;
      canvas.height = 480;
      const ctx = canvas.getContext("2d")!;
      const draw = () => {
        const g = ctx.createLinearGradient(0, 0, 640, 480);
        g.addColorStop(0, "#3a4250");
        g.addColorStop(1, "#1b1f27");
        ctx.fillStyle = g;
        ctx.fillRect(0, 0, 640, 480);
        // A code held up to the camera: a card with a grid of modules.
        ctx.fillStyle = "#f4f4f4";
        ctx.fillRect(220, 140, 200, 200);
        ctx.fillStyle = "#111";
        for (let y = 0; y < 21; y++) for (let x = 0; x < 21; x++) if ((x * 7 + y * 13 + x * y) % 3 === 0 || ((x < 7 || x > 13) && y < 7) || (x < 7 && y > 13)) ctx.fillRect(230 + x * 8.5, 150 + y * 8.5, 8.5, 8.5);
      };
      draw();
      // "frozen": a preview that never gets a frame, as WebKit's sometimes stays: its video has none.
      if (mode === "frozen") {
        const frozen = canvas.captureStream(0);
        const readyState = Object.getOwnPropertyDescriptor(HTMLMediaElement.prototype, "readyState")!;
        Object.defineProperty(HTMLMediaElement.prototype, "readyState", {
          configurable: true,
          get(this: HTMLMediaElement) {
            return this.srcObject === frozen ? 0 : readyState.get!.call(this);
          },
        });
        return frozen;
      }
      const s = canvas.captureStream(10);
      setInterval(draw, 100);
      return s;
    };
    Object.defineProperty(navigator, "mediaDevices", {
      configurable: true,
      value: {
        enumerateDevices: async () => devices,
        getUserMedia: async (c: MediaStreamConstraints) => {
          requests.push(c);
          if (mode === "denied") return fail("NotAllowedError");
          if (mode === "none") return fail("NotFoundError");
          if (mode === "busy") return fail("NotReadableError");
          const s = stream();
          tracks.push(...s.getTracks());
          return s;
        },
      },
    });
  }, camera);
}

const tracksLive = (page: Page) => page.evaluate(() => window.__camera!.tracks.filter((t) => t.readyState === "live").length);
const show = (page: Page, codes: string[] | null) => page.evaluate((c) => window.__camera!.show(c), codes);
const sent = (page: Page) => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "draft_prepare" || c === "draft_broadcast").length);

async function openPay(page: Page, camera: Camera, theme: Theme = "light") {
  await stubCamera(page, camera);
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl("funded", theme));
  await page.getByTestId("hero").waitFor();
  await page.getByTestId("sidebar-pay").click();
  await page.getByTestId("pay-address").waitFor();
  return errors;
}

const sheet = (page: Page, testId = "pay-scan-camera") => page.getByTestId(`${testId}-sheet`);
const view = (page: Page, testId = "pay-scan-camera") => page.getByTestId(`${testId}-sheet-view`);

test("Pay: the camera's payment link fills Pay as an image's would, closes the camera and sends nothing", async ({ page }) => {
  const errors = await openPay(page, "live");
  const button = page.getByTestId("pay-scan-camera");
  await expect(button).toHaveText("Camera");
  // Camera, Screen and Image are one group, Camera first.
  await expect(page.getByRole("group", { name: "Scan a QR code" }).getByRole("button")).toHaveText(["Camera", "Screen", "Image"]);
  expect(await page.evaluate(() => window.__camera!.requests.length)).toBe(0);
  await button.click();
  await expect(view(page)).toHaveAttribute("data-state", "live");
  await expect(sheet(page).locator("video")).toBeVisible();
  expect(await tracksLive(page)).toBe(1);
  // Audio is never asked for.
  expect(await page.evaluate(() => window.__camera!.requests.map((r) => r.audio))).toEqual([false]);
  // Frames without a code keep the camera on; one sheet, one camera, no picker for one camera.
  await page.waitForTimeout(400);
  await expect(sheet(page)).toBeVisible();
  await expect(sheet(page).getByTestId("pay-scan-camera-sheet-picker")).toHaveCount(0);
  const before = await sent(page);
  await show(page, ["https://example.com", `dash:${ADDRESS}?amount=0.25&label=Rent`]);
  await expect(sheet(page)).toHaveCount(0);
  expect(await tracksLive(page)).toBe(0);
  await expect(page.getByTestId("pay-address")).toHaveValue(ADDRESS);
  await expect(page.getByTestId("pay-label")).toHaveValue("Rent");
  await expect(page.getByTestId("pay-amount")).toHaveValue("0.25");
  expect(await sent(page)).toBe(before);
  expect(errors).toEqual([]);
});

test("Pay: a code that pays nothing is refused as an image's is; Cancel and Escape stop the camera", async ({ page }) => {
  await openPay(page, "live");
  await page.getByTestId("pay-scan-camera").click();
  await expect(view(page)).toHaveAttribute("data-state", "live");
  await show(page, ["https://example.com"]);
  await expect(sheet(page)).toHaveCount(0);
  expect(await tracksLive(page)).toBe(0);
  await expect(page.getByTestId("pay-scan-error")).toHaveText("There is no Dash address or payment link in this QR code.");
  await expect(page.getByTestId("pay-address")).toHaveValue("");

  await show(page, null);
  await page.getByTestId("pay-scan-camera").click();
  await expect(view(page)).toHaveAttribute("data-state", "live");
  expect(await tracksLive(page)).toBe(1);
  await sheet(page).getByTestId("pay-scan-camera-sheet-cancel").click();
  await expect(sheet(page)).toHaveCount(0);
  expect(await tracksLive(page)).toBe(0);

  await page.getByTestId("pay-scan-camera").click();
  await expect(view(page)).toHaveAttribute("data-state", "live");
  await page.keyboard.press("Escape");
  await expect(sheet(page)).toHaveCount(0);
  expect(await tracksLive(page)).toBe(0);
});

test("a hidden window turns the camera off; it comes back with the window", async ({ page }) => {
  await openPay(page, "live");
  await page.getByTestId("pay-scan-camera").click();
  await expect(view(page)).toHaveAttribute("data-state", "live");
  const visibility = (state: "hidden" | "visible") =>
    page.evaluate((v) => {
      Object.defineProperty(document, "visibilityState", { configurable: true, get: () => v });
      document.dispatchEvent(new Event("visibilitychange"));
    }, state);
  await visibility("hidden");
  await expect(view(page)).toHaveAttribute("data-state", "paused");
  expect(await tracksLive(page)).toBe(0);
  await visibility("visible");
  await expect(view(page)).toHaveAttribute("data-state", "live");
  expect(await tracksLive(page)).toBe(1);
});

test("no getUserMedia: no Camera button on any scanning screen, the other sources stay", async ({ page }) => {
  const errors = await openPay(page, "unsupported");
  await expect(page.getByTestId("pay-scan-image")).toBeVisible();
  await expect(page.getByTestId("pay-scan-camera")).toHaveCount(0);
  await page.goto(fixtureUrl("dashpay-registered", "light"));
  await page.getByTestId("toolbar").waitFor();
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "contacts" }));
  await page.getByTestId("contacts-add").click();
  await page.getByTestId("add-contact-tabs-scan").click();
  await expect(page.getByTestId("add-contact-open-image")).toBeVisible();
  await expect(page.getByTestId("add-contact-camera")).toHaveCount(0);
  expect(await page.evaluate(() => window.__camera!.requests.length)).toBe(0);
  expect(errors).toEqual([]);
});

test("Connect an app: Escape closes only the camera sheet; the camera's connect link opens the sign-in", async ({ page }) => {
  await stubCamera(page, "live");
  await page.goto(fixtureUrl("dashpay-connected-apps", "light"));
  await page.getByTestId("toolbar").waitFor();
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "settings" }));
  await page.getByTestId("settings-tabs-advanced").click();
  await page.getByTestId("connected-apps-connect").click();
  const entry = page.getByTestId("connect-app-sheet");
  await entry.getByTestId("connect-app-scan-camera").click();
  await expect(view(page, "connect-app-scan-camera")).toHaveAttribute("data-state", "live");
  await page.keyboard.press("Escape");
  await expect(sheet(page, "connect-app-scan-camera")).toHaveCount(0);
  await expect(entry).toBeVisible();
  expect(await tracksLive(page)).toBe(0);
  await entry.getByTestId("connect-app-scan-camera").click();
  await expect(view(page, "connect-app-scan-camera")).toHaveAttribute("data-state", "live");
  await show(page, ["dashpay://connect?v=2&fixture=1"]);
  await expect(entry).toHaveCount(0);
  await page.locator("[data-testid=connect-body][data-phase=sheet]").waitFor();
  expect(await tracksLive(page)).toBe(0);
});

test("several cameras: a picker switches between them, stopping the one before", async ({ page }) => {
  await openPay(page, "two");
  await page.getByTestId("pay-scan-camera").click();
  const picker = sheet(page).getByTestId("pay-scan-camera-sheet-picker");
  await expect(picker).toBeVisible();
  await picker.click();
  await expect(sheet(page).getByRole("option")).toHaveText(["FaceTime HD Camera", "USB Document Camera"]);
  await sheet(page).getByTestId("pay-scan-camera-sheet-picker-usb").click();
  await expect.poll(() => page.evaluate(() => window.__camera!.requests.length)).toBe(2);
  expect(await page.evaluate(() => (window.__camera!.requests[1].video as MediaTrackConstraints).deviceId)).toEqual({ exact: "usb" });
  await expect(view(page)).toHaveAttribute("data-state", "live");
  expect(await tracksLive(page)).toBe(1);
});

for (const [camera, state, title] of [
  ["denied", "denied", "DashPay Desktop is not allowed to use the camera."],
  ["none", "noCamera", "No camera was found."],
  ["busy", "unavailable", "The camera could not be started."],
] as const) {
  test(`${state}: the sheet says so, with no stream left running`, async ({ page }) => {
    const errors = await openPay(page, camera);
    await page.getByTestId("pay-scan-camera").click();
    await expect(view(page)).toHaveAttribute("data-state", state);
    const message = sheet(page).getByTestId(`pay-scan-camera-sheet-${state}`);
    await expect(message).toHaveAttribute("role", "alert");
    await expect(message.locator(".camera-scan-message-title")).toHaveText(title);
    await expect(sheet(page).locator("video")).toBeHidden();
    await sheet(page).getByTestId("pay-scan-camera-sheet-retry").click();
    await expect.poll(() => page.evaluate(() => window.__camera!.requests.length)).toBe(2);
    await fontsReady(page);
    expect(await seriousAxeViolations(page)).toEqual([]);
    await sheet(page).getByTestId("pay-scan-camera-sheet-cancel").click();
    await expect(sheet(page)).toHaveCount(0);
    expect(errors).toEqual([]);
  });
}

test("a preview that never shows a frame keeps its place, then says the camera could not be started; Try again asks again", async ({ page }) => {
  test.setTimeout(PREVIEW_GIVE_UP_MS + 45_000);
  const errors = await openPay(page, "frozen");
  await page.getByTestId("pay-scan-camera").click();
  const box = view(page);
  await expect(box).toHaveAttribute("data-state", "live");
  const live = await box.boundingBox();
  // Given its stream again (PREVIEW_STALL_MS apart): the preview stays where it is.
  await page.waitForTimeout(2_000);
  await expect(box).toHaveAttribute("data-state", "live");
  expect(await box.boundingBox()).toEqual(live);
  // A slow camera still has time: past its last re-attach the preview waits on.
  await page.waitForTimeout(6_000);
  await expect(box).toHaveAttribute("data-state", "live");
  expect(await box.boundingBox()).toEqual(live);
  await expect(box).toHaveAttribute("data-state", "unavailable", { timeout: PREVIEW_GIVE_UP_MS });
  await expect(box).toContainText("The camera could not be started.");
  expect(await tracksLive(page)).toBe(0);
  await sheet(page).getByTestId("pay-scan-camera-sheet-retry").click();
  await expect(box).toHaveAttribute("data-state", "live");
  expect(await page.evaluate(() => window.__camera!.requests.length)).toBe(2);
  await sheet(page).getByTestId("pay-scan-camera-sheet-cancel").click();
  await expect(sheet(page)).toHaveCount(0);
  expect(await tracksLive(page)).toBe(0);
  expect(errors).toEqual([]);
});

test("Add Contact: the camera's contact code is verified as a scanned image's", async ({ page }) => {
  await stubCamera(page, "live");
  await page.goto(fixtureUrl("dashpay-registered", "light"));
  await page.getByTestId("toolbar").waitFor();
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "contacts" }));
  await page.getByTestId("contacts-add").click();
  await page.getByTestId("add-contact-tabs-scan").click();
  await page.getByTestId("add-contact-camera").click();
  await expect(view(page, "add-contact-camera")).toHaveAttribute("data-state", "live");
  await show(page, ["dash:XpayRequest", LINK(IDENTITY.mallory, "mallory")]);
  await expect(sheet(page, "add-contact-camera")).toHaveCount(0);
  await expect(page.getByTestId("add-contact-name")).toHaveText("Mallory");
  expect(await tracksLive(page)).toBe(0);
});

test("Join ▸ Have an invitation? ▸ Scan: the camera's invitation link opens the claim", async ({ page }) => {
  await stubCamera(page, "live");
  await page.goto(fixtureUrl("dashpay-no-identity", "light"));
  await page.locator("[data-testid=onboarding], [data-testid=toolbar]").first().waitFor();
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "joinDashPay" }));
  await page.getByTestId("join-invitation").click();
  await page.getByTestId("claim-qr-camera").click();
  await expect(view(page, "claim-qr-camera")).toHaveAttribute("data-state", "live");
  await show(page, ["dashpay://invite?du=bob&assetlocktx=00ff&pk=cMadeUpKey&islock=00"]);
  await expect(page.getByTestId("claim-paste")).toHaveCount(0);
  await expect(page.getByTestId("claim")).toBeVisible();
  expect(await tracksLive(page)).toBe(0);
});

test("Join's invitation scan: a screen pick under way is cancelled at once, and the link field stays", async ({ page }) => {
  await stubCamera(page, "live");
  await page.goto(fixtureUrl("dashpay-no-identity", "light"));
  await page.locator("[data-testid=onboarding], [data-testid=toolbar]").first().waitFor();
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "joinDashPay" }));
  await page.getByTestId("join-invitation").click();
  const scan = page.getByTestId("claim-qr-scan");
  await expect(scan.getByRole("group", { name: "Scan a QR code" }).getByRole("button")).toHaveText(["Camera", "Screen", "Image"]);
  await page.evaluate(() => (window.__dwFixture!.world.scan.holdScreen = true));
  await page.getByTestId("claim-qr-screen").click();
  await expect(page.getByTestId("claim-qr-camera")).toBeDisabled();
  await page.getByTestId("claim-qr-screen-cancel").click();
  await expect(page.getByTestId("claim-qr-screen")).toBeEnabled();
  await expect(page.getByTestId("claim-qr-camera")).toBeEnabled();
  await expect(page.getByTestId("claim-paste-error")).toHaveCount(0);
  await expect(page.getByTestId("claim-paste-field")).toBeVisible();
});

// PR artifacts (DW_WRITE_SCREENSHOTS=1): each sheet state and each screen's QR buttons, light and dark.
for (const theme of THEMES) {
  test(`screenshots ${theme}`, async ({ browser }, info) => {
    test.skip(process.env.DW_WRITE_SCREENSHOTS !== "1", "screenshots only on request");
    test.setTimeout(120_000);
    const shot = async (page: Page, name: string) => {
      await fontsReady(page);
      await page.waitForTimeout(300);
      await page.screenshot({ path: artifactPath(info, `camera-${name}-${theme}.png`) });
    };
    const fresh = async (camera: Camera) => {
      const page = await browser.newPage({ viewport: { width: 1280, height: 820 } });
      await stubCamera(page, camera);
      return page;
    };
    for (const [camera, name] of [["two", "live"], ["denied", "denied"], ["none", "no-camera"], ["busy", "unavailable"], ["live", "paused"]] as const) {
      const page = await fresh(camera);
      await page.goto(fixtureUrl("funded", theme));
      await page.getByTestId("hero").waitFor();
      await page.getByTestId("sidebar-pay").click();
      await page.getByTestId("pay-address").waitFor();
      if (name === "live") await shot(page, "pay-buttons");
      await page.getByTestId("pay-scan-camera").click();
      await expect(view(page)).not.toHaveAttribute("data-state", "starting");
      if (name === "paused") {
        await page.evaluate(() => {
          Object.defineProperty(document, "visibilityState", { configurable: true, get: () => "hidden" });
          document.dispatchEvent(new Event("visibilitychange"));
        });
        await expect(view(page)).toHaveAttribute("data-state", "paused");
      }
      await shot(page, `sheet-${name}`);
      await page.close();
    }
    const contacts = await fresh("live");
    await contacts.goto(fixtureUrl("dashpay-registered", theme));
    await contacts.getByTestId("toolbar").waitFor();
    await contacts.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "contacts" }));
    await contacts.getByTestId("contacts-add").click();
    await contacts.getByTestId("add-contact-tabs-scan").click();
    await shot(contacts, "add-contact-buttons");
    await contacts.getByTestId("add-contact-camera").click();
    await expect(view(contacts, "add-contact-camera")).toHaveAttribute("data-state", "live");
    await shot(contacts, "add-contact-camera-sheet");
    await contacts.close();
    const connect = await fresh("live");
    await connect.goto(fixtureUrl("dashpay-connected-apps", theme));
    await connect.getByTestId("toolbar").waitFor();
    await connect.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "settings" }));
    await connect.getByTestId("settings-tabs-advanced").click();
    await connect.getByTestId("connected-apps-connect").click();
    await connect.getByTestId("connect-app-sheet").waitFor();
    await shot(connect, "connect-buttons");
    await connect.getByTestId("connect-app-scan-camera").click();
    await expect(view(connect, "connect-app-scan-camera")).toHaveAttribute("data-state", "live");
    await shot(connect, "connect-camera-sheet");
    await connect.close();
    const join = await fresh("live");
    await join.goto(fixtureUrl("dashpay-no-identity", theme));
    await join.locator("[data-testid=onboarding], [data-testid=toolbar]").first().waitFor();
    await join.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "joinDashPay" }));
    await join.getByTestId("join-invitation").click();
    await shot(join, "invitation-buttons");
    await join.getByTestId("claim-qr-camera").click();
    await expect(view(join, "claim-qr-camera")).toHaveAttribute("data-state", "live");
    await shot(join, "invitation-camera-sheet");
    await join.close();
  });
}
