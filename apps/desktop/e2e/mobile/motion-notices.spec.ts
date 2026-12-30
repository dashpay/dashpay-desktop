import { expect, test, type Page } from "./base";
import { FIXTURE_PASSPHRASE, FIXTURE_WALLET_ID } from "../../src/fixture/scenarios";
import { openPhone, settle } from "./phone";
import { navDone, type Surface } from "./removedRows";
import { endLeaving, holdLeaving, lefts, removeAndWatch, watchLeaving } from "./leaving";

// On a phone, Home's join offer and the notices the user puts away collapse out of Home as a removed row does
// (components/leavingRows.tsx), the tray's room above the last of them going with it; one that goes any other way
// goes in one frame. A notice whose going brings back the join offer (hidden while any notice stands) gives it its
// place at once, as before.

const TRAY = '[data-testid="home-notices"]';
const HISTORY = '[data-testid="history-header"]';
const COLUMN = ".page-overview .page-column";
const OFFER = ".page-overview .home-join-row:not(.home-notice)";

/** Opens Home on `scenario`. */
async function home(page: Page, scenario: string, extra = "") {
  await openPhone(page, scenario, "light", extra);
  await page.getByTestId("hero-amount").waitFor();
  await page.locator(HISTORY).waitFor();
  await settle(page);
}

/** The join offer put away before Home opens: no offer waits behind the notices. */
const noOffer = (page: Page) => page.addInitScript((id) => localStorage.setItem(`dashpay.home.joinRow.dismissed:${id}`, "1"), FIXTURE_WALLET_ID);

/** A stuck export's notice, as the engine sends it. */
const staging = (page: Page, path: string) =>
  page.evaluate((detail) => window.__dwFixture!.emit({ kind: "notice", network: null, code: "exportStagingNotDeleted", detail }), path);
const STUCK = "/home/user/.local/share/dashpay/export-1.tmp";

interface Notice extends Surface {
  /** Its test id; and a line of its text, which nothing on the page holds once it is gone. */
  id: string;
  text: string;
}

const NOTICES: Notice[] = [
  {
    name: "the history gap's Not now",
    id: "history-gap-notice",
    text: "Some payments aren't shown",
    open: (page, extra = "") => home(page, "history-gap", extra),
    row: (page) => page.getByTestId("history-gap-notice"),
    remove: (page) => page.getByTestId("history-gap-not-now").tap(),
  },
  {
    name: "the dropped payment's ×",
    id: "dropped-notice",
    text: "didn't go through",
    open: (page, extra = "") => home(page, "dropped-one", extra),
    row: (page) => page.getByTestId("dropped-notice"),
    remove: (page) => page.getByTestId("dropped-notice-dismiss").tap(),
  },
  {
    name: "the saved invitation's ×",
    id: "home-invitation-card",
    text: "invitation",
    open: (page, extra = "") => home(page, "invitation-valid", extra),
    row: (page) => page.getByTestId("home-invitation-card"),
    remove: (page) => page.getByTestId("home-invitation-dismiss").tap(),
  },
  {
    name: "the network advisory's Dismiss",
    id: "protocol-advisory-banner",
    text: "The network has upgraded",
    open: (page, extra = "") => home(page, "protocol-upgraded", extra),
    row: (page) => page.getByTestId("protocol-advisory-banner"),
    remove: (page) => page.getByTestId("protocol-advisory-dismiss").tap(),
  },
  {
    name: "the store upgrade's Dismiss",
    id: "upgrade-notice",
    text: "before-upgrade",
    open: (page, extra = "") => home(page, "funded", `&upgradeNotice=snapshotDamaged${extra}`),
    row: (page) => page.getByTestId("upgrade-notice"),
    remove: (page) => page.getByTestId("upgrade-notice-dismiss").tap(),
  },
  {
    name: "a stuck export's Dismiss",
    id: "export-staging-banner",
    text: STUCK,
    open: async (page, extra = "") => {
      await home(page, "funded", extra);
      await staging(page, STUCK);
      await page.getByTestId("export-staging-banner").waitFor();
      await settle(page);
    },
    row: (page) => page.getByTestId("export-staging-banner"),
    remove: (page) => page.getByTestId("export-staging-dismiss").tap(),
  },
];
const [GAP, DROPPED, INVITATION] = NOTICES;

const pageHolds = (page: Page, text: string) => page.evaluate((text) => document.body.textContent!.includes(text), text);

interface Shot {
  /** History's top in the page (against the page's own scroll), and on screen. */
  history: number;
  screen: number;
  /** The join offer's top, or null while it draws no box. */
  offer: number | null;
  collapsing: number;
  /** The collapsing elements' heights and gaps above them, together. */
  leaving: number;
  /** How far the collapses still under way have to go: each one's height and gap, and the tray's room while it goes. */
  remaining: number;
  tray: { padding: number; animation: string };
  at: number;
}
/** Every frame from now (read in a task after each rAF): History's place, the join offer's, what is collapsing,
 * and the tray's padding and animation. */
