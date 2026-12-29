import { expect, test, type Page, type TestInfo } from "./base";
import { authorize, fontsReady, THEMES, type Theme } from "../helpers";
import { expectSameParts, partBoxes } from "./moneyGeometry";
import { openPhone, settle } from "./phone";

// The phone's Transfer: Max from Shielded over more notes than one transition takes fills the whole
// balance less every transition's fee; To shows what arrives; the review shows the one fee; under the
// amount, a held line says the most one move takes of a balance too split for one move's transitions, and
// with it filled, what later moves take.

/** The fixture's fee of a withdrawal spending `notes` notes (fixture/shielded.ts, protocol 13): proof
 * verification, each action's processing and storage, and the withdrawal document. */
const fee = (notes: number) => 100_000_000n + 31_425_600n * BigInt(Math.max(notes, 2)) + 112_340_000n;
const WHOLE = (750_000_000_000n - fee(6) - fee(3)) / 1000n;

async function shot(page: Page, info: TestInfo, name: string) {
  const dir = process.env.DW_SHOTS;
  if (dir) {
    await fontsReady(page);
    await page.screenshot({ path: `${dir}/${info.project.name}-${name}.png` });
  }
}

async function fromShielded(page: Page, scenario: string, theme: Theme, info: TestInfo, extra = "") {
  await openPhone(page, scenario, theme, extra, info.project.name.startsWith("android") ? "android" : "ios");
  await page.getByTestId("shortcut-transfer").tap();
  await page.getByTestId("transfer-from").tap();
  await page.getByTestId("transfer-picker-shielded").tap();
  await expect(page.getByTestId("transfer-from")).toHaveAttribute("data-pool", "shielded");
  await expect(page.getByTestId("transfer-to")).toHaveAttribute("data-pool", "core");
}

