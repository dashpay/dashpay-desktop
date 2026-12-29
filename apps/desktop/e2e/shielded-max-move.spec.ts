import { expect, test, type Page } from "@playwright/test";
import { seriousAxeViolations } from "./axe";
import { authorize, fixtureUrl, fontsReady, openTransfer, SHELL_WIDTHS, THEMES, trackPageErrors, type Theme } from "./helpers";
import { callsOf, lastGrant, reconciles } from "./transfer";
import { expectSameParts, partBoxes } from "./mobile/moneyGeometry";
import { exact, short } from "../src/format/amount";

// Transfer ▸ Shielded → Dash wallet over more notes than one transition takes: Max is the whole balance
// less every transition's fee, reviewed and authorised once, one row in Activity; a balance too split for
// the ceiling of transitions says, under the amount, the most one move takes; a move stopped part way is
// finished from Home.

/** The fixture's fee of a withdrawal spending `notes` notes (fixture/shielded.ts, protocol 13): proof
 * verification, each action's processing and storage, and the withdrawal document. */
const fee = (notes: number) => 100_000_000n + 31_425_600n * BigInt(Math.max(notes, 2)) + 112_340_000n;
/** Seven and a half in nine notes: Max, in whole duffs. */
const WHOLE = (750_000_000_000n - fee(6) - fee(3)) / 1000n;
const shown = (duffs: bigint) => exact(Number(duffs), false);

async function shot(page: Page, name: string) {
  const dir = process.env.DW_SHOTS;
  if (dir) {
    await fontsReady(page);
    await page.screenshot({ path: `${dir}/${name}.png` });
  }
}

async function open(page: Page, scenario: string, theme: Theme = "light") {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl(scenario, theme));
  await page.getByTestId("hero").waitFor();
  return errors;
}

const moveState = (page: Page) => page.evaluate(() => window.__dwFixture!.world.pending.shielded!.moves?.map((m) => m.steps.every((s) => s.done)) ?? []);

for (const theme of THEMES) {
  test(`Max from Shielded is the whole balance less every transition's fee, reviewed and sent as one (${theme})`, async ({ page }) => {
    const errors = await open(page, "shielded-nine-notes", theme);
    await openTransfer(page, "shieldedToCore");
    await expect(page.getByTestId("transfer-from")).toContainText("7.50");
    await expect(page.getByTestId("transfer-from")).not.toContainText(" of ");
    await expect(page.getByTestId("transfer-limit")).toHaveText("");
    await shot(page, `${theme}-desktop-form`);
    await page.getByTestId("transfer-max").click();
    await expect(page.getByTestId("transfer-amount")).toHaveValue(shown(WHOLE));
    await expect(page.getByTestId("transfer-continue")).toBeEnabled();
    await shot(page, `${theme}-desktop-max`);
    await page.getByTestId("transfer-continue").click();
    const review = page.getByTestId("shielded-quote");
    await expect(review).toBeVisible();
    // What leaves rounds up to the duff.
    await expect(page.getByTestId("shielded-quote-fee")).toContainText(shown((fee(6) + fee(3) + 999n) / 1000n));
    await reconciles(review);
    await shot(page, `${theme}-desktop-review`);
    expect(await seriousAxeViolations(page)).toEqual([]);
    if (theme === "light") {
      await authorize(page, page.getByTestId("shielded-go"));
      await expect(page.getByTestId("shielded-outcome-title")).toBeVisible();
      expect(await lastGrant(page)).toEqual({ kind: "platformOp", maxDuffs: 0, maxCredits: String(WHOLE * 1000n + fee(6) + fee(3)) });
      expect(await callsOf(page, "shielded_move")).toBe(1);
      expect(await moveState(page)).toEqual([true]);
      await shot(page, `${theme}-desktop-done`);
    }
    expect(errors).toEqual([]);
  });
}

