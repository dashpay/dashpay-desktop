import { expect, test, type Page } from "./base";
import { confirmSend, fromMore, giftSignInOnPhone, leaveAndReturn, openGiftOnPhone, openPhone, settle } from "./phone";
import { noShielded } from "./fixtureCoins";
import { sendFromDash } from "../helpers";

// Send's result on a phone opens in its review's place (components/sheetMorph.ts): it starts at the review's
// top, no slide in from the bottom, and travels to its own height in 200 ms while what it says fades in. Its
// primary button never moves on the way, the review is gone in the frame the result opens (no copy of it is
// kept), and a lock, leaving the app or the keyboard ends the travel at the result's own height.

const ADDRESS = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";
type Broadcast = "ok" | "unknown" | "rejected";
type Frame = { before: number; result: { top: number; h: number; primary: number | null } | null; sheets: number; leaving: number; morph: boolean };

type Place = { top: number; h: number; send: number | null };

/** The sheet's place now: its top, height and Send's top (none on a PIN pad review). */
const placeOf = (page: Page, testId: string) => page.evaluate((testId) => {
  const s = document.querySelector<HTMLElement>(`[data-testid="${testId}"]`)!.getBoundingClientRect();
  const send = document.querySelector<HTMLElement>('[data-testid="pay-confirm-send"]')?.getBoundingClientRect();
  return { top: s.top, h: s.height, send: send ? send.top : null };
}, testId);

async function review(page: Page, size: { width: number; height: number; scale?: string }, route: "address" | "request", broadcast: Broadcast, unlock = ""): Promise<Place> {
  await page.setViewportSize({ width: size.width, height: size.height });
  await openPhone(page, "funded", "light", `${size.scale ? `&textScale=${size.scale}` : ""}${unlock ? `&unlock=${unlock}` : ""}`);
  await page.addStyleTag({ content: "*{caret-color:transparent}" });
  if (route === "address") {
    await page.getByTestId("shortcut-send").tap();
    await page.getByTestId("pay-address").fill(ADDRESS);
    await page.getByTestId("compact-title").tap();
    await sendFromDash(page);
    await page.getByTestId("pay-amount").tap();
    for (const k of "0.1") await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
    await page.getByTestId("pay-continue").tap();
  } else {
    await noShielded(page);
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "openUri" }));
    await page.getByTestId("open-uri-input").fill(`dash:${ADDRESS}?amount=0.3&r=https://shop.example/pr/1042`);
    await page.getByTestId("open-uri-open").tap();
    await page.getByTestId("pay-request-review").tap();
  }
  if (unlock.startsWith("pin")) await expect(page.getByTestId("pay-confirm-pin-key-1")).toBeEnabled({ timeout: 15_000 });
  else await expect(page.getByTestId("pay-confirm-send")).toBeEnabled({ timeout: 15_000 });
  await settle(page);
  await page.evaluate((b) => void (window.__dwFixture!.world.send.broadcast = b), broadcast);
  return placeOf(page, "pay-confirm");
}

/** Records every painted frame from now: read after the frame is drawn (a task after its rAF). */
async function record(page: Page) {
  await page.evaluate(() => {
    const frames: Frame[] = [];
    const w = window as unknown as { __frames: Frame[] };
    w.__frames = frames;
    const read = () => {
      const result = document.querySelector<HTMLElement>('[data-testid="pay-result"]');
      const box = result?.getBoundingClientRect();
      const primary = result?.querySelector<HTMLElement>(".dash-button-filledBlue")?.getBoundingClientRect().top ?? null;
      frames.push({
        before: document.querySelectorAll('[data-testid="pay-confirm"], [data-testid="pay-confirm-send"], [data-testid="pay-sending"]').length,
        result: box ? { top: box.top, h: box.height, primary } : null,
        sheets: document.querySelectorAll(".sheet").length,
        leaving: document.querySelectorAll(".sheet-leaving").length,
        morph: !!result?.hasAttribute("data-morph"),
      });
    };
    const tick = () => {
      setTimeout(read, 0);
      requestAnimationFrame(tick);
    };
    requestAnimationFrame(tick);
  });
}

const frames = (page: Page) => page.evaluate(() => (window as unknown as { __frames: Frame[] }).__frames);

/** Holds the result's travel at `at` ms once it starts, for a state on the way. */
async function holdTravel(page: Page, at = 100) {
  await page.evaluate((at) => {
    new MutationObserver((_, seen) => {
      const panel = document.querySelector<HTMLElement>('[data-testid="pay-result"][data-morph]');
      if (!panel) return;
      seen.disconnect();
      for (const a of panel.getAnimations({ subtree: true }).filter((a) => !("animationName" in a) && !("transitionProperty" in a))) {
        a.pause();
        a.currentTime = at;
      }
    }).observe(document.body, { subtree: true, attributes: true, attributeFilter: ["data-morph"] });
  }, at);
}

const traveling = (page: Page) => page.evaluate(() => {
  const panel = document.querySelector<HTMLElement>('[data-testid="pay-result"]');
  return panel ? { morph: panel.hasAttribute("data-morph"), animations: panel.getAnimations({ subtree: true }).filter((a) => !("animationName" in a) && !("transitionProperty" in a) && a.playState !== "finished").length } : null;
});

/** Lets a held travel run on to its end. */
const resume = (page: Page) => page.evaluate(() => {
  const panel = document.querySelector<HTMLElement>('[data-testid="pay-result"]');
  for (const a of panel?.getAnimations({ subtree: true }).filter((a) => !("animationName" in a) && !("transitionProperty" in a)) ?? []) a.play();
});

/** However its travel ended, the result is armed: no `data-morph` left, and Done closes it. */
async function expectDoneWorks(page: Page) {
  const result = page.getByTestId("pay-result");
  await expect(result).toBeVisible();
  await expect(result).not.toHaveAttribute("data-morph");
  await expect(result).not.toHaveAttribute("data-unarmed");
  await page.getByTestId("pay-result-close").tap();
  await expect(result).toHaveCount(0);
}

const broadcasts = (page: Page) => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "draft_broadcast").length);

/** The result as it settles by itself, without a travel: its height and primary top. */
const own = (page: Page) => page.evaluate(() => {
  const panel = document.querySelector<HTMLElement>('[data-testid="pay-result"]')!;
  return { top: panel.getBoundingClientRect().top, h: panel.getBoundingClientRect().height, primary: panel.querySelector<HTMLElement>(".dash-button-filledBlue")!.getBoundingClientRect().top, style: panel.getAttribute("style") };
});