function watchHome(page: Page) {
  return page.evaluate(
    ({ history, offer, tray }) => {
      const w = window as unknown as { __home: Shot[]; __homeStop: boolean };
      w.__home = [];
      w.__homeStop = false;
      const read = () => {
        if (w.__homeStop) return;
        const o = document.querySelector(offer);
        const t = getComputedStyle(document.querySelector(tray)!);
        const scroller = document.querySelector<HTMLElement>("main.page-overview")!;
        const top = document.querySelector(history)!.getBoundingClientRect().top;
        const leaving = [...document.querySelectorAll<HTMLElement>("[data-collapsing]")];
        const height = (el: HTMLElement) => el.getBoundingClientRect().height;
        // What is left of it to take: its height and margins, down to the end's (none above, its gap taken up below).
        const share = (el: HTMLElement) => {
          const style = getComputedStyle(el);
          return height(el) + parseFloat(style.marginTop) + parseFloat(style.marginBottom) + (parseFloat(style.getPropertyValue("--leave-gap")) || 0);
        };
        w.__home.push({
          history: top + scroller.scrollTop,
          screen: top,
          offer: o && o.getClientRects().length > 0 ? o.getBoundingClientRect().top : null,
          collapsing: leaving.length,
          leaving: leaving.reduce((sum, el) => sum + height(el) + parseFloat(getComputedStyle(el).marginTop), 0),
          remaining: leaving.reduce((sum, el) => sum + share(el), 0) + (t.animationName === "compact-tray-leave" ? parseFloat(t.paddingTop) : 0),
          tray: { padding: parseFloat(t.paddingTop), animation: t.animationName },
          at: performance.now(),
        });
        requestAnimationFrame(() => setTimeout(read, 0));
      };
      requestAnimationFrame(() => setTimeout(read, 0));
    },
    { history: HISTORY, offer: OFFER, tray: TRAY },
  );
}
/** The frames, once nothing has collapsed for `after` frames. */
async function homeShots(page: Page, after = 20): Promise<Shot[]> {
  await page.waitForFunction(
    (after) => {
      const f = (window as unknown as { __home: Shot[] }).__home;
      const last = f.findLastIndex((x) => x.collapsing > 0);
      return f.length >= Math.max(last, 0) + after;
    },
    after,
    { timeout: 20_000 },
  );
  return page.evaluate(() => {
    const w = window as unknown as { __home: Shot[]; __homeStop: boolean };
    w.__homeStop = true;
    return w.__home;
  });
}
const historyAt = (page: Page) => page.locator(HISTORY).evaluate((el) => el.getBoundingClientRect().top + document.querySelector("main.page-overview")!.scrollTop);
const tops = (shots: Shot[]) => JSON.stringify(shots.map((s) => [Math.round(s.history * 10) / 10, s.collapsing, Math.round(s.remaining), s.offer === null ? "-" : Math.round(s.offer), Math.round(s.tray.padding * 10) / 10]));
/** History never moves down in the page from one frame to the next, but by `arrival` px in the frame something
 * arrives (the first that moves it down). */
function neverDown(shots: Shot[], from: number, arrival = 0) {
  let allowance = arrival;
  for (let i = 0; i < shots.length; i++) {
    const step = shots[i].history - (i === 0 ? from : shots[i - 1].history);
    if (step > 0.5 && allowance > 0) {
      expect(step, `frame ${i}: the arrival moves History down by its own height ${tops(shots)}`).toBeLessThanOrEqual(allowance + 0.5);
      allowance = 0;
      continue;
    }
    expect(step, `frame ${i}: History moves down ${tops(shots)}`).toBeLessThanOrEqual(0.5);
  }
}
/** No jump as the last collapse ends: the frame after it moves History no further than the collapses still had to go.
 * Unless the page dropped frames there (50 ms or more between the two): a whole collapse, or the offer's swap, may
 * then fall between them, as #2607's helper allows. */
function noEndJump(shots: Shot[]) {
  const last = shots.findLastIndex((s) => s.collapsing > 0);
  if (last < 0 || last + 1 >= shots.length) return;
  if (shots[last + 1].at - shots[last].at >= 50) {
    test.info().annotations.push({ type: "frames dropped at the end", description: tops(shots) });
    return;
  }
  expect(Math.abs(shots[last + 1].history - shots[last].history), `the end: ${tops(shots)}`).toBeLessThanOrEqual(shots[last].remaining + 1.5);
}
const focusedId = (page: Page) => page.evaluate(() => document.activeElement?.getAttribute("data-testid") ?? document.activeElement?.tagName ?? "none");

/** Locks, and unlocks with the passphrase (Home opened with `&unlock=passphrase`). */
async function lockAndUnlock(page: Page) {
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }));
  await page.getByTestId("lock-screen").waitFor();
  await page.getByTestId("lock-field").fill(FIXTURE_PASSPHRASE);
  await page.getByTestId("lock-submit").tap();
  await page.getByTestId("hero-amount").waitFor();
  await settle(page);
}

// ——— Each notice, the last in the tray ———

for (const scale of [1, 1.3])
  for (const n of NOTICES)
    test(`${n.name}, the last notice with nothing waiting (text ×${scale}): it collapses, the tray's room with it, and History follows it up; focus rests on Home`, async ({ page }, info) => {
      test.skip(scale !== 1 && info.project.name !== "android-chromium", "the larger text once, at 360 wide");
      await noOffer(page);
      await n.open(page, scale === 1 ? "" : `&textScale=${scale}`);
      await expect(page.locator(`${TRAY} > *`)).toHaveCount(1);
      await watchHome(page);
      const from = await historyAt(page);
      await removeAndWatch(page, n, page.locator(COLUMN));
      await expect(page.locator(TRAY)).toBeEmpty();
      const shots = await homeShots(page);
      neverDown(shots, from);
      noEndJump(shots);
      // History follows the collapse in every frame drawn of it (a starved page may draw none: then it went as on
      // main, which removeAndWatch checks): above its end place by just the tray's room and what is left of the notice.
      const end = shots.at(-1)!.history;
      const drawn = shots.filter((s) => s.collapsing > 0);
      for (const s of drawn) expect(s.history - end, `History follows the collapse ${tops(shots)}`).toBeCloseTo(s.tray.padding + s.leaving, 0);
      // The tray's room went with the collapse, not after it.
      for (const s of drawn) expect(s.tray.animation, tops(shots)).toBe("compact-tray-leave");
      // Home's place for focus after a notice (ProtocolAdvisoryBanner.tsx): here the page itself, as the advisory's
      // Dismiss gives it on main; main lost it for the others.
      await expect.poll(() => focusedId(page)).toBe("page-home");
      expect(await pageHolds(page, n.text)).toBe(false);
    });

