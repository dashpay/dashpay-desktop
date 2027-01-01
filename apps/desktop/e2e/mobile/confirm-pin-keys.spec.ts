import { expect, test, type Page } from "./base";
import { IDENTITY } from "../../src/fixture/dashpay";
import { LANGS } from "../languageFit";
import { openPhone, settle } from "./phone";
import { sendFromDash } from "../helpers";

// Pay's review on a PIN wallet without biometrics (issue 2436): every key of its pad and its dots are whole,
// on screen and take their taps, nothing drawn over them, on every phone size and text size, in every state
// the pad shows (its first frame, four digits typed, Wrong PIN, the wait after three), and none of them moves
// between those states.

const os = (name: string) => (name.startsWith("android") ? "android" : "ios");
// Each size with the insets of the phones that have it: the status bar and the home indicator take their rows.
const SIZES = [
  [360, 640, "&safeTop=24&safeBottom=16"],
  [360, 740, "&safeTop=24&safeBottom=16"],
  [375, 667, "&safeTop=20"],
  [390, 844, "&safeTop=47&safeBottom=34"],
] as const;
const KEYS = [..."1234567890"].map((d) => `pay-confirm-pin-key-${d}`).concat("pay-confirm-pin-delete");

type Box = { x: number; y: number; width: number; height: number };

/** The rows the phone keeps for itself (status bar, home indicator or gesture bar), from a size's insets. */
const safeArea = (insets: string) => ({ top: Number(/safeTop=(\d+)/.exec(insets)?.[1] ?? 0), bottom: Number(/safeBottom=(\d+)/.exec(insets)?.[1] ?? 0) });

/** Each key's and the dots' boxes; whether they lie whole inside the safe area; and whether a tap at their
 * centre and at four inner points (a fifth in from each corner) would reach them, nothing drawn over them. */
const padState = (page: Page, safe: { top: number; bottom: number }) =>
  page.evaluate(
    ([ids, safe]) => {
      const out: Record<string, { box: Box; reached: boolean[]; inView: boolean }> = {};
      const view = { w: window.innerWidth, top: safe.top, bottom: window.innerHeight - safe.bottom };
      for (const id of [...ids, "pay-confirm-pin-dots"]) {
        const el = document.querySelector(`[data-testid="${id}"]`)!;
        const r = el.getBoundingClientRect();
        const at = (fx: number, fy: number) => [r.left + r.width * fx, r.top + r.height * fy] as const;
        const points = [at(0.5, 0.5), at(0.2, 0.2), at(0.8, 0.2), at(0.2, 0.8), at(0.8, 0.8)];
        // The dots take no taps: what is drawn on top at their points must be the dots themselves.
        const reached = points.map(([x, y]) => {
          const top = document.elementsFromPoint(x, y)[0];
          return top !== undefined && (top === el || el.contains(top) || (id.endsWith("-dots") && top.contains(el)));
        });
        out[id] = { box: { x: r.x, y: r.y, width: r.width, height: r.height }, reached, inView: r.top >= view.top - 0.5 && r.left >= 0 && r.bottom <= view.bottom + 0.5 && r.right <= view.w + 0.5 };
      }
      return out;
    },
    [KEYS, safe] as const,
  );

/** Every painted frame from the first one the pad (or the pad's held room) is drawn in, once the sheet has stopped
 * sliding: read at the start of the next frame (what the last one painted), and on a timer too, in case an engine
 * stops calling frames back. Each read: the body's scroll; whether every key lies whole inside what the body shows
 * of it and inside the safe area; whether Total and the fee (money), and with them who is paid (facts), are whole
 * on screen; and what lies across the edge the review scrolls under (the facts card's foot while it is pinned, else
 * the body's top). */
const watchPad = (safe: { top: number; bottom: number }) => {
  const w = window as unknown as { __padFrames: { scroll: number; whole: boolean; facts: boolean; money: boolean; someKey: boolean; tail: boolean; cut: string[]; size: string; painted: boolean; at: number }[] };
  w.__padFrames = [];
  // A layout no resize observer has seen yet (changed since the last frame, its observers still to run in the
  // coming one) was never painted: a frame is read only while the body has the size they last saw.
  let watched: Element | null = null;
  let seen = "";
  const size = (el: Element) => `${el.clientWidth}x${el.clientHeight}`;
  const sizes = new ResizeObserver(() => {
    if (watched) seen = size(watched);
  });
  const read = (painted: boolean) => {
    const credential = document.querySelector('[data-testid="pay-confirm-credential"]');
    const body = credential?.closest(".sheet-body");
    const sheet = body?.closest(".sheet");
    const keys = credential ? [...credential.querySelectorAll('[data-testid^="pay-confirm-pin-key-"], [data-testid="pay-confirm-pin-delete"]')] : [];
    if (body && body !== watched) {
      watched = body;
      seen = "";
      sizes.disconnect();
      sizes.observe(body);
    }
    if (!body || !sheet || keys.length === 0 || (painted && seen !== size(body)) || !sheet.getAnimations({ subtree: true }).every((a) => a.playState !== "running" || a.effect?.getTiming().iterations === Infinity)) return;
    const b = body.getBoundingClientRect();
    const top = Math.max(b.top, safe.top);
    const bottom = Math.min(b.bottom, window.innerHeight - safe.bottom);
    const inside = (el: Element | null) => {
      if (!el) return false;
      const r = el.getBoundingClientRect();
      return r.top >= top - 0.5 && r.bottom <= bottom + 0.5;
    };
    const factsCard = body.querySelector('.confirm > [data-testid="pay-confirm-facts"]');
    const stuck = factsCard !== null && getComputedStyle(factsCard).position === "sticky" && Math.abs(factsCard.getBoundingClientRect().top - b.top) <= 0.5;
    const edge = stuck ? factsCard!.getBoundingClientRect().bottom : b.top;
    const blocks = [...body.querySelectorAll(".confirm > :not(.detail-list), .confirm .detail-list > .detail-row")].filter((el) => el.getBoundingClientRect().height > 0 && !(stuck && factsCard!.contains(el)));
    const cut = blocks.filter((el) => {
      const r = el.getBoundingClientRect();
      // A scroll is whole pixels: within one, a block meets the edge.
      return r.top < edge - 1 && r.bottom > edge + 1;
    }).map((el) => `${el.getAttribute("data-testid") ?? el.className} ${Math.round(el.getBoundingClientRect().top - edge)}..${Math.round(el.getBoundingClientRect().bottom - edge)}`);
    const payees = [...body.querySelectorAll('[data-testid="pay-confirm-address"], [data-testid^="pay-confirm-recipient-"]')];
    const money = inside(body.querySelector('[data-testid="pay-confirm-total"]')) && inside(body.querySelector('[data-testid="pay-confirm-fee"]'));
    // A key some of which shows can take a tap.
    const someKey = keys.some((el) => {
      const r = el.getBoundingClientRect();
      return r.bottom > top + 0.5 && r.top < bottom - 0.5;
    });
    const tail = parseFloat(factsCard?.parentElement?.style.getPropertyValue("--facts-pinned-top") || "0") < 0;
    w.__padFrames.push({ scroll: body.scrollTop, whole: keys.every(inside), facts: money && payees.length > 0 && payees.every(inside), money, someKey, tail, cut, size: size(body), painted, at: Math.round(sheet.getBoundingClientRect().top) });
  };
  const tick = () => {
    read(true);
    requestAnimationFrame(tick);
  };
  requestAnimationFrame(tick);
  // Should an engine stop calling frames back, a timer reads on: what it reads counts only if no frame was read, and
  // once the body has the size and the sheet the place it ends at (a state it only passed through may never have
  // been painted).
  setInterval(() => read(false), 50);
};

