import { expect, test, type Page } from "./base";
import { authorize } from "../helpers";
import { openPhone, settle, tab } from "./phone";

// A payment's sheet whose steps swap in place on a phone (Sheet's `stepKey`, components/sheetMorph.ts
// `stepTravels`): pay a contact from a balance, send from Platform, send from Shielded, and the Shielded route.
// At each step its height travels from the step before to its own in 200 ms, the action row's foot still, and the
// new step takes no press for 200 ms from its first painted frame. Nothing it does presses anything: every press
// the guard drops works when made again.

type Flow = "balance" | "platform" | "shielded" | "route";
const SHEET: Record<Flow, string> = { balance: "pay-balance-sheet", platform: "platform-send-sheet", shielded: "shielded-sheet", route: "pay-route-sheet" };
const GO: Record<Flow, string> = { balance: "pay-balance-go", platform: "platform-send-go", shielded: "shielded-go", route: "pay-route-go" };
const CALL: Record<Flow, string> = { balance: "contact_pay", platform: "platform_send", shielded: "shielded_send", route: "send_route_start" };
const PLATFORM_PAYEE = "tdash1kq7r3m9x2v5c8n4z6w0e2t4y6u8p0s2a4d6f8h";
const SHIELDED_PAYEE = "tdash1zq0k8yv6m2e3x9n4c5w7a8s0d2f4g6h8j0k2l4m6n8p0q2r4s6t8u0v2w4x6y8z0a2c4e6g8j0m2";
const DASH_PAYEE = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";
const os = (name: string) => (name.startsWith("android") ? "android" : "ios");

type Frame = { t: number; r: number; step: string | null; top: number | null; h: number | null; foot: number | null; vh: number; vw: number; behind: number | null; morph: boolean; unarmed: boolean; grant: boolean; leaving: number; fading: boolean; toast: boolean };
type Rec = { frames: Frame[]; clicks: { t: number; target: string }[]; downs: { t: number; type: string; unarmed: boolean }[]; unarmedOff: number[]; lags: [number, number][]; calls: string[]; heights: { t: number; from: number; to: number; delay: number }[] };

// Every height a sheet travels to, as its animation is made; no page error.
test.beforeEach(async ({ page }) => {
  // A loaded engine takes seconds per step; the checks are on the page's own clock, not on how long the run takes.
  test.setTimeout(90_000);
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(`${e.message}\n${e.stack ?? ""}`));
  page.on("console", (m) => m.type() === "error" && errors.push(m.text()));
  (page as unknown as { __errors: string[] }).__errors = errors;
  await page.addInitScript(() => {
    const w = window as unknown as { __heights: { t: number; from: number; to: number; delay: number }[] };
    w.__heights = [];
    const animate = Element.prototype.animate;
    Element.prototype.animate = function (keyframes, options) {
      if (this instanceof HTMLElement && this.classList.contains("sheet") && Array.isArray(keyframes) && keyframes.some((k) => "height" in k))
        w.__heights.push({ t: performance.now(), from: parseFloat(String(keyframes[0].height)), to: parseFloat(String(keyframes.at(-1)!.height)), delay: typeof options === "object" ? Number(options.delay ?? 0) : 0 });
      return animate.call(this, keyframes, options);
    };
  });
});

async function amount(page: Page, v: string) {
  await page.getByTestId("pay-amount").tap();
  for (const k of v) await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
}

/** The flow's sheet at its confirm step, Send ready. */
async function reach(page: Page, flow: Flow, project: string, extra = "") {
  if (flow === "balance") {
    await openPhone(page, "dashpay-registered", "light", extra, os(project));
    await tab(page, "contacts");
    await page.getByTestId("contacts-group-contacts").getByTestId("contact-row").filter({ hasText: "Bob Builder" }).first().tap();
    await page.getByTestId("contact-pay").tap();
    await page.getByTestId("pay-from-fold").tap();
    await page.getByTestId("pay-from-platform").tap();
    await amount(page, "0.1");
  } else {
    await openPhone(page, flow === "route" ? "fiat-testnet-dashpay" : "funded", "light", extra, os(project));
    await page.getByTestId("tab-money").tap();
    await page.getByTestId("money-send").tap();
    if (flow === "route") {
      await page.getByTestId("pay-from-fold").tap();
      await page.getByTestId("pay-from-fold-sheet").waitFor();
      await page.getByText("Shielded balance", { exact: true }).first().tap();
    }
    await page.getByTestId("pay-address").fill(flow === "platform" ? PLATFORM_PAYEE : flow === "shielded" ? SHIELDED_PAYEE : DASH_PAYEE);
    await expect(page.getByText("Checking recipient…")).toHaveCount(0);
    await amount(page, flow === "shielded" ? "0.2" : "0.1");
  }
  await expect(page.getByTestId("pay-continue")).toBeEnabled({ timeout: 15_000 });
  await page.getByTestId("pay-continue").tap();
  await expect(page.getByTestId(GO[flow])).toBeEnabled({ timeout: 15_000 });
  await settle(page);
}

/** What the flow's funds call comes to. */
async function outcome(page: Page, flow: Flow, o: string) {
  await page.evaluate(({ flow, o }) => {
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    const w = window.__dwFixture!.world as any;
    if (flow === "balance") {
      if (o === "lost") w.pending.platform.loseReply = true;
      else w.pending.platform.nextPayout = o;
    } else if (flow === "platform") w.pending.platform.nextSend = o;
    else if (flow === "shielded") {
      if (o !== "done") w.pending.shielded.next = o;
    } else if (o === "unknown") w.sendRouteStartFailure = { code: "platform.broadcast_unknown", message: "the fixture loses the reply", data: null };
  }, { flow, o });
}

/** Every painted frame from now (read in a ResizeObserver a frame callback wakes: after layout, before paint), every
 * click that reaches the page past the sheet's guard, and when the guard let go. */
async function record(page: Page, flow: Flow) {
  await page.evaluate((sheetId) => {
    const W = window as unknown as { __rec: Rec & { run: boolean; calls0: number; t0: number } };
    const t0 = performance.now();
    const rec = { frames: [] as Frame[], clicks: [] as Rec["clicks"], downs: [] as Rec["downs"], unarmedOff: [] as number[], lags: [] as [number, number][], calls: [] as string[], heights: [] as Rec["heights"], run: true, calls0: window.__dwFixture!.calls.length, t0 };
    W.__rec = rec;
    const live = () => [...document.querySelectorAll<HTMLElement>(`[data-testid="${sheetId}"]`)].find((e) => !e.closest(".sheet-leaving")) ?? null;
    const marker = document.createElement("div");
    marker.style.cssText = "position:fixed;left:0;top:0;width:1px;height:1px;pointer-events:none;opacity:0";
    document.documentElement.appendChild(marker);
    new ResizeObserver(() => {
      if (!rec.run) return;
      const sheet = live();
      const r = sheet?.getBoundingClientRect();
      const act = sheet ? [...sheet.querySelectorAll<HTMLElement>(".sheet-actions")].filter((a) => a.getClientRects().length && !a.closest('[data-testid="grant-sheet"]')).at(-1) : undefined;
      const foot = act?.getBoundingClientRect().bottom;
      const page = document.querySelector<HTMLElement>("main.page");
      // A passphrase field inside anything that fades.
      const fading = [...document.querySelectorAll("input[type=password]")].some((input) => document.getAnimations().some((a) => {
        const target = (a.effect as KeyframeEffect | null)?.target;
        return target instanceof Element && target.contains(input) && (a.effect as KeyframeEffect).getKeyframes().some((k) => "opacity" in k);
      }));
      rec.frames.push({
        t: performance.now() - t0,
        r: lastRaf - t0,
        step: sheet ? `${sheet.querySelector("[data-step]")?.getAttribute("data-step") ?? ""}|${(sheet.querySelector(".sheet-title")?.textContent ?? "").trim()}` : null,
        top: r ? r.top : null,
        h: r ? r.height : null,
        foot: foot ?? null,
        vh: innerHeight,
        vw: innerWidth,
        behind: page ? page.getBoundingClientRect().top : null,
        morph: !!sheet?.hasAttribute("data-morph"),
        unarmed: !!sheet?.hasAttribute("data-unarmed"),
        grant: !!document.querySelector('[data-testid="grant-sheet"]'),
        leaving: document.querySelectorAll(".sheet-leaving").length,
        fading,
        toast: !!document.querySelector('[data-testid="toast"], .toast'),
      });
    }).observe(marker);
    let flip = false;
    let lastRaf = performance.now();
    const tick = () => {
      if (!rec.run) return marker.remove();
      lastRaf = performance.now();
      flip = !flip;
      marker.style.width = flip ? "2px" : "1px";
      requestAnimationFrame(tick);
    };
    requestAnimationFrame(tick);
    // How late the page runs a timer, every 10 ms: a busy page runs the guard's own timer as late.
    const lag = () => {
      const due = performance.now() + 10;
      setTimeout(() => {
        if (!rec.run) return;
        rec.lags.push([due - t0, performance.now() - due]);
        lag();
      }, 10);
    };
    lag();
    // Each press as it goes down (before anything handles it), and whether the step was new then.
    for (const type of ["pointerdown", "keydown"])
      window.addEventListener(type, () => rec.run && rec.downs.push({ t: performance.now() - t0, type, unarmed: !!live()?.hasAttribute("data-unarmed") }), true);
    // A click on a control that got past every guard reaches the window as it bubbles.
    window.addEventListener("click", (e) => {
      if (!rec.run) return;
      const b = (e.target as Element).closest?.("button, a, input, [role=button]");
      if (b) rec.clicks.push({ t: performance.now() - t0, target: b?.getAttribute("data-testid") ?? b?.textContent?.trim() ?? String(e.target) });
    });
    new MutationObserver(() => {
      const sheet = live();
      if (sheet && !sheet.hasAttribute("data-unarmed")) rec.unarmedOff.push(performance.now() - t0);
    }).observe(document.body, { subtree: true, attributes: true, attributeFilter: ["data-unarmed"] });
  }, SHEET[flow]);
}