for (const theme of THEMES) {
  test(`Max from Shielded fills the whole balance less every transition's fee (${theme})`, async ({ page }, info) => {
    await fromShielded(page, "shielded-nine-notes", theme, info);
    await expect(page.getByTestId("transfer-from")).toContainText("7.50");
    await expect(page.getByTestId("transfer-from")).not.toContainText(" of ");
    await expect(page.getByTestId("transfer-limit")).toHaveText("");
    await shot(page, info, `${theme}-form`);
    await page.getByTestId("transfer-max").tap();
    await expect(page.getByTestId("transfer-amount")).toHaveValue((Number(WHOLE) / 1e8).toFixed(8));
    await expect(page.getByTestId("transfer-to")).toContainText("+7.49");
    await expect(page.getByTestId("transfer-fee")).toBeVisible();
    await shot(page, info, `${theme}-max`);
    await page.getByTestId("transfer-continue").tap();
    await expect(page.getByTestId("shielded-quote")).toBeVisible();
    await shot(page, info, `${theme}-review`);
    if (theme === "light") {
      await authorize(page, page.getByTestId("shielded-go"));
      await expect(page.getByTestId("shielded-outcome-title")).toBeVisible();
      await expect.poll(() => page.evaluate(() => window.__dwFixture!.world.pending.shielded!.moves?.every((m) => m.steps.every((s) => s.done)))).toBe(true);
      await shot(page, info, `${theme}-done`);
    }
  });

  test(`with a tip account's notes too, Max takes both accounts' notes, the review says every transition, the line shows when five cannot take them, and a stopped move is Home's to finish (${theme})`, async ({ page }, info) => {
    const whole = (1_050_000_000_000n - fee(3) - fee(6) - fee(3)) / 1000n;
    await fromShielded(page, "shielded-tip-mixed", theme, info);
    await expect(page.getByTestId("transfer-from")).toContainText("10.50");
    await expect(page.getByTestId("transfer-limit")).toHaveText("");
    await page.getByTestId("transfer-max").tap();
    await expect(page.getByTestId("transfer-amount")).toHaveValue((Number(whole) / 1e8).toFixed(8));
    await expect(page.getByTestId("transfer-fee")).toBeVisible();
    await shot(page, info, `${theme}-tip-max`);
    await page.getByTestId("transfer-continue").tap();
    await expect(page.getByTestId("shielded-quote")).toBeVisible();
    await shot(page, info, `${theme}-tip-review`);

    await fromShielded(page, "shielded-tip-mixed-many", theme, info);
    await expect(page.getByTestId("transfer-from")).toContainText("18.00");
    await expect(page.getByTestId("transfer-limit-take")).toHaveText(/^Up to 8\.\d+ tDASH per move$/);
    await shot(page, info, `${theme}-tip-limit`);

    await fromShielded(page, "shielded-tip-mixed-stops", theme, info);
    await page.getByTestId("transfer-max").tap();
    await page.getByTestId("transfer-continue").tap();
    await expect(page.getByTestId("shielded-quote")).toBeVisible();
    await authorize(page, page.getByTestId("shielded-go"));
    await expect(page.getByTestId("shielded-move-needsUser")).toBeVisible();
    // Its amount as the balances write it: the Dash mark, its unit's name for screen readers only.
    await expect(page.getByTestId("shielded-move-needsUser-text")).toHaveText(/^7\.50 tDASH still in Shielded$/);
    await expect(page.getByTestId("shielded-move-needsUser-text").locator(".amount .glyph")).toHaveCount(1);
    await settle(page);
    await shot(page, info, `${theme}-tip-home`);
  });

  test(`sixty-six notes: Max fills the whole balance less eleven transitions' fees, no line under the amount, and the review says eleven steps (${theme})`, async ({ page }, info) => {
    await fromShielded(page, "shielded-many-notes", theme, info);
    await expect(page.getByTestId("transfer-from")).toContainText("6.60");
    await expect(page.getByTestId("transfer-limit")).toHaveText("");
    await page.getByTestId("transfer-max").tap();
    await expect(page.getByTestId("transfer-amount")).toHaveValue(/^6\.55590170?$/);
    await expect(page.getByTestId("transfer-to")).toContainText("+6.5");
    await expect(page.getByTestId("transfer-limit")).toHaveText("");
    await page.getByTestId("transfer-continue").tap();
    await expect(page.getByTestId("shielded-quote-steps")).toHaveText("11 steps");
    await shot(page, info, `${theme}-many-review`);
  });

  test(`on a lease's own key, a balance too split for five transitions: From says the balance, the line under the amount the most one move takes, a tap fills it, and then the line says what later moves take (${theme})`, async ({ page }, info) => {
    await fromShielded(page, "shielded-many-notes-own-key", theme, info);
    await expect(page.getByTestId("transfer-from")).toContainText("6.60");
    await expect(page.getByTestId("transfer-from")).not.toContainText(" of ");
    await expect(page.getByTestId("transfer-limit-take")).toHaveText(/^Up to 2\.\d+ tDASH per move$/);
    await shot(page, info, `${theme}-limit`);
    await page.getByTestId("transfer-max").tap();
    await expect(page.getByTestId("transfer-continue")).toBeEnabled();
    await expect(page.getByTestId("transfer-limit")).toHaveText(/^Later moves: 3\.\d+ tDASH$/);
    const max = await page.getByTestId("transfer-amount").inputValue();
    await shot(page, info, `${theme}-limit-max`);
    await page.getByTestId("transfer-amount").fill("");
    await page.getByTestId("transfer-limit-take").tap();
    await expect(page.getByTestId("transfer-amount")).toHaveValue(max);
  });
}

test("Max never meets the minimum's refusal, from account 0, a tip account or both; an amount that would leave the last transition under the minimum says what moves", async ({ page }, info) => {
  test.setTimeout(120_000);
  for (const scenario of ["shielded-nine-notes", "shielded-tip-only", "shielded-tip-mixed", "shielded-tip-mixed-many"]) {
    await fromShielded(page, scenario, "light", info);
    await page.getByTestId("transfer-max").tap();
    await expect(page.getByTestId("transfer-continue")).toBeEnabled();
    await expect(page.getByTestId("transfer-fee")).toHaveText(/\S/);
    await expect(page.getByTestId("transfer-fee"), scenario).not.toContainText("Move up to");
  }
  // Six notes of 1 move 5.99… in one transition; 500 duffs more would leave a last transition under
  // the 1,190-duff minimum.
  await fromShielded(page, "shielded-nine-notes", "light", info);
  const first = (600_000_000_000n - fee(6)) / 1000n;
  await page.getByTestId("transfer-amount").fill(((Number(first) + 500) / 1e8).toFixed(8));
  await expect(page.getByTestId("transfer-fee")).toHaveText(`Move up to ${(Number(first) / 1e8).toFixed(8).replace(/0+$/, "")} tDASH.`);
  await expect(page.getByTestId("transfer-continue")).toBeDisabled();
});