/** The review's Total: whole between the sheet's header and its body's bottom edge, and nothing drawn over it. */
const readFrames = (page: Page) =>
  page.evaluate(() => {
    const all = (window as unknown as { __padFrames: { scroll: number; whole: boolean; facts: boolean; money: boolean; someKey: boolean; tail: boolean; cut: string[]; size: string; painted: boolean; at: number }[] }).__padFrames;
    const painted = all.filter((f) => f.painted);
    if (painted.length > 0) return painted;
    const body = document.querySelector('[data-testid="pay-confirm-credential"]')?.closest(".sheet-body");
    const final = body ? `${body.clientWidth}x${body.clientHeight}` : "";
    const at = body ? Math.round(body.closest(".sheet")!.getBoundingClientRect().top) : NaN;
    return all.filter((f) => f.size === final && f.at === at);
  });

/** The frames read so far; with no frame called back, once the timer has read the state the review settled in. */
async function padFrames(page: Page) {
  let frames = await readFrames(page);
  for (let i = 0; frames.length === 0 && i < 40; i++) {
    await page.waitForTimeout(50);
    frames = await readFrames(page);
  }
  return frames;
}

/** What the review keeps on screen now: the last read of a body of the size it has now. The last painted read can be from
 * before the screen changed size: a frame is read only when the next one starts, and a busy browser may start none. */
async function keepsNow(page: Page) {
  const read = () =>
    page.evaluate(() => {
      const body = document.querySelector('[data-testid="pay-confirm-credential"]')!.closest(".sheet-body")!;
      const all = (window as unknown as { __padFrames: { someKey: boolean; tail: boolean; size: string }[] }).__padFrames;
      return all.filter((f) => f.size === `${body.clientWidth}x${body.clientHeight}`).at(-1) ?? null;
    });
  await expect.poll(read, "a read of the review at its present size").not.toBeNull();
  return (await read())!;
}

/** Each of these whole between the sheet's header and its body's foot, and nothing drawn over its centre. */
const seen = (page: Page, ids: string[]) =>
  page.evaluate((ids) => {
    const out: Record<string, boolean> = {};
    for (const id of ids) {
      const el = document.querySelector(`[data-testid="${id}"]`);
      const body = el?.closest(".sheet-body");
      if (!el || !body) {
        out[id] = false;
        continue;
      }
      const header = body.closest(".sheet")!.querySelector(".sheet-header")!;
      const r = el.getBoundingClientRect();
      const b = body.getBoundingClientRect();
      const top = Math.max(header.getBoundingClientRect().bottom, b.top);
      const hit = document.elementsFromPoint(r.left + r.width / 2, r.top + r.height / 2)[0];
      out[id] = r.top >= top - 0.5 && r.bottom <= b.bottom + 0.5 && hit !== undefined && el.contains(hit);
    }
    return out;
  }, ids);

const totalSeen = (page: Page) =>
  page.evaluate(() => {
    const total = document.querySelector('[data-testid="pay-confirm-total"]')!;
    const body = total.closest(".sheet-body")!;
    const header = body.closest(".sheet")!.querySelector(".sheet-header")!;
    const r = total.getBoundingClientRect();
    const top = Math.max(header.getBoundingClientRect().bottom, body.getBoundingClientRect().top);
    const hit = document.elementsFromPoint(r.left + r.width / 2, r.top + r.height / 2)[0];
    return { whole: r.top >= top - 0.5 && r.bottom <= body.getBoundingClientRect().bottom + 0.5, uncovered: hit !== undefined && total.contains(hit), scrolled: body.scrollTop };
  });

async function enter(page: Page, digits: string) {
  for (const d of digits) await page.getByTestId(`pay-confirm-pin-key-${d}`).tap();
}