for (const n of NOTICES)
  test(`${n.name}, the last notice with the join offer behind it: the offer takes its place at once, as on main; nothing collapses or moves down`, async ({ page }) => {
    await n.open(page);
    await expect(page.locator(OFFER)).toHaveCount(1);
    await expect(page.locator(OFFER)).toBeHidden();
    await watchLeaving(page);
    await watchHome(page);
    const from = await historyAt(page);
    await n.remove(page);
    await expect(page.locator(OFFER)).toBeVisible();
    const shots = await homeShots(page, 30);
    expect(await lefts(page), "nothing collapses").toEqual([]);
    // History stays, or moves up in one step (a notice taller than the offer), and never down.
    expect(shots.filter((s, i) => Math.abs(s.history - (shots[i - 1]?.history ?? from)) > 0.5).length, tops(shots)).toBeLessThanOrEqual(1);
    neverDown(shots, from);
    // The offer is drawn in the frame History moves in, not after it.
    const movedAt = shots.findIndex((s) => Math.abs(s.history - from) > 0.5);
    if (movedAt >= 0) expect(shots[movedAt].offer, tops(shots)).not.toBeNull();
    test.info().annotations.push({ type: "History moved up", description: `${from - shots.at(-1)!.history} px` });
  });

// ——— Two notices ———

/** The gap's notice over a stuck export's, no offer waiting (or `offer`). */
async function two(page: Page, offer = false) {
  if (!offer) await noOffer(page);
  await GAP.open(page);
  await staging(page, STUCK);
  await expect(page.locator(`${TRAY} > *`)).toHaveCount(2);
  await settle(page);
}

test("the first of two notices: it collapses, the one under it following it up; the tray keeps its room, as the rule for the last one cannot match", async ({ page }) => {
  await two(page);
  await watchHome(page);
  const from = await historyAt(page);
  await removeAndWatch(page, GAP, page.getByTestId("export-staging-banner"));
  const shots = await homeShots(page);
  neverDown(shots, from);
  noEndJump(shots);
  for (const s of shots) expect(s.tray, tops(shots)).toEqual({ padding: 4, animation: "none" });
  // Home's place for focus: the notice left standing.
  await expect.poll(() => focusedId(page)).toBe("export-staging-dismiss");
});

const PRESS = { gap: '[data-testid="history-gap-not-now"]', export: '[data-testid="export-staging-dismiss"]' } as const;
type Press = keyof typeof PRESS;
/** Puts away each of `order` in turn, `ms` apart, by script: each press lands inside the collapse before it. */
const pressEach = (page: Page, order: Press[], ms: number) =>
  page.evaluate(
    ({ sels, ms }) => {
      const press = (sel: string) => document.querySelector<HTMLElement>(sel)!.click();
      press(sels[0]);
      sels.slice(1).forEach((sel, i) => setTimeout(() => press(sel), ms * (i + 1)));
    },
    { sels: order.map((o) => PRESS[o]), ms },
  );

/** The gap's notice over `exports` stuck exports' (no offer waiting, or `offer`). */
async function stack(page: Page, exports: number, offer = false) {
  if (!offer) await noOffer(page);
  await GAP.open(page);
  for (let i = 1; i <= exports; i++) await staging(page, `/home/user/.local/share/dashpay/export-${i}.tmp`);
  await expect(page.locator(`${TRAY} > *`)).toHaveCount(1 + exports);
  await settle(page);
}

for (const ms of [0, 60, 150]) {
  for (const order of [["gap", "export"], ["export", "gap"], ["gap", "export", "export"]] as Press[][])
    test(`${order.join(", then ")} put away ${ms} ms apart: each collapses in its own place, the tray's room with the last; nothing moves down or jumps`, async ({ page }) => {
      await stack(page, order.length - 1);
      await watchLeaving(page);
      await watchHome(page);
      const from = await historyAt(page);
      await pressEach(page, order, ms);
      await expect.poll(async () => (await lefts(page)).length).toBe(order.length);
      const shots = await homeShots(page);
      neverDown(shots, from);
      noEndJump(shots);
      await expect(page.locator(TRAY)).toBeEmpty();
      // Not into one still collapsing: it takes no focus.
      await expect.poll(() => focusedId(page)).toBe("page-home");
    });

  test(`the gap's notice, then the last one ${ms} ms later, the join offer behind them: the offer takes the last one's place at once; nothing moves down`, async ({ page }) => {
    await stack(page, 1, true);
    await expect(page.locator(OFFER)).toHaveCount(1);
    await watchLeaving(page);
    await watchHome(page);
    const from = await historyAt(page);
    await pressEach(page, ["gap", "export"], ms);
    await expect(page.locator(OFFER)).toBeVisible();
    const shots = await homeShots(page);
    // The first collapses; the last, alone standing once the first is pressed, gives the offer its place.
    expect((await lefts(page)).length).toBe(1);
    neverDown(shots, from);
    noEndJump(shots);
  });
}

for (const ms of [30, 90, 150])
  test(`a notice arriving ${ms} ms into the last one's collapse, no offer behind: the arrival moves History down once, by its own room; nothing jumps at the end`, async ({ page }) => {
    await noOffer(page);
    await GAP.open(page);
    await watchLeaving(page);
    await watchHome(page);
    const from = await historyAt(page);
    await page.evaluate(
      ({ ms, detail }) => {
        document.querySelector<HTMLElement>('[data-testid="history-gap-not-now"]')!.click();
        setTimeout(() => window.__dwFixture!.emit({ kind: "notice", network: null, code: "exportStagingNotDeleted", detail }), ms);
      },
      { ms, detail: STUCK },
    );
    await page.getByTestId("export-staging-banner").waitFor();
    const shots = await homeShots(page);
    expect((await lefts(page)).length).toBe(1);
    // The arrival's own room: the notice, its gap and the tray's room above the first.
    const arrived = await page.getByTestId("export-staging-banner").evaluate((el) => el.getBoundingClientRect().height + 12 + 4);
    neverDown(shots, from, arrived);
    noEndJump(shots);
    await expect(page.getByTestId("export-staging-banner")).toBeVisible();
  });