test.beforeEach(async ({ page }) => {
  // The travel is measured once, at the swap: one height animation, never one per resize.
  await page.addInitScript(() => {
    const w = window as unknown as { __heights: number; __from: string | null };
    w.__heights = 0;
    w.__from = null;
    const animate = Element.prototype.animate;
    Element.prototype.animate = function (keyframes, options) {
      if (this instanceof HTMLElement && this.dataset.testid === "pay-result" && Array.isArray(keyframes) && keyframes.some((k) => "height" in k)) {
        w.__heights++;
        w.__from = String(keyframes[0].height);
      }
      return animate.call(this, keyframes, options);
    };
  });
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  page.on("console", (m) => m.type() === "error" && /ResizeObserver/.test(m.text()) && errors.push(m.text()));
  (page as unknown as { __errors: string[] }).__errors = errors;
});

test.afterEach(async ({ page }) => {
  expect((page as unknown as { __errors: string[] }).__errors).toEqual([]);
});

const CASES: { name: string; size: { width: number; height: number; scale?: string }; route: "address" | "request"; broadcast: Broadcast }[] = [
  { name: "sent, 390×844", size: { width: 390, height: 844 }, route: "address", broadcast: "ok" },
  { name: "not sent, 390×844", size: { width: 390, height: 844 }, route: "address", broadcast: "rejected" },
  { name: "sent from a payment request at its cap, 360×640 ×1.3", size: { width: 360, height: 640, scale: "1.3" }, route: "request", broadcast: "ok" },
  { name: "unknown (taller), 390×844", size: { width: 390, height: 844 }, route: "address", broadcast: "unknown" },
  { name: "unknown (taller) to the screen's height, 360×640 ×1.3", size: { width: 360, height: 640, scale: "1.3" }, route: "address", broadcast: "unknown" },
];

/** The result's frames since `record`: it opened in `at` (the sheet it replaced) and travelled to its own
 * height, its top one way only and its primary still, with never a second sheet or a copy drawn. */
async function expectTravel(page: Page, at: Place, own_primary_is_send: boolean) {
  await expect(page.getByTestId("pay-result")).toBeVisible();
  await settle(page);
  await page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))));
  const end = await own(page);
  const all = await frames(page);
  const shown = all.filter((f) => f.result);
  expect(shown.length, "frames with the result").toBeGreaterThan(1);
  // Never two sheets, nor a copy of the one it replaced, in any frame; that one is gone in the result's first.
  expect(all.filter((f) => f.sheets > 1 || f.leaving > 0)).toEqual([]);
  expect(shown.filter((f) => f.before > 0)).toEqual([]);
  // It starts at that sheet's top, no slide in from the bottom: from its height, every frame between its top
  // and the result's own (a loaded WebKit can draw its first frame late).
  const from = await page.evaluate(() => (window as unknown as { __from: string | null }).__from);
  expect(parseFloat(from ?? ""), "the travel's first height").toBeCloseTo(at.h, 0);
  const tops = shown.map((f) => f.result!.top);
  const [lo, hi] = [Math.min(at.top, end.top) - 0.5, Math.max(at.top, end.top) + 0.5];
  expect(tops.filter((t) => t < lo || t > hi), "tops outside the travel").toEqual([]);
  // Its top moves one way only, its primary not at all, and it ends at its own height.
  const dir = Math.sign(end.top - at.top);
  expect(tops.slice(1).filter((t, i) => (t - tops[i]) * dir < -0.5), "tops against the travel").toEqual([]);
  expect([...new Set(shown.map((f) => f.result!.primary))], "primary top per frame").toEqual([end.primary]);
  expect(shown.at(-1)!.result!.h).toBeCloseTo(end.h, 0);
  if (own_primary_is_send) expect(Math.abs(end.primary - at.send!), "primary vs the review's Send").toBeLessThanOrEqual(0.5);
  expect(end.style ?? "").toBe("");
  expect(await traveling(page)).toEqual({ morph: false, animations: 0 });
  expect(await page.evaluate(() => (window as unknown as { __heights: number }).__heights)).toBe(1);
}

for (const c of CASES)
  test(`${c.name}: the result opens in the review's place and travels to its own height, its primary still`, async ({ page }) => {
    const at = await review(page, c.size, c.route, c.broadcast);
    await record(page);
    await confirmSend(page);
    await expectTravel(page, at, c.broadcast !== "unknown");
  });

test("from a PIN pad review, the result opens in its place and travels to its own height", async ({ page }) => {
  const at = await review(page, { width: 390, height: 844 }, "address", "ok", "pin-nobio");
  await record(page);
  await confirmSend(page);
  await expectTravel(page, at, false);
});

test("unlocked while the payment is sending, the result opens in the Sending sheet's place", async ({ page }) => {
  await review(page, { width: 390, height: 844 }, "address", "ok");
  await page.evaluate(() => void ((window as unknown as { __release: () => void }).__release = window.__dwFixture!.hold("draft_broadcast" as never)));
  await confirmSend(page);
  await expect.poll(() => page.evaluate(() => window.__dwFixture!.calls.includes("draft_broadcast"))).toBe(true);
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }));
  await page.getByTestId("lock-screen").waitFor();
  await leaveAndReturn(page);
  await expect(page.getByTestId("lock-screen")).toHaveCount(0, { timeout: 15_000 });
  await expect(page.getByTestId("pay-sending")).toBeVisible();
  // It opened after the lock and slid in as any sheet does. (Why no place is left for it, a lock's drop and the
  // place's 100 ms, is pinned by components/sheetMorph.test.ts, not here.)
  expect(await page.evaluate(() => document.querySelector('[data-testid="pay-sending"]')!.parentElement!.hasAttribute("data-taking-place"))).toBe(false);
  await settle(page);
  const at = await placeOf(page, "pay-sending");
  await record(page);
  await page.evaluate(() => (window as unknown as { __release: () => void }).__release());
  await expectTravel(page, at, false);
});

test("under reduced motion the result is at its own height in its first frame, with no slide", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await review(page, { width: 390, height: 844 }, "address", "ok");
  await record(page);
  await confirmSend(page);
  await expect(page.getByTestId("pay-result")).toBeVisible();
  await settle(page);
  const end = await own(page);
  const shown = (await frames(page)).filter((f) => f.result);
  expect(shown.map((f) => [f.result!.top, f.result!.h, f.morph])).toEqual(shown.map(() => [end.top, end.h, false]));
  expect(await page.evaluate(() => (window as unknown as { __heights: number }).__heights)).toBe(0);
  await expectDoneWorks(page);
});

test("Done takes no press while the result travels; once it lands, it closes the result", async ({ page }) => {
  await review(page, { width: 390, height: 844 }, "address", "ok");
  await holdTravel(page);
  await confirmSend(page);
  const result = page.getByTestId("pay-result");
  await expect(result).toHaveAttribute("data-morph", /.+/);
  const done = (await page.getByTestId("pay-result-close").boundingBox())!;
  await page.touchscreen.tap(done.x + done.width / 2, done.y + done.height / 2);
  await page.evaluate(() => new Promise((d) => requestAnimationFrame(() => requestAnimationFrame(d))));
  await expect(result).toHaveAttribute("data-morph", /.+/);
  await resume(page);
  await expectDoneWorks(page);
  await expect(page.getByTestId("page-pay")).toHaveCount(0);
});

