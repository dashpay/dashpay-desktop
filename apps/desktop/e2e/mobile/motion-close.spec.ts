import { expect, test, type Page } from "./base";
import { enableCoinJoin, fromMore, keyboardHeight, openActivity, openPhone, raiseKeyboard, settle, tab } from "./phone";

// What closes in place on a phone (components/sheetExit.ts, `useClosing`): it stays, inert, for its exit,
// then goes; lock and leaving the app take it at once.

const MENU = '[data-testid="toolbar-wallet-menu"]';

type Closing = { inert: boolean; animations: string[]; at: number; gone: number | null };

/** Records how `selector` closes: as it is first marked closing, and when it leaves the page. */
function watchClosing(page: Page, selector: string) {
  return page.evaluate((sel) => {
    const w = window as unknown as { __closing: Closing[] };
    w.__closing = [];
    let seen: { el: Element; entry: Closing } | null = null;
    new MutationObserver(() => {
      const el = document.querySelector(sel);
      if (el?.hasAttribute("data-closing") && seen?.el !== el) {
        seen = { el, entry: { inert: (el as HTMLElement).inert, animations: el.getAnimations().map((a) => (a as CSSAnimation).animationName), at: performance.now(), gone: null } };
        w.__closing.push(seen.entry);
      }
      if (seen && !seen.el.isConnected && seen.entry.gone === null) seen.entry.gone = performance.now();
    }).observe(document.body, { childList: true, subtree: true, attributes: true, attributeFilter: ["data-closing"] });
  }, selector);
}

const closings = (page: Page) => page.evaluate(() => (window as unknown as { __closing: Closing[] }).__closing);

/** Puts off the end of whatever closes in place: its exit paused, its own timer never set. */
function holdExit(page: Page) {
  return page.evaluate(() => {
    const w = window as unknown as { __both: boolean; __restore: () => void; __hold: MutationObserver };
    const timeout = window.setTimeout;
    window.setTimeout = ((f: TimerHandler, ms?: number, ...rest: unknown[]) => (ms === 300 ? 0 : timeout(f, ms, ...rest))) as typeof setTimeout;
    w.__restore = () => void (window.setTimeout = timeout);
    w.__both = false;
    w.__hold = new MutationObserver(() => {
      for (const el of document.querySelectorAll("[data-closing]")) for (const a of el.getAnimations({ subtree: true })) a.pause();
      if (document.querySelector("[data-closing]") && document.querySelector('[data-testid="lock-screen"]')) w.__both = true;
    });
    w.__hold.observe(document.body, { childList: true, subtree: true, attributes: true });
  });
}

/** Lets an exit held by `holdExit` end: its timer back, no longer paused, its slide run to the end. */
function endExit(page: Page) {
  return page.evaluate(() => {
    const w = window as unknown as { __restore: () => void; __hold: MutationObserver };
    w.__hold.disconnect();
    w.__restore();
    for (const el of document.querySelectorAll("[data-closing]"))
      for (const a of el.getAnimations({ subtree: true }))
        try {
          a.finish();
        } catch {
          // An endless animation inside (a spinner) has no end to run to.
        }
  });
}

/** Whether the middle of the first element `sel` matches is reached by a tap there (nothing over it takes it). */
const reaches = (page: Page, sel: string) =>
  page.evaluate((sel) => {
    const el = document.querySelector(sel)!;
    const r = el.getBoundingClientRect();
    const at = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
    return { inert: !!el.closest("[inert]"), reached: !!at && el.contains(at) };
  }, sel);

async function openMenu(page: Page) {
  await openPhone(page, "two-wallets");
  await page.getByTestId("toolbar-wallet-picker").tap();
  await page.locator(MENU).waitFor();
  await settle(page);
}

test("the wallet menu slides back down as it closes, takes no tap meanwhile, and focus is back at once", async ({ page }) => {
  await openMenu(page);
  await watchClosing(page, MENU);
  await page.getByTestId("toolbar-wallet-menu-close").tap();
  // Inert from its first closing frame, focus already on the switcher.
  await expect.poll(async () => (await closings(page)).length).toBe(1);
  const [first] = await closings(page);
  expect(first.inert).toBe(true);
  expect(first.animations).toContain("compact-sheet-out");
  await expect(page.locator(MENU)).toHaveCount(0);
  await expect(page.locator(".wallet-menu-scrim")).toHaveCount(0);
  // Its 200 ms slide, then gone: a loaded runner's late frames and render allowed for.
  const [done] = await closings(page);
  expect(done.gone).not.toBeNull();
  expect(done.gone! - done.at).toBeLessThan(500);
  // Again with the exit held, to look at the page while the menu is still leaving: focus is on the switcher
  // and a tap where the menu is reaches the page under it.
  await page.getByTestId("toolbar-wallet-picker").tap();
  await page.locator(MENU).waitFor();
  await settle(page);
  await holdExit(page);
  await page.getByTestId("toolbar-wallet-menu-close").tap();
  await expect(page.locator(`${MENU}[data-closing]`)).toHaveCount(1);
  await expect(page.getByTestId("toolbar-wallet-picker")).toBeFocused();
  await expect(page.getByTestId("toolbar-wallet-picker")).toHaveAttribute("aria-expanded", "false");
  const under = await page.evaluate((sel) => {
    const r = document.querySelector(sel)!.getBoundingClientRect();
    const at = document.elementFromPoint(r.left + r.width / 2, Math.min(r.bottom, innerHeight) - 30);
    return !!at?.closest(".wallet-menu, .wallet-menu-scrim");
  }, MENU);
  expect(under, "a tap where the leaving menu is reaches it").toBe(false);
  await endExit(page);
  await expect(page.locator(MENU)).toHaveCount(0);
});

test("the wallet menu tapped away closes in place too", async ({ page }) => {
  await openMenu(page);
  await watchClosing(page, MENU);
  await page.mouse.click(page.viewportSize()!.width / 2, 120);
  await expect.poll(async () => (await closings(page)).length).toBe(1);
  await expect(page.locator(MENU)).toHaveCount(0);
});

test("a wallet menu action that opens a page is one slide: the page pushed, the menu gone at once", async ({ page }) => {
  await openMenu(page);
  await watchClosing(page, MENU);
  await page.getByTestId("toolbar-menu-manage-wallets").tap();
  await expect(page.getByTestId("page-settings")).toBeVisible();
  await expect(page.locator(MENU)).toHaveCount(0);
  expect(await closings(page)).toEqual([]);
});

