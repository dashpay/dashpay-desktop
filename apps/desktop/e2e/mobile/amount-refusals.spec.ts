import { expect, test, type Page } from "./base";
import { fromMore, openPhone, settle } from "./phone";
import { sendFromDash } from "../helpers";

// Send's amount row on a phone says each refusal of the amount in one line, true by itself with its figure
// (the footer's full sentence is a screen reader's there): the line never wraps, so From and Options never
// move, and a figure too long for the line takes a smaller type, whole. What else there is to say is the
// notice under Options, above the footer with the keypad down.

const ADDRESS = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";
const os = (name: string) => (name.startsWith("android") ? "android" : "ios");
const SIZES = [[360, 740, "1"], [360, 740, "1.3"], [390, 844, "1"], [390, 844, "1.3"]] as const;

type Coin = { amount: number; mixed?: number | null };
type Case = {
  name: string;
  amount: string;
  /** The row's words, exactly. */
  line: string | RegExp;
  hint?: string | RegExp;
  coins?: Coin[];
  /** A run of CoinJoin with coins fully mixed, still mixing, or both (the fixture's percentages of the balance). */
  mix?: "mixed" | "mixing" | "both";
  subtractFee?: boolean;
  unit?: "milliDash" | "duffs";
  max?: boolean;
  fiat?: boolean;
  scenario?: string;
  /** A shipped language's tag (`lang=`). */
  lang?: string;
  /** Advanced ▸ Fully mixed funds only. */
  mixedOnly?: boolean;
  /** Text no key can type, as a hardware keyboard or a paste puts it in the field. */
  filled?: boolean;
};

test.slow();

const PROGRESS = { mixed: [10, 10], mixing: [100, 0], both: [100, 10] } as const;

const MIXED = "To spend fully mixed coins, choose Advanced ▸ Fully mixed funds only (CoinJoin).";
const MIXING = "Coins still mixing can't be sent yet. Once mixed, send them with Fully mixed funds only.";
const MIXING_WITH_MIXED = "Coins still being mixed can be spent that way once mixing finishes.";