async function stop(page: Page): Promise<Rec> {
  return page.evaluate(() => {
    const rec = (window as unknown as { __rec: Rec & { run: boolean; calls0: number; t0: number } }).__rec;
    rec.run = false;
    const heights = (window as unknown as { __heights: { t: number; from: number; to: number; delay: number }[] }).__heights.filter((h) => h.t >= rec.t0).map((h) => ({ ...h, t: h.t - rec.t0 }));
    return { frames: rec.frames, clicks: rec.clicks, downs: rec.downs, unarmedOff: rec.unarmedOff, lags: rec.lags, calls: window.__dwFixture!.calls.slice(rec.calls0), heights };
  });
}

/** Holds the flow's funds call from now; resolves a release that lets it answer `ms` after it began. */
async function holdCall(page: Page, flow: Flow) {
  await page.evaluate((c) => {
    (window as unknown as { __release: () => void }).__release = window.__dwFixture!.hold(c as never);
  }, CALL[flow]);
  // Timed in the page, from the moment the call is made: a busy test runner adds nothing to how long it took.
  // Resolves how late, past `ms`, the answer went.
  return async (ms: number) =>
    page.evaluate(
      ({ c, ms }) =>
        new Promise<number>((done, fail) => {
          const until = performance.now() + 15_000;
          let due = 0;
          const answer = () => {
            (window as unknown as { __release: () => void }).__release();
            done(performance.now() - due);
          };
          const made = () => {
            if (window.__dwFixture!.calls.includes(c as never)) {
              due = performance.now() + ms;
              return ms > 0 ? void setTimeout(answer, ms) : answer();
            }
            if (performance.now() > until) return fail(new Error(`no ${c} call`));
            setTimeout(made, 2);
          };
          made();
        }),
      { c: CALL[flow], ms },
    );
}

test.afterEach(async ({ page }) => {
  // Every way a travel ends takes its mark off: a mark left on would keep a Details panel from measuring for good.
  if (!page.isClosed()) await expect(page.locator("[data-step-travel]"), "a step travel's mark left on").toHaveCount(0);
  expect((page as unknown as { __errors: string[] }).__errors.filter((e) => !/Failed to load resource|Viewport argument key/.test(e))).toEqual([]);
});

/** When `first` was on screen: the next frame's start, its frame callbacks (a starved engine can take long to paint
 * it, and longer still to lay out the next), which is where the guard starts its 200 ms. */
const shownAt = (rec: Rec, first: Frame) => rec.frames[rec.frames.indexOf(first) + 1]?.r ?? first.t;
/** Its 200 ms less a frame's slack: a shorter guard is a broken one. */
const GUARD_MIN = 180;
/** The guard took no press for 200 ms from the frame after the step's first (`shownAt`), and took them from then: it
 * let go no sooner than GUARD_MIN, and no later than a frame's slack past 200 ms, or the longest frame the engine took
 * meanwhile, or the latest the page ran a timer meanwhile (a busy page runs the guard's own timer as late). */
function expectGuard(rec: Rec, first: Frame) {
  const off = rec.unarmedOff.find((t) => t > first.t);
  expect(off, "the guard lets go").toBeDefined();
  const from = shownAt(rec, first);
  const raf = [...new Set(rec.frames.map((f) => f.r))].filter((r) => r >= from - 0.5);
  const upTo = raf.findIndex((r) => r > off!);
  const seen = raf.slice(0, upTo < 0 ? undefined : upTo + 1);
  const late = rec.lags.filter(([t]) => t >= from - 10 && t <= off! + 10).map(([, l]) => l);
  const slack = Math.max(20, ...seen.slice(1).map((r, i) => r - seen[i]), ...late.map((l) => l + 10));
  const frames = seen.map((r) => Math.round(r - from));
  expect(off! - from, `from the step's first painted frame to the guard letting go (frames at ${frames}; timers up to ${Math.round(Math.max(0, ...late))} ms late)`).toBeLessThanOrEqual(200 + slack);
  expect(off! - from, "the guard holds its 200 ms").toBeGreaterThanOrEqual(GUARD_MIN);
}

/** Waits until a press has reached the page since `record`, then a moment more for any second one. */
const pressed = async (page: Page) => {
  await expect.poll(() => page.evaluate(() => (window as unknown as { __rec: Rec }).__rec.clicks.length), { timeout: 15_000 }).toBeGreaterThan(0);
  await page.waitForTimeout(300);
};
/** Waits until the flow's sheet neither travels nor guards (or is gone). */
const atRest = (page: Page, flow: Flow) =>
  page.waitForFunction((id) => !document.querySelector(`[data-testid="${id}"]:is([data-morph], [data-unarmed], [data-step-travel])`), SHEET[flow], { polling: "raf", timeout: 15_000 });
const frame2 = (page: Page) => page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
const isSending = (step: string | null) => !!step && (/^running\|/.test(step) || /\|Sending payment$/.test(step));
const isOutcome = (step: string | null) => !!step && !/^(confirm|running)\|/.test(step) && !/\|(Confirm payment|Sending payment)$/.test(step);

/** The travels in `frames`: each from a step change to the frame its travel ended, or the next step came. */
function travels(frames: Frame[]) {
  const shown = frames.filter((f) => f.step !== null && f.top !== null);
  const out: { from: Frame; frames: Frame[]; after: Frame | undefined }[] = [];
  for (let i = 1; i < shown.length; i++) {
    if (shown[i].step === shown[i - 1].step) continue;
    let j = i;
    while (j < shown.length && shown[j].step === shown[i].step && (shown[j].morph || j === i)) j++;
    out.push({ from: shown[i - 1], frames: shown.slice(i, j), after: shown[j] });
  }
  return out;
}

/** Each travel's top moves one way only, between where it began and where it ends, with no step at its end; the
 * action row's foot and what is behind the sheet never move; no copy of a step, no passphrase field fading. */
function expectTravels(rec: Rec, label: string) {
  const shown = rec.frames.filter((f) => !f.grant && f.step !== null && f.top !== null);
  for (const tr of travels(rec.frames)) {
    // One the next step took over is read by its heights against where it was headed: one way, never past it (the
    // next travel goes on from where it was, which that travel's own check reads).
    if (tr.after && tr.after.step !== tr.frames[0].step) {
      const aim = rec.heights.filter((h) => h.t <= tr.frames.at(-1)!.t).at(-1);
      if (!aim) continue;
      const hs = tr.frames.map((f) => f.h!);
      const [lo, hi] = [Math.min(aim.from, aim.to) - 0.5, Math.max(aim.from, aim.to) + 0.5];
      const toward = Math.sign(aim.to - aim.from);
      const all = [aim.from, ...hs];
      expect(hs.filter((h) => h < lo || h > hi), `${label}: ${tr.frames[0].step}: heights outside its travel (${aim.from} → ${aim.to})`).toEqual([]);
      expect(all.slice(1).filter((h, i) => (h - all[i]) * toward < -0.5), `${label}: ${tr.frames[0].step}: heights against its travel`).toEqual([]);
      continue;
    }
    const end = tr.after ?? tr.frames.at(-1)!;
    const tops = [tr.from.top!, ...tr.frames.map((f) => f.top!), end.top!];
    const dir = Math.sign(end.top! - tr.from.top!);
    const [lo, hi] = [Math.min(tr.from.top!, end.top!) - 0.5, Math.max(tr.from.top!, end.top!) + 0.5];
    const trail = () => JSON.stringify({ aims: rec.heights.map((h) => [Math.round(h.t), h.from, h.to, h.delay]), frames: [tr.from, ...tr.frames, end].map((f) => [Math.round(f.t), f.top, f.h, f.morph, f.step]) });
    expect(tops.filter((t) => t < lo || t > hi), `${label}: ${tr.frames[0].step}: tops outside the travel ${trail()}`).toEqual([]);
    expect(tops.slice(1).filter((t, i) => (t - tops[i]) * dir < -0.5), `${label}: ${tr.frames[0].step}: tops against the travel`).toEqual([]);
    // Where the travel was headed is where the sheet is once it ends in its own step: no snap (a figure fitted after it
    // began, say). One the next step took over goes on from where it is, which the next travel checks.
    const aim = tr.after && rec.heights.filter((h) => h.t <= tr.after!.t).at(-1);
    if (tr.after && tr.after.step === tr.frames[0].step && aim && tr.frames.some((f) => f.morph)) expect(Math.abs(tr.after.h! - aim.to), `${label}: ${tr.frames[0].step}: its height past its travel's end (aims ${JSON.stringify(rec.heights.map((h) => [Math.round(h.t), h.from, h.to]))}, frames ${JSON.stringify([...tr.frames, tr.after].map((f) => [Math.round(f.t), f.h, f.morph, f.step]))})`).toBeLessThanOrEqual(1);
  }
  // From the first step change on (the confirm's own row may lie below its fold before Send is pressed), every position
  // the action row's foot takes, on screen or not, is one; and on screen.
  const changed = shown.findIndex((f, i) => i > 0 && f.step !== shown[i - 1].step);
  const after = changed < 0 ? [] : shown.slice(changed).filter((f) => f.foot !== null && !f.grant);
  expect(after.filter((f) => f.foot! > f.vh + 0.5).map((f) => f.foot), `${label}: the action row's foot below the screen`).toEqual([]);
  const feet = after.map((f) => f.foot!);
  expect(Math.max(...feet) - Math.min(...feet), `${label}: the action row's foot per frame: ${[...new Set(feet)].join(", ")}`).toBeLessThanOrEqual(1);
  expect([...new Set(rec.frames.map((f) => f.behind))], `${label}: what is behind the sheet`).toHaveLength(1);
  expect(rec.frames.filter((f) => f.leaving > 0 || f.fading), `${label}: a copy, or a passphrase field fading`).toEqual([]);
}

const CASES: { flow: Flow; o: string }[] = [
  { flow: "balance", o: "sent" },
  { flow: "balance", o: "notSent" },
  { flow: "balance", o: "lost" },
  { flow: "platform", o: "done" },
  { flow: "platform", o: "failed" },
  { flow: "platform", o: "refused" },
  { flow: "shielded", o: "done" },
  { flow: "shielded", o: "refused" },
  { flow: "route", o: "sent" },
  { flow: "route", o: "unknown" },
];