test("Activity shows the move as one row of the whole amount", async ({ page }) => {
  await open(page, "shielded-nine-notes");
  await openTransfer(page, "shieldedToCore");
  await page.getByTestId("transfer-max").click();
  await page.getByTestId("transfer-continue").click();
  await authorize(page, page.getByTestId("shielded-go"));
  await expect(page.getByTestId("shielded-outcome-title")).toBeVisible();
  await page.keyboard.press("Escape");
  await page.getByTestId("sidebar-activity").click();
  const rows = page.locator('.tx-row[data-txid^="shielded:withdrawal:"]');
  await expect(rows).toHaveCount(1);
});

for (const theme of THEMES)
  test(`sixty-six notes, more than eight transitions take: Max is the whole balance less eleven transitions' fees, and the review says eleven steps (${theme})`, async ({ page }) => {
    const errors = await open(page, "shielded-many-notes", theme);
    await openTransfer(page, "shieldedToCore");
    const whole = (660_000_000_000n - 11n * fee(6)) / 1000n;
    await expect(page.getByTestId("transfer-from")).toContainText("6.60 tDASH");
    await expect(page.getByTestId("transfer-limit")).toHaveText("");
    await page.getByTestId("transfer-max").click();
    // The field writes the figure with its trailing zeros dropped.
    await expect(page.getByTestId("transfer-amount")).toHaveValue(shown(whole).replace(/0+$/, ""));
    await expect(page.getByTestId("transfer-limit")).toHaveText("");
    await page.getByTestId("transfer-continue").click();
    const review = page.getByTestId("shielded-quote");
    await expect(review).toBeVisible();
    await expect(page.getByTestId("shielded-quote-steps")).toHaveText("11 steps");
    await expect(page.getByTestId("shielded-quote-fee")).toContainText(shown((11n * fee(6) + 999n) / 1000n));
    await reconciles(review);
    await shot(page, `${theme}-desktop-many-review`);
    expect(await seriousAxeViolations(page)).toEqual([]);
    if (theme === "light") {
      await authorize(page, page.getByTestId("shielded-go"));
      await expect(page.getByTestId("shielded-outcome-title")).toBeVisible();
      expect(await lastGrant(page)).toEqual({ kind: "platformOp", maxDuffs: 0, maxCredits: String(whole * 1000n + 11n * fee(6)) });
      expect(await callsOf(page, "shielded_move")).toBe(1);
      expect(await moveState(page)).toEqual([true]);
    }
    expect(errors).toEqual([]);
  });

for (const theme of THEMES)
  test(`on a lease's own key, a balance too split for five transitions: the line under the amount says the most one move takes, a click fills it, and then says what later moves take (${theme})`, async ({ page }) => {
    await open(page, "shielded-many-notes-own-key", theme);
    await openTransfer(page, "shieldedToCore");
    const one = 60_000_000_000n - fee(6);
    const most = (5n * one) / 1000n;
    const rest = (6n * one) / 1000n;
    await expect(page.getByTestId("transfer-from")).toContainText("6.60 tDASH");
    await expect(page.getByTestId("transfer-from")).not.toContainText(" of ");
    await expect(page.getByTestId("transfer-limit-take")).toHaveText(`Up to ${short(Number(most), false)} tDASH per move`);
    await shot(page, `${theme}-desktop-limit`);
    await page.getByTestId("transfer-limit-take").click();
    await expect(page.getByTestId("transfer-amount")).toHaveValue(shown(most));
    await expect(page.getByTestId("transfer-limit")).toHaveText(`Later moves: ${short(Number(rest), false)} tDASH`);
    // The press keeps its focus as its words change.
    await expect(page.getByTestId("transfer-limit-take")).toBeFocused();
    await page.getByTestId("transfer-amount").fill("");
    await expect(page.getByTestId("transfer-limit-take")).toHaveText(/^Up to /);
    await page.getByTestId("transfer-max").click();
    await expect(page.getByTestId("transfer-amount")).toHaveValue(shown(most));
    await expect(page.getByTestId("transfer-limit-rest")).toBeVisible();
    await shot(page, `${theme}-desktop-limit-rest`);
    // An amount under what one move takes is the user's own: the line says the limit again.
    await page.getByTestId("transfer-amount").fill("1");
    await expect(page.getByTestId("transfer-limit-take")).toHaveText(/^Up to /);
    await page.getByTestId("transfer-amount").fill(shown(most));
    await page.getByTestId("transfer-continue").click();
    await expect(page.getByTestId("shielded-quote-steps")).toHaveText("5 steps");
  });