test("a wallet menu closing as the wallet locks goes with it", async ({ page }) => {
  await openMenu(page);
  await holdExit(page);
  await page.getByTestId("toolbar-wallet-menu-close").tap();
  await expect(page.locator(`${MENU}[data-closing]`)).toHaveCount(1);
  await page.evaluate(() => (window as unknown as { __restore: () => void }).__restore());
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }));
  await page.getByTestId("lock-screen").waitFor();
  const atLock = await page.evaluate(() => new Promise<number>((r) => requestAnimationFrame(() => r(document.querySelectorAll("[data-closing]").length))));
  expect(atLock).toBe(0);
  expect(await page.evaluate(() => (window as unknown as { __both: boolean }).__both)).toBe(false);
});

// Leaving the app ends a held exit in the same call, not a frame later: its timers may not run once away.
// The shell's word comes through its event channel, so that one is looked at in the next frame.
const leaving = {
  "goes to the background": () => {
    Object.defineProperty(document, "visibilityState", { configurable: true, get: () => "hidden" });
    document.dispatchEvent(new Event("visibilitychange"));
  },
  "is being left (pagehide)": () => window.dispatchEvent(new Event("pagehide")),
  "is away, as the shell says": () => void window.__dwFixture!.shellEvent({ kind: "presence", state: "away" }),
};
const nextFrame = new Set(["is away, as the shell says"]);

for (const [how, leave] of Object.entries(leaving))
  test(`a wallet menu closing as the app ${how} goes at once`, async ({ page }) => {
    await openMenu(page);
    await holdExit(page);
    await page.getByTestId("toolbar-wallet-menu-close").tap();
    await expect(page.locator(`${MENU}[data-closing]`)).toHaveCount(1);
    const left = await page.evaluate(
      async ([leave, later]) => {
        new Function(`return (${leave})()`)();
        if (later) await new Promise(requestAnimationFrame);
        return document.querySelectorAll("[data-closing]").length;
      },
      [leave.toString(), nextFrame.has(how)] as const,
    );
    expect(left).toBe(0);
  });

test("a wallet menu closing as a sheet opens gives way to it at once", async ({ page }) => {
  await openMenu(page);
  await holdExit(page);
  await page.getByTestId("toolbar-wallet-menu-close").tap();
  await expect(page.locator(`${MENU}[data-closing]`)).toHaveCount(1);
  const seen = await page.evaluate(
    () =>
      new Promise<{ closing: number; sheet: boolean }[]>((r) => {
        const frames: { closing: number; sheet: boolean }[] = [];
        document.querySelector<HTMLElement>('[data-testid="tab-money"]')!.click();
        const end = performance.now() + 500;
        const frame = () => {
          frames.push({ closing: document.querySelectorAll("[data-closing]").length, sheet: !!document.querySelector('.sheet-scrim > [data-testid="money-sheet"]') });
          if (performance.now() < end) requestAnimationFrame(frame);
          else r(frames);
        };
        requestAnimationFrame(frame);
      }),
  );
  expect(seen.some((f) => f.sheet)).toBe(true);
  expect(seen.filter((f) => f.closing > 0)).toEqual([]);
});

test("with reduced motion the wallet menu goes at once", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await openMenu(page);
  await watchClosing(page, MENU);
  await page.getByTestId("toolbar-wallet-menu-close").tap();
  await expect(page.locator(MENU)).toHaveCount(0);
  await page.waitForTimeout(300);
  expect(await closings(page)).toEqual([]);
});

const PANE = '[data-testid="contacts-pane"]';

/** The tab's page-change mark gone (app/navigation.ts holds it at least 400 ms): what closes while it is set
 * goes at once, as a navigation plays one slide, so an exit test waits it out. */
const navDone = (page: Page) => expect(page.locator("html")).not.toHaveAttribute("data-nav");

async function openContact(page: Page) {
  await openPhone(page, "dashpay-registered");
  await tab(page, "contacts");
  await navDone(page);
  await page.getByTestId("contacts-group-contacts").getByTestId("contact-row").first().tap();
  await page.locator(".pushed-pane").waitFor();
  await settle(page);
}

test("a contact's page slides out to the end on back, inert, over a list that is live at once", async ({ page }) => {
  await openContact(page);
  await watchClosing(page, PANE);
  await page.getByTestId("compact-back").tap();
  await expect.poll(async () => (await closings(page)).length).toBe(1);
  const [first] = await closings(page);
  expect(first.inert).toBe(true);
  expect(first.animations).toContain("compact-pane-out");
  await expect(page.locator(PANE)).toHaveCount(0);
  const [done] = await closings(page);
  expect(done.gone! - done.at).toBeLessThan(500);
  // Again with the exit held: the list under the leaving page takes taps, and the top bar is the list's.
  await page.getByTestId("contacts-group-contacts").getByTestId("contact-row").first().tap();
  await page.locator(".pushed-pane").waitFor();
  await settle(page);
  await holdExit(page);
  await page.getByTestId("compact-back").tap();
  await expect(page.locator(`${PANE}[data-closing]`)).toHaveCount(1);
  // It slides out as it was: the contact, not the empty pane.
  await expect(page.locator(`${PANE}[data-closing] [data-testid="contact-detail"]`)).toHaveCount(1);
  await expect(page.locator(`${PANE}[data-closing] [data-testid="contact-pane-empty"]`)).toHaveCount(0);
  expect(await reaches(page, '[data-testid="contacts-group-contacts"] [data-testid="contact-row"]')).toEqual({ inert: false, reached: true });
  await expect(page.getByTestId("compact-profile")).toBeVisible();
  await endExit(page);
  await expect(page.locator(PANE)).toHaveCount(0);
});