for (const scale of ["1", "1.3"])
  for (const lang of ["en", "en-XA"])
    test(`at its longest figures the line under the amount says its figure whole, never cut (text scale ${scale}, ${lang})`, async ({ page }, info) => {
      await fromShielded(page, "shielded-many-large-notes", "light", info, `&textScale=${scale}&lang=${lang}`);
      // To Platform: a transition to the Dash wallet moves at most one withdrawal's limit, so only Platform's
      // limit line reaches six figures.
      await page.getByTestId("transfer-to").tap();
      await page.getByTestId("transfer-picker-platform").tap();
      await expect(page.getByTestId("transfer-to")).toHaveAttribute("data-pool", "platform");
      const take = page.getByTestId("transfer-limit-take");
      await expect(take).toContainText(/\d{3}\s\d{3}\.\d{2} tDASH/);
      await settle(page);
      const fits = await page.getByTestId("transfer-limit").evaluate((el) => {
        const words = el.querySelector("button")!.getBoundingClientRect();
        const box = el.getBoundingClientRect();
        const line = Number.parseFloat(getComputedStyle(el).lineHeight);
        return { cut: el.scrollWidth > el.clientWidth, inside: words.left >= box.left - 0.5 && words.right <= box.right + 0.5, oneLine: words.height <= line * 1.25 };
      });
      expect(fits).toEqual({ cut: false, inside: true, oneLine: true });
      if (lang === "en-XA") await expect(take).toHaveText(/⟧$/);
      // After Max the fee line has its own slot under the limit's: never the same line.
      await page.getByTestId("transfer-max").tap();
      await expect(page.getByTestId("transfer-fee")).toHaveText(/\S/);
      // The line then says what later moves take, its figure whole on its one line.
      const rest = page.getByTestId("transfer-limit-rest");
      await expect(rest).toContainText(/\d{3}\s\d{3}\.\d{2} tDASH/);
      await settle(page);
      const restFits = await page.getByTestId("transfer-limit").evaluate((el) => {
        const words = el.querySelector("span")!.getBoundingClientRect();
        const box = el.getBoundingClientRect();
        const line = Number.parseFloat(getComputedStyle(el).lineHeight);
        return { cut: el.scrollWidth > el.clientWidth, inside: words.left >= box.left - 0.5 && words.right <= box.right + 0.5, oneLine: words.height <= line * 1.25 };
      });
      expect(restFits).toEqual({ cut: false, inside: true, oneLine: true });
      const apart = await page.evaluate(() => {
        const limit = document.querySelector('[data-testid="transfer-limit"]')!.getBoundingClientRect();
        const fee = document.querySelector('[data-testid="transfer-fee"]')!.getBoundingClientRect();
        return fee.top - limit.bottom;
      });
      expect(apart).toBeGreaterThanOrEqual(-0.5);
      // Both of the fee line's held lines clear the pinned Continue.
      const clear = await page.evaluate(() => {
        const fee = document.querySelector('[data-testid="transfer-fee"]')!.getBoundingClientRect();
        const go = document.querySelector('[data-testid="transfer-continue"]')!.getBoundingClientRect();
        return go.top - fee.bottom;
      });
      expect(clear).toBeGreaterThanOrEqual(-0.5);
      await shot(page, info, `limit-long-${scale}-${lang}`);
    });

for (const scale of ["1", "1.3"])
  test(`a move waiting for its address to resolve reads as syncing, on one line, in the same box as one waiting on a received note (text scale ${scale})`, async ({ page }, info) => {
    const os = info.project.name.startsWith("android") ? "android" : "ios";
    const row = page.getByTestId("shielded-move-stalled");
    const box = async (scenario: string) => {
      await openPhone(page, scenario, "light", `&textScale=${scale}`, os);
      await expect(row).toBeVisible();
      await settle(page);
      return row.evaluate((el) => {
        const r = el.getBoundingClientRect();
        const caption = el.querySelector(".home-notice-caption")!;
        const title = el.querySelector(".home-join-title")!;
        return { top: r.top, height: r.height, oneLine: caption.getBoundingClientRect().height <= Number.parseFloat(getComputedStyle(caption).lineHeight) * 1.25, titleWhole: title.scrollHeight <= title.clientHeight + 0.5 };
      });
    };
    const note = await box("shielded-move-waits-note");
    await expect(page.getByTestId("shielded-move-stalled-syncing")).toHaveCount(0);
    await shot(page, info, `light-home-move-note-${scale}`);
    const syncing = await box("shielded-move-waits-resolving");
    await expect(page.getByTestId("shielded-move-stalled-syncing")).toHaveText("Syncing");
    await expect(page.getByTestId("shielded-move-stalled-action")).toHaveCount(0);
    await shot(page, info, `light-home-move-syncing-${scale}`);
    expect(syncing).toEqual({ ...note, oneLine: true, titleWhole: true });
    expect(note).toMatchObject({ oneLine: true, titleWhole: true });
  });

