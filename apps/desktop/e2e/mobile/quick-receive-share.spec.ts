import { expect, test, type Page } from "./base";
import { fromMore, leaveAndReturn, openPhone, settle } from "./phone";

// Quick receive on a phone's lock screen: Share passes on what the QR says, and only that, to the device's share
// sheet; the wallet stays locked behind it and after it; the sheet closes one way, by its ×.

const os = (name: string) => (name.startsWith("android") ? "android" : "ios");

/** The device's share sheet: what it was given, and (`held`) one that stays up until `__releaseShare`. */
async function shareSheet(page: Page) {
  await page.addInitScript(() => {
    const w = window as unknown as { __shared: unknown[]; __holdShare?: boolean; __releaseShare?: () => void };
    w.__shared = [];
    navigator.share = async (data) => {
      w.__shared.push(data);
      if (w.__holdShare) await new Promise<void>((resolve) => (w.__releaseShare = resolve));
    };
  });
}

async function quickReceive(page: Page, project: string) {
  await shareSheet(page);
  await openPhone(page, "funded", "light", "", os(project));
  await fromMore(page, "lock");
  await page.getByTestId("lock-receive").tap();
  await page.getByTestId("quick-receive-qr").waitFor();
  await settle(page);
}

/** Whether the wallet is locked, and what of the lock screen shows. */
const lockState = (page: Page) =>
  page.evaluate(() => ({
    lock: !!document.querySelector('[data-testid="lock-screen"]'),
    pad: !!document.querySelector('[data-testid="lock-pin-key-1"]'),
    sheet: !!document.querySelector('[data-testid="quick-receive"]'),
    wallet: !!document.querySelector('[data-testid="tab-home"], [data-testid="hero"]'),
  }));

test("Share passes on the QR's link and nothing else, once; the wallet stays locked", async ({ page }, info) => {
  await quickReceive(page, info.project.name);
  const address = (await page.getByTestId("quick-receive-address").locator(".address-line").getAttribute("title"))!;
  expect(address).toMatch(/^[Xy][1-9A-HJ-NP-Za-km-z]{33}$/);
  await page.getByTestId("quick-receive-share").tap();
  await expect.poll(() => page.evaluate(() => (window as unknown as { __shared: unknown[] }).__shared)).toEqual([{ title: "Quick receive", text: `dash:${address}` }]);
  expect(await lockState(page)).toEqual({ lock: true, pad: true, sheet: true, wallet: false });
});

test("one way to close: the × closes it, with no Done beside it, and the lock stays", async ({ page }, info) => {
  await quickReceive(page, info.project.name);
  await expect(page.getByTestId("quick-receive-done")).toHaveCount(0);
  await page.getByTestId("quick-receive").getByRole("button", { name: "Close" }).tap();
  await expect(page.getByTestId("quick-receive")).toHaveCount(0);
  expect(await lockState(page)).toEqual({ lock: true, pad: true, sheet: false, wallet: false });
});

test("leaving and coming back while the share sheet is up is as leaving and coming back without it", async ({ page }, info) => {
  await quickReceive(page, info.project.name);
  await leaveAndReturn(page);
  await settle(page);
  const without = await lockState(page);
  expect(without.wallet).toBe(false);

  await quickReceive(page, info.project.name);
  await page.evaluate(() => ((window as unknown as { __holdShare: boolean }).__holdShare = true));
  await page.getByTestId("quick-receive-share").tap();
  await leaveAndReturn(page);
  await page.evaluate(() => (window as unknown as { __releaseShare?: () => void }).__releaseShare?.());
  await settle(page);
  expect(await lockState(page)).toEqual(without);
});

type Box = { top: number; height: number } | null;
type Frame = { qr: Box; close: Box; address: Box; share: (Box & { disabled: boolean }) | null };