const CASES: Case[] = [
  { name: "more than can be sent", amount: "9000", line: "More than you can send", coins: [{ amount: 100_000_000 }] },
  { name: "not enough for the fee", amount: "1", line: /^Not enough left for the 0\.000\d{2,5} tDASH fee$/, coins: [{ amount: 100_000_000 }] },
  { name: "dust", amount: "0.000001", line: "Too small to send", coins: [{ amount: 100_000_000 }] },
  { name: "too small for its fee", amount: "0.000006", line: "Too small to cover the fee", coins: [{ amount: 100_000_000 }], subtractFee: true },
  { name: "past the money supply", amount: "22000000", line: "Not a valid amount", coins: [{ amount: 100_000_000 }] },
  { name: "pending", amount: "30.3", line: /^0\.2[0-9]* tDASH pending$/, hint: "Try again in a few minutes." },
  { name: "mixed coins left", amount: "0.8", line: "At most 0.50 tDASH", hint: MIXED, coins: [{ amount: 50_000_000 }, { amount: 10_000_100, mixed: 4 }], mix: "mixed" },
  { name: "mixing coins left", amount: "0.8", line: "At most 0.50 tDASH", hint: MIXING, coins: [{ amount: 50_000_000 }, { amount: 100_001_000, mixed: 1 }], mix: "mixing" },
  { name: "mixed and mixing coins left", amount: "0.8", line: "At most 0.50 tDASH", hint: `${MIXED} ${MIXING_WITH_MIXED}`, coins: [{ amount: 50_000_000 }, { amount: 100_001_000, mixed: 1 }, { amount: 10_000_100, mixed: 4 }], mix: "both" },
  { name: "a long exact figure", amount: "100000", line: /^At most 99[\s\u00a0\u202f]?999\.12345678 tDASH$/, hint: MIXED, coins: [{ amount: 9_999_912_345_678 }, { amount: 10_000_100, mixed: 4 }], mix: "mixed" },
  { name: "a longer exact figure", amount: "2000000", line: /^At most 1[\s\u00a0\u202f]?234[\s\u00a0\u202f]?567\.12345678 tDASH$/, hint: MIXED, coins: [{ amount: 123_456_712_345_678 }, { amount: 10_000_100, mixed: 4 }], mix: "mixed" },
  { name: "a long exact figure in mDASH", amount: "2000000000", line: /^At most 1[\s\u00a0\u202f]?234[\s\u00a0\u202f]?567[\s\u00a0\u202f]?123\.45678 mtDASH$/, hint: MIXED, coins: [{ amount: 123_456_712_345_678 }, { amount: 10_000_100, mixed: 4 }], mix: "mixed", unit: "milliDash" },
  { name: "a long exact figure in duffs", amount: "200000000000000", line: /^At most 123[\s\u00a0\u202f]?456[\s\u00a0\u202f]?712[\s\u00a0\u202f]?345[\s\u00a0\u202f]?678 tduffs$/, hint: MIXED, coins: [{ amount: 123_456_712_345_678 }, { amount: 10_000_100, mixed: 4 }], mix: "mixed", unit: "duffs" },
  { name: "Max with nothing to send", amount: "", line: "No Dash to send", coins: [], max: true },
  { name: "too large to convert", amount: "999999999999", line: "Too large to convert", fiat: true, scenario: "fiat-testnet-dashpay" },
  { name: "a negative amount", amount: "-1", filled: true, line: "Enter more than 0", coins: [{ amount: 100_000_000 }] },
  { name: "not an amount in the unit", amount: "1.2.3", filled: true, line: "Enter an amount in tDASH", coins: [{ amount: 100_000_000 }] },
  { name: "not an amount in the currency", amount: "1.2.3", filled: true, line: "Enter an amount in USD", fiat: true, scenario: "fiat-testnet-dashpay" },
  { name: "only mixed coins, too few", amount: "0.8", line: /^Only 0\.100001 tDASH mixed$/, coins: [{ amount: 50_000_000 }, { amount: 10_000_100, mixed: 4 }], mix: "mixed", mixedOnly: true },
];

async function setUnit(page: Page, unit: "milliDash" | "duffs") {
  await fromMore(page, "settings-advanced");
  await page.getByTestId("settings-unit-row").tap();
  await page.getByTestId(`settings-unit-${unit}`).tap();
  await page.getByTestId("tab-home").tap();
}