for (const scale of ["1", "1.3"])
  test(`the limit's press reaches the tap height without taking room, clear of the amount and the fee line, and says what it does (text scale ${scale})`, async ({ page }, info) => {
    await fromShielded(page, "shielded-many-notes-own-key", "light", info, `&textScale=${scale}`);
    const take = page.getByTestId("transfer-limit-take");
    await expect(take).toHaveAccessibleName(/^Fill up to \d\.\d+ tDASH per move$/);
    await expect(take).toHaveText(/^Up to \d\.\d+ tDASH per move$/);
    await settle(page);
    const press = await page.evaluate(() => {
      const take = document.querySelector('[data-testid="transfer-limit-take"]')!;
      const line = document.querySelector('[data-testid="transfer-limit"]')!.getBoundingClientRect();
      const r = take.getBoundingClientRect();
      const x = r.left + r.width / 2;
      const hits = (y: number) => !!document.elementFromPoint(x, y)?.closest('[data-testid="transfer-limit-take"]');
      // The press's extent, scanned from the words out a pixel at a time.
      let top = Math.floor(r.top + r.height / 2);
      while (hits(top - 1) && top > r.top - 60) top -= 1;
      let bottom = Math.ceil(r.top + r.height / 2);
      while (hits(bottom + 1) && bottom < r.bottom + 60) bottom += 1;
      const amount = document.querySelector('[data-testid="transfer-amount"]')!.getBoundingClientRect();
      const max = document.querySelector('[data-testid="transfer-max"]')!.getBoundingClientRect();
      const fee = document.querySelector('[data-testid="transfer-fee"]')!.getBoundingClientRect();
      const height = bottom - top + 1;
      return {
        inLine: r.top >= line.top - 0.5 && r.bottom <= line.bottom + 0.5,
        height,
        clear: top > Math.max(amount.bottom, max.bottom) && bottom < fee.top,
      };
    });
    expect(press).toMatchObject({ inLine: true, clear: true });
    // 44 px, give or take the pixel hit-testing snaps to.
    expect(press.height).toBeGreaterThanOrEqual(43);
    expect(press.height).toBeLessThanOrEqual(46);
  });

/** The sheet's parts: the ends, the amount row, the limit and fee lines and Continue. */
const PARTS = {
  from: '[data-testid="transfer-from"]',
  fromFigure: '[data-testid="transfer-from"] .transfer-end-balance',
  to: '[data-testid="transfer-to"]',
  amount: ".ph-amount-row",
  limit: '[data-testid="transfer-limit"]',
  go: '[data-testid="transfer-continue"]',
};
const sheet = (page: Page) => page.getByTestId("transfer-sheet");

for (const scale of ["1", "1.3"])
  test(`with and without the limit under the amount, empty and after Max: no part of the sheet moves (text scale ${scale})`, async ({ page }, info) => {
    const states: Record<string, Awaited<ReturnType<typeof partBoxes>>> = {};
    for (const scenario of ["shielded-nine-notes", "shielded-many-notes-own-key"]) {
      await fromShielded(page, scenario, "light", info, `&textScale=${scale}`);
      await settle(page);
      states[`${scenario} empty`] = await partBoxes(sheet(page), PARTS);
      await page.getByTestId("transfer-max").tap();
      await expect(page.getByTestId("transfer-continue")).toBeEnabled();
      await settle(page);
      states[`${scenario} max`] = await partBoxes(sheet(page), PARTS);
    }
    await expect(page.getByTestId("transfer-limit-take")).toBeVisible();
    // With the limit and without, empty and after Max: every part the same box. From's figure's own box
    // is as wide as its words, on the same line and height.
    const frame = (s: (typeof states)[string]) => ({ ...s, fromFigure: s.fromFigure && { ...s.fromFigure, x: 0, width: 0 } });
    const [first, ...rest] = Object.values(states);
    for (const s of rest) expectSameParts(frame(first), frame(s));
  });