test("a move stopped part way is pending, and finishes from Home under a grant of what is left", async ({ page }) => {
  const errors = await open(page, "shielded-nine-notes-stops");
  await openTransfer(page, "shieldedToCore");
  await page.getByTestId("transfer-max").click();
  await page.getByTestId("transfer-continue").click();
  await authorize(page, page.getByTestId("shielded-go"));
  // Pending, as any move whose end is not known yet: the sheet closes on its toast, never "done".
  await expect(page.getByTestId("transfer-body")).toHaveCount(0);
  await expect(page.getByTestId("shielded-outcome-title")).toHaveCount(0);
  expect(await moveState(page)).toEqual([false]);
  await shot(page, "light-desktop-stopped");
  // The wallet finishes it by itself where the vault issues a grant with no credential; else Home asks.
  const line = page.getByTestId("shielded-move-needsUser");
  await expect.poll(async () => (await moveState(page))[0] || (await line.isVisible())).toBe(true);
  if (!(await moveState(page))[0]) {
    await expect(line).toContainText(" still in Shielded");
    // Where the rest goes: on the line, and in the prompt Finish opens.
    const address = await page.evaluate(() => window.__dwFixture!.world.pending.shielded!.moves![0].address);
    await expect(page.getByTestId("shielded-move-needsUser-to")).toHaveAttribute("title", address);
    await shot(page, "light-desktop-resume");
    await authorize(page, async () => {
      await page.getByTestId("shielded-move-needsUser-action").click();
      await expect(page.getByTestId("grant-to-address")).toHaveAttribute("title", address);
    });
    await expect.poll(() => moveState(page)).toEqual([true]);
  }
  // Either way, under a grant of exactly what is left of the reviewed total: the second transition's amount and fee.
  const rest = WHOLE * 1000n - (600_000_000_000n - fee(6)) + fee(3);
  expect(await lastGrant(page)).toEqual({ kind: "platformOp", maxDuffs: 0, maxCredits: String(rest) });
  expect(await callsOf(page, "shielded_move_finish")).toBe(1);
  await expect(line).toHaveCount(0);
  expect(errors).toEqual([]);
});

for (const theme of THEMES)
  for (const to of ["core", "platform"] as const)
    for (const [size, viewport] of [["default", SHELL_WIDTHS.default], ["minimum", SHELL_WIDTHS.narrow]] as const)
      test(`the window: Finish's prompt states the whole address the rest goes to, nothing of it cut (${to}, ${theme}, ${size} width)`, async ({ page }) => {
        await page.setViewportSize(viewport);
        const errors = await open(page, to === "core" ? "shielded-nine-notes-stops" : "shielded-nine-notes-stops-platform", theme);
        await openTransfer(page, to === "core" ? "shieldedToCore" : "shieldedToPlatform");
        await page.getByTestId("transfer-max").click();
        await page.getByTestId("transfer-continue").click();
        await authorize(page, page.getByTestId("shielded-go"));
        const line = page.getByTestId("shielded-move-needsUser");
        await expect(line).toContainText(" still in Shielded");
        const address = await page.evaluate(() => window.__dwFixture!.world.pending.shielded!.moves![0].address);
        expect(address.length).toBeGreaterThan(to === "core" ? 30 : 60);
        await page.getByTestId("shielded-move-needsUser-action").click();
        const shown = page.getByTestId("grant-to-address");
        await expect(shown).toHaveText(address);
        await fontsReady(page);
        const cut = await shown.evaluate((el) => {
          const head = el.querySelector(".address-line-head") as HTMLElement;
          const box = el.getBoundingClientRect();
          const prompt = (el.closest("[role=dialog], .sheet, .grant-in-place") ?? el.parentElement!) as HTMLElement;
          return {
            head: head.scrollWidth > head.clientWidth + 0.5,
            ellipsis: getComputedStyle(head).textOverflow === "ellipsis" && getComputedStyle(head).overflow === "hidden",
            outside: box.right > prompt.getBoundingClientRect().right + 0.5,
          };
        });
        expect(cut).toEqual({ head: false, ellipsis: false, outside: false });
        await shot(page, `${theme}-desktop-finish-prompt-${to}-${size}`);
        expect(errors).toEqual([]);
      });

