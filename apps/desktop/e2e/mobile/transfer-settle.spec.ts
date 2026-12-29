import { expect, test, type Page } from "./base";
import { failOnResizeLoops } from "../resizeLoops";
import { enableCoinJoin, openPhone, settle } from "./phone";

// Transfer's sheet comes to rest at every size: as the window changes 1 px at a time (the height from 800 to 600 at
// 375 wide, the width from 420 to 320 at 690 tall), the sheet's fits (the step, the scroll, the room round the amount,
// Mixing's held form) settle within a few frames at each size and stay there, on every route that takes an amount, at
// text size 1 and 1.3, with and without the phone's status and home bars. Two fits that each undo the other at a
// boundary would switch between two layouts every frame.

failOnResizeLoops();

// Every animation frame the page asks for is counted: a fit that asks again each frame has not come to rest, even where
// what it decides does not change.
test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => {
    const w = window as unknown as { __rafRaw: typeof requestAnimationFrame; __rafAsked: number };
    w.__rafRaw = window.requestAnimationFrame.bind(window);
    w.__rafAsked = 0;
    window.requestAnimationFrame = (callback) => (w.__rafAsked++, w.__rafRaw(callback));
  });
});

const os = (name: string) => (name.startsWith("android") ? "android" : "ios");
const bars = () => (os(test.info().project.name) === "ios" ? "&safeTop=47&safeBottom=34" : "&safeTop=24&safeBottom=16");

async function pick(page: Page, end: "from" | "to", pool: string) {
  if ((await page.getByTestId(`transfer-${end}`).getAttribute("data-pool")) === pool) return;
  // A phone offers Mixing after the wallet asked for CoinJoin and its setting is enabled.
  if (pool === "mixing") await enableCoinJoin(page);
  await page.getByTestId(`transfer-${end}`).tap();
  await page.getByTestId(`transfer-picker-${pool}`).tap();
  await expect(page.getByTestId(`transfer-${end}`)).toHaveAttribute("data-pool", pool);
  await settle(page);
}

/** At the window's present size: the frames until what the fits decide (the step, the scroll, the styles they set) has
 * held, with no frame asked for by the page, for six frames, at most 60; and whether it did. */
function cameToRest(page: Page) {
  return page.evaluate(
    () =>
      new Promise<{ rested: boolean; seen: string[] }>((done) => {
        const w = window as unknown as { __rafRaw: typeof requestAnimationFrame; __rafAsked: number };
        const sheet = document.querySelector<HTMLElement>('[data-testid="transfer-sheet"]')!;
        const body = sheet.querySelector<HTMLElement>(".sheet-body")!;
        const held = sheet.querySelector<HTMLElement>(".transfer-mixing-step") ?? sheet.querySelector<HTMLElement>('[data-testid="transfer-body"] form');
        const seen: string[] = [];
        let still = 0;
        let asked = w.__rafAsked;
        const frame = () => {
          const now = `tight ${sheet.dataset.tight ?? 0} scroll ${body.scrollTop} ${(held?.style.cssText ?? "").replace(/\s+/g, "")}`;
          const busy = w.__rafAsked !== asked;
          asked = w.__rafAsked;
          still = now === seen.at(-1) && !busy ? still + 1 : 0;
          seen.push(busy ? `${now} (a frame asked for)` : now);
          if (still >= 6) done({ rested: true, seen });
          else if (seen.length >= 60) done({ rested: false, seen });
          else w.__rafRaw(frame);
        };
        w.__rafRaw(frame);
      }),
  );
}

const ROUTES = [
  ["Shield", "core", "shielded"],
  ["Unshield", "shielded", "core"],
  ["Top Up", "core", "platform"],
  ["Mixing", "core", "mixing"],
] as const;

const SWEEPS = [
  { name: "the height 800 → 600 at 375 wide", sizes: Array.from({ length: 201 }, (_, i) => ({ width: 375, height: 800 - i })) },
  { name: "the width 420 → 320 at 690 tall", sizes: Array.from({ length: 101 }, (_, i) => ({ width: 420 - i, height: 690 })) },
];

for (const withBars of [true, false])
  for (const scale of ["1", "1.3"] as const)
    for (const [name, from, to] of ROUTES)
      test(`${name} at text size ${scale}${withBars ? "" : ", no status or home bar"}: at every size of two 1 px sweeps the sheet comes to rest`, async ({ page }) => {
        test.setTimeout(600_000);
        const sweeps = SWEEPS.map((s) => s.sizes[0]);
        await page.setViewportSize(sweeps[0]);
        await openPhone(page, "funded", "light", `&textScale=${scale}${withBars ? bars() : ""}`, os(test.info().project.name));
        await page.getByTestId("shortcut-transfer").tap();
        await page.getByTestId("amount-keypad").waitFor();
        await settle(page);
        await pick(page, "from", from);
        await pick(page, "to", to);
        if (to === "mixing") {
          await page.getByTestId("mix-amount-amount").tap();
          await page.getByTestId("amount-keypad").waitFor();
          await settle(page);
        }
        const restless: string[] = [];
        for (const sweep of SWEEPS)
          for (const size of sweep.sizes) {
            await page.setViewportSize(size);
            const { rested, seen } = await cameToRest(page);
            if (!rested) restless.push(`${size.width}×${size.height}: ${[...new Set(seen.slice(-6))].join(" ↔ ")}`);
          }
        expect(restless, "sizes where the sheet never came to rest").toEqual([]);
      });