/** The Transfer sheet's walk (transfer-geometry.spec.ts) from Shielded, with the limit under the amount. */
const WALK = {
  sheet: '[data-testid="transfer-sheet"]',
  ends: ".transfer-ends",
  from: '[data-testid="transfer-from"]',
  to: '[data-testid="transfer-to"]',
  swap: ".transfer-swap",
  amount: ".ph-amount-row",
  limit: '[data-testid="transfer-limit"]',
  fee: '[data-testid="transfer-fee"]',
  go: '[data-testid="transfer-continue"]',
};

for (const scale of ["1", "1.3"])
  test(`with the limit under the amount, nothing moves from empty to Max and on, nor when swapped (text scale ${scale})`, async ({ page }, info) => {
    await fromShielded(page, "shielded-many-notes-own-key", "light", info, `&textScale=${scale}`);
    await page.getByTestId("amount-keypad").waitFor();
    await settle(page);
    await expect(page.getByTestId("transfer-limit-take")).toBeVisible();
    const parts = () => partBoxes(page.locator("body"), WALK);
    const key = async (text: string) => {
      for (const k of text) await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
      await settle(page);
    };
    const clear = async () => {
      await page.getByTestId("transfer-amount").fill("");
      await settle(page);
    };
    const empty = await parts();
    // One transition of six notes of 0.1; 500 duffs more would leave a last transition under the minimum.
    const first = ((60_000_000_000n - fee(6)) / 1000n + 500n).toString().padStart(9, "0");
    const typed = async (amount: string) => (await clear(), await page.getByTestId("transfer-amount").fill(amount), await settle(page));
    const fee_ = /^Fee about /;
    for (const [step, says] of [
      [() => key("1"), fee_],
      [async () => (await clear(), await page.getByTestId("transfer-max").tap(), await expect(page.getByTestId("transfer-max")).toHaveAttribute("aria-pressed", "true"), await settle(page)), fee_],
      [async () => (await clear(), await key("0.12345678")), fee_],
      // More than Shielded holds, said at once; then the engine's refusals, once they land: the most one move takes,
      // the minimum's hint.
      [async () => (await clear(), await key("99")), /^More than your Shielded balance \(\d+\.\d+ tDASH\)$/],
      [async () => (await clear(), await key("5")), /^Move up to 2\.\d+ tDASH\.$/],
      [() => typed(`${first.slice(0, -8)}.${first.slice(-8)}`), /^Move up to 0\.\d+ tDASH\.$/],
    ] as const) {
      await step();
      await expect(page.getByTestId("transfer-fee")).toHaveText(says);
      await settle(page);
      expectSameParts(empty, await parts());
      // Held to its two lines: nothing of the reason is cut.
      const cut = await page.getByTestId("transfer-fee").evaluate((el) => el.scrollHeight > el.clientHeight + 0.5);
      expect(cut, String(says)).toBe(false);
    }
    await clear();
    await page.locator(".transfer-swap").tap();
    await settle(page);
    expectSameParts(empty, await parts());
  });

for (const theme of THEMES)
  for (const scale of ["1", "1.3"])
    for (const to of ["core", "platform"] as const)
      test(`Finish's prompt states where the rest goes whole, wrapping, and nothing in it moves after its first frame (${to}, text scale ${scale}, ${theme})`, async ({ page }, info) => {
        await fromShielded(page, to === "core" ? "shielded-nine-notes-stops" : "shielded-nine-notes-stops-platform", theme, info, `&textScale=${scale}`);
        if (to === "platform") {
          await page.getByTestId("transfer-to").tap();
          await page.getByTestId("transfer-picker-platform").tap();
          await expect(page.getByTestId("transfer-to")).toHaveAttribute("data-pool", "platform");
        }
        await page.getByTestId("transfer-max").tap();
        await page.getByTestId("transfer-continue").tap();
        await expect(page.getByTestId("shielded-quote")).toBeVisible();
        await authorize(page, page.getByTestId("shielded-go"));
        await expect(page.getByTestId("shielded-move-needsUser")).toBeVisible();
        const address = await page.evaluate(() => window.__dwFixture!.world.pending.shielded!.moves![0].address);
        await page.getByTestId("shielded-move-needsUser-action").tap();
        const shown = page.getByTestId("grant-to-address");
        await expect(shown).toHaveText(address);
        // From the prompt's first settled frame (its sheet slides in first).
        await settle(page);
        // Every frame from when it shows: the same box, the whole address, nothing cut.
        const frames = await shown.evaluate(
          (el) =>
            new Promise<string[]>((done) => {
              const out: string[] = [];
              const frame = () => {
                const r = el.getBoundingClientRect();
                const head = el.querySelector(".address-line-head") as HTMLElement;
                const line = el.closest("p") as HTMLElement;
                out.push(`${Math.round(r.x)},${Math.round(r.y)},${Math.round(r.width)},${Math.round(r.height)},${head.hasAttribute("data-cut")},${line.scrollWidth > line.clientWidth + 0.5}`);
                if (out.length < 20) requestAnimationFrame(frame);
                else done(out);
              };
              frame();
            }),
        );
        expect(new Set(frames).size, frames.join(" ")).toBe(1);
        expect(frames[0].endsWith(",false,false"), frames[0]).toBe(true);
        await settle(page);
        await shot(page, info, `${theme}-finish-prompt-${to}-${scale}`);
      });

