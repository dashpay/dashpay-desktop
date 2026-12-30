import { join } from "node:path";
import { expect, test, type Page } from "./base";
import { checkAccepted, checkHeld, checkOneDot, checkShake, holdTimers, pressInto, refuse, shootStrip, startFrames, stopFrames, WRONG } from "../pinShake";
import { fromMore, leaveAndReturn, openPhone, settle, tab } from "./phone";
import { enterPin, FIXTURE_PIN_DIGITS as PIN } from "./pin";
import { sendFromDash } from "../helpers";

// A wrong PIN's dots shake filled, then go. The entry itself is empty from the refusal on
// (`data-count` 0, Delete off); only the drawing keeps its six dots for the shake. A key pressed
// during the shake starts the next entry at once with its own dot. Nothing moves; reduced motion,
// leaving the app, and anything that ends the shake early clear the dots at once.

test.describe.configure({ timeout: 90_000 });

/** The lock screen's pad (`unlock`: the fixture wallet's lock; Face ID, when there, is cancelled). */
async function lockToPad(page: Page, extra = "", theme: "light" | "dark" = "light") {
  await openPhone(page, "funded", theme, `&prompt=cancel${extra}`);
  await fromMore(page, "lock");
  await page.getByTestId("lock-screen").waitFor();
  await leaveAndReturn(page);
  await expect(page.getByTestId("lock-pin-keys")).toBeVisible();
  await page.getByTestId("fixture-system-prompt").waitFor({ state: "detached" }).catch(() => undefined);
}

async function shakeOnLock(page: Page) {
  await refuse(page, "lock-pin", "lock-error");
  await expect(page.getByTestId("lock-error")).not.toHaveText("");
  await page.waitForTimeout(700);
  checkShake(await stopFrames(page));
}

const SIZES = [
  ["390 × 844", { width: 390, height: 844 }, ""],
  ["360 × 640, text ×1.3", { width: 360, height: 640 }, "&textScale=1.3"],
] as const;

for (const [name, size, extra] of SIZES)
  for (const theme of ["light", "dark"] as const)
    test(`lock screen, ${name}, ${theme}: the dots shake filled and then go, the entry is empty, nothing moves`, async ({ page }) => {
      await page.setViewportSize(size);
      await lockToPad(page, extra, theme);
      await shakeOnLock(page);
      await expect(page.getByTestId("lock-error")).toHaveText("Wrong PIN");
      // Said once, by the line; the dots say nothing for the refusal and Delete has nothing to take.
      await expect(page.getByTestId("lock-error")).toHaveAttribute("role", "alert");
      await expect(page.getByTestId("lock-pin-said")).toHaveText("");
      await expect(page.getByTestId("lock-pin-delete")).toBeDisabled();
    });

for (const [kind, extra] of [["PIN and Face ID", ""], ["PIN only", "&unlock=pin-nobio"]] as const)
  test(`lock screen, ${kind}: a key pressed early or late in the shake starts the next entry with its one dot`, async ({ page }) => {
    await lockToPad(page, extra);
    for (const ms of [50, 380]) {
      await refuse(page, "lock-pin", "lock-error");
      const { at, into } = await pressInto(page, "lock-pin", "1", ms);
      await page.waitForTimeout(600);
      checkOneDot(await stopFrames(page), at, into);
      // It counts: the screen reader hears one entered, Delete takes it back.
      await expect(page.getByTestId("lock-pin-said")).toHaveText("1 of 6 entered");
      await page.getByTestId("lock-pin-delete").click();
      await expect(page.getByTestId("lock-pin-dots")).toHaveAttribute("data-count", "0");
    }
  });

test("lock screen, PIN only: the same shake", async ({ page }) => {
  await lockToPad(page, "&unlock=pin-nobio");
  await shakeOnLock(page);
});

test("a device-unlock wallet has no PIN pad to shake", async ({ page }) => {
  await openPhone(page, "funded", "light", "&unlock=device&prompt=cancel");
  await fromMore(page, "lock");
  await page.getByTestId("lock-device").waitFor();
  await expect(page.getByTestId("lock-pin-dots")).toHaveCount(0);
});