test("a contact's page closing as the window widens out of the phone layout goes at once", async ({ page }) => {
  await openContact(page);
  await holdExit(page);
  await page.getByTestId("compact-back").tap();
  await expect(page.locator(`${PANE}[data-closing]`)).toHaveCount(1);
  await page.evaluate(() => {
    const w = window as unknown as { __wide: { compact: boolean; closing: boolean; contact: boolean; inert: boolean }[] };
    w.__wide = [];
    const frame = () => {
      const pane = document.querySelector('[data-testid="contacts-pane"]');
      w.__wide.push({
        compact: document.documentElement.dataset.layout === "compact",
        closing: !!pane?.hasAttribute("data-closing"),
        contact: !!pane?.querySelector('[data-testid="contact-detail"]'),
        inert: !!pane?.closest("[inert]"),
      });
      if (w.__wide.length < 120) requestAnimationFrame(frame);
    };
    requestAnimationFrame(frame);
  });
  await page.setViewportSize({ width: 1280, height: 800 });
  await expect(page.locator("html")).not.toHaveAttribute("data-layout", "compact");
  await page.waitForTimeout(300);
  // In the window layout the pane is the list's own again: no leaving contact, nothing held inert.
  const wide = (await page.evaluate(() => (window as unknown as { __wide: { compact: boolean; closing: boolean; contact: boolean; inert: boolean }[] }).__wide)).filter((f) => !f.compact);
  expect(wide.length).toBeGreaterThan(0);
  expect(wide.filter((f) => f.closing || f.contact || f.inert)).toEqual([]);
  await expect(page.getByTestId("contact-pane-empty")).toBeVisible();
});

test("Pay on a contact's page is one slide: the page pushed, the contact's page gone at once", async ({ page }) => {
  await openContact(page);
  await watchClosing(page, PANE);
  await page.getByTestId("contact-pay").tap();
  await expect(page.getByTestId("page-pay")).toBeVisible();
  await expect(page.locator(PANE)).toHaveCount(0);
  expect(await closings(page)).toEqual([]);
});

test("a contact's page closing as the wallet locks goes with it", async ({ page }) => {
  await openContact(page);
  await holdExit(page);
  await page.getByTestId("compact-back").tap();
  await expect(page.locator(`${PANE}[data-closing]`)).toHaveCount(1);
  await page.evaluate(() => (window as unknown as { __restore: () => void }).__restore());
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }));
  await page.getByTestId("lock-screen").waitFor();
  const atLock = await page.evaluate(() => new Promise<number>((r) => requestAnimationFrame(() => r(document.querySelectorAll("[data-closing]").length))));
  expect(atLock).toBe(0);
  expect(await page.evaluate(() => (window as unknown as { __both: boolean }).__both)).toBe(false);
});

test("About's licenses slide out on back too", async ({ page }) => {
  await openPhone(page);
  await fromMore(page, "settings-about");
  await page.getByTestId("settings-about-licenses").tap();
  await page.getByTestId("settings-licenses").waitFor();
  await settle(page);
  await watchClosing(page, '[data-testid="settings-licenses"]');
  await page.goBack();
  await expect.poll(async () => (await closings(page)).length).toBe(1);
  expect((await closings(page))[0]).toMatchObject({ inert: true, animations: ["compact-pane-out"] });
  await expect(page.getByTestId("compact-title")).toHaveText("About");
  await expect(page.getByTestId("settings-licenses")).toHaveCount(0);
});

const TOAST = '[data-testid="toast"]';

/** A payment comes in, on Home: "Received …", a wallet toast that names an amount and runs out on its own.
 * The fixture's, so it is the same on every engine (a copy's toast depends on the clipboard). */
const receive = (page: Page, duffs = 150_000_000) => page.evaluate((d) => void window.__dwFixture!.receivePayment(d), duffs);

async function paymentToast(page: Page) {
  await openPhone(page);
  await settle(page);
  await receive(page);
  await page.locator(TOAST).waitFor();
}

test("a toast whose time runs out fades away", async ({ page }) => {
  await paymentToast(page);
  await watchClosing(page, TOAST);
  await expect.poll(async () => (await closings(page)).length, { timeout: 5_000 }).toBe(1);
  const [first] = await closings(page);
  expect(first.animations).toContain("compact-toast-out");
  await expect(page.locator(TOAST)).toHaveCount(0);
  const [done] = await closings(page);
  expect(done.gone! - done.at).toBeLessThan(500);
});

test("a fading toast is hidden from assistive tech and gives way to the next one at once", async ({ page }) => {
  await paymentToast(page);
  await holdExit(page);
  await expect(page.locator(`${TOAST}[data-closing]`)).toHaveCount(1, { timeout: 5_000 });
  await expect(page.locator(TOAST)).toHaveAttribute("aria-hidden", "true");
  await page.evaluate(() => (window as unknown as { __restore: () => void }).__restore());
  await receive(page, 20_000_000);
  // The new one shows in its place, not beside it, and is not leaving.
  await expect(page.locator(TOAST)).toHaveCount(1);
  await expect(page.locator(`${TOAST}[data-closing]`)).toHaveCount(0);
  await expect(page.locator(TOAST)).not.toHaveAttribute("aria-hidden", "true");
});

test("a toast the lock drops goes at once", async ({ page }) => {
  await paymentToast(page);
  await watchClosing(page, TOAST);
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }));
  await page.getByTestId("lock-screen").waitFor();
  await expect(page.locator(TOAST)).toHaveCount(0);
  await page.waitForTimeout(400);
  expect(await closings(page)).toEqual([]);
});

test("a toast fading as the app goes to the background goes at once", async ({ page }) => {
  await paymentToast(page);
  await holdExit(page);
  await expect(page.locator(`${TOAST}[data-closing]`)).toHaveCount(1, { timeout: 5_000 });
  const left = await page.evaluate(() => {
    Object.defineProperty(document, "visibilityState", { configurable: true, get: () => "hidden" });
    document.dispatchEvent(new Event("visibilitychange"));
    return document.querySelectorAll('[data-testid="toast"]').length;
  });
  expect(left).toBe(0);
});

test("with reduced motion a toast goes at once", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await paymentToast(page);
  await watchClosing(page, TOAST);
  await expect(page.locator(TOAST)).toHaveCount(0, { timeout: 5_000 });
  expect(await closings(page)).toEqual([]);
});