for (const [width, height, insets] of SIZES)
  for (const scale of ["1", "1.3"])
    test(`on a ${width} × ${height} phone at text size ${scale}, the review's PIN pad is whole and takes every tap, in every state`, async ({ page }, info) => {
      await page.setViewportSize({ width, height });
      await page.addInitScript(watchPad, safeArea(insets));
      await openPhone(page, "funded", "light", `&unlock=pin-nobio${insets}&textScale=${scale}`, os(info.project.name));
      await page.getByTestId("tab-money").tap();
      await page.getByTestId("money-send").tap();
      await page.getByTestId("pay-address").fill("yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf");
      await page.getByTestId("compact-title").tap();
      await sendFromDash(page);
      await page.getByTestId("pay-amount").tap().catch(() => undefined);
      for (const k of "0.25") await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
      await page.getByTestId("pay-fee-line").waitFor();
      await page.getByTestId("pay-continue").tap();
      await expect(page.getByTestId("pay-confirm-pin-key-1")).toBeEnabled({ timeout: 15_000 });
      await settle(page);
      // The pad whole in every painted frame once the sheet stopped sliding, the first one included (its scroll is
      // never late); and the payment's Total, which states the figure the header may have scrolled away, whole.
      const frames = await padFrames(page);
      expect(frames.length, "frames with the pad").toBeGreaterThan(0);
      expect(frames.filter((f) => !f.whole).length, `frames with a key not whole (scrolls ${frames.map((f) => f.scroll).join(",")}; ${JSON.stringify(frames.filter((f) => !f.whole).slice(0, 2))})`).toBe(0);
      expect(frames.filter((f) => !f.facts).length, "frames without Total and who is paid whole").toBe(0);
      expect([...new Set(frames.flatMap((f) => f.cut))], `nothing cut at the review's top edge: ${JSON.stringify(frames.map((f) => [f.scroll, f.cut.length]))}`).toEqual([]);
      const total = await totalSeen(page);
      expect(total.whole, `Total whole (scrolled ${total.scrolled})`).toBe(true);
      expect(total.uncovered, "nothing over Total").toBe(true);
      const states: [string, Awaited<ReturnType<typeof padState>>][] = [["first frame", await padState(page, safeArea(insets))]];
      await enter(page, "1234");
      await settle(page);
      states.push(["four digits", await padState(page, safeArea(insets))]);
      await enter(page, "00");
      await expect(page.getByTestId("pay-confirm-pin")).toContainText("Wrong PIN", { timeout: 15_000 });
      await settle(page);
      states.push(["Wrong PIN", await padState(page, safeArea(insets))]);
      await enter(page, "000000");
      await expect(page.getByTestId("pay-confirm-pin")).toContainText("Wrong PIN", { timeout: 15_000 });
      await settle(page);
      await enter(page, "000000");
      await expect(page.getByTestId("pay-confirm-pin")).toContainText(/Try again in|wait/i, { timeout: 15_000 });
      await settle(page);
      states.push(["the wait", await padState(page, safeArea(insets))]);
      // Through the digits, Wrong PIN and the wait too: in every painted frame the keys, who is paid, the fee and Total whole.
      const through = await padFrames(page);
      expect(through.length, "frames through the PIN states").toBeGreaterThan(frames.length);
      expect(through.filter((f) => !f.whole || !f.facts).length, `frames through the PIN states without every key, who is paid, the fee and Total whole (${JSON.stringify(through.filter((f) => !f.whole || !f.facts).slice(0, 2))})`).toBe(0);
      expect([...new Set(through.flatMap((f) => f.cut))], "nothing cut at the review's top edge through the PIN states").toEqual([]);
      const first = states[0][1];
      for (const [name, state] of states)
        for (const [id, s] of Object.entries(state)) {
          expect(s.inView, `${name}: ${id} whole inside the safe area`).toBe(true);
          expect(s.reached, `${name}: ${id} uncovered at its centre and four inner points`).toEqual([true, true, true, true, true]);
          for (const k of ["x", "y", "width", "height"] as const) expect(Math.abs(s.box[k] - first[id].box[k]), `${name}: ${id} ${k} as in the first frame`).toBeLessThanOrEqual(0.5);
        }
    });

async function toReview(page: Page, unlock: string) {
  await page.setViewportSize({ width: 360, height: 740 });
  await openPhone(page, "funded", "light", `&unlock=${unlock}&safeTop=24&safeBottom=16&textScale=1.3`, "android");
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await page.getByTestId("pay-address").fill("yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf");
  await page.getByTestId("compact-title").tap();
  await sendFromDash(page);
  await page.getByTestId("pay-amount").tap().catch(() => undefined);
  for (const k of "0.25") await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
  await page.getByTestId("pay-fee-line").waitFor();
  await page.getByTestId("pay-continue").tap();
}

// Without its action row the PIN step still has every way out: the sheet's ×, a press on the scrim and system
// back each close the review, back to Send with the amount kept. A review that shows Send keeps its row.
test("at the PIN step the review closes by its ×, the scrim and system back; Send keeps its row", async ({ page }, info) => {
  test.skip(info.project.name !== "android-chromium", "one phone");
  const ways: [string, () => Promise<void>][] = [
    ["×", () => page.locator(".sheet:has([data-testid='pay-confirm-credential']) .sheet-close").tap()],
    ["the scrim", () => page.mouse.click(180, 30)],
    ["system back", async () => void (await page.goBack())],
  ];
  await toReview(page, "pin-nobio");
  for (const [way, close] of ways) {
    await expect(page.getByTestId("pay-confirm-pin-key-1")).toBeEnabled({ timeout: 15_000 });
    await settle(page);
    await expect(page.locator(".confirm .sheet-actions")).toBeHidden();
    await close();
    await expect(page.getByTestId("pay-confirm-credential"), `${way} closes the review`).toHaveCount(0);
    await expect(page.getByTestId("pay-amount")).toHaveValue("0.25");
    await page.getByTestId("pay-continue").tap();
  }
  await toReview(page, "passphrase");
  await expect(page.getByTestId("pay-confirm-passphrase")).toBeVisible({ timeout: 15_000 });
  await settle(page);
  await expect(page.locator(".confirm .sheet-actions")).toBeVisible();
  await expect(page.getByTestId("pay-confirm-send")).toBeInViewport({ ratio: 1 });
});

/** A payment's review on a PIN wallet without biometrics, at text size 1.3, with these coins: the mixed-coin
 * payment's (one 0.5 coin and twelve fully mixed ones), paid from mixed coins, gives the longest review. */
async function longReview(page: Page, width: number, height: number, insets: string, system: "ios" | "android", how: { mixed?: boolean; payees?: string[]; amount?: string; payeeAmount?: string; scale?: string; username?: string; lang?: string }) {
  await page.setViewportSize({ width, height });
  await page.addInitScript(watchPad, safeArea(insets));
  await openPhone(page, how.username ? "dashpay-registered" : "funded", "light", `&unlock=pin-nobio${insets}&textScale=${how.scale ?? "1.3"}${how.lang ? `&lang=${how.lang}` : ""}`, system);
  if (how.username) await page.evaluate(([id, username]) => void (window.__dwFixture!.world.dashpay.directory.find((d) => d.identity === id)!.username = username), [IDENTITY.mallory, how.username] as const);
  if (how.mixed) {
    await page.evaluate(`(() => {
      const f = window.__dwFixture;
      const wallet = f.world.wallets[0];
      const c = wallet.coins[0];
      const coin = (vout, amount, extra) => ({ ...c, outpoint: { ...c.outpoint, vout }, amount, spendable: true, confirmations: 10, ...extra });
      wallet.coins = [coin(1, 50_000_000, { coinjoinDenominated: false, coinjoinRounds: null })];
      for (let i = 0; i < 12; i++) wallet.coins.push(coin(10 + i, 10_000_100, { coinjoinDenominated: true, coinjoinRounds: 4 }));
      f.world.coinjoin.settings.enabled = true;
      f.world.coinjoin.settings.targetAmountDash = 1000;
      f.world.coinjoin.mixers[wallet.summary.walletId] = {
        state: "idle", stopReason: null, status: { kind: "idle" },
        progress: { overallPercent: 100, denominatedPercent: 100, partiallyMixedPercent: 100, mixedPercent: 100, averageRounds: 4 },
        sessions: [], queueSize: 0,
      };
      f.emit({ kind: "coinJoin", network: f.world.launch.network.dirName, walletId: wallet.summary.walletId });
    })()`);
  }
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await page.getByTestId("pay-address").fill(how.username ? `dashpay://user?id=${IDENTITY.mallory}&username=${how.username}` : "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf");
  await page.getByTestId("compact-title").tap();
  await sendFromDash(page);
  await page.getByTestId("pay-amount").tap().catch(() => undefined);
  for (const k of how.amount ?? "0.1") await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
  if (how.mixed) {
    await page.getByTestId("pay-options-fold").tap();
    await page.getByTestId("pay-more-options-toggle").tap();
    await page.getByTestId("coin-choice-row").tap();
    await page.getByTestId("coin-choice-mixed").tap();
    await settle(page);
    for (let i = 0; i < 2; i++) {
      const close = page.locator('.sheet:not(:has([data-testid="pay-amount"])) .sheet-close').last();
      if (await close.count()) await close.tap().catch(() => undefined);
      await settle(page);
    }
  }
  // On a phone, Add closes the options and puts the new row on the form.
  for (const [i, payee] of (how.payees ?? []).entries()) {
    await page.getByTestId("pay-options-fold").tap();
    await page.getByTestId("pay-add-recipient").tap();
    await page.getByTestId(`pay-more-${i + 2}-address`).fill(payee);
    await page.getByTestId(`pay-more-${i + 2}-amount`).tap();
    for (const k of how.payeeAmount ?? "1") await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
    await page.getByTestId("compact-title").tap();
    await settle(page);
  }
  await page.getByTestId("pay-fee-line").waitFor();
  await page.getByTestId("pay-continue").tap();
  await expect(page.getByTestId("pay-confirm-pin-key-1")).toBeEnabled({ timeout: 20_000 });
  await settle(page);
}

