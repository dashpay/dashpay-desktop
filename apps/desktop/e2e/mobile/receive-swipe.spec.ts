import { expect, test, type Page } from "./base";
import { trackPageErrors } from "../helpers";
import { horizontalOverflow, openPhone, settle } from "./phone";
import { failOnResizeLoops } from "../resizeLoops";

failOnResizeLoops();

const os = (name: string) => (name.startsWith("android") ? "android" : "ios");

async function openReceive(page: Page, project: string, scenario = "fiat-testnet-dashpay", extra = "") {
  await page.addInitScript(() => {
    const w = window as unknown as { __shared: unknown[] };
    w.__shared = [];
    navigator.share = async (data) => void w.__shared.push(data);
  });
  await openPhone(page, scenario, "light", extra, os(project));
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-receive").tap();
  await page.getByTestId("receive-qr").waitFor();
  await settle(page);
}

async function touchSwipe(
  page: Page,
  {
    x,
    y,
    dx,
    dy = 0,
    steps = 8,
    stepMs = 16,
    release = true,
    cancel = false,
    pauseMs = 0,
  }: {
    x: number;
    y: number;
    dx: number;
    dy?: number;
    steps?: number;
    stepMs?: number;
    release?: boolean;
    cancel?: boolean;
    pauseMs?: number;
  },
) {
  await page.evaluate(
    async ({ x, y, dx, dy, steps, stepMs, release, cancel, pauseMs }) => {
      const target = document.elementFromPoint(x, y)!;
      const at = (px: number, py: number) => new Touch({ identifier: 1, target, clientX: px, clientY: py, pageX: px, pageY: py });
      const fire = (type: string, px: number, py: number, ended = false) =>
        target.dispatchEvent(new TouchEvent(type, { bubbles: true, cancelable: true, touches: ended ? [] : [at(px, py)], targetTouches: ended ? [] : [at(px, py)], changedTouches: [at(px, py)] }));
      fire("touchstart", x, y);
      for (let i = 1; i <= steps; i++) {
        await new Promise((r) => setTimeout(r, stepMs));
        fire("touchmove", x + (dx * i) / steps, y + (dy * i) / steps);
      }
      if (pauseMs > 0) await new Promise((r) => setTimeout(r, pauseMs));
      const endType = cancel ? "touchcancel" : "touchend";
      if (release) fire(endType, x + dx, y + dy, true);
      else (window as unknown as { __releaseSwipe: () => void }).__releaseSwipe = () => fire(endType, x + dx, y + dy, true);
    },
    { x, y, dx, dy, steps, stepMs, release, cancel, pauseMs },
  );
}

const releaseSwipe = (page: Page) => page.evaluate(() => (window as unknown as { __releaseSwipe: () => void }).__releaseSwipe());

async function cardCentre(page: Page) {
  const r = (await page.locator(".receive-card").boundingBox())!;
  return { x: r.x + r.width / 2, y: r.y + r.height / 2, box: r };
}

test("swiping left and right moves across Dash, Shielded and Platform, and stops at each end", async ({ page }, info) => {
  test.skip(info.project.name === "iphone-webkit", "no Touch constructor in desktop WebKit");
  const errors = trackPageErrors(page);
  await openReceive(page, info.project.name);

  await expect(page.getByTestId("receive-select-dash")).toHaveAttribute("aria-pressed", "true");

  // Swiping right at Dash (start edge) stays on Dash and springs back cleanly.
  const start = await cardCentre(page);
  await touchSwipe(page, { x: start.x, y: start.y, dx: 140 });
  await settle(page);
  await expect(page.getByTestId("receive-select-dash")).toHaveAttribute("aria-pressed", "true");
  expect(Math.abs((await page.locator(".receive-card").boundingBox())!.x - start.box.x)).toBeLessThanOrEqual(0.5);

  // Dash -> Shielded.
  await touchSwipe(page, { x: start.x, y: start.y, dx: -140 });
  await expect(page.getByTestId("shielded-receive-open")).toHaveAttribute("aria-pressed", "true");
  await expect(page.getByTestId("shielded-receive-qr")).toBeVisible();
  await settle(page);
  expect(await horizontalOverflow(page)).toEqual([]);

  // Shielded -> Platform.
  await touchSwipe(page, { x: start.x, y: start.y, dx: -140 });
  await expect(page.getByTestId("platform-receive-toggle")).toHaveAttribute("aria-pressed", "true");
  await expect(page.getByTestId("platform-receive-qr")).toBeVisible();
  await settle(page);
  expect(await horizontalOverflow(page)).toEqual([]);

  // Swiping left at Platform (end edge) stays on Platform.
  await touchSwipe(page, { x: start.x, y: start.y, dx: -140 });
  await settle(page);
  await expect(page.getByTestId("platform-receive-toggle")).toHaveAttribute("aria-pressed", "true");

  // Platform -> Shielded -> Dash.
  await touchSwipe(page, { x: start.x, y: start.y, dx: 140 });
  await expect(page.getByTestId("shielded-receive-open")).toHaveAttribute("aria-pressed", "true");
  await settle(page);

  await touchSwipe(page, { x: start.x, y: start.y, dx: 140 });
  await expect(page.getByTestId("receive-select-dash")).toHaveAttribute("aria-pressed", "true");
  await expect(page.getByTestId("receive-qr")).toBeVisible();
  await settle(page);
  expect(await horizontalOverflow(page)).toEqual([]);
  expect(errors).toEqual([]);
});