/** The toast texts the toast host's own state still holds (its hooks), whether drawn or not. */
const keptToasts = (page: Page) =>
  page.evaluate(() => {
    const host = document.querySelector(".toast-stack")!;
    const key = Object.keys(host).find((k) => k.startsWith("__reactFiber$"))!;
    let fiber = (host as unknown as Record<string, { type: unknown; return: unknown; memoizedState: unknown }>)[key];
    while (fiber && typeof fiber.type !== "function") fiber = fiber.return as typeof fiber;
    const kept: string[] = [];
    for (let hook = fiber?.memoizedState as { memoizedState: unknown; next: unknown } | null; hook; hook = hook.next as typeof hook) {
      const v = hook.memoizedState as { current?: { text?: string } } | null;
      if (v && typeof v === "object" && v.current && typeof v.current === "object" && typeof v.current.text === "string") kept.push(v.current.text);
    }
    return kept;
  });

test("a toast's words are not kept once it has gone: after its fade, after the lock drops it", async ({ page }) => {
  await paymentToast(page);
  await expect(page.locator(TOAST)).toHaveCount(0, { timeout: 6_000 });
  await page.waitForTimeout(100);
  expect(await keptToasts(page)).toEqual([]);
  await receive(page, 20_000_000);
  await page.locator(TOAST).waitFor();
  expect((await keptToasts(page)).length).toBeGreaterThan(0);
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }));
  await page.getByTestId("lock-screen").waitFor();
  await page.waitForTimeout(100);
  expect(await keptToasts(page)).toEqual([]);
});

// A toast whose time runs out while it cannot be seen goes as main's did: no fade starts that a return would show.
for (const [how, away, back] of [
  [
    "the page is hidden",
    () => {
      Object.defineProperty(document, "visibilityState", { configurable: true, get: () => "hidden" });
      document.dispatchEvent(new Event("visibilitychange"));
    },
    () => {
      delete (document as unknown as { visibilityState?: unknown }).visibilityState;
      document.dispatchEvent(new Event("visibilitychange"));
    },
  ],
  ["the page is being left (pagehide)", () => window.dispatchEvent(new Event("pagehide")), () => window.dispatchEvent(new Event("pageshow"))],
  [
    "the shell says the app is away",
    () => void window.__dwFixture!.shellEvent({ kind: "presence", state: "away" }),
    () => void window.__dwFixture!.shellEvent({ kind: "presence", state: "front" }),
  ],
] as const)
  test(`a toast whose time runs out while ${how} goes at once on the return`, async ({ page }) => {
    await paymentToast(page);
    await watchClosing(page, TOAST);
    await page.evaluate((f) => new Function(`return (${f})()`)(), away.toString());
    await expect(page.locator(TOAST)).toHaveCount(0, { timeout: 6_000 });
    await page.evaluate((f) => new Function(`return (${f})()`)(), back.toString());
    await page.waitForTimeout(300);
    expect(await closings(page)).toEqual([]);
  });

test("a toast whose time runs out on the lock screen goes at once", async ({ page }) => {
  await openPhone(page);
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }));
  await page.getByTestId("lock-screen").waitFor();
  // A link the app cannot open: the shell's toast, which shows while locked.
  await page.evaluate(() => window.__dwFixture!.deliverLinks([{ kind: "rejected", reason: { kind: "notALink" } }]));
  await page.locator(TOAST).waitFor();
  await watchClosing(page, TOAST);
  await expect(page.locator(TOAST)).toHaveCount(0, { timeout: 6_000 });
  await page.waitForTimeout(300);
  expect(await closings(page)).toEqual([]);
});

test("a toast whose time runs out under a sheet opened since goes at once", async ({ page }) => {
  await paymentToast(page);
  await page.getByTestId("tab-money").tap();
  await expect(page.locator('.sheet-scrim > [data-testid="money-sheet"]')).toHaveCount(1);
  await watchClosing(page, TOAST);
  await expect(page.locator(TOAST)).toHaveCount(0, { timeout: 6_000 });
  await page.waitForTimeout(300);
  expect(await closings(page)).toEqual([]);
});

test("after an away and a front in one go, a toast that runs out fades again, with no tap in between", async ({ page }) => {
  await openPhone(page);
  await settle(page);
  await watchClosing(page, TOAST);
  // The shell's away and front in one task, then a payment with no pointer down: nothing marks the return
  // but the front itself.
  await page.evaluate(() => {
    window.__dwFixture!.shellEvent({ kind: "presence", state: "away" });
    window.__dwFixture!.shellEvent({ kind: "presence", state: "front" });
  });
  await receive(page);
  await page.locator(TOAST).waitFor();
  await expect.poll(async () => (await closings(page)).length, { timeout: 6_000 }).toBe(1);
});

const SORT = '[data-testid="contacts-sort"]';
const SORT_LIST = '[data-testid="contacts-sort-menu"]';

/** Contacts with its Sort list open (four values, so a dropdown, not a sheet). */
async function openSort(page: Page) {
  await openPhone(page, "dashpay-registered");
  await tab(page, "contacts");
  await page.locator(SORT).waitFor();
  await navDone(page);
  await settle(page);
  // How the list starts, seen as it is put in the page.
  await page.evaluate((sel) => {
    const w = window as unknown as { __opened: string[] };
    w.__opened = [];
    new MutationObserver((records) => {
      for (const r of records)
        for (const n of r.addedNodes) if (n instanceof Element && n.matches(sel)) w.__opened.push(...n.getAnimations().map((a) => (a as CSSAnimation).animationName));
    }).observe(document.body, { childList: true, subtree: true });
  }, SORT_LIST);
  await page.locator(SORT).tap();
  await page.locator(SORT_LIST).waitFor();
  await settle(page);
}

/** Holds the reveal of the list `sel` at `ms`, from the frame it is put in the page. */
function holdRevealAt(page: Page, sel: string, ms: number) {
  return page.evaluate(
    ({ sel, ms }) => {
      const w = window as unknown as { __holdReveal?: MutationObserver };
      w.__holdReveal?.disconnect();
      w.__holdReveal = new MutationObserver(() => {
        const list = document.querySelector(sel);
        if (list) for (const a of list.getAnimations({ subtree: true })) { a.pause(); a.currentTime = ms; }
      });
      w.__holdReveal.observe(document.body, { childList: true, subtree: true });
    },
    { sel, ms },
  );
}

/** Lets a reveal held by `holdRevealAt` run to its end. */
const endReveal = (page: Page, sel: string) =>
  page.evaluate((sel) => {
    (window as unknown as { __holdReveal?: MutationObserver }).__holdReveal?.disconnect();
    document.querySelector(sel)?.getAnimations({ subtree: true }).forEach((a) => a.finish());
  }, sel);