const fitState = (page: Page) =>
  page.evaluate(() => {
    const facts = document.querySelector('[data-testid="pay-confirm-facts"]') as HTMLElement;
    const cred = document.querySelector('[data-testid="pay-confirm-credential"]') as HTMLElement;
    const body = cred.closest(".sheet-body") as HTMLElement;
    const form = facts.parentElement as HTMLElement;
    return { pinned: form.hasAttribute("data-facts-pinned"), pinTop: form.style.getPropertyValue("--facts-pinned-top"), position: getComputedStyle(facts).position, top: getComputedStyle(facts).top, facts: facts.offsetHeight, cred: cred.offsetHeight, credPad: cred.style.paddingBottom, ch: body.clientHeight, sh: body.scrollHeight, scroll: body.scrollTop, inner: innerHeight, bodyTop: Math.round(body.getBoundingClientRect().top) };
  });

const ALL_KEYS = (page: Page, safe: { top: number; bottom: number }) => padState(page, safe).then((s) => Object.entries(s).filter(([, k]) => !k.inView || k.reached.some((r) => !r)).map(([id]) => id));

// The longest review (eleven mixed coins: the count, the privacy warning and the large left-over between Total and
// the pad): when the pad takes a digit, who is paid and Total are whole on screen above it, the review's own facts
// card pinned, and every key whole; in every frame from the first.
for (const [width, height, insets] of [[360, 640, "&safeTop=24&safeBottom=16"], [360, 740, "&safeTop=24&safeBottom=16"], [375, 667, "&safeTop=20"]] as const)
  test(`the longest review on a ${width} × ${height} phone at text size 1.3: who is paid, Total and every key whole when the pad takes a digit`, async ({ page }, info) => {
    await longReview(page, width, height, insets, os(info.project.name), { mixed: true, amount: "1.05" });
    await expect(page.getByTestId("pay-confirm-mixed-warning")).toBeVisible();
    console.log(`FIT ${width}x${height} ${info.project.name} ` + JSON.stringify(await fitState(page)));
    expect(await seen(page, ["pay-confirm-address", "pay-confirm-total"])).toEqual({ "pay-confirm-address": true, "pay-confirm-total": true });
    expect(await ALL_KEYS(page, safeArea(insets)), "keys not whole or covered").toEqual([]);
    const frames = await padFrames(page);
    expect(frames.length, "frames with the pad").toBeGreaterThan(0);
    expect(frames.filter((f) => !f.whole || !f.facts).length, `frames without every key, who is paid and Total whole (scrolls ${frames.map((f) => f.scroll).join(",")})`).toBe(0);
    expect([...new Set(frames.flatMap((f) => f.cut))], `nothing cut where the review scrolls under its facts (scrolls ${[...new Set(frames.map((f) => f.scroll))].join(",")})`).toEqual([]);
  });

// A username paid at a public address: the review says so under their name, longest in French and for the longest name.
for (const [width, height, insets] of SIZES)
  for (const [name, username, lang] of [["a username", "mallory", "en"], ["the longest username, in French", "w".repeat(63), "fr"]] as const)
    test(`${name} paid at a public address on a ${width} × ${height} phone at text size 1.3: Total and every key whole when the pad takes a digit`, async ({ page }, info) => {
      await longReview(page, width, height, insets, os(info.project.name), { username, lang });
      await expect(page.getByTestId("review-public-recipient")).toContainText(`@${username}`);
      const body = page.getByTestId("pay-confirm-credential").locator("xpath=ancestor::div[contains(@class,'sheet-body')]");
      await body.evaluate((b) => b.scrollTo({ top: b.scrollHeight }));
      await page.waitForTimeout(400);
      expect(await seen(page, ["pay-confirm-fee", "pay-confirm-total"])).toEqual({ "pay-confirm-fee": true, "pay-confirm-total": true });
      expect(await ALL_KEYS(page, safeArea(insets)), "keys not whole or covered").toEqual([]);
      const frames = await padFrames(page);
      expect(frames.length, "frames with the pad").toBeGreaterThan(0);
      expect(frames.filter((f) => f.someKey && !f.money).length, "frames with a key showing and Total or the fee not whole").toBe(0);
    });