for (const ms of [0, 60, 150])
  test(`an export's notice, then the gap's ${ms} ms later, the join offer behind them: the offer takes the gap's place at once; nothing moves down`, async ({ page }) => {
    await stack(page, 1, true);
    await expect(page.locator(OFFER)).toHaveCount(1);
    await watchLeaving(page);
    await watchHome(page);
    const from = await historyAt(page);
    await pressEach(page, ["export", "gap"], ms);
    await expect(page.locator(OFFER)).toBeVisible();
    const shots = await homeShots(page);
    expect((await lefts(page)).length).toBe(1);
    neverDown(shots, from);
    noEndJump(shots);
  });

for (const hidden of [false, true])
  test(`the balance ${hidden ? "shown" : "hidden"} by its eye mid-collapse: nothing moves down, and nothing jumps at the end`, async ({ page }) => {
    await noOffer(page);
    await GAP.open(page);
    if (hidden) {
      await page.getByTestId("compact-discreet").tap();
      await expect(page.getByTestId("overview-group-0")).toBeVisible();
      await settle(page);
    }
    await watchLeaving(page);
    await watchHome(page);
    const from = await historyAt(page);
    await page.evaluate(() => {
      document.querySelector<HTMLElement>('[data-testid="history-gap-not-now"]')!.click();
      setTimeout(() => document.querySelector<HTMLElement>('[data-testid="compact-discreet"]')!.click(), 60);
    });
    await expect(page.getByTestId("hero-amount")).toContainText(hidden ? /\d/ : "••••");
    const shots = await homeShots(page);
    expect((await lefts(page)).length).toBe(1);
    neverDown(shots, from);
    noEndJump(shots);
  });

test("a notice put away as another arrives in the same read: the new one is drawn at once, the old one collapses, and History only moves up after the arrival", async ({ page }) => {
  await noOffer(page);
  await GAP.open(page);
  await watchLeaving(page);
  await watchHome(page);
  const from = await historyAt(page);
  await page.evaluate((detail) => {
    document.querySelector<HTMLElement>('[data-testid="history-gap-not-now"]')!.click();
    window.__dwFixture!.emit({ kind: "notice", network: null, code: "exportStagingNotDeleted", detail });
  }, STUCK);
  await page.getByTestId("export-staging-banner").waitFor();
  const shots = await homeShots(page);
  expect((await lefts(page)).length).toBe(1);
  // The arrival's frame moves History down by the new notice (and its gap), as any arrival does; after it, only up.
  const arrived = await page.getByTestId("export-staging-banner").evaluate((el) => el.getBoundingClientRect().height + 12);
  neverDown(shots, from, arrived);
  noEndJump(shots);
  for (const s of shots) expect(s.tray.animation, tops(shots)).toBe("none");
});

test("the saved invitation's × with another saved invitation: the other takes its place at once, in the same build; nothing collapses or moves", async ({ page }) => {
  await noOffer(page);
  await INVITATION.open(page);
  // A second, older invitation; Home reads the links again when it is shown again.
  await page.evaluate(() => {
    const stash = window.__dwFixture!.world.stash;
    const first = stash.find((s) => s.info.kind === "invitation")!;
    const id = "b".repeat(32);
    stash.push({ info: { ...first.info, id, stashedAt: first.info.stashedAt - 600 }, route: { kind: "invitation", linkId: id } });
  });
  await page.getByTestId("tab-activity").tap();
  await page.getByTestId("tab-home").tap();
  await page.getByTestId("home-invitation-card").waitFor();
  await navDone(page);
  await settle(page);
  await watchLeaving(page);
  await watchHome(page);
  const from = await historyAt(page);
  await INVITATION.remove(page);
  await expect.poll(() => page.evaluate(() => window.__dwFixture!.world.stash.filter((s) => s.info.kind === "invitation").length)).toBe(1);
  await page.waitForTimeout(500);
  await expect(page.getByTestId("home-invitation-card")).toHaveCount(1);
  const shots = await homeShots(page, 10);
  expect(await lefts(page), "nothing collapses").toEqual([]);
  for (const s of shots) expect(Math.abs(s.history - from), tops(shots)).toBeLessThanOrEqual(0.5);
});

test("the dropped payment's × as another payment drops in the same read: the new notice takes its place at once; nothing collapses", async ({ page }) => {
  await noOffer(page);
  await DROPPED.open(page);
  await page.evaluate(() => void ((window as unknown as { __release: () => void }).__release = window.__dwFixture!.hold("dismiss_dropped_notices")));
  await watchLeaving(page);
  await DROPPED.remove(page);
  await page.evaluate(() => {
    const w = window.__dwFixture!.world.wallets[0];
    const dropped = w.rows.find((r) => r.status.dropped)!;
    w.rows.push({ ...dropped, txid: "fe".repeat(32) });
  });
  await page.evaluate(() => (window as unknown as { __release: () => void }).__release());
  await expect.poll(() => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "dropped_notices").length)).toBeGreaterThan(1);
  await page.waitForTimeout(500);
  await expect(page.getByTestId("dropped-notice")).toHaveCount(1);
  expect(await lefts(page), "nothing collapses").toEqual([]);
});

test("two stuck exports, the first dismissed: it collapses in its place, the other moving up", async ({ page }) => {
  await noOffer(page);
  await home(page, "funded");
  await staging(page, STUCK);
  await staging(page, "/home/user/.local/share/dashpay/export-2.tmp");
  await expect(page.getByTestId("export-staging-banner")).toHaveCount(2);
  await settle(page);
  const first: Surface = {
    name: "first export",
    open: async () => {},
    row: (page) => page.getByTestId("export-staging-banner").first(),
    remove: (page) => page.getByTestId("export-staging-dismiss").first().tap(),
  };
  await removeAndWatch(page, first);
  await expect(page.getByTestId("export-staging-banner")).toHaveCount(1);
  await expect(page.getByTestId("export-staging-path")).toHaveText("/home/user/.local/share/dashpay/export-2.tmp");
});

