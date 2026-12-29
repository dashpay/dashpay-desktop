import { expect, test, type Page } from "./base";
import { FIXTURE_PASSPHRASE, FIXTURE_WALLET_ID, type World } from "../../src/fixture/scenarios";
import { trackPageErrors } from "../helpers";
import { fromMore, horizontalOverflow, leaveAndReturn, longPress, openActivity, openPhone, settle, tapPin } from "./phone";

// Everyday use on a phone: Home's shortcuts (long press and the visible Edit button), the tax
// category row and filter, the export sheet, and Scan to pay from the lock screen.

const ADDRESS = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";

const world = <T>(page: Page, read: (w: World) => T) => page.evaluate(`(${read.toString()})(window.__dwFixture.world)`) as Promise<T>;

declare global {
  interface Window {
    __camera?: { tracks: MediaStreamTrack[]; requests: MediaStreamConstraints[]; show: (codes: string[] | null) => void };
  }
}

/** A camera whose frames hold the codes `show` gives (the fixture's `scan_qr_image` reads them). */
async function stubCamera(page: Page) {
  await page.addInitScript(() => {
    let codes: string[] | null = null;
    window.__camera = { tracks: [], requests: [], show: (c) => void (codes = c) };
    const toBlob = HTMLCanvasElement.prototype.toBlob;
    HTMLCanvasElement.prototype.toBlob = function (callback, type, quality) {
      if (this.dataset.preview === "1") return toBlob.call(this, callback, type, quality);
      callback(new Blob([["fixture-qr:", ...(codes ?? [])].join("\n")], { type: "image/jpeg" }));
    };
    const stream = () => {
      const canvas = document.createElement("canvas");
      canvas.dataset.preview = "1";
      canvas.width = 640;
      canvas.height = 480;
      const ctx = canvas.getContext("2d")!;
      let tick = 0;
      // Each frame differs (a moving bar), so every engine's canvas stream sends it.
      const draw = () => {
        ctx.fillStyle = "#2a2f38";
        ctx.fillRect(0, 0, 640, 480);
        ctx.fillStyle = "#f4f4f4";
        ctx.fillRect(220, 140, 200, 200);
        ctx.fillRect((tick++ * 16) % 640, 460, 40, 8);
      };
      draw();
      setInterval(draw, 100);
      return canvas.captureStream(10);
    };
    Object.defineProperty(navigator, "mediaDevices", {
      configurable: true,
      value: {
        enumerateDevices: async () => [{ kind: "videoinput", deviceId: "back", label: "Back Camera", groupId: "a" }],
        getUserMedia: async () => stream(),
      },
    });
  });
}

/** Holds a touch on `testId` long enough to be a long press. */
/** Locks from More, as a user does: the lock screen keeps the wallet it locked (for Quick Receive and
 * Scan to pay). A passphrase wallet by default; `extra` picks another (a cancelled prompt keeps a
 * device wallet's lock screen up). */
async function lockFromMore(page: Page, extra = "&unlock=passphrase") {
  await openPhone(page, "funded", "light", extra);
  await fromMore(page, "lock");
  await expect(page.getByTestId("lock-screen")).toBeVisible();
}

const tapSize = (page: Page, testId: string) => page.getByTestId(testId).evaluate((el) => el.getBoundingClientRect()).then((r) => Math.min(r.width, r.height));

