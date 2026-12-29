import { expect, test } from "@playwright/test";
import { FIXTURE_PASSPHRASE } from "../src/fixture/scenarios";
import { fixtureUrl, lockEnrolled } from "./helpers";

// A window's unlock lands on a Home already drawn too: the lock screen stays, its controls off, until
// Home shows its figures (app/unlockCover.ts).

/** Only the lock screen, then Home with its figures; once the lock screen says it is unlocking, it says
 * so until it goes (at an engine of 0 ms the whole unlock can fall between two frames). */
function expectStraightToHome(seen: string[]) {
  const all = seen.join(" | ");
  const end = seen.indexOf("home");
  expect(end, all).toBe(seen.length - 1);
  const at = seen.findIndex((f) => f.startsWith("lock:Unlocking"));
  const until = at < 0 ? end : at;
  expect(seen.slice(0, until).every((f) => f.startsWith("lock:")), all).toBe(true);
  expect(seen.slice(until, end).every((f) => f.startsWith("lock:Unlocking")), all).toBe(true);
}

const watchFrames = () => {
  const frames: string[] = [];
  (window as unknown as { __frames: string[] }).__frames = frames;
  const look = () => {
    const lock = document.querySelector('[data-testid="lock-screen"]');
    const chrome = document.querySelector<HTMLElement>(".app-chrome");
    const amount = document.querySelector('[data-testid="hero-amount"]');
    // The lock screen as the eye has it: its one action's words stay as they were when the unlock began.
    const action = lock?.querySelector(".lock-action")?.textContent ?? "";
    if (lock) frames.push(`${chrome ? (chrome.closest("[inert]") && chrome.getAttribute("aria-hidden") === "true" && getComputedStyle(chrome).visibility === "hidden" ? "lock" : "lock+shown") : "lock"}:${action}`);
    else if (document.querySelector('[data-testid="wallets-loading"], [data-testid="page-skeleton"], .hero-skeleton')) frames.push("loading");
    else frames.push(amount && /\d/.test(amount.textContent ?? "") ? "home" : "no-figures");
    if (frames.at(-1) !== "home") requestAnimationFrame(look);
  };
  requestAnimationFrame(look);
};

test("a window's Touch ID unlock goes straight to Home with its figures", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light", "&delay=150"));
  await lockEnrolled(page);
  await expect(page.locator(".app-chrome")).toHaveCount(0);
  await page.evaluate(watchFrames);
  await page.getByTestId("lock-device").click();
  await expect(page.getByTestId("hero-amount")).toHaveText(/\d/, { timeout: 10_000 });
  await page.waitForFunction(() => (window as unknown as { __frames: string[] }).__frames.at(-1) === "home");
  const seen = await page.evaluate(() => (window as unknown as { __frames: string[] }).__frames);
  expectStraightToHome(seen);
});

for (const delay of ["0", "150"])
  test(`a window's passphrase unlock (engine ${delay} ms a call) goes straight to Home with its figures`, async ({ page }) => {
    await page.goto(fixtureUrl("locked", "light", `&delay=${delay}`));
    await page.getByTestId("lock-field").waitFor();
    await expect(page.locator(".app-chrome")).toHaveCount(0);
    await page.getByTestId("lock-field").fill(FIXTURE_PASSPHRASE);
    await page.evaluate(watchFrames);
    await page.getByTestId("lock-field").press("Enter");
    await expect(page.getByTestId("hero-amount")).toHaveText(/\d/, { timeout: 10_000 });
    await page.waitForFunction(() => (window as unknown as { __frames: string[] }).__frames.at(-1) === "home");
    const seen = await page.evaluate(() => (window as unknown as { __frames: string[] }).__frames);
    expectStraightToHome(seen);
  });