test("two stuck exports, the second dismissed: focus is given Home's place, the first notice's Dismiss, not held for the one still standing", async ({ page }) => {
  await noOffer(page);
  await home(page, "funded");
  await staging(page, STUCK);
  await staging(page, "/home/user/.local/share/dashpay/export-2.tmp");
  await expect(page.getByTestId("export-staging-banner")).toHaveCount(2);
  await settle(page);
  await page.getByTestId("export-staging-dismiss").nth(1).tap();
  await expect(page.getByTestId("export-staging-banner")).toHaveCount(1);
  await expect(page.getByTestId("export-staging-path")).toHaveText(STUCK);
  await expect.poll(() => focusedId(page)).toBe("export-staging-dismiss");
});

// ——— The join offer ———

const OFFER_ROW: Surface = {
  name: "the join offer",
  open: (page) => home(page, "funded"),
  row: (page) => page.getByTestId("home-join-row"),
  remove: (page) => page.getByTestId("home-join-dismiss").tap(),
};

test("the join offer's ×: it collapses, what is under it following it up; focus on See all, as before", async ({ page }) => {
  await OFFER_ROW.open(page);
  await watchHome(page);
  const from = await historyAt(page);
  await removeAndWatch(page, OFFER_ROW);
  const shots = await homeShots(page);
  neverDown(shots, from);
  noEndJump(shots);
  await expect(page.getByTestId("history-see-all")).toBeFocused();
  await expect(page.locator(OFFER)).toHaveCount(0);
});

test("the join offer's × is kept from the press: the hint and the dismissal are written before the collapse ends, and a lock mid-collapse loses neither", async ({ page }) => {
  await home(page, "funded", "&unlock=passphrase");
  const key = await page.evaluate(() => `dashpay.home.card:${window.__dwFixture!.world.launch.network.dirName}:${window.__dwFixture!.world.wallets[0].summary.walletId}`);
  expect(await page.evaluate((k) => localStorage.getItem(k), key)).toBe("join");
  await holdLeaving(page);
  await OFFER_ROW.remove(page);
  await expect(page.locator("[data-collapsing]")).toHaveCount(1);
  await expect.poll(() => page.evaluate((k) => localStorage.getItem(k), key)).toBe("none");
  expect(await page.evaluate((id) => localStorage.getItem(`dashpay.home.joinRow.dismissed:${id}`), FIXTURE_WALLET_ID)).toBe("1");
  await lockAndUnlock(page);
  await endLeaving(page);
  await expect(page.locator(OFFER)).toHaveCount(0);
  await expect(page.locator("[data-collapsing]")).toHaveCount(0);
  await page.reload();
  await page.getByTestId("hero-amount").waitFor();
  await settle(page);
  await expect(page.locator(OFFER)).toHaveCount(0);
});

test("the join offer's × as a notice arrives mid-collapse: the offer hides at once as before, with no box and no gap; nothing comes back when that notice goes", async ({ page }) => {
  await OFFER_ROW.open(page);
  await watchHome(page);
  await OFFER_ROW.remove(page);
  await expect(page.locator("[data-collapsing]")).toHaveCount(1);
  await staging(page, STUCK);
  await page.getByTestId("export-staging-banner").waitFor();
  // Hidden as any offer is while a notice stands, it draws nothing, and its own fallback ends it.
  await expect(page.locator("[data-collapsing]")).toHaveCount(0);
  const shots = await homeShots(page, 10);
  const arrived = shots.findIndex((s) => s.tray.padding > 0);
  for (const s of shots.slice(arrived)) expect(s.offer, tops(shots)).toBeNull();
  // History stands where the notice alone puts it, from the notice's first frame.
  const settled = shots.at(-1)!.history;
  for (const s of shots.slice(arrived)) expect(s.history, tops(shots)).toBeCloseTo(settled, 0);
  await page.getByTestId("export-staging-dismiss").tap();
  await expect(page.getByTestId("export-staging-banner")).toHaveCount(0);
  await settle(page);
  await expect(page.locator(OFFER)).toHaveCount(0);
});

for (const ms of [0, 60, 150])
  test(`the join offer's ×, a notice arriving 60 ms later and put away ${ms} ms after it is drawn: the offer is never drawn again; the notice collapses; History moves down only with the arrival`, async ({ page }) => {
    await OFFER_ROW.open(page);
    await watchLeaving(page);
    await watchHome(page);
    const from = await historyAt(page);
    await page.evaluate(
      ({ ms, detail }) => {
        document.querySelector<HTMLElement>('[data-testid="home-join-dismiss"]')!.click();
        setTimeout(() => {
          window.__dwFixture!.emit({ kind: "notice", network: null, code: "exportStagingNotDeleted", detail });
          const drawn = () => {
            const notice = document.querySelector<HTMLElement>('[data-testid="export-staging-banner"]');
            if (!notice || notice.getClientRects().length === 0) return void requestAnimationFrame(drawn);
            (window as unknown as { __room: number }).__room = notice.getBoundingClientRect().height + 12 + 4;
            setTimeout(() => notice.querySelector<HTMLElement>('[data-testid="export-staging-dismiss"]')!.click(), ms);
          };
          requestAnimationFrame(drawn);
        }, 60);
      },
      { ms, detail: STUCK },
    );
    await expect(page.locator(TRAY)).toBeEmpty();
    const shots = await homeShots(page);
    // Once hidden, the offer stays so: it is not drawn again, at its height or any other.
    const hidden = shots.findIndex((s) => s.offer === null);
    expect(hidden, tops(shots)).toBeGreaterThanOrEqual(0);
    for (const s of shots.slice(hidden)) expect(s.offer, tops(shots)).toBeNull();
    neverDown(shots, from, await page.evaluate(() => (window as unknown as { __room: number }).__room));
    noEndJump(shots);
    // Nothing waits behind the notice: it collapses too.
    expect((await lefts(page)).length).toBe(2);
    await expect(page.locator(OFFER)).toHaveCount(0);
  });