for (const { flow, o } of CASES)
  for (const cap of [false, true])
    test(`${flow} ${o}${cap ? ", 360 × 640 ×1.3" : ""}: each step travels from the last, its foot still; its press works once the guard lets go`, async ({ page }, info) => {
      if (cap) await page.setViewportSize({ width: 360, height: 640 });
      await reach(page, flow, info.project.name, cap ? "&textScale=1.3" : "");
      await outcome(page, flow, o);
      await record(page, flow);
      const release = await holdCall(page, flow);
      await authorize(page, page.getByTestId(GO[flow]));
      await release(800);
      await expect.poll(async () => isOutcome((await page.evaluate(() => (window as unknown as { __rec: Rec }).__rec.frames.at(-1)?.step ?? null))), { timeout: 15_000 }).toBe(true);
      await page.waitForTimeout(flow === "route" && o === "sent" ? 2500 : 600);
      await page.waitForFunction((id) => !document.querySelector(`[data-testid="${id}"][data-unarmed]`), SHEET[flow], { polling: "raf", timeout: 15_000 });
      await frame2(page);
      const rec = await stop(page);
      expectTravels(rec, `${flow} ${o}`);
      // One funds call, as on main; no click reached the page after Send's.
      expect(rec.calls.filter((c) => c === CALL[flow]), "funds calls").toHaveLength(1);
      expect(rec.clicks.map((c) => c.target), "clicks").toEqual([GO[flow]]);
      const first = rec.frames.find((f) => isOutcome(f.step));
      expect(first, "the outcome's first frame").toBeDefined();
      // A lost payment's result shows as without a step: at its own height in its first frame, nothing travelling,
      // nothing guarded (pay-balance-settles holds it there as it settles).
      if (flow === "balance" && o === "lost") {
        const lost = rec.frames.filter((f) => f.t >= first!.t && f.step !== null);
        expect([...new Set(lost.map((f) => `${f.top}/${f.h}`))], "the lost result per frame").toHaveLength(1);
        expect(lost.filter((f) => f.morph || f.unarmed), "travelling or guarded").toEqual([]);
        return;
      }
      // The outcome took no press until 200 ms from its first painted frame, and took them from then.
      expect(first!.unarmed, "the outcome's first frame is guarded").toBe(true);
      expectGuard(rec, first!);
      expect(await page.getByTestId(SHEET[flow]).getAttribute("data-unarmed")).toBeNull();
    });

/** Holds the sheet's next travel at `at` ms once it starts (its guard holds with it). */
async function holdTravel(page: Page, flow: Flow, at = 80) {
  await page.evaluate(({ sheetId, at }) => {
    new MutationObserver((_, seen) => {
      const panel = document.querySelector<HTMLElement>(`[data-testid="${sheetId}"][data-morph]`);
      if (!panel) return;
      seen.disconnect();
      for (const a of panel.getAnimations({ subtree: true }).filter((a) => !("animationName" in a) && !("transitionProperty" in a))) {
        a.pause();
        a.currentTime = at;
      }
    }).observe(document.body, { subtree: true, attributes: true, attributeFilter: ["data-morph"] });
  }, { sheetId: SHEET[flow], at });
}

/** The flow at its running step, its travel there over; then the call answers. */
async function toOutcome(page: Page, flow: Flow, release: (ms: number) => Promise<unknown>) {
  await authorize(page, page.getByTestId(GO[flow]));
  await expect.poll(() => page.evaluate((c) => window.__dwFixture!.calls.includes(c as never), CALL[flow]), { timeout: 15_000 }).toBe(true);
  await atRest(page, flow);
  await record(page, flow);
  await release(0);
}

/** A tap at the middle of `box`; a mouse press on WebKit, whose touch's click comes too late to tell (a real touch
 * sequence needs Chromium's protocol). */
const press = (page: Page, project: string, box: { x: number; y: number; width: number; height: number }) =>
  project === "iphone-webkit" ? page.mouse.click(box.x + box.width / 2, box.y + box.height / 2) : page.touchscreen.tap(box.x + box.width / 2, box.y + box.height / 2);

/** Resolves the frame `button` shows in the flow's sheet while its step is new. */
const whileNew = (page: Page, flow: Flow, button: string) =>
  page.waitForFunction(({ sheetId, button }) => !!document.querySelector(`[data-testid="${sheetId}"][data-unarmed] [data-testid="${button}"]`), { sheetId: SHEET[flow], button }, { polling: "raf", timeout: 15_000 });

for (const { flow, o, button } of [
  { flow: "platform" as Flow, o: "failed", button: "platform-send-retry" },
  { flow: "balance" as Flow, o: "pending", button: "pay-balance-done" },
  { flow: "route" as Flow, o: "unknown", button: "pay-route-go" },
  { flow: "shielded" as Flow, o: "done", button: "shielded-done" },
])
  test(`${flow} ${o}: a tap on ${button} while the step is new presses nothing; tapped again after, it acts`, async ({ page }, info) => {
    // A loaded engine can take longer than the guard to deliver the tap: the flow is run again until it lands inside.
    let during: Rec | null = null;
    for (let attempt = 0; attempt < 3 && !during; attempt++) {
      await reach(page, flow, info.project.name);
      await outcome(page, flow, o);
      await toOutcome(page, flow, await holdCall(page, flow));
      await whileNew(page, flow, button);
      const box = (await page.getByTestId(button).boundingBox())!;
      await press(page, info.project.name, box);
      await expect(page.locator(`[data-testid="${SHEET[flow]}"][data-unarmed]`)).toHaveCount(0);
      await page.waitForTimeout(300);
      const rec = await stop(page);
      if (rec.downs.some((d) => d.type === "pointerdown" && d.unarmed)) during = rec;
    }
    if (!during) throw new Error("no tap landed while the step was new in three runs");
    expect(during.downs.filter((d) => d.type === "pointerdown").map((d) => d.unarmed), "the tap went down while the step was new").toEqual([true]);
    expect(during.clicks, "clicks while the step was new").toEqual([]);
    expect(during.calls.filter((c) => /^(platform_send_quote|contact_pay|platform_send|shielded_send|send_route_start|send_route_finish)$/.test(c)), "funds calls from the dropped tap").toEqual([]);
    await record(page, flow);
    await page.getByTestId(button).tap();
    await pressed(page);
    expect((await stop(page)).clicks.map((c) => c.target), "the same button pressed again").toContain(button);
  });

for (const { flow, o, done } of [
  { flow: "platform" as Flow, o: "done", done: "platform-send-done" },
  { flow: "balance" as Flow, o: "sent", done: "pay-balance-done" },
  { flow: "shielded" as Flow, o: "done", done: "shielded-done" },
])
  test(`${flow} ${o}: Enter on the focused Done presses nothing while the step is new; a fresh Enter after closes it`, async ({ page }, info) => {
    let during: Rec | null = null;
    for (let attempt = 0; attempt < 3 && !during; attempt++) {
      await reach(page, flow, info.project.name);
      await outcome(page, flow, o);
      await toOutcome(page, flow, await holdCall(page, flow));
      await page.waitForFunction(({ sheetId, done }) => document.activeElement === document.querySelector(`[data-testid="${sheetId}"][data-unarmed] [data-testid="${done}"]`), { sheetId: SHEET[flow], done }, { polling: "raf", timeout: 15_000 });
      await page.keyboard.press("Enter");
      await expect(page.locator(`[data-testid="${SHEET[flow]}"][data-unarmed]`)).toHaveCount(0);
      await page.waitForTimeout(100);
      const rec = await stop(page);
      if (rec.downs.some((d) => d.type === "keydown" && d.unarmed)) during = rec;
    }
    if (!during) throw new Error("no Enter landed while the step was new in three runs");
    expect(during.downs.filter((d) => d.type === "keydown").map((d) => d.unarmed), "Enter went down while the step was new").toEqual([true]);
    expect(during.clicks, "presses while new").toEqual([]);
    await expect(page.getByTestId(SHEET[flow])).toBeVisible();
    await expect(page.getByTestId(done)).toBeFocused();
    await page.keyboard.press("Enter");
    await expect(page.getByTestId(SHEET[flow])).toHaveCount(0);
  });

// A step that lasts less than its travel: the next starts from where the sheet is, one motion, no bounce.
for (const { flow, o } of [
  { flow: "platform" as Flow, o: "failed" },
  { flow: "platform" as Flow, o: "done" },
  { flow: "balance" as Flow, o: "sent" },
  { flow: "shielded" as Flow, o: "done" },
])
  for (const ms of [0, 60, 100])
    test(`${flow} ${o}: running for ${ms} ms, the sheet goes from its confirm's height to its outcome's in one motion`, async ({ page }, info) => {
      await reach(page, flow, info.project.name);
      await outcome(page, flow, o);
      await record(page, flow);
      const release = await holdCall(page, flow);
      await authorize(page, page.getByTestId(GO[flow]));
      await release(ms);
      await expect.poll(async () => isOutcome((await page.evaluate(() => (window as unknown as { __rec: Rec }).__rec.frames.at(-1)?.step ?? null))), { timeout: 15_000 }).toBe(true);
      await atRest(page, flow);
      await page.waitForTimeout(300);
      await frame2(page);
      const rec = await stop(page);
      // The funds call starts a moment after Sending shows, so an answer this quick can still reach the page after the
      // hold. Inside the hold (its travel made within the hold and a frame of the travel into Sending), the sheet goes
      // from Confirm to the outcome in one motion, never past either end; after it, from where it is.
      const [into, out] = rec.heights;
      const inHold = !out || out.t - into.t <= 130;
      info.annotations.push({ type: "outcome", description: inHold ? "inside the hold" : `after the hold (${Math.round(out.t - into.t)} ms)` });
      const shown = rec.frames.filter((f) => !f.grant && f.step !== null && f.top !== null);
      const start = shown.filter((f) => f.step!.startsWith("confirm|")).at(-1)!;
      const end = shown.at(-1)!;
      if (inHold) {
        const tops = shown.slice(shown.indexOf(start)).map((f) => f.top!);
        const [lo, hi] = [Math.min(start.top!, end.top!) - 0.5, Math.max(start.top!, end.top!) + 0.5];
        expect(tops.filter((t) => t < lo || t > hi), `tops past either end (${start.top} → ${end.top})`).toEqual([]);
        const dir = Math.sign(end.top! - start.top!);
        expect(tops.slice(1).filter((t, i) => (t - tops[i]) * dir < -0.5), "tops against the motion").toEqual([]);
      }
      expectTravels(rec, `${flow} ${o} running ${ms} ms`);
      // The outcome's guard counts 200 ms from its own first frame, whatever the steps before it held.
      const first = rec.frames.find((f) => isOutcome(f.step))!;
      expectGuard(rec, first);
      expect(rec.clicks.map((c) => c.target)).toEqual([GO[flow]]);
    });