test("the window: notes each over one withdrawal's limit move to the Dash wallet the limit at a time: Max is the limit, more says move up to it first", async ({ page }) => {
  const errors = await open(page, "shielded-many-large-notes");
  await openTransfer(page, "shieldedToCore");
  await page.getByTestId("transfer-max").click();
  // One transition of the limit (500 DASH), its fee from the note's change: the engine's `withdrawal::Rules::max`.
  await expect(page.getByTestId("transfer-amount")).toHaveValue("500.00");
  // What arrives is the fixture's simplification of the payout (the engine's is net of the Core fee): about 500.
  await expect(page.getByTestId("transfer-fee")).toContainText(/You receive about (500\.0|499\.9)/);
  await expect(page.getByTestId("transfer-continue")).toBeEnabled();
  for (const amount of ["500.01", "100000"]) {
    await page.getByTestId("transfer-amount").fill(amount);
    await expect(page.getByTestId("transfer-fee")).toContainText("Move up to 500.00 tDASH first");
    await expect(page.getByTestId("transfer-fee")).not.toContainText("Not enough");
    await expect(page.getByTestId("transfer-continue")).toBeDisabled();
  }
  expect(errors).toEqual([]);
});

test("Home's × on a move's line stops the move: what is left stays in Shielded, nothing more is signed", async ({ page }) => {
  const errors = await open(page, "shielded-nine-notes-stops");
  expect(await page.evaluate(() => window.__dwFixture!.world.paymentAuth)).toBe(true);
  await openTransfer(page, "shieldedToCore");
  await page.getByTestId("transfer-max").click();
  await page.getByTestId("transfer-continue").click();
  await authorize(page, page.getByTestId("shielded-go"));
  await expect(page.getByTestId("transfer-body")).toHaveCount(0);
  const line = page.getByTestId("shielded-move-needsUser");
  await expect(line).toContainText(" still in Shielded");
  await page.getByTestId("shielded-move-needsUser-dismiss").click();
  await expect(line).toHaveCount(0);
  expect(await callsOf(page, "shielded_move_dismiss")).toBe(1);
  expect(await callsOf(page, "shielded_move_finish")).toBe(0);
  expect(await page.evaluate(() => window.__dwFixture!.world.pending.shielded!.moves!.map((m) => m.dismissed))).toEqual([true]);
  expect(await moveState(page)).toEqual([false]);
  expect(errors).toEqual([]);
});

test("the window: a move waiting for its address to resolve reads as syncing, in the same box as one waiting on a received note", async ({ page }) => {
  const line = page.getByTestId("shielded-move-stalled");
  const box = async (scenario: string) => {
    await open(page, scenario);
    await expect(line).toBeVisible();
    await fontsReady(page);
    return line.evaluate((el) => {
      const r = el.getBoundingClientRect();
      return { top: r.top, height: r.height };
    });
  };
  const note = await box("shielded-move-waits-note");
  await expect(page.getByTestId("shielded-move-stalled-syncing")).toHaveCount(0);
  await expect(line).toContainText(/1\.50*\stDASH still in Shielded/);
  const syncing = await box("shielded-move-waits-resolving");
  await expect(page.getByTestId("shielded-move-stalled-syncing")).toHaveText("Syncing");
  await shot(page, "light-desktop-move-syncing");
  expect(syncing).toEqual(note);
});