/** Points of a grid over the list's box that a tap would not take to the row there (or to the list, between rows). */
const missed = (page: Page, sel: string) =>
  page.locator(sel).evaluate((l) => {
    const box = l.getBoundingClientRect();
    const rows = [...l.querySelectorAll('[role="option"], [role="menuitem"]')];
    const out: string[] = [];
    for (let i = 0; i < 6; i++)
      for (let j = 0; j < 12; j++) {
        const x = box.left + 8 + ((box.width - 16) * i) / 5;
        const y = box.top + 8 + ((box.height - 16) * j) / 11;
        const hit = document.elementFromPoint(x, y);
        const row = rows.find((r) => {
          const b = r.getBoundingClientRect();
          return x > b.left && x < b.right && y > b.top && y < b.bottom;
        });
        if (!(row ? row.contains(hit) : l.contains(hit))) out.push(`${Math.round(x)},${Math.round(y)} → ${hit?.getAttribute("data-testid") ?? hit?.className ?? "nothing"}`);
      }
    return out;
  });

/** Transfer at 360 × 640 with text at 1.3 and the OS's insets, its sheet at rest. */
async function openTransfer(page: Page, info: { project: { name: string } }, mixing = false) {
  const ios = !info.project.name.startsWith("android");
  await page.setViewportSize({ width: 360, height: 640 });
  await openPhone(page, "funded", "light", `&textScale=1.3${ios ? "&safeTop=47&safeBottom=34" : "&safeTop=24&safeBottom=16"}${mixing ? "&coinjoin=on" : ""}`, ios ? "ios" : "android");
  // Mixing is in the To list after the wallet asked for CoinJoin and its setting is enabled.
  if (mixing) await enableCoinJoin(page);
  await page.getByTestId("shortcut-transfer").tap();
  await page.getByTestId("amount-keypad").waitFor();
  await settle(page);
}

const PICKER = '[data-testid="transfer-picker"]';

test("a dropdown's whole box takes a tap from its first frame; only its paint is revealed, from its trigger's edge", async ({ page }, info) => {
  await openTransfer(page, info);
  for (const ms of [0, 15, 30, 75]) {
    await holdRevealAt(page, PICKER, ms);
    await page.getByTestId("transfer-from").tap();
    await page.locator(PICKER).waitFor();
    const shown = await page.locator(PICKER).evaluate((l) => {
      const rows = l.querySelector(".dropdown-rows")!;
      return { panel: l.getAnimations().map((a) => (a as CSSAnimation).animationName), rows: rows.getAnimations().map((a) => (a as CSSAnimation).animationName), size: getComputedStyle(rows).maskSize, at: getComputedStyle(rows).maskPosition, clip: getComputedStyle(l).clipPath, mask: getComputedStyle(l).maskImage };
    });
    // The panel only fades: nothing of it, its ring or its shadow, is masked or clipped.
    expect(shown.panel).toEqual(["compact-dropdown-in"]);
    expect([shown.clip, shown.mask]).toEqual(["none", "none"]);
    // Hanging below its trigger, its rows are uncovered downward from their top edge.
    expect(shown.rows).toEqual(["compact-dropdown-rows-in"]);
    expect(shown.at).toMatch(/^0(px|%) 0(px|%)$/);
    if (ms === 0) expect(shown.size).toMatch(/^100% 0(px|%)?$/);
    expect(await missed(page, PICKER), `taps at ${ms} ms`).toEqual([]);
    await endReveal(page, PICKER);
    await page.keyboard.press("Escape");
    await page.locator(PICKER).waitFor({ state: "detached" });
    await settle(page);
  }
});

test("a tap on a dropdown's row as it closes does nothing", async ({ page }) => {
  await openSort(page);
  const row = (await page.getByTestId("contacts-sort-username").boundingBox())!;
  await holdExit(page);
  await page.keyboard.press("Escape");
  await expect(page.locator(`${SORT_LIST}[data-closing]`)).toHaveCount(1);
  await page.touchscreen.tap(row.x + row.width / 2, row.y + row.height / 2);
  await expect(page.locator(SORT)).not.toHaveAttribute("data-value", "username");
});

test("a dropdown that opens upward is revealed from its trigger's edge too, its whole box taking a tap from its first frame", async ({ page }) => {
  // A transaction's tax category sits near the foot of its sheet: its list opens over the trigger.
  const TAX = '[data-testid="tx-tax-select-menu"]';
  await openPhone(page);
  await openActivity(page);
  await settle(page);
  await page.locator("[data-txid]").first().tap();
  await page.getByTestId("tx-detail-facts").waitFor();
  await settle(page);
  for (const ms of [0, 15, 30, 75]) {
    await holdRevealAt(page, TAX, ms);
    await page.getByTestId("tx-tax-select").tap();
    const list = page.locator(TAX);
    await list.waitFor();
    await expect(list).toHaveAttribute("data-placement", "above");
    const shown = await list.evaluate((l) => ({ name: (l.getAnimations()[0] as CSSAnimation | undefined)?.animationName, at: getComputedStyle(l.querySelector(".dropdown-rows")!).maskPosition }));
    expect(shown.name).toBe("compact-dropdown-in");
    // Over its trigger, its rows are uncovered upward from their bottom edge.
    expect(shown.at).toMatch(/^0(px|%) 100%$/);
    expect(await missed(page, TAX), `taps at ${ms} ms`).toEqual([]);
    await endReveal(page, TAX);
    await page.keyboard.press("Escape");
    await list.waitFor({ state: "detached" });
    await settle(page);
  }
});

/** Records the list `sel` in every painted frame from now (read after layout, before paint): its box, or null
 * where none is drawn; `__at` marks the frame the user's act (a tap, a key) came before. */