// The sheet keeps its height a moment only on its way into Sending (`stepHolds`), which the payment passes through;
// into an outcome from rest it travels at once, so it lands as its guard lets go.
for (const { flow, o } of [
  { flow: "balance" as Flow, o: "sent" },
  { flow: "platform" as Flow, o: "failed" },
  { flow: "shielded" as Flow, o: "done" },
  { flow: "route" as Flow, o: "unknown" },
])
  test(`${flow} ${o}: the sheet holds its height into Sending, and travels into the outcome at once`, async ({ page }, info) => {
    await reach(page, flow, info.project.name);
    await outcome(page, flow, o);
    await record(page, flow);
    const release = await holdCall(page, flow);
    await authorize(page, page.getByTestId(GO[flow]));
    await atRest(page, flow);
    await release(0);
    await expect.poll(async () => isOutcome((await page.evaluate(() => (window as unknown as { __rec: Rec }).__rec.frames.at(-1)?.step ?? null))), { timeout: 15_000 }).toBe(true);
    await atRest(page, flow);
    await frame2(page);
    const rec = await stop(page);
    // Its travel into Sending waits the hold (counted by the animation from its first frame); into the outcome, from
    // rest, it does not wait at all. (A frame's own clock is no measure of it: WebKit tells observers a frame late.)
    expect(rec.heights.map((h) => h.delay), "each travel's wait: into Sending, then into the outcome").toEqual([100, 0]);
    expect(rec.frames.filter((f) => isSending(f.step)).length, "Sending shown").toBeGreaterThan(0);
  });

// A lost reply arriving as the sheet travels into Sending shows at once at its own height, as on main: the travel and
// the guard end as it comes (its step has no key).
test("balance lost during the travel into Sending: one geometry from its first frame, nothing travelling or guarded", async ({ page }, info) => {
  // The fixture loses the reply 150 ms after the call: inside the hold and travel into Sending (100 + 200 ms).
  await reach(page, "balance", info.project.name, "&delay=150");
  await outcome(page, "balance", "lost");
  await record(page, "balance");
  await authorize(page, page.getByTestId(GO.balance));
  await expect(page.getByTestId("pay-balance-outcome-title")).toHaveAttribute("data-state", "lost", { timeout: 15_000 });
  await page.waitForTimeout(500);
  await frame2(page);
  const rec = await stop(page);
  const lost = rec.frames.filter((f) => f.step !== null && f.step.startsWith("lost|"));
  expect(lost.length, "lost frames").toBeGreaterThan(0);
  const sending = rec.frames.filter((f) => f.step?.startsWith("running|"));
  expect(sending.some((f) => f.morph), "it came as the sheet travelled").toBe(true);
  expect([...new Set(lost.map((f) => `${f.top}/${f.h}`))], "the lost result per frame").toHaveLength(1);
  expect(lost.filter((f) => f.morph || f.unarmed), "travelling or guarded").toEqual([]);
  await expect(page.locator(`[data-testid="${SHEET.balance}"]:is([data-morph], [data-unarmed], [data-step-travel])`)).toHaveCount(0);
});

const own = (page: Page, flow: Flow) => page.evaluate((sheetId) => {
  const p = document.querySelector<HTMLElement>(`[data-testid="${sheetId}"]`)!;
  const r = p.getBoundingClientRect();
  return { top: r.top, h: r.height, morph: p.hasAttribute("data-morph"), unarmed: p.hasAttribute("data-unarmed"), animations: p.getAnimations({ subtree: true }).filter((a) => !("animationName" in a) && !("transitionProperty" in a) && a.playState !== "finished").length, style: p.getAttribute("style") };
}, SHEET[flow]);

for (const how of ["away", "resize"] as const)
  test(`platform failed: ${how === "away" ? "leaving the app" : "the screen's height changing"} mid-travel ends the travel at once at the sheet's own height`, async ({ page }, info) => {
    await reach(page, "platform", info.project.name);
    await outcome(page, "platform", "failed");
    const release = await holdCall(page, "platform");
    await authorize(page, page.getByTestId(GO.platform));
    await expect.poll(() => page.evaluate((c) => window.__dwFixture!.calls.includes(c as never), CALL.platform), { timeout: 15_000 }).toBe(true);
    await atRest(page, "platform");
    await holdTravel(page, "platform");
    // Leaving the app is timed in the page, in the outcome's first moment, while its guard certainly holds.
    if (how === "away")
      await page.evaluate((sheetId) => {
        const W = window as unknown as { __away: { before: boolean; after: boolean; morph: boolean } | null };
        W.__away = null;
        new MutationObserver((_, seen) => {
          const panel = document.querySelector<HTMLElement>(`[data-testid="${sheetId}"][data-morph]`);
          if (!panel) return;
          seen.disconnect();
          const before = panel.hasAttribute("data-unarmed");
          window.__dwFixture!.shellEvent({ kind: "presence", state: "away" });
          window.__dwFixture!.shellEvent({ kind: "presence", state: "front" });
          // The shell's word reaches the sheets within a frame; the guard's own 200 ms are far off.
          requestAnimationFrame(() => requestAnimationFrame(() => (W.__away = { before, after: panel.hasAttribute("data-unarmed"), morph: panel.hasAttribute("data-morph") })));
        }).observe(document.body, { subtree: true, attributes: true, attributeFilter: ["data-morph"] });
      }, SHEET.platform);
    await release(0);
    await expect(page.getByTestId("platform-send-outcome-title")).toBeVisible({ timeout: 15_000 });
    if (how === "away") {
      await expect.poll(() => page.evaluate(() => (window as unknown as { __away: unknown }).__away)).not.toBeNull();
      expect(await page.evaluate(() => (window as unknown as { __away: unknown }).__away), "guarded and travelling before, neither after").toEqual({ before: true, after: false, morph: false });
    } else {
      await expect(page.locator(`[data-testid="${SHEET.platform}"][data-morph]`)).toHaveCount(1, { timeout: 15_000 });
      const v = page.viewportSize()!;
      await page.setViewportSize({ width: v.width, height: v.height - 120 });
    }
    await frame2(page);
    const at = await own(page, "platform");
    expect(at.morph, "travelling").toBe(false);
    expect(at.animations, "animations left").toBe(0);
    expect(at.style ?? "").toBe("");
    await expect(page.getByTestId(SHEET.platform)).not.toHaveAttribute("data-unarmed");
    await page.getByTestId("platform-send-done").tap();
    await expect(page.getByTestId(SHEET.platform)).toHaveCount(0);
  });

test("platform failed: a lock mid-travel takes the sheet, its travel and its guard; nothing is left listening", async ({ page }, info) => {
  await reach(page, "platform", info.project.name);
  await outcome(page, "platform", "failed");
  const release = await holdCall(page, "platform");
  await authorize(page, page.getByTestId(GO.platform));
  await expect.poll(() => page.evaluate((c) => window.__dwFixture!.calls.includes(c as never), CALL.platform), { timeout: 15_000 }).toBe(true);
  await atRest(page, "platform");
  await holdTravel(page, "platform");
  await release(0);
  await expect(page.locator(`[data-testid="${SHEET.platform}"][data-morph]`)).toHaveCount(1, { timeout: 15_000 });
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }));
  await expect(page.locator(".sheet[data-morph], .sheet[data-unarmed]")).toHaveCount(0);
});

test("shielded unknown: the pending send still closes with its toast in one frame, nothing travelling", async ({ page }, info) => {
  await reach(page, "shielded", info.project.name);
  await outcome(page, "shielded", "unknown");
  await record(page, "shielded");
  const release = await holdCall(page, "shielded");
  await authorize(page, page.getByTestId(GO.shielded));
  await release(800);
  await expect(page.getByTestId(SHEET.shielded)).toHaveCount(0, { timeout: 15_000 });
  await frame2(page);
  const rec = await stop(page);
  const i = rec.frames.findIndex((f) => f.step === null && f.toast);
  expect(i, "the toast's frame").toBeGreaterThan(0);
  expect(rec.frames[i - 1].step ?? "", "the frame before it").toMatch(/^running\|/);
  expect(rec.frames.filter((f) => f.step !== null && /^done\|/.test(f.step)), "a pending outcome painted").toEqual([]);
  expect(rec.frames.filter((f) => f.leaving > 0)).toEqual([]);
});

test("under reduced motion a step does not travel, and still takes no press for 200 ms", async ({ page }, info) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  let got: Rec | null = null;
  for (let attempt = 0; attempt < 3 && !got; attempt++) {
    await reach(page, "platform", info.project.name);
    await outcome(page, "platform", "failed");
    await toOutcome(page, "platform", await holdCall(page, "platform"));
    await whileNew(page, "platform", "platform-send-retry");
    const box = (await page.getByTestId("platform-send-retry").boundingBox())!;
    await press(page, info.project.name, box);
    await expect(page.locator(`[data-testid="${SHEET.platform}"][data-unarmed]`)).toHaveCount(0);
    await frame2(page);
    const r = await stop(page);
    if (r.downs.some((d) => d.type === "pointerdown" && d.unarmed)) got = r;
  }
  if (!got) throw new Error("no tap landed while the step was new in three runs");
  const rec = got;
  expect(rec.frames.filter((f) => f.morph), "frames travelling").toEqual([]);
  expect(rec.heights, "height animations").toEqual([]);
  expect(rec.downs.filter((d) => d.type === "pointerdown").map((d) => d.unarmed)).toEqual([true]);
  expect(rec.clicks).toEqual([]);
  const first = rec.frames.find((f) => isOutcome(f.step))!;
  expect(first.unarmed).toBe(true);
  expectGuard(rec, first);
});