/** Every frame from now: the QR (or its placeholder), the ×, the address row (or its loading line) and Share. */
async function sampleSheet(page: Page) {
  await page.evaluate(() => {
    const frames: Frame[] = [];
    (window as unknown as { __frames: Frame[] }).__frames = frames;
    const box = (el: Element | null | undefined) => {
      if (!el) return null;
      const r = el.getBoundingClientRect();
      return { top: r.top, height: r.height };
    };
    const tick = () => {
      const sheet = document.querySelector('[data-testid="quick-receive"]');
      if (sheet) {
        const share = sheet.querySelector<HTMLButtonElement>('[data-testid="quick-receive-share"]');
        frames.push({
          qr: box(sheet.querySelector('[data-testid="quick-receive-qr"], [data-testid="quick-receive-loading"]')),
          close: box(sheet.querySelector('button[aria-label="Close"]')),
          address: box(sheet.querySelector('[data-testid="quick-receive-address"]') ?? sheet.querySelector('.receive-qr ~ p[role="status"]')),
          share: share ? { ...box(share)!, disabled: share.disabled } : null,
        });
      }
      requestAnimationFrame(tick);
    };
    requestAnimationFrame(tick);
  });
}

test("Share is there from the sheet's first frame, disabled until the address is in; the address arriving moves only what it moves without Share", async ({ page }, info) => {
  await shareSheet(page);
  await openPhone(page, "funded", "light", "", os(info.project.name));
  await fromMore(page, "lock");
  const release = await page.evaluateHandle(() => window.__dwFixture!.hold("current_receive_address"));
  await sampleSheet(page);
  await page.getByTestId("lock-receive").tap();
  await page.getByTestId("quick-receive-loading").waitFor();
  await settle(page);
  // A tap on it while the address loads shares nothing.
  await page.getByTestId("quick-receive-share").dispatchEvent("click");
  const loading = await page.evaluate(() => (window as unknown as { __frames: Frame[] }).__frames.length);
  await release.evaluate((go) => go());
  await page.getByTestId("quick-receive-qr").waitFor();
  await settle(page);
  const frames = await page.evaluate(() => (window as unknown as { __frames: Frame[] }).__frames);
  expect(await page.evaluate(() => (window as unknown as { __shared: unknown[] }).__shared)).toEqual([]);
  // From the first frame the sheet shows, Share is there; disabled while the address is not.
  expect(frames.length).toBeGreaterThan(0);
  expect(frames.every((f) => f.share !== null)).toBe(true);
  expect(frames.slice(0, loading).every((f) => f.share!.disabled)).toBe(true);
  const before = frames[loading - 1];
  const after = frames.at(-1)!;
  expect(after.share!.disabled).toBe(false);
  // The sheet grows by what the address row adds and nothing else: the QR and the × move up by exactly that,
  // and Share stays where it was.
  const grew = after.address!.height - before.address!.height;
  expect(grew).toBeGreaterThan(0);
  expect(before.qr!.top - after.qr!.top).toBeCloseTo(grew, 0);
  expect(before.close!.top - after.close!.top).toBeCloseTo(grew, 0);
  expect(after.share!.top).toBeCloseTo(before.share!.top, 0);
  expect(after.share!.height).toBe(before.share!.height);
});

test("a double tap on Share opens one share sheet; once it is done, Share works again", async ({ page }, info) => {
  await quickReceive(page, info.project.name);
  await page.evaluate(() => ((window as unknown as { __holdShare: boolean }).__holdShare = true));
  const share = page.getByTestId("quick-receive-share");
  await share.tap();
  await share.tap();
  await page.waitForTimeout(300);
  expect(await page.evaluate(() => (window as unknown as { __shared: unknown[] }).__shared.length)).toBe(1);
  await page.evaluate(() => {
    const w = window as unknown as { __holdShare: boolean; __releaseShare?: () => void };
    w.__holdShare = false;
    w.__releaseShare?.();
  });
  await page.waitForTimeout(300);
  await share.tap();
  await expect.poll(() => page.evaluate(() => (window as unknown as { __shared: unknown[] }).__shared.length)).toBe(2);
});