test("the window: with and without the limit under the amount, empty and after Max, moves no part of the sheet", async ({ page }) => {
  const parts = { from: '[data-testid="transfer-from"]', to: '[data-testid="transfer-to"]', amount: '[data-testid="transfer-amount"]', limit: '[data-testid="transfer-limit"]', go: '[data-testid="transfer-continue"]' };
  const states = [];
  for (const scenario of ["shielded-nine-notes", "shielded-tip-mixed-many"]) {
    await open(page, scenario);
    await openTransfer(page, "shieldedToCore");
    await fontsReady(page);
    states.push(await partBoxes(page.getByTestId("transfer-body"), parts));
    await page.getByTestId("transfer-max").click();
    await expect(page.getByTestId("transfer-continue")).toBeEnabled();
    states.push(await partBoxes(page.getByTestId("transfer-body"), parts));
    await page.keyboard.press("Escape");
  }
  await expect.poll(() => states.length).toBe(4);
  // With the limit and without, empty and after Max: every part the same box.
  for (const s of states.slice(1)) expectSameParts(states[0], s);
});

for (const theme of THEMES)
  for (const to of ["core", "platform"] as const)
    test(`a move of two transitions reads as one row in Activity and on Home once its ${to === "core" ? "payouts" : "receipts"} landed (${theme})`, async ({ page }) => {
      const errors = await open(page, `shielded-move-landed-${to}`, theme);
      const move = page.locator(`button[data-txid="shielded:${to === "core" ? "withdrawal" : "unshield"}:sh-landed-1"]`);
      const legs = page.locator(`button[data-txid="${"1d".repeat(32)}"], button[data-txid="${"2d".repeat(32)}"], button[data-txid*="from-shielded-sh-landed"], button[data-txid*="sh-landed-2"]`);
      // Home's recent activity, then Activity's whole list.
      await expect(move).toHaveCount(1);
      await expect(legs).toHaveCount(0);
      await page.getByTestId("sidebar-activity").click();
      await page.getByTestId("tx-list").waitFor();
      await expect(move).toHaveCount(1);
      await expect(legs).toHaveCount(0);
      // The move's amount, both transitions' (fee apart): 5.99625240 + 1.49699380.
      await expect(move).toContainText("7.49");
      await shot(page, `${theme}-desktop-activity-move-${to}`);
      // The count is the list's: the move once, its legs not at all, under every filter. A CoinJoin
      // group is one line of the transactions it says it holds.
      const list = page.getByTestId("tx-list");
      const listed = async () =>
        (await list.locator("button[data-txid]").count()) +
        (await list.locator(".tx-mixing-group").allInnerTexts()).reduce((n, g) => n + Number(/· (\d+) transactions/.exec(g)?.[1] ?? 0), 0);
      const counted = async () => ((await page.getByTestId("tx-footer").count()) === 0 ? null : Number((await page.getByTestId("tx-footer").innerText()).replace(/\D/g, "")));
      const filters: [string, () => Promise<void>][] = [
        ["all", async () => {}],
        ["received", () => page.getByTestId("tx-category-received").click()],
        ["sent", () => page.getByTestId("tx-category-sent").click()],
        ["today", async () => {
          await page.getByTestId("tx-category-all").click();
          await page.getByTestId("tx-date").click();
          await page.getByTestId("tx-date-today").click();
        }],
      ];
      for (const [name, pick] of filters) {
        await pick();
        await expect(page.getByTestId("tx-footer"), name).toBeVisible();
        await expect
          .poll(async () => {
            const [c, l] = [await counted(), await listed()];
            return c === l ? "the same" : `${c} counted, ${l} listed`;
          }, { message: name })
          .toBe("the same");
      }
      expect(errors).toEqual([]);
    });