test("Enter and Space on the result's focused button press nothing while it travels, and do once it lands", async ({ page }) => {
  await review(page, { width: 390, height: 844 }, "address", "ok");
  await holdTravel(page);
  await confirmSend(page);
  const result = page.getByTestId("pay-result");
  await expect(result).toHaveAttribute("data-morph", /.+/);
  await expect(page.getByTestId("pay-result-close")).toBeFocused();
  await page.keyboard.press("Enter");
  await page.keyboard.press(" ");
  await page.evaluate(() => new Promise((d) => requestAnimationFrame(() => requestAnimationFrame(d))));
  await expect(result).toHaveAttribute("data-morph", /.+/);
  await resume(page);
  await expect(result).not.toHaveAttribute("data-unarmed");
  await expect(page.getByTestId("pay-result-close")).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(result).toHaveCount(0);
});

for (const broadcast of ["rejected", "unknown"] as const)
  for (const size of [{ width: 390, height: 844 }, { width: 360, height: 640, scale: "1.3" }])
    test(`${broadcast === "rejected" ? "not sent" : "unknown"}, ${size.width}×${size.height}${size.scale ? ` ×${size.scale}` : ""}: a second tap at Send's place does nothing while the result travels, and acts once it lands`, async ({ page }) => {
      await review(page, size, "address", broadcast);
      const send = (await page.getByTestId("pay-confirm-send").boundingBox())!;
      const [x, y] = [send.x + send.width / 2, send.y + send.height / 2];
      await holdTravel(page);
      await confirmSend(page);
      const result = page.getByTestId("pay-result");
      await expect(result).toHaveAttribute("data-morph", /.+/);
      const sent = await broadcasts(page);
      await page.touchscreen.tap(x, y);
      await page.evaluate(() => new Promise((d) => requestAnimationFrame(() => requestAnimationFrame(d))));
      await expect(result).toHaveAttribute("data-morph", /.+/);
      expect(await broadcasts(page), "broadcasts after a tap mid-travel").toBe(sent);
      await resume(page);
      await expect(result).not.toHaveAttribute("data-unarmed");
      const under = await page.evaluate(([x, y]) => document.elementFromPoint(x, y)?.closest<HTMLElement>("button")?.dataset.testid ?? null, [x, y]);
      expect(under, "the result's button where Send was").not.toBeNull();
      await page.touchscreen.tap(x, y);
      if (under === "pay-result-retry") await expect.poll(() => broadcasts(page)).toBe(sent + 1);
      else await expect(result).toHaveCount(0);
    });

for (const [broadcast, size, frame] of [["rejected", { width: 390, height: 844 }, 2], ["unknown", { width: 360, height: 640, scale: "1.3" }, 2], ["rejected", { width: 390, height: 844 }, 1]] as const)
  test(`${broadcast === "rejected" ? "not sent" : "unknown"} at ${size.width}×${size.height}: the keyboard going away ${frame === 1 ? "in the result's first frame" : "30 ms after the result opens"} ends its travel, but no button takes a press for 200 ms`, async ({ page }) => {
    await review(page, size, "address", broadcast);
    await page.evaluate(() => document.documentElement.style.setProperty("--keyboard-inset", "300px"));
    await page.evaluate((frame) => {
      type Seen = { t: number; morph: boolean; live: string[] };
      const w = window as unknown as { __seen: Seen[] };
      w.__seen = [];
      let t0 = 0;
      const read = () => {
        const panel = document.querySelector<HTMLElement>('[data-testid="pay-result"]');
        if (!panel) return;
        const live = [...panel.querySelectorAll<HTMLElement>("button")].filter((b) => {
          const r = b.getBoundingClientRect();
          return r.width > 0 && document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2)?.closest("button") === b;
        });
        w.__seen.push({ t: performance.now() - t0, morph: panel.hasAttribute("data-morph"), live: live.map((b) => b.dataset.testid ?? b.className) });
      };
      // Until a button takes a press: a busy WebKit can draw its next frame long after the 200 ms.
      const tick = () => {
        if (w.__seen.at(-1)?.live.length) return;
        setTimeout(read, 0);
        requestAnimationFrame(tick);
      };
      new MutationObserver((_, seen) => {
        if (!document.querySelector('[data-testid="pay-result"][data-morph]')) return;
        seen.disconnect();
        t0 = performance.now();
        tick();
        const gone = () => document.documentElement.style.removeProperty("--keyboard-inset");
        if (frame === 1) requestAnimationFrame(gone);
        else setTimeout(gone, 30);
      }).observe(document.body, { subtree: true, attributes: true, attributeFilter: ["data-morph"] });
    }, frame);
    await confirmSend(page);
    await expect(page.getByTestId("pay-result")).not.toHaveAttribute("data-unarmed");
    const frames = () => page.evaluate(() => (window as unknown as { __seen: { t: number; morph: boolean; live: string[] }[] }).__seen);
    await expect.poll(async () => (await frames()).some((f) => f.live.length > 0), "buttons taking a press once armed").toBe(true);
    const seen = await frames();
    expect(seen.filter((f) => f.t < 200 && f.live.length > 0), "buttons taking a press before 200 ms").toEqual([]);
    // It checks the guard, not the travel, only when a frame was drawn before 200 ms with the travel already ended
    // by the resize. A loaded machine can draw none (the resize's frame comes later): that run says so, not fails.
    if (!seen.some((f) => f.t < 200 && !f.morph))
      test.info().annotations.push({ type: "no check", description: "no frame before 200 ms with the travel ended: the guard was not tested apart from the travel in this run" });
  });

test("a touch that goes down while the result is new and lifts after presses nothing; a fresh touch does", async ({ page }, info) => {
  // The only test of the dropped click: a touch clicks what is under it at the lift. A mouse click whose down and
  // up land on different elements clicks neither, so the mouse test below passes without the drop.
  test.skip(info.project.name === "iphone-webkit", "a real touch sequence needs Chromium's protocol");
  await review(page, { width: 360, height: 640, scale: "1.3" }, "address", "unknown");
  const send = (await page.getByTestId("pay-confirm-send").boundingBox())!;
  const [x, y] = [send.x + send.width / 2, send.y + send.height / 2];
  const cdp = await page.context().newCDPSession(page);
  const touch = (type: "touchStart" | "touchEnd") => cdp.send("Input.dispatchTouchEvent", { type, touchPoints: type === "touchEnd" ? [] : [{ x, y }] });
  await holdTravel(page);
  await confirmSend(page);
  const result = page.getByTestId("pay-result");
  await expect(result).toHaveAttribute("data-unarmed");
  const sent = await broadcasts(page);
  await touch("touchStart");
  await resume(page);
  await expect(result).not.toHaveAttribute("data-unarmed");
  await page.waitForTimeout(50);
  await touch("touchEnd");
  await page.waitForTimeout(500);
  expect(await broadcasts(page), "broadcasts after a touch that went down while guarded").toBe(sent);
  await expect(result).toBeVisible();
  await touch("touchStart");
  await touch("touchEnd");
  await expect.poll(() => broadcasts(page)).toBe(sent + 1);
});