const watchPaint = (page: Page, sel: string, events = ["click", "keydown"]) =>
  page.evaluate(([sel, events]) => {
    const w = window as unknown as { __painted: (number[] | null)[]; __at: number | null };
    w.__painted = [];
    w.__at = null;
    const mark = () => void (w.__at ??= w.__painted.length);
    for (const e of events) document.addEventListener(e, mark, { capture: true, once: true });
    const ro = new ResizeObserver((entries) => {
      for (const e of entries) {
        ro.unobserve(e.target);
        e.target.remove();
      }
      const l = document.querySelector(sel);
      const cs = l && getComputedStyle(l);
      const r = l?.getBoundingClientRect();
      w.__painted.push(!l || !cs || !r || cs.visibility === "hidden" || Number(cs.opacity) === 0 ? null : [Math.round(r.left), Math.round(r.top), Math.round(r.width), Math.round(r.height)]);
    });
    let n = 0;
    const tick = () => {
      const probe = document.createElement("i");
      probe.style.cssText = "position:fixed;width:1px;height:1px;pointer-events:none";
      document.body.append(probe);
      ro.observe(probe);
      if (++n < 15) requestAnimationFrame(tick);
    };
    requestAnimationFrame(tick);
  }, [sel, events] as [string, string[]]);
const painted = async (page: Page) => {
  await page.waitForFunction(() => (window as unknown as { __painted: unknown[] }).__painted.length >= 15, null, { timeout: 30_000 });
  return page.evaluate(() => {
    const w = window as unknown as { __painted: (number[] | null)[]; __at: number };
    return { before: w.__painted[w.__at - 1], after: w.__painted.slice(w.__at) };
  });
};

for (const [what, trigger, option] of [
  ["From → Shielded", "transfer-from", "transfer-picker-shielded"],
  ["To → Mixing", "transfer-to", "transfer-picker-mixing"],
  ["To → Platform", "transfer-to", "transfer-picker-platform"],
] as const)
  test(`a pick removes the list in the frame it applies, as main does: Transfer ${what}`, async ({ page }) => {
    // A loaded WebKit draws frames slowly: the frames watched take their time.
    test.setTimeout(60_000);
    await openPhone(page, "funded", "light", option === "transfer-picker-mixing" ? "&coinjoin=on" : "");
    if (option === "transfer-picker-mixing") await enableCoinJoin(page);
    await page.getByTestId("shortcut-transfer").tap();
    await page.getByTestId("amount-keypad").waitFor();
    await settle(page);
    await watchClosing(page, PICKER);
    await page.getByTestId(trigger).tap();
    await page.getByTestId(option).waitFor();
    await settle(page);
    await watchPaint(page, PICKER);
    await page.getByTestId(option).tap();
    const { after } = await painted(page);
    expect(after.filter(Boolean), "frames that drew the list after the pick").toEqual([]);
    expect(await closings(page)).toEqual([]);
  });

test("a pick removes the list in the frame it applies, the tax category too; a dismissed list is drawn only at its open box", async ({ page }) => {
  test.setTimeout(60_000);
  const TAX = '[data-testid="tx-tax-select-menu"]';
  await openPhone(page);
  await openActivity(page);
  await settle(page);
  await page.locator("[data-txid]").first().tap();
  await page.getByTestId("tx-detail-facts").waitFor();
  await settle(page);
  await page.getByTestId("tx-tax-select").tap();
  await page.locator(TAX).waitFor();
  await settle(page);
  const open = await page.locator(TAX).evaluate((l) => { const r = l.getBoundingClientRect(); return [Math.round(r.left), Math.round(r.top), Math.round(r.width), Math.round(r.height)]; });
  await watchPaint(page, TAX);
  await page.keyboard.press("Escape");
  const dismissed = await painted(page);
  expect(dismissed.after.filter((f) => f !== null && JSON.stringify(f) !== JSON.stringify(open)), "frames drawn away from its open box").toEqual([]);
  await page.locator(TAX).waitFor({ state: "detached" });
  await settle(page);
  await page.getByTestId("tx-tax-select").tap();
  await page.locator(TAX).waitFor();
  await settle(page);
  await watchPaint(page, TAX);
  await page.getByRole("option", { name: "Transfer out" }).tap();
  expect((await painted(page)).after.filter(Boolean)).toEqual([]);
});

test("one list at a time: a list still closing goes as another opens; its rows are not found by test id or role", async ({ page }, info) => {
  await openTransfer(page, info, true);
  await holdExit(page);
  await page.getByTestId("transfer-from").tap();
  await page.getByTestId("transfer-picker-shielded").waitFor();
  await settle(page);
  await page.keyboard.press("Escape");
  await expect(page.locator(`${PICKER}[data-closing]`)).toHaveCount(1);
  await expect(page.getByTestId("transfer-picker-shielded")).toHaveCount(0);
  await expect(page.getByRole("listbox")).toHaveCount(0);
  await expect(page.getByRole("option")).toHaveCount(0);
  await page.getByTestId("transfer-to").tap();
  await expect(page.locator(PICKER)).toHaveCount(1);
  expect(await page.evaluate(() => document.querySelectorAll("[data-closing]").length)).toBe(0);
  await expect(page.getByRole("listbox")).toHaveCount(1);
  await expect(page.getByTestId("transfer-picker-mixing")).toHaveCount(1);
  await page.keyboard.press("Escape");
  await endExit(page);
  await expect(page.locator(PICKER)).toHaveCount(0);
  // Picked in one, then at once in the other, as main's specs do: one list, its rows found once.
  await page.getByTestId("transfer-from").tap();
  await page.getByTestId("transfer-picker-shielded").tap();
  await page.getByTestId("transfer-to").tap();
  await expect(page.getByRole("listbox")).toHaveCount(1);
  await page.getByTestId("transfer-picker-core").tap();
  await expect(page.getByTestId("transfer-to")).toHaveAttribute("data-pool", "core");
});

test("Transfer's swap and Max stay out of sight until its list has closed", async ({ page }) => {
  await openPhone(page, "funded");
  await page.getByTestId("shortcut-transfer").tap();
  await page.getByTestId("amount-keypad").waitFor();
  await settle(page);
  const shown = () => page.evaluate(() => [".transfer-swap", ".ph-amount-max"].map((sel) => `${sel} ${getComputedStyle(document.querySelector(sel)!).visibility}`));
  const rest = await shown();
  expect(rest).toEqual([".transfer-swap visible", ".ph-amount-max visible"]);
  await page.getByTestId("transfer-from").tap();
  await page.locator(PICKER).waitFor();
  await settle(page);
  expect(await shown()).toEqual([".transfer-swap hidden", ".ph-amount-max hidden"]);
  await holdExit(page);
  await page.keyboard.press("Escape");
  await expect(page.locator(`${PICKER}[data-closing]`)).toHaveCount(1);
  expect(await shown()).toEqual([".transfer-swap hidden", ".ph-amount-max hidden"]);
  await endExit(page);
  await expect(page.locator(PICKER)).toHaveCount(0);
  expect(await shown()).toEqual(rest);
});