// The same with the warning on the fees, which stands under the fee. Where the card then leaves no room for the pad, the
// review opens at its top instead, the pad a scroll away.
for (const [width, height, insets] of SIZES)
  for (const scale of ["1", "1.3"])
    for (const username of ["mallory", undefined])
      test(`${username ? "a username paid at a public address" : "an address"} with a warning on the fees on a ${width} × ${height} phone at text size ${scale}: the facts and the warning in view at opening, the amount and the pad a scroll away at most`, async ({ page }, info) => {
        await longReview(page, width, height, insets, os(info.project.name), { username, amount: "0.0007", scale });
        const warning = page.getByTestId("pay-confirm-fee-warning");
        await expect(warning).toHaveCount(1);
        await expect(page.getByTestId("pay-confirm-fee").locator("dd")).toHaveText(/tDASH.*Fees are \d+% of this amount\.$/);
        const facts = ["pay-confirm-total", "pay-confirm-fee", "pay-confirm-fee-warning", ...(username ? ["review-public-recipient"] : [])];
        expect(await seen(page, facts)).toEqual(Object.fromEntries(facts.map((id) => [id, true])));
        const opensAtPad = (await ALL_KEYS(page, safeArea(insets))).length === 0;
        // Only a username's review on a narrow phone at the larger text has no room for both.
        if (scale === "1" || width > 360 || !username) expect(opensAtPad, "keys not whole or covered").toBe(true);
        else if (!opensAtPad) expect(await seen(page, ["pay-confirm-amount"])).toEqual({ "pay-confirm-amount": true });
        const body = page.getByTestId("pay-confirm-credential").locator("xpath=ancestor::div[contains(@class,'sheet-body')]");
        // A finger scrolls it: a scroll nobody touched is taken back while the sheet settles.
        await body.evaluate((b) => {
          b.dispatchEvent(new Event("touchstart"));
          b.scrollTo({ top: 0 });
        });
        await page.waitForTimeout(1_000);
        expect(await seen(page, ["pay-confirm-amount"])).toEqual({ "pay-confirm-amount": true });
        await body.evaluate((b) => b.scrollTo({ top: b.scrollHeight }));
        await page.waitForTimeout(400);
        expect(await ALL_KEYS(page, safeArea(insets)), "keys not whole or covered").toEqual([]);
        expect(await seen(page, ["pay-confirm-total", "pay-confirm-fee"])).toEqual({ "pay-confirm-total": true, "pay-confirm-fee": true });
      });

for (const [name, amount] of [["their share", "0.0007"], ["most of the payment", "0.0003"]] as const)
  test(`the warning on the fees (${name}) is whole in every language at the largest text size on a 320 px phone`, async ({ page }, info) => {
    test.slow();
    await longReview(page, 320, 640, "&safeTop=24&safeBottom=16", os(info.project.name), { amount, scale: "1.5" });
    for (const lang of ["en", ...LANGS]) {
      await page.evaluate((tag) => window.__dwFixture!.setLanguage(tag), lang);
      await expect(page.locator("html")).toHaveAttribute("lang", lang);
      await settle(page);
      const cut = await page.getByTestId("pay-confirm-fee-warning").evaluate((warning) => {
        const card = warning.closest(".detail-list")!.getBoundingClientRect();
        const words = document.createRange();
        words.selectNodeContents(warning);
        const box = warning.getBoundingClientRect();
        const over = [...words.getClientRects()].filter((r) => r.left < box.left - 0.5 || r.right > box.right + 0.5 || r.top < box.top - 0.5 || r.bottom > box.bottom + 0.5);
        return { text: warning.textContent !== "", outside: box.left < card.left || box.right > card.right, over: over.length, clipped: warning.scrollWidth > warning.clientWidth + 1 };
      });
      expect(cut, lang).toEqual({ text: true, outside: false, over: 0, clipped: false });
    }
  });

// What lies above the pad growing after the sheet settled (a note whose figures arrive late): the pad is fitted
// again, every key whole, Total whole.
test("a block above the pad that grows after the review settled: the pad is fitted again", async ({ page }, info) => {
  const insets = "&safeTop=24&safeBottom=16";
  await longReview(page, 360, 640, insets, os(info.project.name), {});
  await page.waitForTimeout(1200);
  await page.getByTestId("pay-confirm-details").evaluate((el) => {
    (el as HTMLElement).style.minHeight = `${el.getBoundingClientRect().height + 90}px`;
  });
  await page.waitForTimeout(400);
  expect(await ALL_KEYS(page, safeArea(insets)), "keys not whole or covered").toEqual([]);
  expect(await seen(page, ["pay-confirm-total"])).toEqual({ "pay-confirm-total": true });
});

// Two people paid on a 360 × 740 phone: the facts card with both and the pad fit, so both and Total are on screen when the pad takes a
// digit. Three on a 360 × 640 phone: they do not fit; the review opens at its top, every payee read on the way down, and at the pad the
// fee and Total stay pinned above it, every key whole.
test("two people paid on a 360 × 740 phone at text size 1.3: both and Total whole when the pad takes a digit", async ({ page }, info) => {
  const insets = "&safeTop=24&safeBottom=16";
  await longReview(page, 360, 740, insets, os(info.project.name), { payees: ["yMsgnH1xKGa85n4bq2imrZbG2KgrmGttAV"] });
  console.log("TWO " + JSON.stringify(await page.evaluate(() => {
    const facts = document.querySelector('[data-testid="pay-confirm-facts"]') as HTMLElement;
    const cred = document.querySelector('[data-testid="pay-confirm-credential"]') as HTMLElement;
    const body = cred.closest(".sheet-body") as HTMLElement;
    return { rows: [...facts.children].map((r) => (r as HTMLElement).offsetHeight).join(","), gap: getComputedStyle(facts.parentElement as HTMLElement).rowGap, close: (facts.parentElement as HTMLElement).hasAttribute("data-facts-close"), facts: facts.offsetHeight, cred: cred.offsetHeight, ch: body.clientHeight, pb: getComputedStyle(body).paddingBottom, pinned: (facts.parentElement as HTMLElement).hasAttribute("data-facts-pinned"), top: getComputedStyle(facts).top, scroll: body.scrollTop };
  })));
  expect(await seen(page, ["pay-confirm-recipient-0", "pay-confirm-recipient-1", "pay-confirm-total"])).toEqual({ "pay-confirm-recipient-0": true, "pay-confirm-recipient-1": true, "pay-confirm-total": true });
  expect(await ALL_KEYS(page, safeArea(insets)), "keys not whole or covered").toEqual([]);
  // Where they miss it by a little its rows stand closer (an iPhone's home indicator leaves a little more room, so
  // a shorter screen there); on a taller screen they stand as always, and closer again back here.
  const factsHeight = () => page.getByTestId("pay-confirm-facts").evaluate((el) => (el as HTMLElement).offsetHeight);
  const short = os(info.project.name) === "ios" ? 716 : 740;
  await page.setViewportSize({ width: 360, height: short });
  await expect(page.locator(".confirm[data-facts-close][data-facts-pinned]")).toBeVisible();
  const close = await factsHeight();
  await page.setViewportSize({ width: 360, height: 844 });
  await expect.poll(factsHeight, { message: "the rows at their usual height on a taller screen" }).toBeGreaterThan(close);
  await page.setViewportSize({ width: 360, height: short });
  await expect.poll(factsHeight).toBe(close);
  await page.waitForTimeout(400);
  expect(await seen(page, ["pay-confirm-recipient-0", "pay-confirm-recipient-1", "pay-confirm-total"])).toEqual({ "pay-confirm-recipient-0": true, "pay-confirm-recipient-1": true, "pay-confirm-total": true });
  expect(await ALL_KEYS(page, safeArea(insets)), "keys not whole or covered back on the shorter screen").toEqual([]);
});