// It pins the pointer rule: a mouse press that went down on a guarded result lands on the sheet, not on a button,
// so its lift after the guard presses nothing (without the rule and the dropped click both, it presses).
test("a mouse press that goes down while the result is new and lifts after presses nothing; a fresh press does", async ({ page }) => {
  await review(page, { width: 360, height: 640, scale: "1.3" }, "address", "unknown");
  const send = (await page.getByTestId("pay-confirm-send").boundingBox())!;
  const [x, y] = [send.x + send.width / 2, send.y + send.height / 2];
  await holdTravel(page);
  await confirmSend(page);
  const result = page.getByTestId("pay-result");
  await expect(result).toHaveAttribute("data-unarmed");
  const sent = await broadcasts(page);
  await page.mouse.move(x, y);
  await page.mouse.down();
  await resume(page);
  await expect(result).not.toHaveAttribute("data-unarmed");
  await page.waitForTimeout(50);
  await page.mouse.up();
  await page.waitForTimeout(500);
  expect(await broadcasts(page), "broadcasts after a press that went down while guarded").toBe(sent);
  await expect(result).toBeVisible();
  await page.mouse.click(x, y);
  await expect.poll(() => broadcasts(page)).toBe(sent + 1);
});

test("a lock while the result is new, with a press still down, leaves no listener and no guard behind", async ({ page }) => {
  await review(page, { width: 390, height: 844 }, "address", "rejected");
  // Listeners the guard leaves on the document, by name, counted from the app's own add and remove.
  await page.evaluate(() => {
    const w = window as unknown as { __guard: [string, EventListenerOrEventListenerObject][] };
    w.__guard = [];
    const add = Document.prototype.addEventListener;
    const remove = Document.prototype.removeEventListener;
    Document.prototype.addEventListener = function (type: string, f: EventListenerOrEventListenerObject, o?: boolean | AddEventListenerOptions) {
      if (type === "pointerup" || type === "pointercancel") w.__guard.push([type, f]);
      return add.call(this, type, f, o);
    };
    Document.prototype.removeEventListener = function (type: string, f: EventListenerOrEventListenerObject, o?: boolean | EventListenerOptions) {
      w.__guard = w.__guard.filter(([t, g]) => t !== type || g !== f);
      return remove.call(this, type, f, o);
    };
  });
  const send = (await page.getByTestId("pay-confirm-send").boundingBox())!;
  await holdTravel(page);
  await confirmSend(page);
  await expect(page.getByTestId("pay-result")).toHaveAttribute("data-unarmed");
  expect(await page.evaluate(() => (window as unknown as { __guard: unknown[] }).__guard.length), "the guard's document listeners while it holds").toBeGreaterThanOrEqual(2);
  await page.mouse.move(send.x + send.width / 2, send.y + send.height / 2);
  await page.mouse.down();
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }));
  await page.getByTestId("lock-screen").waitFor();
  await page.mouse.up();
  expect(await page.evaluate(() => (window as unknown as { __guard: unknown[] }).__guard.length), "the guard's document listeners after the lock").toBe(0);
  await expect(page.locator("[data-unarmed], [data-morph]")).toHaveCount(0);
});

// A press that went down while the result was new and lifted off what it went down on makes no click. Its record
// must not drop a fresh press made after the guard. The events are synthetic: they reach the guard's own listeners
// (the panel's capture pointerdown and click, the document's pointerup) as a real press's do, with no frame between.
test("a press made while the result was new that clicked nothing drops no fresh press after the guard", async ({ page }) => {
  await review(page, { width: 390, height: 844 }, "address", "ok");
  await holdTravel(page);
  await confirmSend(page);
  const result = page.getByTestId("pay-result");
  await expect(result).toHaveAttribute("data-unarmed");
  // Past 200 ms from the first frame: only the held travel keeps the guard.
  await page.waitForTimeout(300);
  const { elapsed, gap } = await page.evaluate(async () => {
    const panel = document.querySelector<HTMLElement>('[data-testid="pay-result"]')!;
    const close = panel.querySelector<HTMLElement>('[data-testid="pay-result-close"]')!;
    panel.dispatchEvent(new PointerEvent("pointerdown", { pointerId: 7, bubbles: true }));
    document.dispatchEvent(new PointerEvent("pointerup", { pointerId: 7, bubbles: true }));
    const lifted = performance.now();
    // The longest wait between frames until the guard ends (its end comes with the travel's finish, in a frame).
    let last = lifted;
    let gap = 0;
    let watching = true;
    const frame = (t: number) => {
      gap = Math.max(gap, t - last);
      last = t;
      if (watching) requestAnimationFrame(frame);
    };
    requestAnimationFrame(frame);
    const armed = new Promise<void>((done) => {
      const check = () => !panel.hasAttribute("data-unarmed") && (done(), true);
      if (!check()) new MutationObserver((_, o) => check() && o.disconnect()).observe(panel, { attributes: true, attributeFilter: ["data-unarmed"] });
    });
    for (const a of panel.getAnimations({ subtree: true }).filter((a) => !("animationName" in a) && !("transitionProperty" in a))) a.finish();
    await armed;
    watching = false;
    close.dispatchEvent(new PointerEvent("pointerdown", { pointerId: 8, bubbles: true }));
    document.dispatchEvent(new PointerEvent("pointerup", { pointerId: 8, bubbles: true }));
    close.click();
    return { elapsed: performance.now() - lifted, gap: Math.max(gap, performance.now() - last) };
  });
  // Within the 300 ms a lifted press's click may still take, unless a starved frame (100 ms or more) held the
  // guard's end past it: that run says so and tests nothing.
  if (elapsed >= 300 && gap >= 100) test.info().annotations.push({ type: "no check", description: `a ${Math.round(gap)} ms frame put the fresh press ${Math.round(elapsed)} ms after the lift` });
  else expect(elapsed, "the fresh press came within the 300 ms a lifted press's click may still take").toBeLessThan(300);
  await expect(result).toHaveCount(0);
});