// Enter held from the grant's passphrase field: it submits once; the repeats press nothing on any step.
for (const { flow, o } of [
  { flow: "balance" as Flow, o: "sent" },
  { flow: "balance" as Flow, o: "notSent" },
  { flow: "platform" as Flow, o: "done" },
  { flow: "platform" as Flow, o: "failed" },
  { flow: "shielded" as Flow, o: "done" },
  { flow: "shielded" as Flow, o: "refused" },
  { flow: "route" as Flow, o: "sent" },
  { flow: "route" as Flow, o: "unknown" },
])
  test(`${flow} ${o}: Enter held from the passphrase field pays once and presses nothing after`, async ({ page }, info) => {
    await reach(page, flow, info.project.name, "&unlock=passphrase");
    await outcome(page, flow, o);
    await record(page, flow);
    await page.getByTestId(GO[flow]).tap();
    const field = page.getByTestId("grant-sheet").locator("input[type=password]");
    await field.waitFor({ timeout: 15_000 });
    await field.fill("demo");
    await field.focus();
    await page.keyboard.down("Enter");
    for (let i = 0; i < 60; i++) {
      await page.waitForTimeout(30);
      await page.keyboard.down("Enter");
    }
    await page.keyboard.up("Enter");
    await expect.poll(async () => isOutcome((await page.evaluate(() => (window as unknown as { __rec: Rec }).__rec.frames.at(-1)?.step ?? null))), { timeout: 15_000 }).toBe(true);
    await atRest(page, flow);
    await page.waitForTimeout(flow === "route" ? 2000 : 300);
    const rec = await stop(page);
    expect(rec.calls.filter((c) => c === CALL[flow]), "funds calls").toHaveLength(1);
    expect(rec.clicks.map((c) => c.target).filter((t) => t !== GO[flow] && t !== "grant-sheet-submit"), "presses after the passphrase").toEqual([]);
    expectTravels(rec, `${flow} ${o}`);
  });

// The outcome's Details panel measures the room above it once the sheet is at its own height: opened (and closed and
// opened again) while the sheet holds and travels, it neither loops nor leaves the sheet anywhere but its height.
// (Of the four flows only pay-a-contact's outcome has one on a phone; Shielded's Details is a sheet of its own.)
for (const { flow, o, toggle } of [{ flow: "balance" as Flow, o: "sent", toggle: "pay-balance-details-toggle" }])
  for (const cap of [false, true])
    test(`${flow} ${o}${cap ? ", 360 × 640 ×1.3" : ""}: Details opened while the outcome holds and travels measures once it lands`, async ({ page }, info) => {
      if (cap) await page.setViewportSize({ width: 360, height: 640 });
      await reach(page, flow, info.project.name, cap ? "&textScale=1.3" : "");
      await outcome(page, flow, o);
      const release = await holdCall(page, flow);
      await authorize(page, page.getByTestId(GO[flow]));
      // As the outcome commits (its hold), 150 ms in and 250 ms in (its travel), the toggle is clicked from the page.
      await page.evaluate(({ sheetId, toggle }) => {
        new MutationObserver((_, seen) => {
          const panel = document.querySelector<HTMLElement>(`[data-testid="${sheetId}"][data-step-travel]`);
          const t = panel?.querySelector<HTMLElement>(`[data-testid="${toggle}"]`);
          if (!panel || !t) return;
          seen.disconnect();
          t.click();
          setTimeout(() => panel.querySelector<HTMLElement>(`[data-testid="${toggle}"]`)?.click(), 150);
          setTimeout(() => panel.querySelector<HTMLElement>(`[data-testid="${toggle}"]`)?.click(), 250);
        }).observe(document.body, { subtree: true, attributes: true, attributeFilter: ["data-step-travel"] });
      }, { sheetId: SHEET[flow], toggle });
      await record(page, flow);
      await release(400);
      await expect(page.getByTestId(toggle)).toHaveAttribute("aria-expanded", "true", { timeout: 15_000 });
      await expect(page.locator("[data-step-travel]")).toHaveCount(0);
      await page.waitForTimeout(300);
      await frame2(page);
      const rec = await stop(page);
      expect(rec.heights.length, "travels").toBeGreaterThan(0);
      expectTravels(rec, `${flow} ${o} with Details`);
      await expect(page.getByTestId("screen-error")).toHaveCount(0);
      // Open, its panel is inside the sheet and the screen.
      const fits = await page.evaluate(({ sheetId, toggle }) => {
        const sheet = document.querySelector<HTMLElement>(`[data-testid="${sheetId}"]`)!.getBoundingClientRect();
        const panel = document.getElementById(document.querySelector(`[data-testid="${toggle}"]`)!.getAttribute("aria-controls")!)!.getBoundingClientRect();
        return panel.top >= sheet.top - 0.5 && panel.bottom <= Math.min(sheet.bottom, innerHeight) + 0.5;
      }, { sheetId: SHEET[flow], toggle });
      expect(fits, "the open Details inside the sheet").toBe(true);
    });

/** The sheet at rest: its box and every box in it that has a test id (its Details panel's too, laid out closed). */
const boxesAtRest = async (page: Page, sheetId: string) => {
  await expect(page.locator(`[data-testid="${sheetId}"]:not([data-unarmed], [data-morph], [data-step-travel])`)).toHaveCount(1, { timeout: 15_000 });
  await page.waitForTimeout(300);
  await frame2(page);
  return page.evaluate((id) => {
    const sheet = document.querySelector<HTMLElement>(`[data-testid="${id}"]`)!;
    const box = (el: Element) => {
      const r = el.getBoundingClientRect();
      return [r.top, r.left, r.width, r.height];
    };
    // The room its Details keeps above it, and the room the panel opens over.
    const details = sheet.querySelector<HTMLElement>('[data-testid="pay-balance-details"]');
    const room = details && [parseFloat(details.style.marginBlockStart || "0"), parseFloat(details.querySelector<HTMLElement>(".details-panel")!.style.getPropertyValue("--room") || "0")];
    return Object.fromEntries([["sheet", box(sheet)], ...(room ? [["reserve, room", room]] : []), ...[...sheet.querySelectorAll("[data-testid]")].map((el, i) => [`${el.getAttribute("data-testid")}#${i}`, box(el)])]) as Record<string, number[]>;
  }, sheetId);
};
const SIZES = [
  { label: "", extra: "" },
  { label: ", 360 × 640 ×1.3", extra: "&textScale=1.3", size: { width: 360, height: 640 } },
];

/** The boxes of `got` that are not where `want` has them. */
const movedBoxes = (got: Record<string, number[]>, want: Record<string, number[]>) =>
  Object.entries(got).filter(([k, b]) => !want[k] || b.some((v, i) => Math.abs(v - want[k][i]) > 0.5)).map(([k, b]) => `${k}: ${b.map((v) => v.toFixed(1))} vs ${want[k]?.map((v) => v.toFixed(1))}`);

// An outcome that mounts while the step before it still holds or travels (Sending answered at once) travels straight
// to where one that mounts after rests: its Details keeps the room above it it needs, measured before the travel
// aims, so nothing moves once the travel's last frame is drawn; opening Details at rest moves nothing either.
for (const { label, extra, size } of SIZES)
  for (const ms of [0, 80, 150, 200, 230, 250, 300])
    test(`balance sent${label}: answered ${ms} ms into Sending, the outcome travels straight to where it rests after a long Sending`, async ({ page }, info) => {
      test.setTimeout(120_000);
      const settled = async (answer: number) => {
        if (size) await page.setViewportSize(size);
        await reach(page, "balance", info.project.name, extra);
        await outcome(page, "balance", "sent");
        await record(page, "balance");
        const release = await holdCall(page, "balance");
        await authorize(page, page.getByTestId(GO.balance));
        await release(answer);
        await expect(page.getByTestId("pay-balance-details-toggle")).toBeVisible({ timeout: 15_000 });
        const boxes = await boxesAtRest(page, SHEET.balance);
        return { boxes, rec: await stop(page) };
      };
      const want = (await settled(800)).boxes;
      const { boxes: got, rec } = await settled(ms);
      expect(movedBoxes(got, want), "boxes off where a long Sending rests them").toEqual([]);
      expect(Object.keys(got)).toEqual(Object.keys(want));
      // Every frame after the travel's last animated one is where the sheet rests, and it heads there all along.
      const shown = rec.frames.filter((f) => !f.grant && f.top !== null);
      // It travelled (an engine as starved as WebKit here can paint none of it); every frame painted after its last
      // travelling one, or from the outcome's first if none was, is where it rests.
      expect(rec.heights.length, "the outcome travels").toBeGreaterThan(0);
      const last = Math.max(shown.findLastIndex((f) => f.morph), shown.findIndex((f) => isOutcome(f.step)) - 1);
      const rest = shown.at(-1)!;
      const tops = shown.slice(shown.findIndex((f) => isOutcome(f.step))).map((f) => f.top!);
      const dir = Math.sign(rest.top! - tops[0]);
      expect(tops.slice(1).filter((t, i) => (t - tops[i]) * dir < -0.5), "tops against the motion").toEqual([]);
      expect(shown.slice(last + 1).filter((f) => Math.abs(f.top! - rest.top!) > 0.5 || Math.abs(f.h! - rest.h!) > 0.5).map((f) => `${f.t.toFixed(0)}: ${f.top} ${f.h}`), `frames off its rest after its travel: ${JSON.stringify(shown.slice(Math.max(0, last - 3)).map((f) => [Math.round(f.t), f.step, f.top, f.h, f.morph, f.vh]))}`).toEqual([]);
      // Opening Details at rest moves nothing.
      await page.getByTestId("pay-balance-details-toggle").click();
      await expect(page.getByTestId("pay-balance-details-toggle")).toHaveAttribute("aria-expanded", "true");
      expect(movedBoxes(await boxesAtRest(page, SHEET.balance), got), "boxes moved by opening Details").toEqual([]);
      await expect(page.getByTestId("screen-error")).toHaveCount(0);
    });