test("reduced motion: no shake, the dots clear with the refusal as before", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await lockToPad(page);
  await refuse(page, "lock-pin", "lock-error");
  await expect(page.getByTestId("lock-error")).toHaveText("Wrong PIN");
  await page.waitForTimeout(300);
  const frames = await stopFrames(page);
  const say = JSON.stringify(frames.map(({ filled, count, shaking, line }) => ({ filled, count, shaking, line })));
  expect(frames.some((f) => f.shaking), say).toBe(false);
  const refused = frames.findIndex((f) => f.line !== "");
  expect(refused, say).toBeGreaterThan(0);
  for (const f of frames.slice(refused)) expect(f.filled, say).toBe(0);
});

test("leaving the app during the shake drops the kept dots at once", async ({ page }) => {
  await lockToPad(page);
  await refuse(page, "lock-pin", "lock-error");
  const seen = await page.evaluate(async () => {
    const dots = () => document.querySelector<HTMLElement>('[data-testid="lock-pin-dots"]')!;
    for (let i = 0; i < 120 && !dots().getAnimations().length; i++) await new Promise((r) => requestAnimationFrame(r));
    const filled = () => dots().querySelectorAll(".pin-dot.is-filled").length;
    const during = filled();
    window.__dwFixture!.shellEvent({ kind: "presence", state: "away" });
    // The app hears it once every listener has (a microtask); read in the next task, with the shake still running.
    await new Promise((r) => setTimeout(r, 0));
    return { during, left: filled(), shaking: dots().getAnimations().some((a) => a.playState === "running") };
  });
  await stopFrames(page);
  expect(seen).toEqual({ during: 6, left: 0, shaking: true });
});

test("the wrong PIN that starts a wait shakes the same way; the wait line moves nothing", async ({ page }) => {
  await lockToPad(page, "&pinFailed=2");
  await refuse(page, "lock-pin", "lock-error");
  await expect(page.getByTestId("lock-error")).toHaveText(/^Try again in \d+:\d\d · \d+ tries left$/);
  await page.waitForTimeout(700);
  checkShake(await stopFrames(page));
  await expect(page.getByTestId("lock-error-wait-said")).toHaveText(/^Try again in /);
});

async function toReview(page: Page) {
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await page.getByTestId("pay-amount").waitFor();
  await page.getByTestId("pay-address").fill("yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf");
  await sendFromDash(page);
  await page.getByTestId("pay-amount").fill("0.25");
  await page.getByTestId("pay-fee-line").waitFor();
  await page.getByTestId("pay-continue").tap();
  await expect(page.getByTestId("pay-confirm-pin-keys")).toBeVisible();
  await page.waitForTimeout(3500);
}

test("Send's PIN step: the same shake, and a key early in it starts the next entry", async ({ page }) => {
  await openPhone(page, "funded", "light", "&unlock=pin-nobio");
  await toReview(page);
  await refuse(page, "pay-confirm-pin", "pay-confirm-pin-status");
  await expect(page.getByTestId("pay-confirm-pin-status")).toHaveText("Wrong PIN");
  await page.waitForTimeout(700);
  checkShake(await stopFrames(page));
  await refuse(page, "pay-confirm-pin", "pay-confirm-pin-status");
  const { at, into } = await pressInto(page, "pay-confirm-pin", "1", 50);
  await page.waitForTimeout(600);
  checkOneDot(await stopFrames(page), at, into);
});