// A finger held from while the result was new keeps its click dropped when it lifts, even if another finger pressed
// after the guard meanwhile: the fresh press forgets only presses that lifted. Synthetic, as above.
test("a finger held from while the result was new still presses nothing when it lifts after another finger's press", async ({ page }) => {
  await review(page, { width: 390, height: 844 }, "address", "ok");
  await holdTravel(page);
  await confirmSend(page);
  const result = page.getByTestId("pay-result");
  await expect(result).toHaveAttribute("data-unarmed");
  await page.waitForTimeout(300);
  await page.evaluate(async () => {
    const panel = document.querySelector<HTMLElement>('[data-testid="pay-result"]')!;
    const close = panel.querySelector<HTMLElement>('[data-testid="pay-result-close"]')!;
    close.dispatchEvent(new PointerEvent("pointerdown", { pointerId: 7, bubbles: true }));
    const armed = new Promise<void>((done) => {
      const check = () => !panel.hasAttribute("data-unarmed") && (done(), true);
      if (!check()) new MutationObserver((_, o) => check() && o.disconnect()).observe(panel, { attributes: true, attributeFilter: ["data-unarmed"] });
    });
    for (const a of panel.getAnimations({ subtree: true }).filter((a) => !("animationName" in a) && !("transitionProperty" in a))) a.finish();
    await armed;
    // Another finger, down and up on the panel's background after the guard: it clicks nothing.
    panel.dispatchEvent(new PointerEvent("pointerdown", { pointerId: 8, bubbles: true }));
    document.dispatchEvent(new PointerEvent("pointerup", { pointerId: 8, bubbles: true }));
    // The first finger lifts on Close, and its click comes.
    document.dispatchEvent(new PointerEvent("pointerup", { pointerId: 7, bubbles: true }));
    close.click();
  });
  await page.waitForTimeout(400);
  await expect(result, "the result after the held finger's click").toBeVisible();
  await expectDoneWorks(page);
});

// A held Enter: the first press went down on the review's Send; the result opens with focus on its primary
// (Try again, Back to payment), and the key's repeats press nothing there. A fresh Enter presses it once.
for (const broadcast of ["unknown", "rejected"] as const)
  test(`${broadcast === "unknown" ? "unknown" : "not sent"}: an Enter held from the review's Send presses nothing on the result; a fresh Enter does`, async ({ page }) => {
    await review(page, { width: 390, height: 844 }, "address", broadcast);
    const send = page.getByTestId("pay-confirm-send");
    await expect(send).toBeEnabled({ timeout: 15_000 });
    const passphrase = page.getByTestId("pay-confirm-passphrase");
    if (await passphrase.isVisible()) await passphrase.fill("demo");
    await send.focus();
    await page.keyboard.down("Enter");
    const result = page.getByTestId("pay-result");
    await result.waitFor();
    const primary = page.getByTestId(broadcast === "unknown" ? "pay-result-retry" : "pay-result-back");
    await expect(primary).toBeFocused();
    await expect(result).not.toHaveAttribute("data-unarmed");
    const sent = await broadcasts(page);
    // The key held 1.5 s more: its repeats, about 30 a second.
    for (const until = Date.now() + 1500; Date.now() < until; ) {
      await page.keyboard.down("Enter");
      await page.waitForTimeout(30);
    }
    await page.keyboard.up("Enter");
    await page.waitForTimeout(300);
    expect(await broadcasts(page), "broadcasts while Enter was held").toBe(sent);
    await expect(result).toBeVisible();
    await expect(primary).toBeFocused();
    await page.keyboard.press("Enter");
    if (broadcast === "unknown") await expect.poll(() => broadcasts(page)).toBe(sent + 1);
    else await expect(result).toHaveCount(0);
  });

// An Enter pressed on Try again and held: its retry moves focus to the dialog and back to Try again, which then has
// the held key's repeats again. Each press broadcasts once, however long it is held, and the window losing focus
// mid-hold and getting it back (an OS prompt the press raised, the device's unlock) changes nothing.
test("unknown: an Enter pressed on Try again and held broadcasts once per press, across its retry", async ({ page }) => {
  await review(page, { width: 390, height: 844 }, "address", "unknown");
  await confirmSend(page);
  const result = page.getByTestId("pay-result");
  const retry = page.getByTestId("pay-result-retry");
  await expect(result).not.toHaveAttribute("data-unarmed");
  await expect(retry).toBeEnabled();
  const hold = async () => {
    await retry.focus();
    const before = await broadcasts(page);
    await page.keyboard.down("Enter");
    let away = false;
    for (const until = Date.now() + 1500; Date.now() < until; ) {
      await page.keyboard.down("Enter");
      await page.waitForTimeout(30);
      if (!away && Date.now() > until - 1000) {
        away = true;
        await page.evaluate(() => {
          window.dispatchEvent(new FocusEvent("blur"));
          window.dispatchEvent(new FocusEvent("focus"));
        });
      }
    }
    await page.keyboard.up("Enter");
    await page.waitForTimeout(300);
    await expect(retry).toBeEnabled();
    return (await broadcasts(page)) - before;
  };
  expect(await hold(), "broadcasts of the first press, held").toBe(1);
  expect(await hold(), "broadcasts of a second press, held").toBe(1);
  await expect(result).toBeVisible();
});

test("Escape still closes the result while it is new", async ({ page }) => {
  await review(page, { width: 390, height: 844 }, "address", "ok");
  await holdTravel(page);
  await confirmSend(page);
  const result = page.getByTestId("pay-result");
  await expect(result).toHaveAttribute("data-unarmed");
  await page.keyboard.press("Escape");
  await expect(result).toHaveCount(0);
});