// Details opened as the sheet starts to travel to its outcome (or a second on, where an engine too busy to paint it shows no
// travel), and at times from the moment the outcome mounts, rests open over the room above it, its content whole
// and its Show in Activity under a press.
for (const { label, extra, size } of SIZES)
  for (const answer of [0, 200])
  for (const at of [0, 100, 200, 250, 300])
    test(`balance sent${label}: answered ${answer} ms into Sending, Details opened ${at} ms into the outcome rests open and whole`, async ({ page }, info) => {
      if (size) await page.setViewportSize(size);
      await reach(page, "balance", info.project.name, extra);
      await outcome(page, "balance", "sent");
      const release = await holdCall(page, "balance");
      await authorize(page, page.getByTestId(GO.balance));
      await page.evaluate((at) => {
        const W = window as unknown as { __opened: boolean | null; __travelled: boolean };
        W.__opened = null;
        W.__travelled = false;
        new MutationObserver((_, seen) => {
          const toggle = document.querySelector('[data-testid="pay-balance-details-toggle"]');
          if (!toggle) return;
          const open = () => {
            if (W.__opened) return;
            W.__opened = true;
            seen.disconnect();
            const now = document.querySelector<HTMLElement>('[data-testid="pay-balance-details-toggle"]')!;
            W.__travelled = now.closest("[data-step-travel]") !== null;
            now.click();
          };
          if (at === 0 && toggle.closest("[data-step-travel]")) open();
          if (W.__opened === null) setTimeout(open, at === 0 ? 1_000 : at);
          W.__opened ??= false;
        }).observe(document.body, { subtree: true, childList: true, attributes: true, attributeFilter: ["data-step-travel"] });
      }, at);
      await release(answer);
      await expect.poll(() => page.evaluate(() => (window as unknown as { __opened: unknown }).__opened), { timeout: 15_000 }).toBe(true);
      if (at === 0 && !(await page.evaluate(() => (window as unknown as { __travelled: boolean }).__travelled))) console.log("Details opened with no travel seen");
      await expect(page.getByTestId("pay-balance-details-toggle")).toHaveAttribute("aria-expanded", "true");
      await boxesAtRest(page, SHEET.balance);
      const open = await page.evaluate((sheetId) => {
        const sheet = document.querySelector<HTMLElement>(`[data-testid="${sheetId}"]`)!.getBoundingClientRect();
        const panel = document.querySelector<HTMLElement>('[data-testid="pay-balance-details-panel"]')!;
        const content = panel.querySelector<HTMLElement>(".details-panel-content")!;
        const p = panel.getBoundingClientRect();
        const show = document.querySelector<HTMLElement>('[data-testid="pay-balance-show"]')!;
        const s = show.getBoundingClientRect();
        const hit = document.elementFromPoint(s.left + s.width / 2, s.top + s.height / 2);
        return {
          inside: p.top >= sheet.top - 0.5 && p.bottom <= Math.min(sheet.bottom, innerHeight) + 0.5,
          whole: panel.clientHeight + 0.5 >= Math.min(content.offsetHeight, 160),
          showInPanel: s.top >= p.top - 0.5 && s.bottom <= p.bottom + 0.5,
          hit: !!hit && show.contains(hit),
        };
      }, SHEET.balance);
      expect(open).toEqual({ inside: true, whole: true, showInPanel: true, hit: true });
      await page.getByTestId("pay-balance-show").click();
      await expect(page.getByTestId(SHEET.balance)).toHaveCount(0);
    });

/** A press on the dimming above the sheet. */
const pressDimming = async (page: Page, flow: Flow, project: string) => {
  const top = (await page.getByTestId(SHEET[flow]).boundingBox())!.y;
  const at = { x: 20, y: Math.max(4, top / 2), width: 0, height: 0 };
  await press(page, project, at);
};

// Outside a step's guard, the dimming does what it does on main: closes a sheet that may close, and not one held open.
test("balance: the dimming does not close the sheet while it sends, and closes its outcome once the guard is over", async ({ page }, info) => {
  await reach(page, "balance", info.project.name);
  await outcome(page, "balance", "notSent");
  const release = await holdCall(page, "balance");
  await authorize(page, page.getByTestId(GO.balance));
  await expect(page.locator(`[data-testid="${SHEET.balance}"]:not([data-unarmed], [data-morph]) [data-testid="pay-balance-body"][data-step="running"]`)).toHaveCount(1, { timeout: 15_000 });
  await pressDimming(page, "balance", info.project.name);
  await page.waitForTimeout(300);
  await expect(page.getByTestId(SHEET.balance), "held open while it sends").toBeVisible();
  await release(0);
  await expect(page.locator(`[data-testid="${SHEET.balance}"]:not([data-unarmed], [data-morph]) [data-testid="pay-balance-outcome-title"]`)).toHaveCount(1, { timeout: 15_000 });
  await pressDimming(page, "balance", info.project.name);
  await expect(page.getByTestId(SHEET.balance)).toHaveCount(0);
});

test("platform: the dimming takes a sending sheet away once the guard is over, as on main", async ({ page }, info) => {
  await reach(page, "platform", info.project.name);
  await outcome(page, "platform", "done");
  const release = await holdCall(page, "platform");
  await authorize(page, page.getByTestId(GO.platform));
  await expect(page.locator(`[data-testid="${SHEET.platform}"]:not([data-unarmed], [data-morph]) [data-testid="platform-send-body"][data-step="running"]`)).toHaveCount(1, { timeout: 15_000 });
  await pressDimming(page, "platform", info.project.name);
  await expect(page.getByTestId(SHEET.platform)).toHaveCount(0);
  await release(0);
});

// A lost payment that settles changes only its words, as on main: nothing moves, nothing is guarded, Done takes the
// first press as it settles.
test("balance lost then sent: as it settles the sheet stays put, and Done takes the first press", async ({ page }, info) => {
  await reach(page, "balance", info.project.name, "&delay=150");
  await outcome(page, "balance", "lost");
  await authorize(page, page.getByTestId(GO.balance));
  await expect(page.getByTestId("pay-balance-outcome-title")).toHaveAttribute("data-state", "lost", { timeout: 15_000 });
  await page.waitForTimeout(400);
  await record(page, "balance");
  await page.waitForFunction(() => document.querySelector('[data-testid="pay-balance-outcome-title"]:not([data-state="lost"])'), undefined, { polling: "raf", timeout: 15_000 });
  const box = (await page.getByTestId("pay-balance-done").boundingBox())!;
  await press(page, info.project.name, box);
  await expect(page.getByTestId(SHEET.balance)).toHaveCount(0);
  const rec = await stop(page);
  const shown = rec.frames.filter((f) => f.step !== null);
  expect([...new Set(shown.map((f) => `${f.top}/${f.h}/${f.foot}`))], "the sheet per frame").toHaveLength(1);
  expect(shown.filter((f) => f.morph || f.unarmed), "travelling or guarded").toEqual([]);
  expect(rec.heights, "travels").toEqual([]);
  expect(rec.clicks.map((c) => c.target)).toEqual(["pay-balance-done"]);
});

// Every way a travel ends takes its mark off (the after-each check reads it): here the sheet closing while it travels.
test("platform failed: the sheet closed mid-travel leaves no travel and no mark", async ({ page }, info) => {
  await reach(page, "platform", info.project.name);
  await outcome(page, "platform", "failed");
  const release = await holdCall(page, "platform");
  await authorize(page, page.getByTestId(GO.platform));
  await expect.poll(() => page.evaluate((c) => window.__dwFixture!.calls.includes(c as never), CALL.platform), { timeout: 15_000 }).toBe(true);
  await atRest(page, "platform");
  await holdTravel(page, "platform");
  await release(0);
  await expect(page.locator(`[data-testid="${SHEET.platform}"][data-step-travel]`)).toHaveCount(1, { timeout: 15_000 });
  // Its × from the page: a press would wait for the guard.
  await page.evaluate((sheetId) => document.querySelector<HTMLElement>(`[data-testid="${sheetId}"] .sheet-close`)!.click(), SHEET.platform);
  await expect(page.getByTestId(SHEET.platform)).toHaveCount(0);
});

// ---- Found in review ----

/** A point on the dimming above the sheet. */
const dimPoint = (page: Page, sheetId: string) => page.evaluate((id) => {
  const top = document.querySelector<HTMLElement>(`[data-testid="${id}"]`)!.getBoundingClientRect().top;
  return { x: 20, y: Math.max(4, Math.round(top / 2)) };
}, sheetId);
const armedNow = (page: Page, sheetId: string) => page.waitForFunction((id) => !document.querySelector(`[data-testid="${id}"][data-unarmed]`), sheetId, { polling: "raf", timeout: 15_000 });