/** From now: whether the join offer is drawn again after `since` (a resize it reports with a box, or a frame that
 * reads one), and React's warnings in the console. */
function watchOffer(page: Page) {
  const warnings: string[] = [];
  page.on("console", (m) => {
    if (m.type() === "error" || m.type() === "warning") warnings.push(m.text());
  });
  const drawn = () =>
    page.evaluate(() => {
      const w = window as unknown as { __offer: { since: number; drawn: number[] } };
      return w.__offer.drawn.filter((t) => t > w.__offer.since);
    });
  const start = () =>
    page.evaluate((sel) => {
      const w = window as unknown as { __offer: { since: number; drawn: number[] } };
      w.__offer = { since: Infinity, drawn: [] };
      const offer = document.querySelector<HTMLElement>(sel)!;
      new ResizeObserver((entries) => {
        for (const e of entries) if (e.contentRect.width > 0 && offer.isConnected && offer.getClientRects().length > 0) w.__offer.drawn.push(performance.now());
      }).observe(offer);
      const read = () => {
        if (offer.isConnected && offer.getClientRects().length > 0) w.__offer.drawn.push(performance.now());
        if (offer.isConnected) requestAnimationFrame(() => setTimeout(read, 0));
      };
      requestAnimationFrame(() => setTimeout(read, 0));
    }, OFFER);
  return { warnings, drawn, start };
}

for (const ms of [0, 8, 40, 80])
  test(`the join offer's ×, a notice arriving 60 ms later and put away ${ms} ms after its insertion, drawn or not: the offer is never drawn again`, async ({ page }) => {
    await OFFER_ROW.open(page);
    const offer = watchOffer(page);
    await offer.start();
    await page.evaluate(
      ({ ms, detail }) => {
        const w = window as unknown as { __offer: { since: number } };
        const tray = document.querySelector<HTMLElement>('[data-testid="home-notices"]')!;
        const arrived = new MutationObserver(() => {
          const notice = tray.querySelector<HTMLElement>('[data-testid="export-staging-banner"]');
          if (!notice) return;
          arrived.disconnect();
          setTimeout(() => {
            w.__offer.since = performance.now();
            notice.querySelector<HTMLElement>('[data-testid="export-staging-dismiss"]')!.click();
          }, ms);
        });
        arrived.observe(tray, { childList: true });
        document.querySelector<HTMLElement>('[data-testid="home-join-dismiss"]')!.click();
        setTimeout(() => window.__dwFixture!.emit({ kind: "notice", network: null, code: "exportStagingNotDeleted", detail }), 60);
      },
      { ms, detail: STUCK },
    );
    await expect(page.locator(TRAY)).toBeEmpty();
    await page.waitForTimeout(400);
    expect(await offer.drawn(), "the offer drawn again after the notice's Dismiss").toEqual([]);
    await expect(page.locator(OFFER)).toHaveCount(0);
    expect(offer.warnings.filter((w) => /flushSync|lifecycle/i.test(w))).toEqual([]);
  });

test("the join offer's × and a notice arriving in the same task: the offer is gone, and is never drawn again when the notice goes", async ({ page }) => {
  await OFFER_ROW.open(page);
  const offer = watchOffer(page);
  await offer.start();
  await page.evaluate((detail) => {
    document.querySelector<HTMLElement>('[data-testid="home-join-dismiss"]')!.click();
    window.__dwFixture!.emit({ kind: "notice", network: null, code: "exportStagingNotDeleted", detail });
  }, STUCK);
  await page.getByTestId("export-staging-banner").waitFor();
  await expect(page.locator(OFFER)).toHaveCount(0);
  await page.evaluate(() => void ((window as unknown as { __offer: { since: number } }).__offer.since = performance.now()));
  await page.getByTestId("export-staging-dismiss").tap();
  await expect(page.locator(TRAY)).toBeEmpty();
  await page.waitForTimeout(400);
  expect(await offer.drawn(), "the offer drawn again after the notice's Dismiss").toEqual([]);
  expect(offer.warnings.filter((w) => /flushSync|lifecycle/i.test(w))).toEqual([]);
});

test("the join offer's × with no See all (an empty History): focus rests on Home, not on nothing", async ({ page }) => {
  await home(page, "empty-activity");
  await expect(page.getByTestId("history-see-all")).toHaveCount(0);
  await page.getByTestId("home-join-dismiss").tap();
  await expect(page.locator(OFFER)).toHaveCount(0);
  await expect.poll(() => focusedId(page)).toBe("page-home");
});

// ——— The dismissals that ask the engine ———

const ASKS = [
  { n: DROPPED, command: "dismiss_dropped_notices" },
  { n: INVITATION, command: "dismiss_stashed_link" },
] as const;