// With the keyboard going away in that slow frame, the travel ends there and only the guard's own count holds it: the
// count from the first frame's callback (not its drawing) is then caught on every engine, Chromium's too.
for (const [broadcast, size, keyboard] of [["unknown", { width: 360, height: 640, scale: "1.3" }, false], ["rejected", { width: 390, height: 844 }, false], ["unknown", { width: 360, height: 640, scale: "1.3" }, true]] as const)
  test(`${broadcast === "rejected" ? "not sent" : "unknown"} at ${size.width}×${size.height}: a first frame that takes long to draw counts the guard's 200 ms from when it is drawn${keyboard ? ", the keyboard going away in it" : ""}`, async ({ page }) => {
    await review(page, size, "address", broadcast);
    if (keyboard) await page.evaluate(() => document.documentElement.style.setProperty("--keyboard-inset", "300px"));
    await page.evaluate((keyboard) => {
      type Seen = { t: number; live: string[] };
      const w = window as unknown as { __seen: Seen[]; __drawn: number | null };
      w.__seen = [];
      w.__drawn = null;
      // Each read runs after its frame is drawn (a task after the frame's callback); the first is the first frame.
      const read = () => {
        const panel = document.querySelector<HTMLElement>('[data-testid="pay-result"]');
        if (!panel) return;
        const now = performance.now();
        w.__drawn ??= now;
        const live = [...panel.querySelectorAll<HTMLElement>("button")].filter((b) => {
          const r = b.getBoundingClientRect();
          return r.width > 0 && document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2)?.closest("button") === b;
        });
        w.__seen.push({ t: now - w.__drawn, live: live.map((b) => b.dataset.testid ?? b.className) });
      };
      // It looks for 700 ms and until a button takes a press: a slow machine draws few frames, and the last look can come before.
      const tick = () => {
        if (w.__drawn !== null && performance.now() - w.__drawn > 700 && w.__seen.some((f) => f.live.length > 0)) return;
        setTimeout(read, 0);
        requestAnimationFrame(tick);
      };
      new MutationObserver((_, seen) => {
        if (!document.querySelector('[data-testid="pay-result"][data-morph]')) return;
        seen.disconnect();
        // After the app's own first frame callback, the frame takes 350 ms more to draw (a slow first frame).
        requestAnimationFrame(() => {
          if (keyboard) document.documentElement.style.removeProperty("--keyboard-inset");
          const until = performance.now() + 350;
          while (performance.now() < until);
          tick();
        });
      }).observe(document.body, { subtree: true, attributes: true, attributeFilter: ["data-morph"] });
    }, keyboard);
    await confirmSend(page);
    await expect(page.getByTestId("pay-result")).not.toHaveAttribute("data-unarmed");
    await page.waitForTimeout(800);
    const read = () => page.evaluate(() => (window as unknown as { __seen: { t: number; live: string[] }[] }).__seen);
    await expect.poll(async () => (await read()).some((f) => f.live.length > 0), "buttons taking a press once armed").toBe(true);
    const seen = await read();
    expect(seen.filter((f) => f.t < 200 && f.live.length > 0), "buttons (the × too) taking a press before 200 ms after the first drawn frame").toEqual([]);
  });

for (const press of ["Enter", "a tap"] as const)
  test(`a press whose lift never reaches the page drops clicks for a second past the guard, no longer: then ${press} acts`, async ({ page }) => {
    await review(page, { width: 390, height: 844 }, "address", "ok");
    await holdTravel(page);
    await confirmSend(page);
    const result = page.getByTestId("pay-result");
    await expect(result).toHaveAttribute("data-unarmed");
    // A pointer that goes down on the guarded sheet and whose lift or cancel never arrives.
    await page.evaluate(() => document.querySelector('[data-testid="pay-result"]')!.dispatchEvent(new PointerEvent("pointerdown", { pointerId: 77, bubbles: true, cancelable: true })));
    await resume(page);
    await expect(result).not.toHaveAttribute("data-unarmed");
    const armed = Date.now();
    await expect(page.getByTestId("pay-result-close")).toBeFocused();
    // Inside the second its record still drops clicks (checked only when the press lands well inside it).
    await page.keyboard.press("Enter");
    const inside = Date.now() - armed < 700;
    await page.evaluate(() => new Promise((d) => requestAnimationFrame(() => requestAnimationFrame(d))));
    if (inside) await expect(result).toBeVisible();
    else test.info().annotations.push({ type: "no check", description: "the press inside the second landed too late to check" });
    await page.waitForTimeout(Math.max(0, 1_300 - (Date.now() - armed)));
    if (press === "Enter") await page.keyboard.press("Enter");
    else await page.getByTestId("pay-result-close").tap();
    await expect(result).toHaveCount(0);
  });

test("a real touch held from inside the guard to 600 ms past it still presses nothing", async ({ page }, info) => {
  test.skip(info.project.name === "iphone-webkit", "a real touch sequence needs Chromium's protocol");
  await review(page, { width: 360, height: 640, scale: "1.3" }, "address", "unknown");
  const send = (await page.getByTestId("pay-confirm-send").boundingBox())!;
  const [x, y] = [send.x + send.width / 2, send.y + send.height / 2];
  const cdp = await page.context().newCDPSession(page);
  await holdTravel(page);
  await confirmSend(page);
  const result = page.getByTestId("pay-result");
  await expect(result).toHaveAttribute("data-unarmed");
  const sent = await broadcasts(page);
  await cdp.send("Input.dispatchTouchEvent", { type: "touchStart", touchPoints: [{ x, y }] });
  await resume(page);
  await expect(result).not.toHaveAttribute("data-unarmed");
  await page.waitForTimeout(600);
  await cdp.send("Input.dispatchTouchEvent", { type: "touchEnd", touchPoints: [] });
  await page.waitForTimeout(500);
  expect(await broadcasts(page), "broadcasts after a touch held 600 ms past the guard").toBe(sent);
  await expect(result).toBeVisible();
});

/** A real downward flick: a touch 24 px below the top of `on` (the result, or the review it will open over), 12
 * moves of 30 px, the lift; `between` runs after the first move. Returns whether the result was in the page and
 * guarded when the touch went down. */
async function flick(page: Page, { on = "pay-result", between }: { on?: string; between?: () => Promise<void> } = {}) {
  const cdp = await page.context().newCDPSession(page);
  const box = (await page.getByTestId(on).boundingBox())!;
  const [x, y] = [box.x + box.width / 2, box.y + 24];
  await page.evaluate(() => {
    const w = window as unknown as { __guardedAtStart?: boolean };
    delete w.__guardedAtStart;
    const seen = () => {
      const result = document.querySelector('[data-testid="pay-result"]');
      if (!result) return;
      w.__guardedAtStart = result.hasAttribute("data-unarmed");
      removeEventListener("touchstart", seen, true);
    };
    addEventListener("touchstart", seen, true);
  });
  await cdp.send("Input.dispatchTouchEvent", { type: "touchStart", touchPoints: [{ x, y }] });
  for (let i = 1; i <= 12; i++) {
    await cdp.send("Input.dispatchTouchEvent", { type: "touchMove", touchPoints: [{ x, y: y + i * 30 }] });
    if (i === 1 && between) await between();
  }
  await cdp.send("Input.dispatchTouchEvent", { type: "touchEnd", touchPoints: [] });
  return page.evaluate(() => (window as unknown as { __guardedAtStart?: boolean }).__guardedAtStart === true);
}

test("a flick begun while the result's travel is held is dropped, even past the guard's end", async ({ page }, info) => {
  test.skip(info.project.name === "iphone-webkit", "a real touch sequence needs Chromium's protocol");
  await review(page, { width: 360, height: 640, scale: "1.3" }, "address", "unknown");
  await holdTravel(page);
  await confirmSend(page);
  const result = page.getByTestId("pay-result");
  await expect(result).toHaveAttribute("data-unarmed");
  const sent = await broadcasts(page);
  const guarded = await flick(page, {
    between: async () => {
      await resume(page);
      await expect(result).not.toHaveAttribute("data-unarmed");
    },
  });
  expect(guarded, "the touch went down while guarded").toBe(true);
  await page.waitForTimeout(600);
  await expect(result).toBeVisible();
  expect(await broadcasts(page), "broadcasts after the flick").toBe(sent);
  await expectDoneWorks(page);
});