for (const scale of ["1", "1.3"])
  test(`picking Shielded as From scrolls nothing after the route's first frame (text scale ${scale})`, async ({ page }, info) => {
    await openPhone(page, "shielded-many-notes-own-key", "light", `&textScale=${scale}`, info.project.name.startsWith("android") ? "android" : "ios");
    await page.getByTestId("shortcut-transfer").tap();
    await page.getByTestId("amount-keypad").waitFor();
    await settle(page);
    await page.getByTestId("transfer-from").tap();
    await page.getByTestId("transfer-picker-shielded").waitFor();
    // Every frame from the tap on: where the amount row and the sheet's body are, once the route shows.
    const frames = await page.evaluate(
      () =>
        new Promise<{ pool: string | null; scroll: number; row: number }[]>((done) => {
          const out: { pool: string | null; scroll: number; row: number }[] = [];
          (document.querySelector('[data-testid="transfer-picker-shielded"]') as HTMLElement).click();
          const frame = () => {
            const body = document.querySelector('[data-testid="transfer-sheet"] .sheet-body, [data-testid="transfer-sheet"] .ph-money-body');
            const row = document.querySelector('[data-testid="transfer-sheet"] .ph-amount-row');
            out.push({ pool: document.querySelector('[data-testid="transfer-from"]')?.getAttribute("data-pool") ?? null, scroll: body?.scrollTop ?? -1, row: row?.getBoundingClientRect().top ?? -1 });
            if (out.length < 40) requestAnimationFrame(frame);
            else done(out);
          };
          requestAnimationFrame(frame);
        }),
    );
    const shown = frames.filter((f) => f.pool === "shielded");
    expect(shown.length).toBeGreaterThan(20);
    for (const f of shown) expect([f.scroll, f.row], JSON.stringify(frames.map((x) => [x.pool, x.scroll, Math.round(x.row)]))).toEqual([shown[0].scroll, shown[0].row]);
  });

test("a phone's refusals keep to the fee line's two held lines in the pseudo-locale at text scale 1.3, nothing cut, nothing moved", async ({ page }, info) => {
  await fromShielded(page, "shielded-many-large-notes", "light", info, "&textScale=1.3&lang=en-XA");
  await page.getByTestId("amount-keypad").waitFor();
  await settle(page);
  const before = await partBoxes(page.locator("body"), WALK);
  for (const amount of ["99999999", "1000000"]) {
    await page.getByTestId("transfer-amount").fill(amount);
    await expect(page.getByTestId("transfer-fee")).toHaveText(/\S/);
    await expect(page.getByTestId("transfer-fee")).not.toHaveText(/…/);
    await settle(page);
    expectSameParts(before, await partBoxes(page.locator("body"), WALK));
    const cut = await page.getByTestId("transfer-fee").evaluate((el) => el.scrollHeight > el.clientHeight + 0.5);
    expect(cut, amount).toBe(false);
  }
});

/** The engine's refusals with no short form, as a move's quote returns them, longest first, and what the fee
 * line says for each. */