test("Change PIN: a wrong current PIN, and a confirmation that does not match, shake the same way; a later step does not shake again", async ({ page }) => {
  await openPhone(page, "funded", "light", "&unlock=pin-nobio");
  await fromMore(page, "settings-security");
  await page.getByTestId("settings-change-pin").tap();
  await expect(page.getByTestId("settings-pin-sheet")).toContainText("Current PIN");
  await refuse(page, "settings-pin", "settings-pin-status");
  await expect(page.getByTestId("settings-pin-status")).toHaveText("Wrong PIN");
  await page.waitForTimeout(700);
  checkShake(await stopFrames(page));

  // The next steps' pads are drawn anew: neither shakes again for the refusal before them.
  for (const [digits, title] of [[PIN, "New PIN"], ["246810", "Confirm PIN"]] as const) {
    await startFrames(page, "settings-pin", "settings-pin-status");
    await enterPin(page, "settings-pin", digits);
    await expect(page.getByTestId("settings-pin-sheet")).toContainText(title);
    await page.waitForTimeout(500);
    // A busy browser draws fewer frames in that time.
    await page
      .waitForFunction((title) => (window as unknown as { __f: { title: string }[] }).__f.filter((f) => f.title.includes(title)).length > 5, title, { polling: 50, timeout: 15_000 })
      .catch(() => undefined);
    const frames = (await stopFrames(page)).filter((f) => f.title.includes(title));
    expect(frames.length, title).toBeGreaterThan(5);
    expect(frames.filter((f) => f.shaking).length, `${title}: ${JSON.stringify(frames.slice(0, 12))}`).toBe(0);
  }
  // Two confirmations that do not match: the second goes back to a new PIN. Each shakes filled, and the
  // title is the one it ends on from the refusal's first frame (as before: both change in one commit).
  for (const title of ["Confirm PIN", "New PIN"]) {
    await refuse(page, "settings-pin", "settings-pin-status");
    await expect(page.getByTestId("settings-pin-status")).toHaveText("Doesn't match");
    await page.waitForTimeout(700);
    const frames = await stopFrames(page);
    checkShake(frames);
    for (const f of frames.filter((f) => f.t >= 0)) expect(f.title, `t=${f.t}`).toContain(title);
  }
});

// A slow check (every call 150 ms late): from the last key the row stays full while the PIN is checked,
// on every pad, though most disable it meanwhile (which empties the entry); then a refusal shakes the
// same six, and an acceptance leaves none drawn.
/** `opens`: the pad's screen keeps the row full until it goes (the lock screen, as the wallet opens). */
type Surface = { name: string; pad: string; status: string; next?: string; opens?: boolean; open: (page: Page, extra: string) => Promise<void> };
const SURFACES: Surface[] = [
  { name: "the lock screen", pad: "lock-pin", status: "lock-error", opens: true, open: (page, extra) => lockToPad(page, `&unlock=pin-nobio${extra}`) },
  {
    name: "Change PIN",
    pad: "settings-pin",
    status: "settings-pin-status",
    next: "New PIN",
    open: async (page, extra) => {
      await openPhone(page, "funded", "light", `&unlock=pin-nobio${extra}`);
      await fromMore(page, "settings-security");
      await page.getByTestId("settings-change-pin").tap();
      await expect(page.getByTestId("settings-pin-sheet")).toContainText("Current PIN");
    },
  },
  {
    name: "Send's PIN step",
    pad: "pay-confirm-pin",
    status: "pay-confirm-pin-status",
    open: async (page, extra) => {
      await openPhone(page, "funded", "light", `&unlock=pin-nobio${extra}`);
      await toReview(page);
    },
  },
  {
    name: "the recovery phrase's PIN prompt",
    pad: "recovery-passphrase-pin",
    status: "recovery-passphrase-pin-status",
    open: async (page, extra) => {
      await openPhone(page, "funded", "light", `&unlock=pin-nobio&backup=pending${extra}`);
      await fromMore(page, "settings-security");
      await page.getByTestId("settings-backup-phrase").tap();
      await expect(page.getByTestId("recovery-passphrase-pin-keys")).toBeVisible();
    },
  },
  {
    name: "a vote's PIN step",
    pad: "vote-pin",
    status: "vote-pin-status",
    open: async (page, extra) => {
      await openPhone(page, "governance", "light", `&unlock=pin-nobio${extra}`);
      // Under a slow engine the hub is given time to load before a row is opened.
      await tab(page, "more");
      await page.getByTestId("page-more").waitFor();
      await page.waitForTimeout(2000);
      await settle(page);
      await fromMore(page, "masternodes");
      await page.getByTestId("masternodes-tabs-governance").tap();
      await page.getByTestId("proposal-row-dash-incubator-nov").tap();
      await page.getByTestId("proposal-vote").tap();
      await page.getByTestId("vote-sheet").waitFor();
      await page.getByTestId("vote-outcome-yes").tap();
      await page.getByTestId("vote-send").tap();
      await expect(page.getByTestId("vote-pin-key-0")).toBeEnabled();
    },
  },
];