for (const { n, command } of ASKS) {
  test(`${n.name} that fails: the notice stays as it was, with the error under it; nothing collapses, and it later goes in one frame`, async ({ page }) => {
    await noOffer(page);
    await n.open(page);
    await page.evaluate((c) => window.__dwFixture!.fail(c as never, "none"), command);
    await watchLeaving(page);
    await n.remove(page);
    await expect(n.row(page).locator('[role="alert"]')).toHaveText("Something went wrong (internal).");
    await expect(n.row(page)).toBeVisible();
    await page.waitForTimeout(400);
    expect(await lefts(page)).toEqual([]);
    expect(await focusedId(page), "a failed dismissal gives focus no place").not.toBe("page-home");
    await page.evaluate((c) => window.__dwFixture!.fail(c as never, null), command);
    if (n.id === "dropped-notice") {
      // Gone by the data now (another device, a refresh): unmarked, it goes at once.
      await page.evaluate(() => {
        const f = window.__dwFixture!;
        const w = f.world.wallets[0];
        w.droppedSeen = w.rows.map((r) => r.txid);
        f.emit({ kind: "historyChanged", network: f.world.launch.network.dirName, walletId: w.summary.walletId, txids: [] });
      });
      await expect(n.row(page)).toHaveCount(0, { timeout: 10_000 });
      expect(await lefts(page)).toEqual([]);
    } else {
      // Pressed again, it goes through: it collapses then.
      await n.remove(page);
      await expect(n.row(page)).toHaveCount(0);
      expect((await lefts(page)).length).toBe(1);
    }
  });

  test(`${n.name} pressed twice while the engine answers: one request, one collapse`, async ({ page }) => {
    await noOffer(page);
    await n.open(page);
    const from = await page.evaluate(() => window.__dwFixture!.calls.length);
    await page.evaluate((c) => void ((window as unknown as { __release: () => void }).__release = window.__dwFixture!.hold(c as never)), command);
    await watchLeaving(page);
    await n.remove(page);
    await page.evaluate((id) => document.querySelector<HTMLElement>(`[data-testid="${id}"] .home-join-dismiss`)!.click(), n.id);
    await page.waitForTimeout(200);
    expect(await lefts(page), "held: nothing collapses yet").toEqual([]);
    await page.evaluate(() => (window as unknown as { __release: () => void }).__release());
    await expect.poll(async () => (await lefts(page)).length).toBe(1);
    await expect(n.row(page)).toHaveCount(0);
    expect(await page.evaluate(({ from, c }) => window.__dwFixture!.calls.slice(from).filter((x) => x === c).length, { from, c: command })).toBe(1);
  });

  test(`${n.name} with a lock before the engine answers: after unlocking the notice is gone, with nothing left collapsing and no error`, async ({ page }) => {
    await noOffer(page);
    await n.open(page, "&unlock=passphrase");
    await page.evaluate((c) => void ((window as unknown as { __release: () => void }).__release = window.__dwFixture!.hold(c as never)), command);
    await n.remove(page);
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }));
    await page.getByTestId("lock-screen").waitFor();
    await page.evaluate(() => (window as unknown as { __release: () => void }).__release());
    await page.getByTestId("lock-field").fill(FIXTURE_PASSPHRASE);
    await page.getByTestId("lock-submit").tap();
    await page.getByTestId("hero-amount").waitFor();
    await settle(page);
    await expect(n.row(page)).toHaveCount(0);
    await expect(page.locator("[data-collapsing]")).toHaveCount(0);
    expect(await pageHolds(page, n.text)).toBe(false);
  });
}

test("the dropped payment's ×, its notice read away before the engine answers: it collapses, and focus is given Home's place", async ({ page }) => {
  await noOffer(page);
  await DROPPED.open(page);
  await page.evaluate(() => void ((window as unknown as { __release: () => void }).__release = window.__dwFixture!.hold("dismiss_dropped_notices")));
  await watchLeaving(page);
  await DROPPED.remove(page);
  // The engine has dismissed it and its history change comes before its answer: the re-read drops the notice.
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    const w = f.world.wallets[0];
    w.droppedSeen = w.rows.map((r) => r.txid);
    f.emit({ kind: "historyChanged", network: f.world.launch.network.dirName, walletId: w.summary.walletId, txids: [] });
  });
  await expect.poll(async () => (await lefts(page)).length).toBe(1);
  await page.evaluate(() => (window as unknown as { __release: () => void }).__release());
  await expect(page.locator(TRAY)).toBeEmpty();
  await expect.poll(() => focusedId(page)).toBe("page-home");
});

test("a lock mid-collapse drops the notice at once: nothing of its text is left on the page", async ({ page }) => {
  await noOffer(page);
  await DROPPED.open(page);
  await holdLeaving(page);
  await DROPPED.remove(page);
  await expect(page.locator("[data-collapsing]")).toHaveCount(1);
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }));
  await page.getByTestId("lock-screen").waitFor();
  expect(await page.evaluate(() => document.querySelectorAll("[data-collapsing]").length)).toBe(0);
  expect(await pageHolds(page, DROPPED.text)).toBe(false);
  await endLeaving(page);
});

test("the app left mid-collapse drops the notice at once", async ({ page }) => {
  await noOffer(page);
  await GAP.open(page);
  await holdLeaving(page);
  await GAP.remove(page);
  await expect(page.locator("[data-collapsing]")).toHaveCount(1);
  await page.evaluate(() => void window.dispatchEvent(new Event("pagehide")));
  expect(await page.evaluate(() => document.querySelectorAll("[data-collapsing]").length)).toBe(0);
  expect(await pageHolds(page, GAP.text)).toBe(false);
  await endLeaving(page);
});

test("a collapsing notice is inert, hidden from assistive tech, and takes no tap", async ({ page }) => {
  await noOffer(page);
  await DROPPED.open(page);
  await holdLeaving(page);
  await DROPPED.remove(page);
  const leaving = page.locator(`${TRAY} > [data-collapsing]`);
  await expect(leaving).toHaveCount(1);
  expect(await leaving.evaluate((el) => [(el as HTMLElement).inert, el.getAttribute("aria-hidden"), el.querySelectorAll("[data-testid]").length + (el.hasAttribute("data-testid") ? 1 : 0)])).toEqual([true, "true", 0]);
  const from = await page.evaluate(() => window.__dwFixture!.calls.length);
  const box = (await leaving.locator(".home-join-open").boundingBox())!;
  await page.touchscreen.tap(box.x + box.width / 2, box.y + box.height / 2);
  await page.waitForTimeout(200);
  await expect(page.locator(".sheet-scrim")).toHaveCount(0);
  await expect(page.getByTestId("page-home")).toBeVisible();
  expect(await page.evaluate((from) => window.__dwFixture!.calls.slice(from).filter((c) => !c.startsWith("dropped_notices")), from)).toEqual([]);
  await endLeaving(page);
});

test("with reduced motion a notice put away goes in one frame, as before", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await noOffer(page);
  await GAP.open(page);
  await watchLeaving(page);
  await GAP.remove(page);
  await expect(GAP.row(page)).toHaveCount(0);
  await page.waitForTimeout(300);
  expect(await lefts(page)).toEqual([]);
});