// A touch on the dimming counts by where it began (its mousedown comes after it lifts): begun while the step is new it
// closes nothing, even lifted after; begun on a sheet at rest it closes the sheet, even lifted inside a new step's
// guard; one that slid onto the sheet leaves nothing behind for the next.
for (const { flow, o } of [
  { flow: "platform" as Flow, o: "failed" },
  { flow: "shielded" as Flow, o: "done" },
  { flow: "route" as Flow, o: "unknown" },
  { flow: "balance" as Flow, o: "pending" },
])
  test(`${flow} ${o}: a touch on the dimming begun while the step is new and lifted after closes nothing`, async ({ page }, info) => {
    test.skip(info.project.name === "iphone-webkit", "a real touch sequence needs Chromium's protocol");
    const cdp = await page.context().newCDPSession(page);
    let started = false;
    for (let attempt = 0; attempt < 3 && !started; attempt++) {
      await reach(page, flow, info.project.name);
      await outcome(page, flow, o);
      await toOutcome(page, flow, await holdCall(page, flow));
      await page.waitForFunction((id) => !!document.querySelector(`[data-testid="${id}"][data-unarmed]`), SHEET[flow], { polling: "raf", timeout: 15_000 });
      const p = await dimPoint(page, SHEET[flow]);
      await cdp.send("Input.dispatchTouchEvent", { type: "touchStart", touchPoints: [{ x: p.x, y: p.y }] });
      started = (await stop(page)).downs.some((d) => d.type === "pointerdown" && d.unarmed);
      await armedNow(page, SHEET[flow]);
      await cdp.send("Input.dispatchTouchEvent", { type: "touchEnd", touchPoints: [] });
    }
    if (!started) throw new Error("no touch began while the step was new in three runs");
    await page.waitForTimeout(400);
    await expect(page.getByTestId(SHEET[flow]), "still open").toBeVisible();
    // A fresh tap on the dimming once the step is at rest closes it, as on main.
    const p = await dimPoint(page, SHEET[flow]);
    await page.touchscreen.tap(p.x, p.y);
    await expect(page.getByTestId(SHEET[flow])).toHaveCount(0);
  });

/** Lifts a touch held on the dimming; resolves whether its mousedown (which a touch makes as it lifts) came while
 * the sheet's step was new. */
async function liftWhenNew(page: Page, cdp: import("@playwright/test").CDPSession) {
  await page.evaluate(() => {
    const W = window as unknown as { __downNew: boolean | null };
    W.__downNew = null;
    window.addEventListener("mousedown", () => (W.__downNew = !!document.querySelector(".sheet:is([data-unarmed], [data-step-travel])")), { capture: true, once: true });
  });
  await cdp.send("Input.dispatchTouchEvent", { type: "touchEnd", touchPoints: [] });
  await expect.poll(() => page.evaluate(() => (window as unknown as { __downNew: boolean | null }).__downNew), { timeout: 5_000 }).not.toBeNull();
  return page.evaluate(() => (window as unknown as { __downNew: boolean }).__downNew);
}

// A touch begun on the dimming while a step is at rest and lifted as the next step comes lands where that step is
// taking its place: it closes nothing, as on main, where that step is there at once. Sending at rest, then its outcome;
// an outcome at rest, then Try again's Confirm.
for (const { flow, o, label } of [
  { flow: "platform" as Flow, o: "failed", label: "Sending at rest, lifted as the outcome comes" },
  { flow: "balance" as Flow, o: "sent", label: "Sending at rest, lifted as the outcome comes" },
  { flow: "platform" as Flow, o: "retry", label: "the outcome at rest, lifted as Try again's Confirm comes" },
])
  test(`${flow} ${o}: a touch on the dimming begun with ${label} closes nothing`, async ({ page }, info) => {
    test.skip(info.project.name === "iphone-webkit", "a real touch sequence needs Chromium's protocol");
    const cdp = await page.context().newCDPSession(page);
    let landed = false;
    for (let attempt = 0; attempt < 3 && !landed; attempt++) {
      await reach(page, flow, info.project.name);
      await outcome(page, flow, o === "retry" ? "failed" : o);
      const release = await holdCall(page, flow);
      await authorize(page, page.getByTestId(GO[flow]));
      await expect.poll(() => page.evaluate((c) => window.__dwFixture!.calls.includes(c as never), CALL[flow]), { timeout: 15_000 }).toBe(true);
      await atRest(page, flow);
      if (o === "retry") {
        await release(0);
        await expect(page.getByTestId("platform-send-retry")).toBeVisible({ timeout: 15_000 });
        await atRest(page, flow);
      }
      const p = await dimPoint(page, SHEET[flow]);
      await cdp.send("Input.dispatchTouchEvent", { type: "touchStart", touchPoints: [{ x: p.x, y: p.y }] });
      if (o === "retry") await page.evaluate(() => document.querySelector<HTMLElement>('[data-testid="platform-send-retry"]')!.click());
      else await release(0);
      // Lifted in the new step's first moments.
      await page.waitForFunction((id) => !!document.querySelector(`[data-testid="${id}"][data-unarmed]`), SHEET[flow], { polling: "raf", timeout: 15_000 });
      landed = await liftWhenNew(page, cdp);
    }
    if (!landed) throw new Error("no lift landed while the step was new in three runs");
    await page.waitForTimeout(400);
    await expect(page.getByTestId(SHEET[flow]), "still open").toBeVisible();
    if (o === "retry") await expect(page.getByTestId("platform-send-go")).toBeVisible();
    else await expect(page.getByTestId(flow === "balance" ? "pay-balance-outcome-title" : "platform-send-outcome-title")).toBeVisible();
  });

test("platform failed: a touch begun on the dimming while the step is new that slides onto the sheet leaves the next tap free", async ({ page }, info) => {
  test.skip(info.project.name === "iphone-webkit", "a real touch sequence needs Chromium's protocol");
  const cdp = await page.context().newCDPSession(page);
  await reach(page, "platform", info.project.name);
  await outcome(page, "platform", "failed");
  await toOutcome(page, "platform", await holdCall(page, "platform"));
  await page.waitForFunction((id) => !!document.querySelector(`[data-testid="${id}"][data-unarmed]`), SHEET.platform, { polling: "raf", timeout: 15_000 });
  const p = await dimPoint(page, SHEET.platform);
  const box = (await page.getByTestId(SHEET.platform).boundingBox())!;
  await cdp.send("Input.dispatchTouchEvent", { type: "touchStart", touchPoints: [{ x: p.x, y: p.y }] });
  await cdp.send("Input.dispatchTouchEvent", { type: "touchMove", touchPoints: [{ x: p.x, y: box.y + 40 }] });
  await cdp.send("Input.dispatchTouchEvent", { type: "touchMove", touchPoints: [{ x: box.x + box.width / 2, y: box.y + box.height / 2 }] });
  await cdp.send("Input.dispatchTouchEvent", { type: "touchEnd", touchPoints: [] });
  await armedNow(page, SHEET.platform);
  await page.waitForTimeout(300);
  await expect(page.getByTestId(SHEET.platform)).toBeVisible();
  const q = await dimPoint(page, SHEET.platform);
  await page.touchscreen.tap(q.x, q.y);
  await expect(page.getByTestId(SHEET.platform)).toHaveCount(0);
});

// The guard's 200 ms can end before the travel does (its hold and 200 ms): a press on the dimming begun while the
// sheet still travels closes nothing either; once it rests, the dimming closes it, as on main.
for (const { flow, o } of [
  { flow: "platform" as Flow, o: "failed" },
  { flow: "balance" as Flow, o: "sent" },
])
  test(`${flow} ${o}: a press on the dimming after the guard while the sheet still travels closes nothing`, async ({ page }, info) => {
    await reach(page, flow, info.project.name);
    await outcome(page, flow, o);
    const release = await holdCall(page, flow);
    await authorize(page, page.getByTestId(GO[flow]));
    await expect.poll(() => page.evaluate((c) => window.__dwFixture!.calls.includes(c as never), CALL[flow]), { timeout: 15_000 }).toBe(true);
    await atRest(page, flow);
    await holdTravel(page, flow, 150);
    await release(0);
    await armedNow(page, SHEET[flow]);
    await expect(page.locator(`[data-testid="${SHEET[flow]}"][data-step-travel]`), "still travelling").toHaveCount(1);
    const p = await dimPoint(page, SHEET[flow]);
    await press(page, info.project.name, { x: p.x, y: p.y, width: 0, height: 0 });
    await page.waitForTimeout(400);
    await expect(page.getByTestId(SHEET[flow]), "still open").toBeVisible();
    await page.evaluate((id) => {
      for (const a of document.querySelector<HTMLElement>(`[data-testid="${id}"]`)!.getAnimations({ subtree: true })) a.play();
    }, SHEET[flow]);
    await expect(page.locator("[data-step-travel]")).toHaveCount(0, { timeout: 15_000 });
    const q = await dimPoint(page, SHEET[flow]);
    await press(page, info.project.name, { x: q.x, y: q.y, width: 0, height: 0 });
    await expect(page.getByTestId(SHEET[flow])).toHaveCount(0);
  });