const LONG_REFUSALS = [
  ["platform hold", { code: "platform.restored" }, /^DashPay( Desktop)? hasn't finished checking this wallet .* The check runs while Dash Platform is on\.$/],
  ["earlier payment pending", { code: "shielded.tip_pending" }, /^An earlier Shielded payment may still go through\. Wait for it to settle before paying this username again\.$/],
  ["unrecorded", { code: "shielded.unrecorded_spend" }, /^A shielded payment from before the restart may still go through\. Confirm to send anyway\.$/],
  ["rescan hold", { code: "tx_action_refused", data: { kind: "txAction", refusal: "rescanFirst", walletId: null } }, /^Your Dash is held until a check finishes\. Run Rescan from the wallet's birth in Repair\.$/],
  ["trust mismatch", { code: "platform.trust_mismatch" }, /^Your Shielded account could not be verified against the network\. Nothing was moved\.$/],
  ["too many notes, none movable", { code: "shielded.too_many_notes", data: { kind: "spendNotes", notes: 60, max: 48, most: "0" } }, /^That takes too many separate Shielded amounts for one move\. Try a smaller amount\.$/],
  ["context unavailable", { code: "platform.context_unavailable" }, /^Waiting for the network to sync before Shielded can be used\. Try again shortly\.$/],
] as const;

for (const scale of ["1", "1.3"])
  test(`a refusal longer than the fee line's two lines is never cut: whole, above the pinned actions as it lands, and the amount still in reach (text scale ${scale})`, async ({ page }, info) => {
    await fromShielded(page, "shielded-nine-notes", "light", info, `&textScale=${scale}`);
    await page.getByTestId("amount-keypad").waitFor();
    await settle(page);
    const fee = page.getByTestId("transfer-fee");
    for (const [name, refusal, says] of LONG_REFUSALS) {
      await page.getByTestId("transfer-amount").fill("");
      await settle(page);
      await page.evaluate((r) => {
        window.__dwFixture!.world.pending.shielded!.quoteRefusal = r;
      }, refusal);
      await page.getByTestId("amount-key-1").tap();
      await expect(fee).toHaveText(says);
      await settle(page);
      const g = await page.evaluate(() => {
        const box = (sel: string) => document.querySelector(sel)!.getBoundingClientRect();
        const line = document.querySelector<HTMLElement>('[data-testid="transfer-fee"]')!;
        const style = getComputedStyle(line);
        return {
          cut: line.scrollHeight > line.clientHeight + 0.5 || style.overflowY === "hidden" || style.textOverflow === "ellipsis",
          lines: Math.round(line.getBoundingClientRect().height / parseFloat(style.lineHeight)),
          fee: box('[data-testid="transfer-fee"]'),
          actions: box(".transfer-amount-actions"),
          sheet: box('[data-testid="transfer-sheet"]'),
          keypad: box('[data-testid="amount-keypad"]'),
        };
      });
      expect(g.cut, name).toBe(false);
      expect(g.lines, name).toBeGreaterThanOrEqual(2);
      // Brought up as it lands: its last line above the pinned actions, inside the sheet, above the keypad.
      expect(g.fee.bottom, name).toBeLessThanOrEqual(g.actions.top + 0.5);
      expect(g.fee.top, name).toBeGreaterThanOrEqual(g.sheet.top - 0.5);
      expect(g.actions.bottom, name).toBeLessThanOrEqual(g.keypad.top + 0.5);
      // The amount row in reach: the sheet scrolls back to it, above the pinned actions.
      const row = await page.evaluate(() => {
        const r = document.querySelector(".ph-amount-row")!;
        let s: HTMLElement | null = r.parentElement;
        while (s && !/(auto|scroll)/.test(getComputedStyle(s).overflowY)) s = s.parentElement;
        s?.scrollTo({ top: 0, behavior: "instant" });
        const b = r.getBoundingClientRect();
        return { top: b.top, bottom: b.bottom, actions: document.querySelector(".transfer-amount-actions")!.getBoundingClientRect().top, sheet: document.querySelector('[data-testid="transfer-sheet"]')!.getBoundingClientRect().top };
      });
      expect(row.top, name).toBeGreaterThanOrEqual(row.sheet - 0.5);
      expect(row.bottom, name).toBeLessThanOrEqual(row.actions + 0.5);
    }
    await page.evaluate(() => {
      delete window.__dwFixture!.world.pending.shielded!.quoteRefusal;
    });
  });

for (const scale of ["1", "1.3"])
  test(`Home's row for a move left to finish keeps its text where it is while a × runs: Finish stays in its place, off (text scale ${scale})`, async ({ page }, info) => {
    await fromShielded(page, "shielded-nine-notes-stops", "light", info, `&textScale=${scale}&hold=shielded_move_dismiss`);
    await page.getByTestId("transfer-max").tap();
    await page.getByTestId("transfer-continue").tap();
    await expect(page.getByTestId("shielded-quote")).toBeVisible();
    await authorize(page, page.getByTestId("shielded-go"));
    const row = page.getByTestId("shielded-move-needsUser");
    await expect(page.getByTestId("shielded-move-needsUser-action")).toBeVisible();
    await settle(page);
    const parts = () => Promise.all([row.locator(".home-join-title"), row.locator(".home-notice-caption"), page.getByTestId("shielded-move-needsUser-action")].map((l) => l.boundingBox()));
    const idle = await parts();
    await page.getByTestId("shielded-move-needsUser-dismiss").tap();
    // While the × runs, Finish is off, in its own place: nothing on the row moves.
    await expect(page.getByTestId("shielded-move-needsUser-action")).toBeDisabled();
    await settle(page);
    expect(await parts()).toEqual(idle);
    await page.evaluate(() => window.__dwFixture!.release("shielded_move_dismiss"));
    await expect(row).toHaveCount(0);
  });

for (const scale of ["1", "1.3"])
  test(`Home's row for a move left to finish: its title whole with the amount and its unit on one line, and where the rest goes on one line through the shared address line, its start and end in view (text scale ${scale})`, async ({ page }, info) => {
    await fromShielded(page, "shielded-nine-notes-stops", "light", info, `&textScale=${scale}`);
    await page.getByTestId("transfer-max").tap();
    await page.getByTestId("transfer-continue").tap();
    await expect(page.getByTestId("shielded-quote")).toBeVisible();
    await authorize(page, page.getByTestId("shielded-go"));
    const row = page.getByTestId("shielded-move-needsUser");
    await expect(row).toBeVisible();
    await expect(page.getByTestId("shielded-move-needsUser-text")).toHaveText(/^1\.50 tDASH still in Shielded$/);
    const address = await page.evaluate(() => window.__dwFixture!.world.pending.shielded!.moves![0].address);
    await settle(page);
    const title = await page.getByTestId("shielded-move-needsUser-text").evaluate((el) => {
      // The amount with its mark: its figure and the mark on one line.
      const amount = el.querySelector(".amount")!;
      return { whole: el.scrollHeight <= el.clientHeight + 0.5, amountLines: amount.getClientRects().length };
    });
    expect(title).toEqual({ whole: true, amountLines: 1 });
    const to = page.getByTestId("shielded-move-needsUser-to");
    await expect(to).toHaveAttribute("title", address);
    const caption = await row.locator(".home-notice-caption").evaluate((el, address) => {
      const line = Number.parseFloat(getComputedStyle(el).lineHeight);
      const box = el.getBoundingClientRect();
      const shared = el.querySelector(".address-line")!;
      const head = shared.querySelector(".address-line-head")!;
      const tail = shared.querySelector(".address-line-tail")!;
      const shown = (head.getAttribute("data-cut") ?? head.textContent!).replace(/…$/, "");
      const end = tail.getBoundingClientRect();
      return { oneLine: box.height <= line * 1.25, start: address.startsWith(shown) && shown.length >= 4, end: tail.textContent === address.slice(-8) && end.right <= box.right + 0.5 };
    }, address);
    expect(caption).toEqual({ oneLine: true, start: true, end: true });
    await shot(page, info, `light-home-move-to-${scale}`);
  });

for (const to of ["core", "platform"] as const)
  test(`a move of two transitions reads as one row in Activity and on Home once its ${to === "core" ? "payouts" : "receipts"} landed`, async ({ page }, info) => {
    for (const theme of THEMES) {
      await openPhone(page, `shielded-move-landed-${to}`, theme, "", info.project.name.startsWith("android") ? "android" : "ios");
      const move = page.locator(`button[data-txid="shielded:${to === "core" ? "withdrawal" : "unshield"}:sh-landed-1"]`);
      const legs = page.locator(`button[data-txid="${"1d".repeat(32)}"], button[data-txid="${"2d".repeat(32)}"], button[data-txid*="from-shielded-sh-landed"], button[data-txid*="sh-landed-2"]`);
      await expect(move).toHaveCount(1);
      await expect(legs).toHaveCount(0);
      await page.getByTestId("tab-activity").tap();
      await expect(move).toHaveCount(1);
      await expect(legs).toHaveCount(0);
      await expect(move).toContainText("7.49");
      await settle(page);
      await shot(page, info, `${theme}-activity-move-${to}`);
    }
  });