// A flick that lands inside the guard without a held travel is out of reach here: the protocol's touch comes about
// 300 ms after the result is in the page. The test above holds the travel for it.
test("a drag begun on the review before the swap leaves the result open; a flick begun after the guard closes it", async ({ page }, info) => {
  test.skip(info.project.name === "iphone-webkit", "a real touch sequence needs Chromium's protocol");
  await review(page, { width: 360, height: 640, scale: "1.3" }, "address", "unknown");
  await page.evaluate(() => void ((window as unknown as { __release: () => void }).__release = window.__dwFixture!.hold("draft_broadcast" as never)));
  await confirmSend(page);
  await expect.poll(() => page.evaluate(() => window.__dwFixture!.calls.includes("draft_broadcast"))).toBe(true);
  const result = page.getByTestId("pay-result");
  const guarded = await flick(page, {
    on: "pay-confirm",
    between: async () => {
      await page.evaluate(() => (window as unknown as { __release: () => void }).__release());
      await result.waitFor();
    },
  });
  expect(guarded, "the touch went down on the review").toBe(false);
  await page.waitForTimeout(600);
  await expect(result, "the result after a drag begun on the review").toBeVisible();
  const sent = await broadcasts(page);
  await expect(result).not.toHaveAttribute("data-unarmed");
  expect(await flick(page)).toBe(false);
  await expect(result).toHaveCount(0);
  expect(await broadcasts(page), "broadcasts after the later flick").toBe(sent);
});

test("a travel whose animation is cancelled ends with it; Done works", async ({ page }) => {
  await review(page, { width: 390, height: 844 }, "address", "ok");
  await holdTravel(page);
  await confirmSend(page);
  await expect(page.getByTestId("pay-result")).toHaveAttribute("data-morph", /.+/);
  // Read at the cancel event itself (this listener runs after the app's): the travel ends with it, not with the
  // overdue timer a moment later.
  const atCancel = await page.evaluate(
    () =>
      new Promise<boolean>((done) => {
        const panel = document.querySelector<HTMLElement>('[data-testid="pay-result"]')!;
        const height = panel.getAnimations().find((a) => (a.effect as KeyframeEffect).getKeyframes().some((k) => "height" in k))!;
        height.addEventListener("cancel", () => done(panel.hasAttribute("data-morph")));
        height.cancel();
      }),
  );
  expect(atCancel, "still travelling at the cancel event").toBe(false);
  await expectDoneWorks(page);
});

test("a travel that never moves (a stalled animation) ends a moment past its length; Done works", async ({ page }) => {
  await review(page, { width: 390, height: 844 }, "address", "ok");
  await page.evaluate(() => {
    new MutationObserver((_, seen) => {
      const panel = document.querySelector<HTMLElement>('[data-testid="pay-result"][data-morph]');
      if (!panel) return;
      seen.disconnect();
      for (const a of panel.getAnimations({ subtree: true }).filter((a) => !("animationName" in a) && !("transitionProperty" in a))) a.playbackRate = 0;
    }).observe(document.body, { subtree: true, attributes: true, attributeFilter: ["data-morph"] });
  });
  await confirmSend(page);
  await expect(page.getByTestId("pay-result")).toBeVisible();
  await expectDoneWorks(page);
});

test("a travel that never moves, behind a first frame that takes long to draw, ends a moment past its length from when that frame is drawn", async ({ page }) => {
  await review(page, { width: 390, height: 844 }, "address", "ok");
  await page.evaluate(() => {
    const w = window as unknown as { __seen: { t: number; morph: boolean }[]; __drawn: number | null };
    w.__seen = [];
    w.__drawn = null;
    const read = () => {
      const panel = document.querySelector<HTMLElement>('[data-testid="pay-result"]');
      if (!panel) return;
      const now = performance.now();
      w.__drawn ??= now;
      w.__seen.push({ t: now - w.__drawn, morph: panel.hasAttribute("data-morph") });
    };
    const tick = () => {
      if (w.__drawn !== null && performance.now() - w.__drawn > 800) return;
      setTimeout(read, 0);
      requestAnimationFrame(tick);
    };
    new MutationObserver((_, seen) => {
      const panel = document.querySelector<HTMLElement>('[data-testid="pay-result"][data-morph]');
      if (!panel) return;
      seen.disconnect();
      for (const a of panel.getAnimations({ subtree: true }).filter((a) => !("animationName" in a) && !("transitionProperty" in a))) a.playbackRate = 0;
      requestAnimationFrame(() => {
        const until = performance.now() + 350;
        while (performance.now() < until);
        tick();
      });
    }).observe(document.body, { subtree: true, attributes: true, attributeFilter: ["data-morph"] });
  });
  await confirmSend(page);
  await expect(page.getByTestId("pay-result")).not.toHaveAttribute("data-morph");
  await page.waitForTimeout(900);
  const seen = await page.evaluate(() => (window as unknown as { __seen: { t: number; morph: boolean }[] }).__seen);
  // Its 300 ms (the travel's 200 and 100 more) count from the drawn frame: it is still on 200 ms after it.
  expect(seen.filter((f) => f.t < 200 && !f.morph), "frames before 200 ms with the travel already ended").toEqual([]);
  expect(seen.some((f) => f.t < 800 && !f.morph), "the travel ended").toBe(true);
  await expectDoneWorks(page);
});

// A flick begun in the result's first frame, with nothing held: the protocol's touch comes too late for that
// (about 300 ms after the result is in the page), so the touch is synthetic, dispatched in the page from that
// frame's callback. sheetDrag's touch listeners take it on the same path as a real touch.
test("a flick begun in the result's first frame, nothing held, leaves the result open", async ({ page }) => {
  await review(page, { width: 360, height: 640, scale: "1.3" }, "address", "unknown");
  const builds = await page.evaluate(() => {
    try {
      return new TouchEvent("touchstart", { touches: [new Touch({ identifier: 1, target: document.body, clientX: 0, clientY: 0 })] }).touches.length === 1;
    } catch {
      return false;
    }
  });
  test.skip(!builds, "this engine builds no Touch in the page (WebKit: an illegal constructor)");
  await page.evaluate(() => {
    const w = window as unknown as { __flick: { guarded: boolean; at: number } | null };
    w.__flick = null;
    new MutationObserver((_, seen) => {
      const panel = document.querySelector<HTMLElement>('[data-testid="pay-result"][data-morph]');
      if (!panel) return;
      seen.disconnect();
      requestAnimationFrame(() => {
        const box = panel.getBoundingClientRect();
        const x = box.left + box.width / 2;
        const y = box.top + 24;
        const target = document.elementFromPoint(x, y) ?? panel;
        const send = (type: string, dy: number) => {
          const touch = new Touch({ identifier: 1, target, clientX: x, clientY: y + dy });
          const touches = type === "touchend" ? [] : [touch];
          target.dispatchEvent(new TouchEvent(type, { touches, targetTouches: touches, changedTouches: [touch], bubbles: true, cancelable: true }));
        };
        w.__flick = { guarded: panel.hasAttribute("data-unarmed"), at: performance.now() };
        send("touchstart", 0);
        let i = 0;
        const move = () => {
          if (++i <= 12) {
            send("touchmove", i * 30);
            setTimeout(move, 8);
          } else send("touchend", i * 30);
        };
        setTimeout(move, 8);
      });
    }).observe(document.body, { subtree: true, attributes: true, attributeFilter: ["data-morph"] });
  });
  const sent = await broadcasts(page);
  await confirmSend(page);
  const result = page.getByTestId("pay-result");
  await expect.poll(() => page.evaluate(() => (window as unknown as { __flick: unknown }).__flick)).not.toBeNull();
  expect(await page.evaluate(() => (window as unknown as { __flick: { guarded: boolean } }).__flick.guarded), "the touch went down while the result was new").toBe(true);
  await page.waitForTimeout(600);
  await expect(result).toBeVisible();
  expect(await broadcasts(page)).toBe(sent + 1);
  await expectDoneWorks(page);
});

