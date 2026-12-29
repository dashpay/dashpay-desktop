import { expect, test } from "@playwright/test";
import { HERO_FIRST_READ_MS } from "../src/format/homeBalance";
import { authorize, fixtureUrl, openTransfer, pauseSoon } from "./helpers";
import { run } from "./transfer";

// Home's total while money moves between the wallet's own balances, on the fixture: a lock's coins
// leave the Dash wallet once proved and the total keeps them in flight; a move back to the Dash wallet
// arrives there as pending. Nothing reads higher or lower than the money the wallet holds.

const FUNDED = "32.04 tDASH";
// Longer than HERO_FIRST_READ_MS (5 s) so a loaded WebKit runner does not time out while the
// initial balance skeleton is legitimately still up.
const SETTLE_TIMEOUT = 15_000;

test("a move from Shielded to the Dash wallet keeps the total: it arrives as Dash pending", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light"));
  const hero = page.getByTestId("hero-amount");
  await expect(hero).toHaveAccessibleName(FUNDED, { timeout: SETTLE_TIMEOUT });
  await openTransfer(page, "shieldedToCore");
  await page.getByTestId("transfer-amount").fill("0.5");
  await page.getByTestId("transfer-continue").click();
  await authorize(page, page.getByTestId("shielded-go"));
  await page.getByTestId("shielded-done").click();
  await expect(page.getByTestId("breakdown-core")).toContainText("0.70 pending", { timeout: SETTLE_TIMEOUT });
  // Only the move's fee (0.00275191) left the wallet; on the base the total dropped to 31.54.
  await expect(hero).toHaveAccessibleName("32.04 tDASH", { timeout: SETTLE_TIMEOUT });
  await expect(hero.locator(".amount").first()).toHaveAttribute("title", "32.04423096 tDASH");
});

test("a proved lock on its way to Platform or Shielded is counted once", async ({ page }) => {
  for (const scenario of ["paddr-fund-resume-ended", "shielded-syncing-pending"]) {
    await page.goto(fixtureUrl(scenario, "light"));
    await expect(page.getByTestId("breakdown-core")).toContainText("29.89", { timeout: SETTLE_TIMEOUT });
  }
  await page.goto(fixtureUrl("paddr-fund-resume-ended", "light"));
  await expect(page.getByTestId("hero-amount")).toHaveAccessibleName(FUNDED, { timeout: SETTLE_TIMEOUT });
});

const duffsOf = (name: string | null) => Math.round(Number((name ?? "").replace(/[^\d.]/g, "")) * 1e8);

// The four routes the engine reports apart (`incoming_transfers`): held on their way, Home's total keeps the
// money and the destination says pending; landed, it is in the destination and the total is unchanged.
for (const [route, to] of [["platformToCore", "core"], ["platformToShielded", "shielded"], ["shieldedToPlatform", "platform"], ["shieldedToCore", "core"]] as const) {
  test(`${route}: on its way, the total keeps it and ${to} says pending; landed, nothing moves`, async ({ page }) => {
    await page.goto(fixtureUrl("funded", "light"));
    const hero = page.getByTestId("hero-amount");
    await expect(hero).toHaveAccessibleName(FUNDED, { timeout: SETTLE_TIMEOUT });
    await page.evaluate(() => window.__dwFixture!.deferArrivals());
    await run(page, route);
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "home" }));
    const arriving = await page.evaluate(() => window.__dwFixture!.world.incoming!.arrivals.reduce((sum, a) => sum + a.transfer.duffs, 0));
    expect(arriving).toBeGreaterThan(0);
    // The destination's caption counts what is on its way (Dash says it apart from its own 0.20 still confirming).
    const caption = page.getByTestId(`breakdown-${to}`);
    const word = to === "core" ? "arriving" : "pending";
    await expect(caption).toContainText(word);
    const pendingShown = async () => duffsOf(new RegExp(`([\\d.,]+) ${word}`).exec(await caption.innerText())?.[1] ?? "0");
    await expect.poll(pendingShown).toBeGreaterThanOrEqual(Math.floor(arriving / 1_000_000) * 1_000_000);
    const held = duffsOf(await hero.innerText());
    // Only the move's fees left the wallet.
    expect(duffsOf(FUNDED) - held).toBeGreaterThanOrEqual(0);
    expect(duffsOf(FUNDED) - held).toBeLessThan(1_000_000);
    const reads = () => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "incoming_transfers").length);
    const before = await reads();
    await page.evaluate(() => window.__dwFixture!.landIncoming());
    // Landed: the list is read again after the destination's new reading, and the total has not moved.
    await expect.poll(reads).toBeGreaterThan(before);
    await expect(caption).not.toContainText(word);
    await expect.poll(async () => duffsOf(await hero.innerText())).toBe(held);
    await page.waitForTimeout(300);
    expect(duffsOf(await hero.innerText())).toBe(held);
  });
}

/** Opens Home with the page clock paused before navigation so the 1 s incoming-transfers wait and
 * the 5 s HERO_FIRST_READ_MS bound cannot expire during a slow page load.
 * Gives real wall time between 16 ms virtual ticks so lazy Overview chunk loading cannot exhaust
 * the fake-clock budget. */
async function openPausedHome(page: import("@playwright/test").Page, extra: string) {
  const start = new Date("2026-06-01T09:00:00Z").getTime();
  await page.clock.install({ time: start });
  await pauseSoon(page);
  await page.goto(fixtureUrl("funded", "light", extra));
  const hero = page.getByTestId("hero-amount");
  let stepped = 0;
  while (!(await hero.isVisible()) && stepped < 900) {
    await page.clock.runFor(16);
    stepped += 16;
    if (await hero.isVisible()) break;
    await hero.waitFor({ state: "visible", timeout: 250 }).catch(() => {});
  }
  await expect(hero).toBeVisible({ timeout: SETTLE_TIMEOUT });
  expect(stepped, "page time before Home mounts").toBeLessThan(900);
}