async function openWith(page: Page, project: string, c: Case, scale: string) {
  await openPhone(page, c.scenario ?? "funded", "light", `&textScale=${scale}${c.lang ? `&lang=${c.lang}` : ""}`, os(project));
  if (c.coins || c.mix) {
    await page.evaluate(
      ({ coins, progress }) => {
        const f = window.__dwFixture!;
        const wallet = f.world.wallets[0];
        if (coins) {
          const c0 = wallet.coins[0];
          wallet.coins = coins.map((c, i) => ({ ...c0, outpoint: { ...c0.outpoint, vout: 900 + i }, amount: c.amount, spendable: true, confirmations: 10, coinjoinDenominated: c.mixed != null, coinjoinRounds: c.mixed ?? null }));
        }
        if (progress) {
          f.world.coinjoin.settings.enabled = true;
          // Above what is mixed, so the phone's guard leaves the run going.
          f.world.coinjoin.settings.targetAmountDash = 1000;
          f.world.coinjoin.mixers[wallet.summary.walletId] = {
            state: "mixing",
            stopReason: null,
            status: { kind: "mixingInProgress" },
            progress: { overallPercent: 40, denominatedPercent: progress[0], partiallyMixedPercent: 0, mixedPercent: progress[1], averageRounds: 1.5 },
            sessions: [],
            queueSize: 0,
          } as never;
        }
        f.emit({ kind: "coinJoin", network: f.world.launch.network.dirName, walletId: wallet.summary.walletId } as never);
      },
      { coins: c.coins ?? null, progress: c.mix ? PROGRESS[c.mix] : null },
    );
  }
  if (c.unit) await setUnit(page, c.unit);
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await page.getByTestId("pay-address").fill(ADDRESS);
  await sendFromDash(page);
  await page.getByTestId("compact-title").tap();
  if (c.subtractFee) {
    await page.getByTestId("pay-options-fold").tap();
    await page.getByTestId("pay-options-fold-sheet").getByTestId("pay-options-subtract-fee").check();
    await page.goBack();
    await expect(page.getByTestId("pay-options-fold-sheet")).toHaveCount(0);
  }
  if (c.mixedOnly) {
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
  await page.getByTestId("pay-amount").tap().catch(() => undefined);
  await page.getByTestId("amount-keypad").waitFor();
  if (c.fiat) await page.getByTestId("pay-amount-toggle").tap();
  await settle(page);
}

const layout = (page: Page) =>
  page.evaluate(() => {
    const y = (id: string) => document.querySelector(`[data-testid="${id}"]`)!.getBoundingClientRect().top;
    const sub = document.querySelector(".pay-amount-row .ph-amount-sub")!.getBoundingClientRect();
    return { from: y("pay-from-fold"), options: y("pay-options-fold"), subTop: sub.top, subHeight: sub.height };
  });

for (const [width, height, scale] of SIZES)
  for (const c of CASES)
    test(`${c.name} on a ${width}-wide phone at text size ${scale}: one line, nothing moves`, async ({ page }, info) => {
      await page.setViewportSize({ width, height });
      await openWith(page, info.project.name, c, scale);
      const before = await layout(page);
      if (c.max) await page.getByTestId("pay-max").tap();
      else if (c.filled) await page.getByTestId("pay-amount").fill(c.amount);
      else for (const k of c.amount) await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
      const said = page.locator(".pay-amount-row .field-error");
      await expect(said).toHaveText(c.line, { timeout: 15_000 });
      await settle(page);
      // One line, whole: the text is never cut, never wraps, and the row keeps its height.
      const m = await said.evaluate((el) => {
        const range = document.createRange();
        range.selectNodeContents(el);
        const half = parseFloat(getComputedStyle(el).fontSize) / 2;
      const lines = new Set<number>();
      for (const r of range.getClientRects()) if (r.width > 0 && ![...lines].some((y) => Math.abs(y - r.bottom) < half)) lines.add(r.bottom);
        return { lines: lines.size, scrollWidth: el.scrollWidth, clientWidth: el.clientWidth };
      });
      expect(m.lines, "one line").toBe(1);
      expect(m.scrollWidth, "whole, nothing cut").toBeLessThanOrEqual(m.clientWidth + 0.5);
      const after = await layout(page);
      expect(after, "From, Options and the row's line stay where they were").toEqual(before);
      // The footer's sentence is the full one, for a screen reader (Review's description).
      const full = await page.locator("#pay-reason").textContent();
      expect(full?.trim().length, "the full sentence stays Review's description").toBeGreaterThan(0);
      const notice = page.getByTestId("pay-amount-notice");
      if (c.hint) {
        await expect(notice).toHaveText(c.hint);
        await expect(page.getByTestId("pay-amount")).toHaveAttribute("aria-describedby", /\bpay-amount-notice\b/);
        // With the keypad down the notice is on screen above the footer, while Review is off for it.
        await page.getByTestId("compact-title").tap();
        await expect(page.getByTestId("amount-keypad")).toHaveCount(0);
        await settle(page);
        await expect(page.getByTestId("pay-continue")).toBeDisabled();
        const [n, footer] = await Promise.all([notice.boundingBox(), page.getByTestId("pay-footer").boundingBox()]);
        expect(n!.y + n!.height, "the notice above the footer").toBeLessThanOrEqual(footer!.y + 0.5);
        expect(n!.y, "the notice on screen").toBeGreaterThanOrEqual(0);
        // Dismissing the keypad may scroll the form: what sits above the notice keeps its place on it.
        const down = await layout(page);
        expect({ from: down.from - down.subTop, options: down.options - down.subTop }, "nothing above the notice moved").toEqual({ from: before.from - before.subTop, options: before.options - before.subTop });
      } else {
        await expect(notice).toBeHidden();
      }
    });

// The fee that refuses the amount is on its line, in every shipped language, at the narrowest phone and the
// largest text: the figure (every duff of it) and its unit are one, on one line, never cut.
for (const lang of ["es", "pt-BR", "de", "fr", "it", "pl", "uk", "ru", "tr", "zh-Hans", "ja", "ko", "ar"])
  test(`not enough for the fee in ${lang} on a 360-wide phone at text size 1.3: the fee on one line`, async ({ page }, info) => {
    await page.setViewportSize({ width: 360, height: 740 });
    const c: Case = { name: "fee", amount: "1", line: /./, coins: [{ amount: 100_000_000 }], lang };
    await openWith(page, info.project.name, c, "1.3");
    const before = await layout(page);
    for (const k of c.amount) await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
    const said = page.locator(".pay-amount-row .field-error");
    await expect(said).toHaveText(/[0-9\u0660-\u0669][.,\u066b][0-9\u0660-\u0669]{5,8}/, { timeout: 15_000 });
    await settle(page);
    // A read lays the line out outside a frame (WebKit may draw a fallback face's glyphs only then); the line fits
    // again in the next frame's observers, before that frame is painted: measure after it.
    await said.evaluate((el) => {
      el.getBoundingClientRect();
      return new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done)));
    });
    const m = await said.evaluate((el) => {
      const range = document.createRange();
      range.selectNodeContents(el);
      const half = parseFloat(getComputedStyle(el).fontSize) / 2;
      const lines = new Set<number>();
      for (const r of range.getClientRects()) if (r.width > 0 && ![...lines].some((y) => Math.abs(y - r.bottom) < half)) lines.add(r.bottom);
      // The words' own box and every box that holds them, up to the row: none cuts them.
      const text = range.getBoundingClientRect();
      const row = el.closest(".pay-amount-row")!.getBoundingClientRect();
      let clipped = false;
      for (let at: HTMLElement | null = el as HTMLElement; at && !at.classList.contains("pay-amount-row"); at = at.parentElement) {
        const box = at.getBoundingClientRect();
        if (getComputedStyle(at).overflowX !== "visible" && (text.left < box.left - 0.5 || text.right > box.right + 0.5)) clipped = true;
      }
      return { lines: lines.size, scrollWidth: el.scrollWidth, clientWidth: el.clientWidth, inRow: text.left >= row.left - 0.5 && text.right <= row.right + 0.5, clipped };
    });
    expect(m.lines, "one line").toBe(1);
    expect(m.scrollWidth, "whole, nothing cut").toBeLessThanOrEqual(m.clientWidth + 0.5);
    expect(m.inRow, "the words within the row").toBe(true);
    expect(m.clipped, "no box cuts the words").toBe(false);
    expect(await layout(page), "From, Options and the row's line stay where they were").toEqual(before);
  });

test("the notice clears with its refusal", async ({ page }, info) => {
  await page.setViewportSize({ width: 360, height: 740 });
  await openWith(page, info.project.name, CASES.find((c) => c.name === "mixed coins left")!, "1.3");
  for (const k of "0.8") await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
  await expect(page.getByTestId("pay-amount-notice")).toHaveText(MIXED, { timeout: 15_000 });
  for (let i = 0; i < 3; i++) await page.getByTestId("amount-key-delete").tap();
  for (const k of "0.1") await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
  await expect(page.getByTestId("pay-amount-notice")).toBeHidden({ timeout: 15_000 });
  await expect(page.locator(".pay-amount-row .field-error")).toHaveCount(0);
});