test("a dropdown's pick applies at the tap and the list goes in that frame; nothing under it moves", async ({ page }) => {
  await openSort(page);
  const rows = page.locator('[data-testid="contacts-group-contacts"] [data-testid="contact-row"]');
  const before = await rows.evaluateAll((els) => els.map((e) => Math.round(e.getBoundingClientRect().top)));
  await watchClosing(page, SORT_LIST);
  await page.getByTestId("contacts-sort-username").tap();
  await expect(page.locator(SORT_LIST)).toHaveCount(0);
  await expect(page.locator(SORT)).toHaveAttribute("data-value", "username");
  await expect(page.locator(SORT)).toBeFocused();
  expect(await closings(page)).toEqual([]);
  await settle(page);
  const after = await rows.evaluateAll((els) => els.map((e) => Math.round(e.getBoundingClientRect().top)));
  // The rows may reorder (the sort changed), but the list's place on the page does not move.
  expect(Math.min(...after)).toBe(Math.min(...before));
});

for (const [how, dismiss] of Object.entries({
  Escape: (page: Page) => page.keyboard.press("Escape"),
  "a tap on its trigger": (page: Page) => page.locator(SORT).tap(),
}))
  test(`a dropdown dismissed by ${how} closes in place, inert, held at its box; focus on its trigger at once`, async ({ page }) => {
    await openSort(page);
    const rows = page.locator('[data-testid="contacts-group-contacts"] [data-testid="contact-row"]');
    const tops = () => rows.evaluateAll((els) => els.map((e) => Math.round(e.getBoundingClientRect().top)));
    const box = () => page.locator(SORT_LIST).evaluate((l) => { const r = l.getBoundingClientRect(); return [r.top, r.left, r.width, r.height]; });
    const before = await tops();
    const open = await box();
    await watchClosing(page, SORT_LIST);
    await holdExit(page);
    await dismiss(page);
    await expect(page.locator(`${SORT_LIST}[data-closing]`)).toHaveCount(1);
    await expect(page.locator(SORT)).toBeFocused();
    const [first] = await closings(page);
    expect(first.inert).toBe(true);
    expect(first.animations).toContain("compact-dropdown-out");
    expect(await box()).toEqual(open);
    expect(await tops()).toEqual(before);
    await endExit(page);
    await expect(page.locator(SORT_LIST)).toHaveCount(0);
    const [done] = await closings(page);
    expect(done.gone).not.toBeNull();
    expect(await tops()).toEqual(before);
  });

test("a dropdown whose trigger goes away goes with it: a resize, a tab", async ({ page }) => {
  await openSort(page);
  await watchClosing(page, SORT_LIST);
  const vp = page.viewportSize()!;
  await page.setViewportSize({ width: vp.width, height: vp.height - 40 });
  await expect(page.locator(SORT_LIST)).toHaveCount(0);
  expect(await closings(page)).toEqual([]);
  await page.setViewportSize(vp);
  // Closed by a pick, held, then another tab: the page and its list leave together.
  await page.locator(SORT).tap();
  await page.locator(SORT_LIST).waitFor();
  await settle(page);
  await holdExit(page);
  await page.keyboard.press("Escape");
  await expect(page.locator(`${SORT_LIST}[data-closing]`)).toHaveCount(1);
  await tab(page, "home");
  await expect(page.locator(SORT_LIST)).toHaveCount(0);
});

for (const [how, leave] of Object.entries({
  "the wallet locks": async (page: Page) => {
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }));
    await page.getByTestId("lock-screen").waitFor();
  },
  "the app is left": (page: Page) => page.evaluate(() => void window.dispatchEvent(new Event("pagehide"))),
}))
  test(`a dropdown closing as ${how} goes at once`, async ({ page }) => {
    await openSort(page);
    await holdExit(page);
    await page.keyboard.press("Escape");
    await expect(page.locator(`${SORT_LIST}[data-closing]`)).toHaveCount(1);
    await leave(page);
    expect(await page.evaluate(() => document.querySelectorAll("[data-closing]").length)).toBe(0);
    await expect(page.locator(SORT_LIST)).toHaveCount(0);
  });

test("a sheet that fits itself comes to rest where it would with a dismissed list gone at once", async ({ page }, info) => {
  // Transfer at 1.3 fits itself to its content; with its To list dismissed it must end where main's does, which
  // reduced motion shows (the list goes in one frame there).
  const rest = async () => {
    await openTransfer(page, info, true);
    await page.getByTestId("transfer-to").tap();
    await page.getByTestId("transfer-picker-mixing").waitFor();
    await settle(page);
    await page.keyboard.press("Escape");
    await page.locator(PICKER).waitFor({ state: "detached" });
    await settle(page);
    return page.getByTestId("transfer-to").evaluate((t) => {
      const body = t.closest(".sheet-body")!;
      const sheet = t.closest(".sheet")!.getBoundingClientRect();
      return [body.scrollHeight, Math.round(body.scrollTop), Math.round(sheet.top), Math.round(sheet.height)];
    });
  };
  const animated = await rest();
  await page.emulateMedia({ reducedMotion: "reduce" });
  expect(animated).toEqual(await rest());
});