test.describe("Home shortcuts on a phone", () => {
  test("the bar starts as before; a long press opens the editor, and Edit is a named button for VoiceOver and the keyboard", async ({ page }) => {
    const errors = trackPageErrors(page);
    await openPhone(page);
    const ids = () => page.getByTestId("shortcut-card").locator(".shortcut-item").evaluateAll((els) => els.map((e) => e.getAttribute("data-testid")));
    // Home draws once its chunk is in (app/lazyScreens.ts).
    await expect.poll(ids).toEqual(["shortcut-receive", "shortcut-send", "shortcut-scan", "shortcut-transfer"]);
    // No badge on the card: Edit is there for assistive tech, out of sight until a keyboard focuses it.
    await expect(page.getByTestId("shortcut-card").getByRole("button", { name: "Edit shortcuts" })).toHaveCount(1);
    expect((await page.getByTestId("shortcut-edit").boundingBox())!.width).toBeLessThanOrEqual(1);

    await longPress(page, "shortcut-scan");
    const editor = page.getByTestId("shortcut-editor");
    await expect(editor).toBeVisible();
    await expect(page.getByTestId("shortcut-slot-2")).toHaveAttribute("aria-checked", "true");
    // The long press opened the editor and did not also open the scanner.
    await expect(page.getByTestId("pay-scan-camera-sheet")).toHaveCount(0);
    await settle(page);
    expect(await horizontalOverflow(page)).toEqual([]);
    await page.getByTestId("shortcut-choice-activity").tap();
    await expect.poll(ids).toEqual(["shortcut-receive", "shortcut-send", "shortcut-activity", "shortcut-transfer"]);
    expect(await world(page, (w) => w.settings.ui.homeShortcuts)).toEqual({ [FIXTURE_WALLET_ID]: ["receive", "send", "activity", "transfer"] });
    await page.getByTestId("shortcut-editor-done").tap();

    await page.getByTestId("shortcut-edit").focus();
    await page.keyboard.press("Enter");
    await expect(page.getByTestId("shortcut-slot-0")).toHaveAttribute("aria-checked", "true");
    await settle(page);
    for (const id of ["shortcut-move-left", "shortcut-move-right", "shortcut-editor-done", "shortcut-choice-receive"]) expect(await tapSize(page, id), id).toBeGreaterThanOrEqual(44);
    expect(errors).toEqual([]);
  });
});

test.describe("tax categories on a phone", () => {
  test("the details carry a Tax category row, and the filter sheet filters by it", async ({ page }) => {
    const errors = trackPageErrors(page);
    await openPhone(page);
    await openActivity(page);
    const txid = await world(page, (w) => w.wallets[0].rows.find((r) => r.txType === "recvWithAddress" && r.status.kind === "confirmed")!.txid);
    await page.locator(`.tx-row[data-txid="${txid}"]`).first().tap();
    await page.getByTestId("tx-detail").waitFor();
    const row = page.getByTestId("tx-detail-tax");
    await row.scrollIntoViewIfNeeded();
    expect(await tapSize(page, "tx-tax-select")).toBeGreaterThanOrEqual(44);
    await page.getByTestId("tx-tax-select").tap();
    await page.getByTestId("tx-tax-select-transferIn").tap();
    await expect.poll(() => world(page, (w) => w.wallets[0].notes?.[Object.keys(w.wallets[0].notes ?? {})[0]]?.category ?? null)).toBe("transferIn");
    await settle(page);
    expect(await horizontalOverflow(page)).toEqual([]);
    expect(errors).toEqual([]);
  });

  test("the export sheet fits and offers the tax formats", async ({ page }) => {
    await openPhone(page);
    await openActivity(page);
    await page.getByTestId("tx-export-open").tap();
    await expect(page.getByTestId("tx-export-sheet")).toBeVisible();
    for (const id of ["tx-export-core", "tx-export-taxReport", "tx-export-taxBit"]) await expect(page.getByTestId(id)).toBeVisible();
    await settle(page);
    expect(await horizontalOverflow(page)).toEqual([]);
    await page.getByTestId("tx-export-taxReport").check();
    await page.getByTestId("tx-export-run").tap();
    await expect.poll(() => world(page, (w) => w.tools.files.saved.length)).toBe(1);
  });
});

/** A canvas camera's first frame can take a while on a loaded machine. */
const FRAME_WAIT = 40_000;

test.describe("Scan to pay from the lock screen", () => {
  test.describe.configure({ timeout: 90_000 });

  test("the camera opens over the lock screen, and Cancel comes back to it", async ({ page }) => {
    await stubCamera(page);
    await lockFromMore(page);
    await page.getByTestId("lock-scan-pay").tap();
    await expect(page.getByTestId("lock-scan-camera-sheet")).toBeVisible();
    await page.getByTestId("lock-scan-camera-sheet-cancel").tap();
    await expect(page.getByTestId("lock-scan-camera-sheet")).toHaveCount(0);
    await expect(page.getByTestId("lock-field")).toBeVisible();
    await expect(page.getByTestId("lock-scan-pay")).toBeVisible();
  });

  test("a phone turned sideways keeps Scan to pay, beside Quick Receive", async ({ page }) => {
    await stubCamera(page);
    await lockFromMore(page);
    await page.setViewportSize({ width: 900, height: 420 });
    await expect(page.locator("html")).not.toHaveAttribute("data-layout", "compact");
    await expect(page.getByTestId("lock-quick-receive")).toBeVisible();
    await expect(page.getByTestId("lock-scan-pay")).toBeVisible();
    await expect(page.getByTestId("lock-scan-pay")).toHaveCount(1);
  });
});