for (const s of SURFACES) {
  test(`${s.name}, checked slowly: a wrong PIN's six dots stay from the last key through the shake, then go`, async ({ page }) => {
    await s.open(page, "&delay=150");
    await refuse(page, s.pad, s.status);
    await expect(page.getByTestId(s.status)).not.toHaveText("", { timeout: 10_000 });
    await page.waitForTimeout(700);
    checkHeld(await stopFrames(page));
  });

  test(`${s.name}, checked slowly: the right PIN's dots go with the check's yes`, async ({ page }) => {
    await s.open(page, "&delay=150");
    await enterPin(page, s.pad, PIN.slice(0, -1));
    await expect(page.getByTestId(`${s.pad}-dots`)).toHaveAttribute("data-count", String(PIN.length - 1));
    await startFrames(page, s.pad, s.status);
    await page.getByTestId(`${s.pad}-key-${PIN.slice(-1)}`).click();
    await page.waitForTimeout(1500);
    checkAccepted(await stopFrames(page), s.next, s.opens);
  });
}

test("checked slowly, the wrong PIN that starts a wait: six from the last key through the shake", async ({ page }) => {
  await lockToPad(page, "&pinFailed=2&delay=150");
  await refuse(page, "lock-pin", "lock-error");
  await expect(page.getByTestId("lock-error")).toHaveText(/^Try again in /, { timeout: 10_000 });
  await page.waitForTimeout(700);
  checkHeld(await stopFrames(page));
});

test("checked slowly under reduced motion: six while it is checked, none from the refusal", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await SURFACES[1].open(page, "&delay=150");
  await refuse(page, "settings-pin", "settings-pin-status");
  await expect(page.getByTestId("settings-pin-status")).toHaveText("Wrong PIN", { timeout: 10_000 });
  await page.waitForTimeout(300);
  const frames = await stopFrames(page);
  const say = JSON.stringify(frames.map(({ filled, count, shaking, keysOff, line }) => ({ filled, count, shaking, keysOff, line })));
  // The refusal is the first frame after the last key without the six; the caller's line may be
  // painted over the six one frame before it, no more.
  const last = frames.findIndex((f) => f.count !== String(WRONG.length - 1));
  const refused = frames.findIndex((f, i) => i > last && f.filled !== 6);
  expect(last, say).toBeGreaterThan(0);
  expect(refused, say).toBeGreaterThan(last);
  expect(frames.slice(last, refused).filter((f) => f.line !== "").length, say).toBeLessThanOrEqual(1);
  for (const f of frames.slice(refused)) {
    expect(f.filled, say).toBe(0);
    expect(f.line, say).toBe("Wrong PIN");
  }
  expect(frames.some((f) => f.shaking), say).toBe(false);
});

// Frame strips for the pull request: DW_PIN_SHAKE_SHOTS=<dir> writes the screen at 0, 120 and 240 ms
// into the shake and after it, with the boxes to crop by. Fixture PIN only.
const SHOTS = process.env.DW_PIN_SHAKE_SHOTS;
for (const [name, size, extra] of SIZES)
  for (const theme of ["light", "dark"] as const)
    test(`frame strip, ${name}, ${theme}`, async ({ page }, info) => {
      test.skip(!SHOTS, "shots only when asked");
      await page.setViewportSize(size);
      await holdTimers(page);
      await lockToPad(page, extra, theme);
      await shootStrip(page, join(SHOTS!, info.project.name), `${size.width}x${size.height}-${theme}`);
    });