test("three people paid on a 360 × 640 phone at text size 1.3: the review opens at its top; at the pad, Total and every key whole", async ({ page }, info) => {
  const insets = "&safeTop=24&safeBottom=16";
  await longReview(page, 360, 640, insets, os(info.project.name), { payees: ["yMsgnH1xKGa85n4bq2imrZbG2KgrmGttAV", "yeRZBWYfeNE4yVUHV4ZLs83Ppn9aMRH57A"] });
  const body = page.getByTestId("pay-confirm-credential").locator("xpath=ancestor::div[contains(@class,'sheet-body')]");
  expect(await body.evaluate((b) => b.scrollTop), "opens at its top").toBe(0);
  expect(await seen(page, ["pay-confirm-recipient-0"])).toEqual({ "pay-confirm-recipient-0": true });
  await body.evaluate((b) => b.scrollTo({ top: b.scrollHeight }));
  await page.waitForTimeout(400);
  expect(await seen(page, ["pay-confirm-total", "pay-confirm-fee"])).toEqual({ "pay-confirm-total": true, "pay-confirm-fee": true });
  expect(await ALL_KEYS(page, safeArea(insets)), "keys not whole or covered").toEqual([]);
});

// The screen changing size with the review open (a rotation, a split screen): whether the facts card and the pad
// fit is decided again. In every painted frame after the change, while a key shows: with the card and the pad
// fitting, who is paid, the fee and Total whole; else the fee and Total whole, pinned. Three reviews: three people
// paid from mixed coins (the coin count and the privacy warning between Total and the pad), and two and three
// people paid with nothing between; each opened on a tall phone and shrunk, or opened short and grown.
const MIXED_THREE = { mixed: true, amount: "0.95", payees: ["yMsgnH1xKGa85n4bq2imrZbG2KgrmGttAV", "yeRZBWYfeNE4yVUHV4ZLs83Ppn9aMRH57A"], payeeAmount: "0.05", scale: "1" };
const REVIEWS = {
  "three paid from mixed coins": MIXED_THREE,
  "two paid": { payees: ["yMsgnH1xKGa85n4bq2imrZbG2KgrmGttAV"], scale: "1" },
  "three paid": { payees: ["yMsgnH1xKGa85n4bq2imrZbG2KgrmGttAV", "yeRZBWYfeNE4yVUHV4ZLs83Ppn9aMRH57A"], scale: "1" },
};
const CHANGES: [string, number, number, boolean][] = Object.keys(REVIEWS).flatMap((name) => ([[844, 640], [844, 560], [915, 640], [640, 844]] as const).map(([from, to]): [string, number, number, boolean] => [name, from, to, false]));
// The page called back for no frame after the change, as in a busy browser: the last one read is of the old size.
CHANGES.push(["three paid", 844, 560, true]);
for (const [name, from, to, unread] of CHANGES)
    test(`${name}, the screen ${from} → ${to} tall with the review open${unread ? ", no frame read after it" : ""}: what the review keeps on screen stays whole while a key shows`, async ({ page }, info) => {
      const how: { mixed?: boolean; payees: string[]; amount?: string; payeeAmount?: string; scale?: string } = REVIEWS[name as keyof typeof REVIEWS];
      const insets = "&safeTop=24&safeBottom=16";
      await longReview(page, 390, from, insets, os(info.project.name), how);
      await page.waitForTimeout(1000);
      await page.evaluate(() => void ((window as unknown as { __padFrames: unknown[] }).__padFrames.length = 0));
      if (unread) {
        await page.waitForFunction(() => (window as unknown as { __padFrames: { painted: boolean }[] }).__padFrames.some((f) => f.painted));
        await page.evaluate(() => void (window.requestAnimationFrame = () => 0));
      }
      await page.setViewportSize({ width: 390, height: to });
      await page.waitForTimeout(1200);
      const state = JSON.stringify(await fitState(page));
      const frames = await padFrames(page);
      expect(frames.length, `frames at ${to}`).toBeGreaterThan(0);
      const off = frames.filter((f) => f.someKey && !(f.tail ? f.money : f.facts));
      expect(off.length, `frames with a key showing and what the review keeps not whole: ${JSON.stringify(off.slice(0, 2))}; ${state}`).toBe(0);
      const last = await keepsNow(page);
      if (unread) expect(last.tail, "three paid and the pad do not fit at 560").toBe(true);
      if (!last.tail) {
        const payees = Array.from({ length: how.payees.length + 1 }, (_, i) => `pay-confirm-recipient-${i}`);
        const all = await seen(page, [...payees, "pay-confirm-fee", "pay-confirm-total"]);
        expect(Object.values(all).every(Boolean), `whole card at ${to}: ${JSON.stringify(all)}; ${state}`).toBe(true);
        expect(await ALL_KEYS(page, safeArea(insets)), `keys at ${to}`).toEqual([]);
      } else if (last.someKey) {
        expect(await seen(page, ["pay-confirm-fee", "pay-confirm-total"]), `at ${to}: ${state}`).toEqual({ "pay-confirm-fee": true, "pay-confirm-total": true });
      }
    });

// The window telling its new size before the page is laid out for it (as WebKit can): whether the card and the pad fit is
// decided as for a change told in time.
for (const from of [844, 915])
  test(`three paid, the screen ${from} → 640 tall, told before the page is laid out for it: decided as when told in time`, async ({ page }, info) => {
    await longReview(page, 390, from, "&safeTop=24&safeBottom=16", os(info.project.name), REVIEWS["three paid"]);
    await page.waitForTimeout(1000);
    const at640 = async () => {
      await page.setViewportSize({ width: 390, height: 640 });
      await page.waitForTimeout(1200);
      const { pinTop, scroll, ch, sh } = await fitState(page);
      return { pinTop, scroll, ch, sh };
    };
    const inTime = await at640();
    expect(inTime.scroll, "at its top, as it opens there").toBe(0);
    await page.setViewportSize({ width: 390, height: from });
    await page.waitForTimeout(1200);
    await page.evaluate(() => {
      Object.defineProperty(window, "innerHeight", { get: () => 640, configurable: true });
      window.dispatchEvent(new Event("resize"));
    });
    expect(await at640()).toEqual(inTime);
  });