// Reading a code needs the canvas camera's frames, which WebKit's iPhone emulation never plays here (the
// video stays empty), so Chromium covers the reading. A real iPhone build reads codes through this same
// preview (the shell's `native_scan` is false on phones).
test.describe("Scan to pay reads the code", () => {
  test.describe.configure({ timeout: 90_000 });
  test.skip(({ browserName }) => browserName === "webkit", "WebKit's emulated iPhone plays no canvas camera");
  test("a payment code waits alone for the unlock, which lands on Pay filled in", async ({ page }) => {
    await stubCamera(page);
    const errors = trackPageErrors(page);
    await lockFromMore(page);
    const button = page.getByTestId("lock-scan-pay");
    await expect(button).toBeVisible();
    expect(await tapSize(page, "lock-scan-pay")).toBeGreaterThanOrEqual(44);
    await button.tap();
    await expect(page.getByTestId("lock-scan-camera-sheet-view")).toHaveAttribute("data-state", "live");
    await page.evaluate((a) => window.__camera!.show([`dash:${a}?amount=0.25&label=Rent`]), ADDRESS);
    await expect(page.getByTestId("lock-scan-ready")).toBeVisible({ timeout: FRAME_WAIT });
    // Still locked: the lock screen holds the request, nothing of the wallet.
    await expect(page.getByTestId("lock-field")).toBeVisible();
    await expect(page.locator(".app-chrome")).toHaveCount(0);
    await settle(page);
    expect(await horizontalOverflow(page)).toEqual([]);

    await page.getByTestId("lock-field").fill(FIXTURE_PASSPHRASE);
    await page.getByTestId("lock-field").press("Enter");
    await expect(page.getByTestId("lock-screen")).toHaveCount(0);
    await expect(page.getByTestId("pay-address")).toHaveValue(ADDRESS);
    await expect(page.getByTestId("pay-amount")).toHaveValue("0.25");
    // Nothing was prepared or sent: Pay's own review and confirmation come next.
    expect(await page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "draft_prepare" || c === "draft_broadcast").length)).toBe(0);
    expect(errors).toEqual([]);
  });

  test("on a PIN wallet the PIN unlocks onto Pay filled in", async ({ page }) => {
    await stubCamera(page);
    await lockFromMore(page, "&prompt=cancel");
    await expect(page.getByTestId("lock-pin-keys")).toBeVisible();
    await page.getByTestId("lock-scan-pay").tap();
    await expect(page.getByTestId("lock-scan-camera-sheet-view")).toHaveAttribute("data-state", "live");
    await page.evaluate((a) => window.__camera!.show([`dash:${a}?amount=0.25`]), ADDRESS);
    await expect(page.getByTestId("lock-scan-ready")).toHaveText("Payment ready. Unlock to review it.", { timeout: FRAME_WAIT });
    await expect(page.getByTestId("lock-field")).toHaveCount(0);
    await tapPin(page, "lock-pin");
    await expect(page.getByTestId("lock-screen")).toHaveCount(0);
    await expect(page.getByTestId("pay-address")).toHaveValue(ADDRESS);
    await expect(page.getByTestId("pay-amount")).toHaveValue("0.25");
  });

  test("a payment waiting on the PIN lock, the phone turned sideways: Discard goes back to the page before the scan", async ({ page }) => {
    await stubCamera(page);
    await openPhone(page, "funded", "light", "&prompt=cancel");
    await openActivity(page);
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }));
    await page.getByTestId("lock-screen").waitFor();
    await leaveAndReturn(page);
    await expect(page.getByTestId("lock-pin-keys")).toBeVisible();
    await page.getByTestId("lock-scan-pay").tap();
    await expect(page.getByTestId("lock-scan-camera-sheet-view")).toHaveAttribute("data-state", "live");
    await page.evaluate((a) => window.__camera!.show([`dash:${a}?amount=0.25`]), ADDRESS);
    await expect(page.getByTestId("lock-scan-ready")).toBeVisible({ timeout: FRAME_WAIT });
    // Across the layouts: the wider lock screen draws its own Scan to pay.
    await page.setViewportSize({ width: 932, height: 430 });
    await expect(page.locator("html")).not.toHaveAttribute("data-layout", "compact");
    await page.getByTestId("lock-scan-discard").tap();
    await expect(page.getByTestId("lock-scan-pay")).toBeVisible();
    await tapPin(page, "lock-pin");
    await expect(page.getByTestId("lock-screen")).toHaveCount(0);
    await expect(page.getByTestId("tx-list")).toBeVisible();
    await expect(page.getByTestId("pay-address")).toHaveCount(0);
  });

  test("on a PIN wallet a scan's answer replaces a plain Wrong PIN, and a wrong PIN after it says so again", async ({ page }) => {
    await stubCamera(page);
    await lockFromMore(page, "&prompt=cancel");
    await expect(page.getByTestId("lock-pin-keys")).toBeVisible();
    for (const d of "000000") await page.getByTestId(`lock-pin-key-${d}`).tap();
    await expect(page.getByTestId("lock-error")).toHaveText(/^Wrong PIN( · \d+ tries left)?$/);
    await page.getByTestId("lock-scan-pay").tap();
    await expect(page.getByTestId("lock-scan-camera-sheet-view")).toHaveAttribute("data-state", "live");
    await page.evaluate((a) => window.__camera!.show([`dash:${a}?amount=0.25`]), ADDRESS);
    await expect(page.getByTestId("lock-scan-ready")).toBeVisible({ timeout: FRAME_WAIT });
    for (const d of "000000") await page.getByTestId(`lock-pin-key-${d}`).tap();
    await expect(page.getByTestId("lock-error")).toHaveText(/^Wrong PIN( · \d+ tries left)?$/);
    await expect(page.getByTestId("lock-scan-ready")).toHaveCount(0);
  });

  test("a code that is not a payment request says so and stays on the lock screen", async ({ page }) => {
    await stubCamera(page);
    await lockFromMore(page);
    await page.getByTestId("lock-scan-pay").tap();
    await expect(page.getByTestId("lock-scan-camera-sheet-view")).toHaveAttribute("data-state", "live");
    await page.evaluate(() => window.__camera!.show(["https://example.com/not-a-payment"]));
    await expect(page.getByTestId("lock-scan-not-payment")).toHaveText("That QR code isn’t a payment request.", { timeout: FRAME_WAIT });
    await expect(page.getByTestId("lock-scan-camera-sheet")).toHaveCount(0);
    await expect(page.getByTestId("lock-field")).toBeVisible();
    const asked = await page.evaluate(() => [...window.__dwFixture!.calls]);
    expect(asked).not.toContain("route_link");
  });

  test("Discard drops the scanned request even when the wallet locked on Pay", async ({ page }) => {
    await stubCamera(page);
    await openPhone(page, "funded", "light", "&unlock=passphrase");
    await page.getByTestId("tab-money").tap();
    await page.getByTestId("money-send").tap();
    await expect(page.getByTestId("pay-address")).toHaveValue("");
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }));
    await page.getByTestId("lock-scan-pay").tap();
    await expect(page.getByTestId("lock-scan-camera-sheet-view")).toHaveAttribute("data-state", "live");
    await page.evaluate((a) => window.__camera!.show([`dash:${a}?amount=0.25`]), ADDRESS);
    await page.getByTestId("lock-scan-discard").tap({ timeout: FRAME_WAIT });
    await page.getByTestId("lock-field").fill(FIXTURE_PASSPHRASE);
    await page.getByTestId("lock-field").press("Enter");
    await expect(page.getByTestId("lock-screen")).toHaveCount(0);
    await expect(page.getByTestId("pay-address")).toHaveValue("");
  });

  test("Discard drops the scanned request before the unlock", async ({ page }) => {
    await stubCamera(page);
    await lockFromMore(page);
    await page.getByTestId("lock-scan-pay").tap();
    await expect(page.getByTestId("lock-scan-camera-sheet-view")).toHaveAttribute("data-state", "live");
    await page.evaluate((a) => window.__camera!.show([`dash:${a}?amount=0.25`]), ADDRESS);
    await page.getByTestId("lock-scan-discard").tap({ timeout: FRAME_WAIT });
    await expect(page.getByTestId("lock-scan-ready")).toHaveCount(0);
    await page.getByTestId("lock-field").fill(FIXTURE_PASSPHRASE);
    await page.getByTestId("lock-field").press("Enter");
    await expect(page.getByTestId("lock-screen")).toHaveCount(0);
    await expect(page.getByTestId("pay-address")).toHaveCount(0);
  });
});