test("a sheet closed as its dropdown's list closes takes the list with it; a sliding copy shows none", async ({ page }) => {
  await openPhone(page, "funded", "light", "&coinjoin=on");
  await enableCoinJoin(page);
  await page.getByTestId("shortcut-transfer").tap();
  await page.getByTestId("transfer-to").waitFor();
  await settle(page);
  await page.getByTestId("transfer-to").tap();
  await page.getByTestId("transfer-picker-mixing").waitFor();
  await settle(page);
  await holdExit(page);
  await page.keyboard.press("Escape");
  await expect(page.locator('[data-testid="transfer-picker"][data-closing]')).toHaveCount(1);
  await page.getByTestId("transfer-sheet").locator(".sheet-close").tap();
  await expect(page.getByTestId("transfer-sheet")).toHaveCount(0);
  expect(await page.evaluate(() => document.querySelectorAll(".dropdown-menu, [data-closing]").length)).toBe(0);
  await endExit(page);
  // No sheet that slides out holds a dropdown today: the money sheet is given a list still closing.
  await page.getByTestId("tab-money").tap();
  await page.locator('.sheet-scrim > [data-testid="money-sheet"]').waitFor();
  await settle(page);
  await page.evaluate(() => {
    const w = window as unknown as { __copies: boolean[] };
    w.__copies = [];
    const list = document.createElement("ul");
    list.className = "dropdown-menu";
    list.setAttribute("data-closing", "");
    document.querySelector('[data-testid="money-sheet"] .sheet-body')!.append(list);
    new MutationObserver((records) => {
      for (const r of records) for (const n of r.addedNodes) if (n instanceof HTMLElement && n.classList.contains("sheet-leaving")) w.__copies.push(n.querySelector("[data-closing], .dropdown-menu") !== null);
    }).observe(document.body, { childList: true, subtree: true });
  });
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("money-sheet")).toHaveCount(0);
  expect(await page.evaluate(() => (window as unknown as { __copies: boolean[] }).__copies)).toEqual([false]);
});

test("a dropdown's list closing goes at once when what it hangs from moves", async ({ page }) => {
  // A transaction's tax category in a short window: its sheet scrolls, and the tap brings the trigger into view.
  await page.setViewportSize({ width: 360, height: 420 });
  await openPhone(page);
  await openActivity(page);
  await settle(page);
  await page.locator("[data-txid]").first().tap();
  await page.getByTestId("tx-detail-facts").waitFor();
  await settle(page);
  await page.getByTestId("tx-tax-select").tap();
  const list = page.getByTestId("tx-tax-select-menu");
  await list.waitFor();
  await settle(page);
  const body = page.locator('[data-testid="tx-tax-select"]').locator("xpath=ancestor::*[contains(@class,'sheet-body')][1]");
  expect(await body.evaluate((b) => b.scrollTop)).toBeGreaterThan(40);
  await holdExit(page);
  await page.keyboard.press("Escape");
  await expect(page.locator('[data-testid="tx-tax-select-menu"][data-closing]')).toHaveCount(1);
  // Still, it stays.
  await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
  await expect(page.locator('[data-testid="tx-tax-select-menu"][data-closing]')).toHaveCount(1);
  await watchPaint(page, '[data-testid="tx-tax-select-menu"]', ["scroll"]);
  await body.evaluate((b) => void (b.scrollTop -= 10));
  await expect(list).toHaveCount(0);
  // Not drawn in the frame that sees its trigger move.
  const { after } = await painted(page);
  expect(after[0]).toBeNull();
});

test("a dropdown's list goes at once when the keyboard comes up or goes down as it closes", async ({ page }, info) => {
  const os = info.project.name.startsWith("android") ? "android" : "ios";
  await openSort(page);
  const full = page.viewportSize()!;
  const px = keyboardHeight(os, full.height);
  await holdExit(page);
  await page.keyboard.press("Escape");
  await expect(page.locator(`${SORT_LIST}[data-closing]`)).toHaveCount(1);
  await raiseKeyboard(page, os, px, full);
  await expect(page.locator(SORT_LIST)).toHaveCount(0);
  await endExit(page);
  await page.locator(SORT).tap();
  await page.locator(SORT_LIST).waitFor();
  await settle(page);
  await holdExit(page);
  await page.keyboard.press("Escape");
  await expect(page.locator(`${SORT_LIST}[data-closing]`)).toHaveCount(1);
  await raiseKeyboard(page, os, 0, full);
  await expect(page.locator(SORT_LIST)).toHaveCount(0);
});

test("a dropdown closing as a sheet opens gives way to it", async ({ page }) => {
  await openSort(page);
  await holdExit(page);
  await page.keyboard.press("Escape");
  await expect(page.locator(`${SORT_LIST}[data-closing]`)).toHaveCount(1);
  await page.evaluate(() => document.querySelector<HTMLElement>('[data-testid="tab-money"]')!.click());
  await page.locator('.sheet-scrim > [data-testid="money-sheet"]').waitFor();
  expect(await page.evaluate(() => document.querySelectorAll("[data-closing]").length)).toBe(0);
});

test("with reduced motion a dropdown opens and closes at once", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await openSort(page);
  expect(await page.locator(SORT_LIST).evaluate((l) => l.getAnimations().length)).toBe(0);
  await watchClosing(page, SORT_LIST);
  await page.keyboard.press("Escape");
  await expect(page.locator(SORT_LIST)).toHaveCount(0);
  await page.waitForTimeout(300);
  expect(await closings(page)).toEqual([]);
});

test("in a window a dropdown closes in one frame, as before", async ({ page }) => {
  await openSort(page);
  await page.keyboard.press("Escape");
  await page.setViewportSize({ width: 1280, height: 800 });
  await expect(page.locator("html")).not.toHaveAttribute("data-layout", "compact");
  await page.locator(SORT).click();
  await page.locator(SORT_LIST).waitFor();
  expect(await page.locator(SORT_LIST).evaluate((l) => l.getAnimations().map((a) => (a as CSSAnimation).animationName))).not.toContain("compact-dropdown-in");
  await watchClosing(page, SORT_LIST);
  await page.getByTestId("contacts-sort-username").click();
  await expect(page.locator(SORT_LIST)).toHaveCount(0);
  await page.waitForTimeout(300);
  expect(await closings(page)).toEqual([]);
});

test("a dropdown inside a sheet that holds a secret closes in one frame, as that sheet does", async ({ page }) => {
  // Transfer's To list, in its sheet; no sheet with a short list holds a secret today, so this one is given a
  // passphrase field.
  await openPhone(page, "funded");
  await page.getByTestId("shortcut-transfer").tap();
  await page.getByTestId("transfer-to").waitFor();
  await settle(page);
  await page.getByTestId("transfer-sheet").evaluate((sheet) => {
    const field = document.createElement("input");
    field.type = "password";
    sheet.append(field);
  });
  await page.getByTestId("transfer-to").tap();
  await page.getByTestId("transfer-picker-platform").waitFor();
  await settle(page);
  await watchClosing(page, '[data-testid="transfer-picker"]');
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("transfer-picker")).toHaveCount(0);
  await page.waitForTimeout(300);
  expect(await closings(page)).toEqual([]);
});