test("a lock on the way ends the travel, and nothing of the payment stays drawn", async ({ page }) => {
  await review(page, { width: 390, height: 844 }, "address", "ok");
  await holdTravel(page);
  await confirmSend(page);
  await expect(page.getByTestId("pay-result")).toHaveAttribute("data-morph", /.+/);
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }));
  await page.getByTestId("lock-screen").waitFor();
  expect(await traveling(page)).toBeNull();
  await expect(page.locator(".sheet, .sheet-leaving")).toHaveCount(0);
  await leaveAndReturn(page);
  await expect(page.getByTestId("lock-screen")).toHaveCount(0, { timeout: 15_000 });
  await expectDoneWorks(page);
});

/** A $25 PiggyCards card at Hudson Market, at its checkout's review: gift card checkouts pay through Send's
 * review and result sheets; a sent order goes to the order, any other outcome to the result. */
async function giftReview(page: Page, broadcast: Broadcast): Promise<Place> {
  test.slow(); // the whole purchase comes first: more than 30 s in a WebKit just started
  await page.setViewportSize({ width: 390, height: 844 });
  await openPhone(page, "funded", "light", "&network=mainnet");
  await fromMore(page, "settings-advanced");
  await page.getByTestId("settings-gift-cards-piggycards").check();
  await page.getByTestId("compact-back").tap();
  await fromMore(page, "explore-spend");
  await giftSignInOnPhone(page);
  await openGiftOnPhone(page, "hudson market");
  await page.getByTestId("gift-amount-2500").tap();
  await page.getByTestId("gift-quote-submit").tap();
  await page.getByRole("button", { name: "Continue to Pay" }).tap();
  await expect(page.getByTestId("pay-confirm-send")).toBeEnabled({ timeout: 15_000 });
  await settle(page);
  await page.evaluate((b) => void (window.__dwFixture!.world.send.broadcast = b), broadcast);
  return placeOf(page, "pay-confirm");
}

test("a gift card checkout's result opens in its review's place and travels to its own height", async ({ page }) => {
  const at = await giftReview(page, "unknown");
  await record(page);
  await confirmSend(page);
  await expectTravel(page, at, false);
});

test("a lock while a gift card checkout's result travels leaves nothing of it drawn", async ({ page }) => {
  await giftReview(page, "rejected");
  await holdTravel(page);
  await confirmSend(page);
  await expect(page.getByTestId("pay-result")).toHaveAttribute("data-morph", /.+/);
  const said = (await page.getByTestId("pay-result").innerText()).split("\n").map((l) => l.trim()).filter((l) => l.length > 3);
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }));
  await page.getByTestId("lock-screen").waitFor();
  expect(await traveling(page)).toBeNull();
  await expect(page.locator(".sheet, .sheet-leaving")).toHaveCount(0);
  const shown = await page.locator("body").innerText();
  expect(said.filter((l) => shown.includes(l)), "the result's lines still on screen").toEqual([]);
});

test("leaving the app on the way ends the travel at the result's own height", async ({ page }) => {
  await review(page, { width: 390, height: 844 }, "address", "ok");
  await holdTravel(page);
  await confirmSend(page);
  await expect(page.getByTestId("pay-result")).toHaveAttribute("data-morph", /.+/);
  const ended = await page.evaluate(async () => {
    window.__dwFixture!.shellEvent({ kind: "presence", state: "away" });
    await Promise.resolve();
    await Promise.resolve();
    const panel = document.querySelector<HTMLElement>('[data-testid="pay-result"]');
    return panel ? { morph: panel.hasAttribute("data-morph"), animations: panel.getAnimations({ subtree: true }).filter((a) => !("animationName" in a) && !("transitionProperty" in a) && a.playState !== "finished").length } : null;
  });
  expect(ended).not.toEqual(expect.objectContaining({ morph: true }));
  expect(ended?.animations ?? 0).toBe(0);
  await page.evaluate(() => window.__dwFixture!.shellEvent({ kind: "presence", state: "front" }));
  await expectDoneWorks(page);
});

test("the keyboard coming up on the way ends the travel at the result's own height there", async ({ page }) => {
  await review(page, { width: 390, height: 844 }, "address", "ok");
  await holdTravel(page);
  await confirmSend(page);
  await expect(page.getByTestId("pay-result")).toHaveAttribute("data-morph", /.+/);
  await page.evaluate(() => document.documentElement.style.setProperty("--keyboard-inset", "336px"));
  await expect.poll(() => traveling(page)).toEqual({ morph: false, animations: 0 });
  await settle(page);
  const box = await page.evaluate(() => {
    const panel = document.querySelector<HTMLElement>('[data-testid="pay-result"]')!;
    const r = panel.getBoundingClientRect();
    const body = panel.querySelector<HTMLElement>(":scope > .sheet-body")!;
    const scrim = panel.parentElement!;
    const pad = getComputedStyle(scrim);
    const room = scrim.clientHeight - parseFloat(pad.paddingTop) - parseFloat(pad.paddingBottom);
    return { bottom: r.bottom, h: r.height, natural: panel.querySelector<HTMLElement>(":scope > .sheet-header")!.offsetHeight + body.scrollHeight, room, inner: innerHeight, style: panel.getAttribute("style") ?? "" };
  });
  expect(box.bottom).toBeCloseTo(box.inner - 336, 0);
  expect(box.h).toBeCloseTo(Math.min(box.natural, box.room), 0);
  expect(box.style).toBe("");
  await expectDoneWorks(page);
});
