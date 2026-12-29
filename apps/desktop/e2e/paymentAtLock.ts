import { expect, type Page } from "@playwright/test";

// A payment that arrives while the app locks, for the window's and the phone's page tests.

/** The payment's amount as the pages show it. */
export const SHOWN = "1.23";
const DUFFS = 123_456_789;

declare global {
  interface Window {
    toastsSeen?: string[];
  }
}

/** Keeps the text of every toast the page shows from its start on. */
export async function keepToasts(page: Page) {
  await page.addInitScript(() => {
    const seen: string[] = (window.toastsSeen = []);
    let last = "";
    new MutationObserver(() => {
      const said = document.querySelector('[data-testid="toast"]')?.textContent ?? "";
      if (said && said !== last) seen.push(said);
      last = said;
    }).observe(document, { childList: true, subtree: true, characterData: true });
  });
}

const paymentToasts = (page: Page) => page.evaluate((shown) => window.toastsSeen!.filter((text) => text.includes(shown)).length, SHOWN);

export const calls = (page: Page) => page.evaluate(() => [...window.__dwFixture!.calls]);

/** The engine reports a payment. */
export const paymentArrives = (page: Page, source: "live" | "unlocked" = "live") =>
  page.evaluate(([duffs, from]) => void window.__dwFixture!.receivePayment(duffs, undefined, undefined, from), [DUFFS, source] as const);

type Tauri = { __TAURI_INTERNALS__: { invoke: (cmd: string, ...rest: unknown[]) => Promise<unknown> } };

/** The page's Lock goes no further until released: it is asked for, and the wallet has not locked yet. */
export async function holdLock(page: Page) {
  const held = await page.evaluateHandle(() => {
    const tauri = (window as unknown as Tauri).__TAURI_INTERNALS__;
    const invoke = tauri.invoke;
    const lock = { asked: false, release: () => undefined as void };
    const released = new Promise<void>((r) => (lock.release = r));
    tauri.invoke = async (cmd, ...rest) => {
      if (cmd === "lock") {
        lock.asked = true;
        await released;
      }
      return invoke(cmd, ...rest);
    };
    return lock;
  });
  return {
    asked: async () => {
      await expect.poll(() => held.evaluate((l) => l.asked)).toBe(true);
      expect(await page.evaluate(() => window.__dwFixture!.world.lock.state)).toBe("unlocked");
    },
    release: () => held.evaluate((l) => l.release()),
  };
}

/** A payment that arrives as the app locks by itself; `lockReported` ends the lock. */
export const paymentArrivesAsItLocks = (page: Page) =>
  page.evaluate((duffs) => {
    const f = window.__dwFixture!;
    const tauri = (window as unknown as Tauri).__TAURI_INTERNALS__;
    const invoke = tauri.invoke;
    const reports: Parameters<typeof invoke>[] = [];
    tauri.invoke = async (...report) => void reports.push(report);
    f.receivePayment(duffs);
    tauri.invoke = invoke;
    if (reports.length < 2) throw new Error("the payment was not reported");
    f.world.lock = { ...f.world.lock, state: "locked" };
    for (const report of reports) void invoke(...report);
  }, DUFFS);

export const lockReported = (page: Page) =>
  page.evaluate(() => {
    const f = window.__dwFixture!;
    f.emit({ kind: "vaultLockState", network: f.world.launch.network.dirName, state: "locked" });
  });

/** The toasts so far that name the payment or say `text`, in order. */
export const toastsWith = (page: Page, text: string) =>
  page.evaluate(([shown, other]) => window.toastsSeen!.filter((said) => said.includes(shown) || said.includes(other)).map((said) => (said.includes(shown) ? shown : other)), [SHOWN, text]);

/** For a moment nothing on the page names the payment. */
export async function expectNotShown(page: Page) {
  await page.evaluate(() => new Promise((r) => setTimeout(r, 300)));
  expect(await page.evaluate(() => `${document.body.innerText}\n${document.documentElement.outerHTML}`)).not.toContain(SHOWN);
}

/** The bell lists the payment once, and as many toasts named it as said. */
export async function expectSaidOnce(page: Page, bell: string, toasts: 0 | 1) {
  await expect.poll(() => paymentToasts(page)).toBe(toasts);
  await page.getByTestId(bell).click();
  await expect(page.getByTestId("bell-payment")).toHaveCount(1);
  await expect(page.getByTestId("bell-payment")).toContainText(SHOWN);
  await page.evaluate(() => new Promise((r) => setTimeout(r, 300)));
  await expect(page.getByTestId("bell-payment")).toHaveCount(1);
  expect(await paymentToasts(page)).toBe(toasts);
}