// The PIN half typed as the screen gets shorter (Android's split screen): the digits in stay in, the keys and Total
// stay on screen, and the next digit counts, typed on a keyboard with the focus still on the sheet's × or tapped.
for (const by of ["keyboard", "finger"] as const)
  test(`three paid, two digits of the PIN in by ${by}, the screen 844 → 640 tall: the keys stay, and the next digit counts`, async ({ page }, info) => {
    const insets = "&safeTop=24&safeBottom=16";
    await longReview(page, 390, 844, insets, os(info.project.name), REVIEWS["three paid"]);
    await page.waitForTimeout(1000);
    const dots = page.getByTestId("pay-confirm-pin-dots");
    const digit = (d: string) => (by === "keyboard" ? page.keyboard.press(d) : page.getByTestId(`pay-confirm-pin-key-${d}`).tap());
    await digit("1");
    await digit("2");
    await expect(dots).toHaveAttribute("data-count", "2");
    await page.setViewportSize({ width: 390, height: 640 });
    await page.waitForTimeout(1200);
    await expect(dots).toHaveAttribute("data-count", "2");
    expect(await seen(page, ["pay-confirm-fee", "pay-confirm-total"])).toEqual({ "pay-confirm-fee": true, "pay-confirm-total": true });
    expect(await ALL_KEYS(page, safeArea(insets)), "keys not whole or covered").toEqual([]);
    await digit("3");
    await expect(dots).toHaveAttribute("data-count", "3");
  });

const reviewBody = (page: Page) => page.getByTestId("pay-confirm-credential").locator("xpath=ancestor::div[contains(@class,'sheet-body')]");

test("three paid, two digits of the PIN in, the screen shorter: who is paid is a scroll away, and the digits stay; taller again, all is as before", async ({ page }, info) => {
  const insets = "&safeTop=24&safeBottom=16";
  await longReview(page, 390, 844, insets, os(info.project.name), REVIEWS["three paid"]);
  await page.waitForTimeout(1000);
  const dots = page.getByTestId("pay-confirm-pin-dots");
  const at = async () => {
    const { pinTop, scroll, ch, sh } = await fitState(page);
    return { pinTop, scroll, ch, sh };
  };
  const tall = await at();
  for (const d of "12") await page.getByTestId(`pay-confirm-pin-key-${d}`).tap();
  await page.setViewportSize({ width: 390, height: 640 });
  await page.waitForTimeout(1200);
  const body = reviewBody(page);
  const drag = async (by: number) => {
    const box = (await body.boundingBox())!;
    const cdp = info.project.name.startsWith("android") ? await page.context().newCDPSession(page) : null;
    if (!cdp) return void (await body.evaluate((b, by) => (b.dispatchEvent(new Event("touchstart")), b.scrollBy(0, by)), by));
    const touch = (type: string, y: number) => cdp.send("Input.dispatchTouchEvent", { type: type as "touchStart", touchPoints: type === "touchEnd" ? [] : [{ x: box.x + 40, y }] });
    const from = box.y + (by < 0 ? 40 : box.height - 40);
    await touch("touchStart", from);
    for (let i = 1; i <= 12; i++) await touch("touchMove", from - (by * i) / 12);
    await touch("touchEnd", from - by);
  };
  await drag(-400);
  await expect.poll(() => seen(page, ["pay-confirm-recipient-0", "pay-confirm-recipient-1", "pay-confirm-recipient-2"])).toEqual({ "pay-confirm-recipient-0": true, "pay-confirm-recipient-1": true, "pay-confirm-recipient-2": true });
  await expect(dots).toHaveAttribute("data-count", "2");
  await drag(400);
  await expect.poll(() => ALL_KEYS(page, safeArea(insets)), { message: "keys not whole or covered, back at the pad" }).toEqual([]);
  await page.setViewportSize({ width: 390, height: 844 });
  await page.waitForTimeout(1200);
  await expect(dots).toHaveAttribute("data-count", "2");
  // WebKit rounds the heights anew after a resize: the end of the scroll can be a pixel further.
  const { scroll, sh, ...rest } = await at();
  expect(rest).toEqual({ pinTop: tall.pinTop, ch: tall.ch });
  expect(Math.abs(scroll - tall.scroll), `scrolled to ${scroll}, before ${tall.scroll}`).toBeLessThanOrEqual(1);
  expect(Math.abs(sh - tall.sh), `${sh} high, before ${tall.sh}`).toBeLessThanOrEqual(1);
  expect(await ALL_KEYS(page, safeArea(insets)), "keys not whole or covered on the tall screen").toEqual([]);
});

// Android's split screen on a 411 × 914 phone, halves alike: 452 is left, under the status bar in the upper half and over
// the gesture bar in the lower one. A phone holds the app upright, so nothing else makes its window this short.
for (const [who, payees] of [["one", []], ["three", REVIEWS["three paid"].payees]] as const)
  for (const [half, top, bottom] of [["upper", 52, 0], ["lower", 0, 24]] as const)
    test(`${who} paid, two digits of the PIN in, then the ${half} half of a split screen: the dots, every key and Total whole, and the next digit counts`, async ({ page }, info) => {
      await longReview(page, 411, 914, "&safeTop=52&safeBottom=24", os(info.project.name), { payees: [...payees], scale: "1" });
      await page.waitForTimeout(1000);
      for (const d of "12") await page.getByTestId(`pay-confirm-pin-key-${d}`).tap();
      const dots = page.getByTestId("pay-confirm-pin-dots");
      await expect(dots).toHaveAttribute("data-count", "2");
      await page.evaluate(({ top, bottom }) => {
        document.documentElement.style.setProperty("--native-safe-top", `${top}px`);
        document.documentElement.style.setProperty("--native-safe-bottom", `${bottom}px`);
      }, { top, bottom });
      await page.setViewportSize({ width: 411, height: 452 });
      await page.waitForTimeout(1200);
      await expect(dots).toHaveAttribute("data-count", "2");
      expect(await ALL_KEYS(page, { top, bottom }), "keys or dots not whole or covered").toEqual([]);
      expect(await seen(page, ["pay-confirm-total"])).toEqual({ "pay-confirm-total": true });
      await page.getByTestId("pay-confirm-pin-key-3").tap();
      await expect(dots).toHaveAttribute("data-count", "3");
    });

// The narrowest phone at the largest text, with little height: the dots and the keys come first, then Total, then the fee.
for (const to of [568, 520, 480])
  test(`three paid, two digits of the PIN in, 320 wide at text size 1.5, the screen 844 → ${to} tall: the dots, every key and Total whole`, async ({ page }, info) => {
    const insets = "&safeTop=24&safeBottom=16";
    await longReview(page, 320, 844, insets, os(info.project.name), { ...REVIEWS["three paid"], scale: "1.5" });
    await page.waitForTimeout(1000);
    await reviewBody(page).evaluate((b) => (b.dispatchEvent(new Event("touchstart")), b.scrollTo({ top: b.scrollHeight })));
    for (const d of "12") await page.getByTestId(`pay-confirm-pin-key-${d}`).tap();
    await page.setViewportSize({ width: 320, height: to });
    await page.waitForTimeout(1200);
    await expect(page.getByTestId("pay-confirm-pin-dots")).toHaveAttribute("data-count", "2");
    expect(await ALL_KEYS(page, safeArea(insets)), "keys or dots not whole or covered").toEqual([]);
    expect(await seen(page, ["pay-confirm-total"])).toEqual({ "pay-confirm-total": true });
  });