for (const n of NOTICES)
  test(`in a window, ${n.name} goes as before, in one frame`, async ({ page }) => {
    await noOffer(page);
    await n.open(page);
    await page.setViewportSize({ width: 1280, height: 800 });
    await expect(page.locator("html")).not.toHaveAttribute("data-layout", "compact");
    await watchLeaving(page);
    const dismiss = { "history-gap-notice": "history-gap-not-now", "dropped-notice": "dropped-notice-dismiss", "home-invitation-card": "home-invitation-dismiss", "protocol-advisory-banner": "protocol-advisory-dismiss", "upgrade-notice": "upgrade-notice-dismiss", "export-staging-banner": "export-staging-dismiss" }[n.id]!;
    await page.getByTestId(dismiss).click();
    await expect(page.getByTestId(n.id)).toHaveCount(0);
    await page.waitForTimeout(300);
    expect(await lefts(page)).toEqual([]);
  });
// ——— What a leaving row's measure holds, and the offer's room ———

/** A browser that steps animations between a leaving row's two measuring reads (WebKit under load does): as a row
 * is taken out to be measured, every animation still running on the page moves on by `ms`. */
const stepBetweenReads = (page: Page, ms: number) =>
  page.evaluate((ms) => {
    const remove = Node.prototype.removeChild;
    Node.prototype.removeChild = function <T extends Node>(this: Node, child: T): T {
      if (child instanceof HTMLElement && child.hasAttribute("data-collapsing"))
        for (const a of document.getAnimations()) if (a.playState === "running" && typeof a.currentTime === "number") a.currentTime += ms;
      return remove.call(this, child) as T;
    };
  }, ms);

test("a notice put away while another collapses, on a browser that steps animations between the measure's reads: what else moves is held, so nothing moves down", async ({ page }) => {
  await stack(page, 2);
  await stepBetweenReads(page, 80);
  await watchLeaving(page);
  await watchHome(page);
  const from = await historyAt(page);
  await pressEach(page, ["gap", "export", "export"], 60);
  await expect.poll(async () => (await lefts(page)).length).toBe(3);
  const shots = await homeShots(page);
  neverDown(shots, from);
  noEndJump(shots);
  // Once all three are leaving, History follows the collapses in every frame: above its end by just what they still have
  // to take. A gap measured with another row's collapse in it would pull History up ahead of them.
  const end = shots.at(-1)!.history;
  const all = shots.findIndex((s) => s.collapsing === 3);
  for (const s of all < 0 ? [] : shots.slice(all).filter((s) => s.collapsing > 0)) expect(s.history - end, `History follows the collapses ${tops(shots)}`).toBeCloseTo(s.remaining, 0);
});

test("notices put away in quick succession each end with their own collapse: gone by 200 ms and a little more, their height never growing", async ({ page }) => {
  await stack(page, 2);
  await page.evaluate(() => {
    const w = window as unknown as { __heights: number[][]; __rows: Element[] };
    w.__heights = [];
    w.__rows = [];
    const read = () => {
      for (const el of document.querySelectorAll("[data-collapsing]")) if (!w.__rows.includes(el)) w.__rows.push(el);
      w.__heights.push(w.__rows.map((el) => (el.isConnected ? el.getBoundingClientRect().height : -1)));
      if (w.__heights.length < 90) requestAnimationFrame(() => setTimeout(read, 0));
    };
    requestAnimationFrame(() => setTimeout(read, 0));
  });
  await watchLeaving(page);
  await pressEach(page, ["gap", "export", "export"], 60);
  await expect.poll(async () => (await lefts(page)).filter((l) => l.gone !== null).length, { timeout: 5_000 }).toBe(3);
  // Each ends with its collapse (200 ms), not with the 300 ms backstop that ends one whose end was never sent. Not on
  // WebKit: there some collapses send no end (before this change too) and the backstop ends them.
  if (test.info().project.name !== "iphone-webkit") for (const l of await lefts(page)) expect(l.gone! - l.at, l.what).toBeLessThan(280);
  const heights = await page.evaluate(() => (window as unknown as { __heights: number[][] }).__heights);
  for (let i = 1; i < heights.length; i++)
    heights[i].forEach((h, row) => {
      const was = heights[i - 1][row];
      if (h >= 0 && was !== undefined && was >= 0) expect(h, `row ${row}, frame ${i}: a collapse never grows ${JSON.stringify(heights)}`).toBeLessThanOrEqual(was + 0.5);
    });
});

test("the offer back in the place of the last notice standing, another still collapsing: the tray's room goes in the frame the offer is drawn", async ({ page }) => {
  await stack(page, 1, true);
  await expect(page.locator(OFFER)).toHaveCount(1);
  const tray = () =>
    page.evaluate(
      ({ tray, offer }) => ({
        padding: parseFloat(getComputedStyle(document.querySelector(tray)!).paddingTop),
        offer: (document.querySelector(offer)?.getClientRects().length ?? 0) > 0,
        collapsing: document.querySelectorAll("[data-collapsing]").length,
      }),
      { tray: TRAY, offer: OFFER },
    );
  await holdLeaving(page);
  await page.getByTestId("export-staging-dismiss").evaluate((el) => (el as HTMLElement).click());
  await expect(page.locator("[data-collapsing]")).toHaveCount(1);
  // The gap's notice still standing: the offer hidden, the tray's room kept.
  expect(await tray()).toEqual({ padding: 4, offer: false, collapsing: 1 });
  await page.getByTestId("history-gap-not-now").evaluate((el) => (el as HTMLElement).click());
  await expect(page.locator(OFFER)).toBeVisible();
  // The export's notice still collapsing, the offer back: the tray's room is gone with the swap.
  expect(await tray()).toEqual({ padding: 0, offer: true, collapsing: 1 });
  await endLeaving(page);
  await expect(page.locator("[data-collapsing]")).toHaveCount(0);
});