// An Enter held from inside a new step's guard presses nothing, through the guard's end and after the sheet is gone;
// released, a fresh Enter presses once. Every focusable control of each outcome, and the running step's × where the
// sheet may close while it sends.
// (Shielded's form reads its quote again by itself after a send: no press asks for it.)
const FUNDS_OR_QUOTE = /^(platform_send_quote|contact_pay|platform_send|shielded_send|send_route_start|send_route_finish|contact_pay_quote)$/;
for (const { flow, o, control } of [
  { flow: "platform" as Flow, o: "failed", control: "platform-send-retry" },
  { flow: "platform" as Flow, o: "failed", control: "platform-send-view" },
  { flow: "platform" as Flow, o: "failed", control: "platform-send-done" },
  { flow: "platform" as Flow, o: "failed", control: "×" },
  { flow: "platform" as Flow, o: "done", control: "platform-send-done" },
  { flow: "platform" as Flow, o: "running", control: "×" },
  { flow: "balance" as Flow, o: "sent", control: "pay-balance-done" },
  { flow: "balance" as Flow, o: "sent", control: "pay-balance-details-toggle" },
  { flow: "balance" as Flow, o: "pending", control: "pay-balance-show" },
  { flow: "balance" as Flow, o: "pending", control: "pay-balance-done" },
  { flow: "balance" as Flow, o: "pending", control: "×" },
  { flow: "shielded" as Flow, o: "done", control: "shielded-done" },
  { flow: "shielded" as Flow, o: "refused", control: "shielded-close" },
  { flow: "shielded" as Flow, o: "refused", control: "×" },
  { flow: "route" as Flow, o: "unknown", control: "pay-route-go" },
  { flow: "route" as Flow, o: "unknown", control: "×" },
])
  test(`${flow} ${o}: Enter held on ${control} from inside the step's guard presses nothing; a fresh Enter after does, once`, async ({ page }, info) => {
    const sel = control === "×" ? `[data-testid="${SHEET[flow]}"] .sheet-close` : `[data-testid="${control}"]`;
    let got: Rec | null = null;
    for (let attempt = 0; attempt < 3 && !got; attempt++) {
      await reach(page, flow, info.project.name);
      await outcome(page, flow, o === "running" ? "done" : o);
      const release = await holdCall(page, flow);
      if (o === "running") {
        await record(page, flow);
        await authorize(page, page.getByTestId(GO[flow]));
      } else await toOutcome(page, flow, release);
      // Focus goes to the control in the step's first guarded moment, from the page.
      await page.evaluate(({ sheetId, sel, running }) => new Promise<void>((done) => {
        const look = () => {
          const el = document.querySelector<HTMLElement>(`[data-testid="${sheetId}"][data-unarmed] ${sel.replace(`[data-testid="${sheetId}"] `, "")}`);
          const step = document.querySelector(`[data-testid="${sheetId}"] [data-step]`)?.getAttribute("data-step");
          if (el && (!running || step === "running")) {
            el.focus();
            return done();
          }
          requestAnimationFrame(look);
        };
        look();
      }), { sheetId: SHEET[flow], sel, running: o === "running" });
      await page.keyboard.down("Enter");
      for (let i = 0; i < 20; i++) {
        await page.waitForTimeout(30);
        await page.keyboard.down("Enter");
      }
      await armedNow(page, SHEET[flow]);
      for (let i = 0; i < 10; i++) {
        await page.waitForTimeout(30);
        await page.keyboard.down("Enter");
      }
      await page.keyboard.up("Enter");
      await page.waitForTimeout(300);
      const r = await stop(page);
      if (r.downs.find((d) => d.type === "keydown")?.unarmed) got = r;
      if (o === "running") await release(0).catch(() => undefined);
    }
    if (!got) throw new Error("no Enter went down while the step was new in three runs");
    expect(got.clicks.filter((c) => c.target !== GO[flow]), "presses from the held Enter").toEqual([]);
    expect(got.calls.filter((c) => FUNDS_OR_QUOTE.test(c)).filter((c) => o !== "running" || c !== CALL[flow]), "funds or quote calls from it").toEqual([]);
    await expect(page.getByTestId(SHEET[flow]), "still open").toBeVisible();
    if (o === "running") return;
    await record(page, flow);
    await page.locator(sel).focus();
    await page.keyboard.press("Enter");
    await pressed(page);
    expect((await stop(page)).clicks, "a fresh Enter presses once").toHaveLength(1);
  });

// A press record is kept per press, not per pointer: the same pointer pressed on Try again and lifted off the sheet,
// then pressed on it again at once and held past the first press's own timer and the guard, presses nothing when it
// lifts. (Made in the page, so both go down while the step is new however busy the engine is.)
test("platform failed: a pointer pressed again while the step is new keeps its new press past the first's timer", async ({ page }, info) => {
  await reach(page, "platform", info.project.name);
  await outcome(page, "platform", "failed");
  await toOutcome(page, "platform", await holdCall(page, "platform"));
  const went = await page.evaluate((sheetId) => new Promise<{ unarmed: boolean[]; armedAtUp: boolean }>((done) => {
    const look = () => {
      const panel = document.querySelector<HTMLElement>(`[data-testid="${sheetId}"][data-unarmed]`);
      const retry = panel?.querySelector<HTMLElement>('[data-testid="platform-send-retry"]');
      if (!panel || !retry) return requestAnimationFrame(look);
      const at = (type: string, target: Element) => target.dispatchEvent(new PointerEvent(type, { pointerId: 7, pointerType: "mouse", isPrimary: true, bubbles: true, cancelable: true, composed: true }));
      const unarmed = [panel.hasAttribute("data-unarmed")];
      at("pointerdown", retry);
      at("pointerup", document.body);
      at("pointerdown", retry);
      unarmed.push(panel.hasAttribute("data-unarmed"));
      // Lifted once the first press's 300 ms timer has run and the guard is over (well before a held press's second):
      // its click comes then.
      const down = performance.now();
      const lift = () => {
        if (performance.now() - down < 600 || panel.hasAttribute("data-unarmed")) return void setTimeout(lift, 5);
        const armedAtUp = !panel.hasAttribute("data-unarmed");
        at("pointerup", retry);
        retry.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true, composed: true }));
        done({ unarmed, armedAtUp });
      };
      lift();
    };
    look();
  }), SHEET.platform);
  expect(went, "both presses went down while the step was new, the second lifted after it").toEqual({ unarmed: [true, true], armedAtUp: true });
  await page.waitForTimeout(400);
  const rec = await stop(page);
  expect(rec.clicks, "presses").toEqual([]);
  expect(rec.calls.filter((x) => FUNDS_OR_QUOTE.test(x)), "quotes").toEqual([]);
  await expect(page.getByTestId(SHEET.platform)).toBeVisible();
});

// The screen's width changing as a step travels ends the travel at once at the sheet's height for that width.
for (const held of [true, false])
  test(`balance sent: the screen growing narrower ${held ? "while the travel is held" : "as the outcome travels"} ends it at the sheet's height for that width`, async ({ page }, info) => {
    await reach(page, "balance", info.project.name);
    await outcome(page, "balance", "sent");
    const release = await holdCall(page, "balance");
    await authorize(page, page.getByTestId(GO.balance));
    await expect.poll(() => page.evaluate((c) => window.__dwFixture!.calls.includes(c as never), CALL.balance), { timeout: 15_000 }).toBe(true);
    await atRest(page, "balance");
    if (held) await holdTravel(page, "balance");
    await record(page, "balance");
    await release(0);
    await page.waitForFunction((id) => !!document.querySelector(`[data-testid="${id}"][data-step-travel]`), SHEET.balance, { polling: "raf", timeout: 15_000 });
    const v = page.viewportSize()!;
    await page.setViewportSize({ width: v.width - 110, height: v.height });
    await frame2(page);
    if (held) expect(await page.locator(`[data-testid="${SHEET.balance}"]:is([data-morph], [data-step-travel])`).count(), "travelling after the width changed").toBe(0);
    await atRest(page, "balance");
    await page.waitForTimeout(300);
    await frame2(page);
    const rec = await stop(page);
    const end = rec.frames.at(-1)!;
    expect(end.vw).toBe(v.width - 110);
    // From the frame after the first at the new width on: never travelling, never anywhere but the sheet's own height.
    const narrow = rec.frames.filter((f) => f.step !== null && f.vw === end.vw).slice(1);
    expect(narrow.length, "frames at the new width").toBeGreaterThan(5);
    expect(narrow.filter((f) => f.morph || Math.abs(f.h! - end.h!) > 0.5).map((f) => `${f.h}${f.morph ? " travelling" : ""}`), "frames off the sheet's own height").toEqual([]);
    await expect(page.locator("[data-step-travel]")).toHaveCount(0);
  });

/** Platform's failed outcome, recorded, with `key` gone down on its focused Try again while the step is new (a starved
 * engine can let the guard go first: up to three runs). */
async function keyDownWhileNew(page: Page, project: string, key: string) {
  for (let attempt = 0; attempt < 3; attempt++) {
    await reach(page, "platform", project);
    await outcome(page, "platform", "failed");
    await toOutcome(page, "platform", await holdCall(page, "platform"));
    await page.evaluate((sheetId) => new Promise<void>((done) => {
      const look = () => {
        const el = document.querySelector<HTMLElement>(`[data-testid="${sheetId}"][data-unarmed] [data-testid="platform-send-retry"]`);
        if (el) return done(void el.focus());
        requestAnimationFrame(look);
      };
      look();
    }), SHEET.platform);
    await page.keyboard.down(key);
    if (await page.evaluate(() => (window as unknown as { __rec: Rec }).__rec.downs.find((d) => d.type === "keydown")?.unarmed)) return;
    await page.keyboard.up(key);
  }
  throw new Error(`no ${key === " " ? "Space" : key} went down while the step was new in three runs`);
}

// The held Enter's repeats press nothing after the sheet is gone either: the form's own Review, which focus returns
// to, takes none of them.
test("platform failed: an Enter held from inside the guard presses nothing on the form after the sheet closes", async ({ page }, info) => {
  await keyDownWhileNew(page, info.project.name, "Enter");
  await stop(page);
  await armedNow(page, SHEET.platform);
  // The sheet goes while the key is still down (its × from the page).
  await page.evaluate((sheetId) => document.querySelector<HTMLElement>(`[data-testid="${sheetId}"] .sheet-close`)!.click(), SHEET.platform);
  await expect(page.getByTestId(SHEET.platform)).toHaveCount(0);
  await record(page, "platform");
  for (let i = 0; i < 15; i++) {
    await page.waitForTimeout(30);
    await page.keyboard.down("Enter");
  }
  await page.keyboard.up("Enter");
  await page.waitForTimeout(300);
  const after = await stop(page);
  expect(after.clicks, "presses after the sheet went").toEqual([]);
  expect(after.calls.filter((c) => FUNDS_OR_QUOTE.test(c)), "quotes or sends after it").toEqual([]);
});

// Space pressed while the step is new and let go after the guard presses nothing (a button presses on Space's release).
test("platform failed: Space held on Try again from inside the guard and let go after presses nothing; a fresh Space does", async ({ page }, info) => {
  await keyDownWhileNew(page, info.project.name, " ");
  for (let i = 0; i < 10; i++) {
    await page.waitForTimeout(30);
    await page.keyboard.down(" ");
  }
  await armedNow(page, SHEET.platform);
  await page.keyboard.up(" ");
  await page.waitForTimeout(300);
  const rec = await stop(page);
  expect(rec.downs.find((d) => d.type === "keydown")?.unarmed, "Space went down while the step was new").toBe(true);
  expect(rec.clicks, "presses").toEqual([]);
  expect(rec.calls.filter((c) => FUNDS_OR_QUOTE.test(c)), "quotes").toEqual([]);
  await record(page, "platform");
  await page.getByTestId("platform-send-retry").focus();
  await page.keyboard.press(" ");
  await pressed(page);
  expect((await stop(page)).clicks.map((c) => c.target)).toEqual(["platform-send-retry"]);
});