// A block above the pad that changes while the sheet slides is measured where the slide has it, a hair beside where it
// ends: the review still scrolls to the whole pixel, and nothing of what goes under the facts shows below them.
test("measured at any point of the sheet's slide, the review leaves nothing showing under its facts", async ({ page }, info) => {
  test.slow(); // it steps through the whole slide: more than 30 s in a WebKit just started
  await longReview(page, 360, 640, "&safeTop=24&safeBottom=16", os(info.project.name), { mixed: true, amount: "1.05", scale: "1" });
  await page.waitForTimeout(1000);
  const shows = await page.evaluate(async () => {
    const facts = document.querySelector<HTMLElement>('[data-testid="pay-confirm-facts"]')!;
    const sheet = facts.closest<HTMLElement>(".sheet")!;
    const details = document.querySelector<HTMLElement>('[data-testid="pay-confirm-details"]')!;
    const frames = () => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done)));
    const height = details.getBoundingClientRect().height;
    const out: number[] = [];
    for (let i = 0; i < 24; i++) {
      sheet.style.transform = `translateY(${(i * 7.3 + i / 13).toFixed(3)}px)`;
      details.style.minHeight = `${height + 1 + (i % 2)}px`;
      await frames();
      sheet.style.transform = "";
      await frames();
      const edge = facts.getBoundingClientRect().bottom;
      out.push(Math.max(0, ...[...facts.parentElement!.children].filter((el) => el !== facts).map((el) => el.getBoundingClientRect()).filter((r) => r.height > 0 && r.top < edge && r.bottom > edge).map((r) => r.bottom - edge)));
    }
    return out;
  });
  expect(Math.max(...shows), `px shown below the facts at each step: ${shows.map((s) => s.toFixed(2)).join(" ")}`).toBeLessThanOrEqual(0.5);
});

// Something other than the user moving the review's scroll while the sheet slides in (on iPhone WebKit, a focus placed at
// the top of the sheet): the pad is fitted again, every key and Total whole once the sheet settled.
test("the review's scroll reset while the sheet slides in: the pad is fitted again", async ({ page }, info) => {
  const insets = "&safeTop=24&safeBottom=16";
  await page.addInitScript(() => {
    // Once the sheet has stopped sliding (what it measures no longer changing), while it still settles.
    const reset = setInterval(() => {
      const body = document.querySelector('[data-testid="pay-confirm-credential"]')?.closest(".sheet-body");
      const sheet = body?.closest(".sheet");
      if (!body || !sheet || body.scrollTop === 0 || document.querySelector(".amount-keypad")) return;
      if (sheet.getAnimations({ subtree: true }).some((a) => a.playState === "running" && a.effect?.getTiming().iterations !== Infinity)) return;
      clearInterval(reset);
      body.scrollTop = 0;
    }, 5);
  });
  await longReview(page, 360, 640, insets, os(info.project.name), {});
  await page.waitForTimeout(1000);
  expect(await ALL_KEYS(page, safeArea(insets)), `keys not whole or covered: ${JSON.stringify(await fitState(page))}`).toEqual([]);
  expect(await seen(page, ["pay-confirm-address", "pay-confirm-total"])).toEqual({ "pay-confirm-address": true, "pay-confirm-total": true });
});

// Once the review settled, the user's own scroll is never undone, and at no scroll position (every 2 px, top to
// bottom) can a key be tapped while Total is not whole on screen.
const SWEEPS: [string, number, number, { mixed?: boolean; amount?: string; payees?: string[] }][] = [
  ["one paid", 360, 640, {}],
  ["the longest review", 360, 640, { mixed: true, amount: "1.05" }],
  ["two paid", 360, 740, { payees: ["yMsgnH1xKGa85n4bq2imrZbG2KgrmGttAV"] }],
  ["three paid", 360, 640, { payees: ["yMsgnH1xKGa85n4bq2imrZbG2KgrmGttAV", "yeRZBWYfeNE4yVUHV4ZLs83Ppn9aMRH57A"] }],
];
for (const [name, width, height, how] of SWEEPS)
  test(`${name} on a ${width} × ${height} phone at text size 1.3, scrolled every 2 px: no key takes a tap while Total is not whole`, async ({ page }, info) => {
    const insets = "&safeTop=24&safeBottom=16";
    await longReview(page, width, height, insets, os(info.project.name), how);
    await page.waitForTimeout(2000);
    const sweep = await page.evaluate((safe) => {
      const body = document.querySelector('[data-testid="pay-confirm-credential"]')!.closest(".sheet-body") as HTMLElement;
      const header = body.closest(".sheet")!.querySelector(".sheet-header")!;
      const keys = [...body.querySelectorAll('[data-testid^="pay-confirm-pin-key-"], [data-testid="pay-confirm-pin-delete"]')];
      const total = body.querySelector('[data-testid="pay-confirm-total"]')!;
      const bad: number[] = [];
      const kept: number[] = [];
      for (let y = 0; y <= body.scrollHeight - body.clientHeight; y += 2) {
        body.scrollTop = y;
        kept.push(body.scrollTop);
        const b = body.getBoundingClientRect();
        const top = Math.max(b.top, header.getBoundingClientRect().bottom, safe.top);
        const bottom = Math.min(b.bottom, window.innerHeight - safe.bottom);
        const tappable = keys.some((k) => {
          const r = k.getBoundingClientRect();
          const x = r.left + r.width / 2;
          const at = r.top + r.height / 2;
          const hit = at > top && at < bottom ? document.elementsFromPoint(x, at)[0] : undefined;
          return hit !== undefined && k.contains(hit);
        });
        const t = total.getBoundingClientRect();
        const hit = document.elementsFromPoint(t.left + t.width / 2, t.top + t.height / 2)[0];
        const whole = t.top >= top - 0.5 && t.bottom <= bottom + 0.5 && hit !== undefined && total.contains(hit);
        if (tappable && !whole) bad.push(y);
      }
      return { bad, undone: kept.filter((at, i) => Math.abs(at - Math.min(i * 2, body.scrollHeight - body.clientHeight)) > 1).length, positions: kept.length };
    }, safeArea(insets));
    expect(sweep.positions, "positions swept").toBeGreaterThan(0);
    expect(sweep.undone, "the user's scroll undone").toBe(0);
    expect(sweep.bad, "scroll positions with a key to tap and Total not whole").toEqual([]);
  });