test("the card follows the finger during drag: a short slow drag springs back, a quick flick switches", async ({ page }, info) => {
  test.skip(info.project.name === "iphone-webkit", "no Touch constructor in desktop WebKit");
  await openReceive(page, info.project.name);
  const { x, y, box: resting } = await cardCentre(page);

  // Hold mid-drag: the card moves with the finger and creates no horizontal page overflow.
  await touchSwipe(page, { x, y, dx: -40, steps: 4, stepMs: 20, release: false, pauseMs: 140 });
  const moved = (await page.locator(".receive-card").boundingBox())!;
  expect(moved.x).toBeLessThan(resting.x - 25);
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= document.documentElement.clientWidth)).toBe(true);
  await releaseSwipe(page);
  await settle(page);

  // Short slow drag stayed on Dash and returned to its resting position.
  await expect(page.getByTestId("receive-select-dash")).toHaveAttribute("aria-pressed", "true");
  expect(Math.abs((await page.locator(".receive-card").boundingBox())!.x - resting.x)).toBeLessThanOrEqual(0.5);

  // Quick flick (short distance, high velocity) commits the switch.
  await touchSwipe(page, { x, y, dx: -42, steps: 3, stepMs: 10 });
  await expect(page.getByTestId("shielded-receive-open")).toHaveAttribute("aria-pressed", "true");
  await settle(page);
});

test("swiping starting on Share switches without triggering Share; tapping Share afterward still works", async ({ page }, info) => {
  test.skip(info.project.name === "iphone-webkit", "no Touch constructor in desktop WebKit");
  await openReceive(page, info.project.name);
  const share = (await page.getByTestId("receive-share").boundingBox())!;
  await touchSwipe(page, { x: share.x + share.width / 2, y: share.y + share.height / 2, dx: -140 });
  await expect(page.getByTestId("shielded-receive-open")).toHaveAttribute("aria-pressed", "true");
  await expect(page.getByTestId("shielded-receive-share")).toBeVisible();
  await settle(page);
  expect(await page.evaluate(() => (window as unknown as { __shared: unknown[] }).__shared)).toEqual([]);

  await page.getByTestId("shielded-receive-share").tap();
  expect(await page.evaluate(() => (window as unknown as { __shared: unknown[] }).__shared.length)).toBe(1);
});

test("edge back-swipe, vertical drags, selector drags and touchcancel do not switch address types", async ({ page }, info) => {
  test.skip(info.project.name === "iphone-webkit", "no Touch constructor in desktop WebKit");
  await openReceive(page, info.project.name);
  await page.getByTestId("shielded-receive-open").tap();
  await page.getByTestId("shielded-receive-qr").waitFor();
  await settle(page);

  const { x, y, box: resting } = await cardCentre(page);

  // Touch starting inside the iOS 24 px left-edge back-swipe zone.
  await touchSwipe(page, { x: 12, y, dx: 160 });
  await settle(page);
  await expect(page.getByTestId("shielded-receive-open")).toHaveAttribute("aria-pressed", "true");

  // Mostly vertical drag (scrolling).
  await touchSwipe(page, { x, y, dx: -30, dy: -140 });
  await settle(page);
  await expect(page.getByTestId("shielded-receive-open")).toHaveAttribute("aria-pressed", "true");

  // Drag starting on the segmented selector.
  const selector = (await page.locator(".receive-selector").boundingBox())!;
  await touchSwipe(page, { x: selector.x + selector.width / 2, y: selector.y + selector.height / 2, dx: -140 });
  await settle(page);
  await expect(page.getByTestId("shielded-receive-open")).toHaveAttribute("aria-pressed", "true");

  // Cancelled drag past threshold springs back without switching.
  await touchSwipe(page, { x, y, dx: -160, cancel: true });
  await settle(page);
  await expect(page.getByTestId("shielded-receive-open")).toHaveAttribute("aria-pressed", "true");
  expect(Math.abs((await page.locator(".receive-card").boundingBox())!.x - resting.x)).toBeLessThanOrEqual(0.5);
});

test("swiping skips a disabled address type", async ({ page }, info) => {
  test.skip(info.project.name === "iphone-webkit", "no Touch constructor in desktop WebKit");
  await openReceive(page, info.project.name, "shielded-inactive");
  await expect(page.getByTestId("shielded-receive-open")).toBeDisabled();
  await expect(page.getByTestId("platform-receive-toggle")).toBeEnabled();

  const { x, y } = await cardCentre(page);
  await touchSwipe(page, { x, y, dx: -140 });
  await expect(page.getByTestId("platform-receive-toggle")).toHaveAttribute("aria-pressed", "true");
  await expect(page.getByTestId("platform-receive-qr")).toBeVisible();
  await settle(page);

  await touchSwipe(page, { x, y, dx: 140 });
  await expect(page.getByTestId("receive-select-dash")).toHaveAttribute("aria-pressed", "true");
  await expect(page.getByTestId("receive-qr")).toBeVisible();
  await settle(page);
});

test("RTL flips the swipe direction to match the segmented control", async ({ page }, info) => {
  test.skip(info.project.name === "iphone-webkit", "no Touch constructor in desktop WebKit");
  await openReceive(page, info.project.name, "fiat-testnet-dashpay", "&lang=ar-XB");
  await expect(page.locator("html")).toHaveAttribute("dir", "rtl");

  const { x, y } = await cardCentre(page);
  await touchSwipe(page, { x, y, dx: 140 });
  await expect(page.getByTestId("shielded-receive-open")).toHaveAttribute("aria-pressed", "true");
  await settle(page);

  await touchSwipe(page, { x, y, dx: 140 });
  await expect(page.getByTestId("platform-receive-toggle")).toHaveAttribute("aria-pressed", "true");
  await settle(page);

  await touchSwipe(page, { x, y, dx: -140 });
  await expect(page.getByTestId("shielded-receive-open")).toHaveAttribute("aria-pressed", "true");
  await settle(page);
});