test("the total waits a second at most for its first reading of what is on its way, so a quick one never jumps", async ({ page }) => {
  await openPausedHome(page, "&hold=incoming_transfers");
  // Settling, as while a balance is read: no figure, and never "unavailable".
  await expect(page.getByTestId("hero-amount")).toHaveAttribute("data-settling", "");
  await expect(page.getByTestId("hero")).not.toContainText("unavailable");
  await page.evaluate(() => window.__dwFixture!.release("incoming_transfers"));
  await page.clock.resume();
  await expect(page.getByTestId("hero-amount")).not.toHaveAttribute("data-settling", "", { timeout: SETTLE_TIMEOUT });
  await expect(page.getByTestId("hero-amount")).toHaveAccessibleName(FUNDED, { timeout: SETTLE_TIMEOUT });
});

test("while the Dash balance itself is read, the total holds its place, never says unavailable, and the same mark then shows it", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light", "&hold=balance"));
  await page.getByTestId("hero").waitFor();
  const amount = page.getByTestId("hero-amount");
  await expect(amount).toHaveAttribute("data-settling", "");
  await expect(page.getByTestId("hero")).not.toContainText("unavailable");
  const held = (await amount.boundingBox())!;
  await amount.evaluate((el) => el.setAttribute("data-first", ""));
  await page.evaluate(() => window.__dwFixture!.release("balance"));
  await expect(amount).toHaveAccessibleName(FUNDED, { timeout: SETTLE_TIMEOUT });
  await expect(amount).not.toHaveAttribute("data-settling", "", { timeout: SETTLE_TIMEOUT });
  await expect(amount).toHaveAttribute("data-first", "");
  const shown = (await amount.boundingBox())!;
  expect([shown.x, shown.y, shown.height]).toEqual([held.x, held.y, held.height]);
});

test("a window narrowed to the phone layout holds the total's place while the Dash balance is read, as a phone does", async ({ page }) => {
  await page.setViewportSize({ width: 400, height: 820 });
  await page.goto(fixtureUrl("funded", "light", "&hold=balance"));
  await expect(page.locator("html")).toHaveAttribute("data-layout", "compact");
  await page.getByTestId("hero").waitFor();
  const amount = page.getByTestId("hero-amount");
  await expect(amount).toHaveAttribute("data-settling", "");
  await expect(amount).not.toHaveClass(/hero-unknown/);
  await expect(page.getByTestId("hero")).not.toContainText("unavailable");
  const held = (await amount.boundingBox())!;
  await page.evaluate(() => window.__dwFixture!.release("balance"));
  await expect(amount).toContainText("32.04", { timeout: SETTLE_TIMEOUT });
  await expect(amount).not.toHaveAttribute("data-settling", "", { timeout: SETTLE_TIMEOUT });
  const shown = (await amount.boundingBox())!;
  expect([shown.y, shown.height]).toEqual([held.y, held.height]);
});

test("a Dash balance read still out after HERO_FIRST_READ_MS says unavailable, not loading for ever; the late answer still shows", async ({ page }) => {
  await openPausedHome(page, "&hold=balance");
  const amount = page.getByTestId("hero-amount");
  await expect(amount).toHaveAttribute("data-settling", "");
  await page.clock.runFor(2_000);
  await expect(amount).toHaveAttribute("data-settling", "");
  await expect(page.getByTestId("hero")).not.toContainText("unavailable");
  await page.clock.runFor(HERO_FIRST_READ_MS);
  await expect(amount).toHaveClass(/hero-unknown/);
  await expect(amount).toContainText("Balance unavailable");
  await expect(amount).not.toHaveAttribute("data-settling", "");
  await expect(page.getByTestId("hero").getByRole("img", { name: "Loading" })).toHaveCount(0);
  await page.evaluate(() => window.__dwFixture!.release("balance"));
  await page.clock.resume();
  await expect(amount).toHaveAccessibleName(FUNDED, { timeout: SETTLE_TIMEOUT });
  await expect(page.getByTestId("hero")).not.toContainText("unavailable");
});

test("a Dash balance read that answers within HERO_FIRST_READ_MS never shows unavailable", async ({ page }) => {
  await openPausedHome(page, "&hold=balance");
  await page.clock.runFor(3_000);
  await page.evaluate(() => window.__dwFixture!.release("balance"));
  for (let step = 0; step < 40; step++) {
    await expect(page.getByTestId("hero-amount")).not.toHaveClass(/hero-unknown/, { timeout: 1_000 });
    await page.clock.runFor(100);
  }
  await page.clock.resume();
  await expect(page.getByTestId("hero-amount")).toHaveAccessibleName(FUNDED, { timeout: SETTLE_TIMEOUT });
});

test("a slow reading of what is on its way holds the total one second, no more", async ({ page }) => {
  await openPausedHome(page, "&hold=incoming_transfers");
  await expect(page.getByTestId("hero-amount")).toHaveAttribute("data-settling", "");
  await page.clock.runFor(1_100);
  await expect(page.getByTestId("hero-amount")).not.toHaveAttribute("data-settling", "", { timeout: SETTLE_TIMEOUT });
  await expect(page.getByTestId("hero-amount")).toHaveAccessibleName(FUNDED, { timeout: SETTLE_TIMEOUT });
});
