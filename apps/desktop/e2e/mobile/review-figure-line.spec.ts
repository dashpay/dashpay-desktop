import { expect, test, type Page } from "./base";
import { failOnResizeLoops } from "../resizeLoops";
import { openPhone, settle } from "./phone";
import { sendFromDash } from "../helpers";

// Each takes 20 to 30 s on a loaded runner: the slow budget, not the 30 s default.
test.slow();

failOnResizeLoops();

// A review's figures keep their figure and unit on one line at every phone size and text size: the type
// steps down while one runs past its cell (useFitFigures), and nothing is cut.
const SIZES = [
  [360, 740, 1.3],
  [320, 568, 1.3],
  [390, 844, 1.3],
  [390, 844, 1],
] as const;

const os = (project: string) => (project.startsWith("android") ? "android" : "ios");
const keys = async (page: Page, s: string) => {
  for (const k of s) await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
};

/** One coin that pays 0.25 with nothing left worth keeping as change: its fee, 0.00019512, has all eight decimals. */
const longFee = (page: Page) =>
  page.evaluate(() => {
    const f = window.__dwFixture!;
    const wallet = f.world.wallets[0];
    const c0 = wallet.coins[0];
    wallet.coins = [{ ...c0, outpoint: { ...c0.outpoint, vout: 900 }, amount: 25_019_512, spendable: true, confirmations: 10, coinjoinDenominated: false, coinjoinRounds: null }];
    f.emit({ kind: "coinJoin", network: f.world.launch.network.dirName, walletId: wallet.summary.walletId } as never);
  });

/** Every figure in the open review: its text, its lines, and whether it runs past its cell. */
const figures = (page: Page) =>
  page.evaluate(() =>
    [...document.querySelectorAll<HTMLElement>(':is(.confirm, .review-summary, .review-rows) .detail-value > :is(.amount, bdi[dir="ltr"])')]
      .filter((f) => f.getClientRects().length > 0)
      .map((f) => {
        const range = document.createRange();
        range.selectNodeContents(f);
        const lines = new Set([...range.getClientRects()].filter((r) => r.width > 0).map((r) => Math.round(r.bottom)));
        const cell = f.parentElement!.getBoundingClientRect();
        const own = f.getBoundingClientRect();
        return { text: f.innerText, lines: lines.size, inside: own.left >= cell.left - 0.5 && own.right <= cell.right + 0.5, fit: f.dataset.fit ?? null };
      }),
  );

async function expectOneLine(page: Page, review: string) {
  await settle(page);
  const all = await figures(page);
  expect(all.length, `${review}: figures`).toBeGreaterThan(1);
  for (const f of all) {
    expect(f.inside, `${review}: "${f.text}" stays inside its cell`).toBe(true);
    expect(f.lines, `${review}: "${f.text}" on one line (fit ${f.fit})`).toBe(1);
  }
}

for (const [width, height, scale] of SIZES) {
  test(`on a ${width} × ${height} phone at text size ${scale}: Send's review keeps each figure and its unit on one line`, async ({ page }, info) => {
    await page.setViewportSize({ width, height });
    await openPhone(page, "funded", "light", `&textScale=${scale}`, os(info.project.name));
    await longFee(page);
    await page.getByTestId("tab-money").tap();
    await page.getByTestId("money-send").tap();
    await page.getByTestId("pay-address").fill("yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf");
    await page.getByTestId("compact-title").tap();
    await settle(page);
    await sendFromDash(page);
    await page.getByTestId("pay-amount").tap().catch(() => undefined);
    await keys(page, "0.25");
    await page.getByTestId("pay-fee-line").waitFor();
    await page.getByTestId("pay-continue").tap();
    await expect(page.getByTestId("pay-confirm-fee")).toBeVisible({ timeout: 15_000 });
    await expectOneLine(page, "Send");
  });

  test(`on a ${width} × ${height} phone at text size ${scale}: Unshield's review keeps each figure and its unit on one line`, async ({ page }, info) => {
    await page.setViewportSize({ width, height });
    await openPhone(page, "funded", "light", `&textScale=${scale}`, os(info.project.name));
    await page.getByTestId("shortcut-transfer").tap();
    await page.getByTestId("transfer-from").waitFor();
    await page.getByTestId("transfer-from").tap();
    await page.getByTestId("transfer-picker-shielded").tap();
    await page.getByTestId("transfer-to").tap();
    await page.getByTestId("transfer-picker-core").tap();
    await keys(page, "0.5");
    await page.getByTestId("transfer-continue").tap();
    await expect(page.getByTestId("shielded-go")).toBeEnabled();
    await expectOneLine(page, "Unshield");
  });
}

/** Records what each painted frame shows: the window's width, and for each review figure (or the amount row's refusal
 * line) its words, lines, type size and step. Read from a ResizeObserver made after the page's own and given a box this
 * sampler resizes on every frame, so it is delivered each frame once every fit of that frame has run. `stop` returns
 * the frames and a last reading once the page has settled. */
async function sampleFrames(page: Page, what: "figures" | "line") {
  await page.evaluate((what) => {
    const w = window as unknown as { __ff: { frames: Map<number, string>; no: number; on: boolean; ro?: ResizeObserver; probe?: HTMLElement; state: () => string } };
    const sel = what === "figures" ? ':is(.confirm, .review-summary, .review-rows) .detail-value > :is(.amount, bdi[dir="ltr"])' : ".pay-amount-row .field-error";
    const state = () =>
      `${document.documentElement.clientWidth} ` +
      [...document.querySelectorAll<HTMLElement>(sel)]
        .filter((f) => f.getClientRects().length > 0)
        .map((f) => {
          const range = document.createRange();
          range.selectNodeContents(f);
          // Rects a line apart are lines; within half the type size they are one line (its spans, mid-slide).
          const half = parseFloat(getComputedStyle(f).fontSize) / 2;
          const bottoms = [...range.getClientRects()].filter((r) => r.width > 0).map((r) => r.bottom).sort((a, b) => a - b);
          const lines = bottoms.filter((b, i) => i === 0 || b - bottoms[i - 1] > half).length;
          const over = f.scrollWidth > f.clientWidth + 0.5 ? " cut" : "";
          return `[${f.innerText}|${lines}|${getComputedStyle(f).fontSize}|${f.dataset.fit ?? "-"}${over}]`;
        })
        .join("");
    const probe = document.createElement("div");
    probe.style.cssText = "position:fixed;left:0;top:0;height:1px;width:1px;pointer-events:none;visibility:hidden";
    document.body.append(probe);
    const ff = { frames: new Map<number, string>(), no: 0, on: true, probe, state };
    w.__ff = ff;
    const tick = () => {
      if (!ff.on) return;
      ff.no++;
      probe.style.width = `${(ff.no % 2) + 1}px`;
      requestAnimationFrame(tick);
    };
    requestAnimationFrame(tick);
    const ro = new ResizeObserver(() => {
      if (!ff.frames.has(ff.no)) ff.frames.set(ff.no, state());
    });
    ro.observe(probe);
    (ff as { ro?: ResizeObserver }).ro = ro;
  }, what);
  return async () => {
    await page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(() => setTimeout(done)))));
    return page.evaluate(() => {
      const w = window as unknown as { __ff: { frames: Map<number, string>; on: boolean; ro?: ResizeObserver; probe: HTMLElement; state: () => string } };
      const settled = w.__ff.state();
      w.__ff.on = false;
      w.__ff.ro?.disconnect();
      w.__ff.probe.remove();
      return { frames: [...w.__ff.frames.values()], settled };
    });
  };
}

/** Every painted frame at the settled width that shows the settled words shows them as they settled: never a frame
 * at another size, on two lines, or cut. */
function asSettled({ frames, settled }: { frames: string[]; settled: string }, when: string) {
  const width = settled.split(" ")[0];
  const words = (f: string) => [...f.matchAll(/\[([^|]*)\|/g)].map((m) => m[1]).join(",");
  const at = frames.filter((f) => f.split(" ")[0] === width && words(f) === words(settled));
  expect(at.length, `${when}: frames painted at ${width} with the settled words`).toBeGreaterThan(0);
  for (const f of at) expect(f, `${when}: every painted frame is the settled one`).toBe(settled);
  expect(settled, `${when}: settled on one line, whole`).not.toMatch(/\|[2-9]\||cut/);
}

test("opening Send's review on a 360 × 740 phone at text size 1.3: no painted frame shows a figure but as it settles", async ({ page }, info) => {
  await page.setViewportSize({ width: 360, height: 740 });
  await openPhone(page, "funded", "light", "&textScale=1.3", os(info.project.name));
  await longFee(page);
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await page.getByTestId("pay-address").fill("yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf");
  await page.getByTestId("compact-title").tap();
  await settle(page);
  await sendFromDash(page);
  await page.getByTestId("pay-amount").tap().catch(() => undefined);
  await keys(page, "0.25");
  await page.getByTestId("pay-fee-line").waitFor();
  const stop = await sampleFrames(page, "figures");
  await page.getByTestId("pay-continue").tap();
  await expect(page.getByTestId("pay-confirm-fee")).toBeVisible({ timeout: 15_000 });
  await settle(page);
  const sampled = await stop();
  expect(sampled.settled, "the fee steps down at this size").toMatch(/\|1\|[^|]*\|1\]/);
  asSettled(sampled, "opening");
});

test("Send's review narrowed from 412 to 360 at text size 1.3: the figures step down before the narrow frame is painted", async ({ page }, info) => {
  await page.setViewportSize({ width: 412, height: 800 });
  await openPhone(page, "funded", "light", "&textScale=1.3", os(info.project.name));
  await longFee(page);
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await page.getByTestId("pay-address").fill("yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf");
  await page.getByTestId("compact-title").tap();
  await settle(page);
  await sendFromDash(page);
  await page.getByTestId("pay-amount").tap().catch(() => undefined);
  await keys(page, "0.25");
  await page.getByTestId("pay-fee-line").waitFor();
  await page.getByTestId("pay-continue").tap();
  await expect(page.getByTestId("pay-confirm-fee")).toBeVisible({ timeout: 15_000 });
  await settle(page);
  const stop = await sampleFrames(page, "figures");
  await page.setViewportSize({ width: 360, height: 740 });
  await settle(page);
  asSettled(await stop(), "narrowed");
});

test("the amount row's refusal with its fee, in Italian, narrowed from 412 to 360 at text size 1.3: its step is taken before the narrow frame is painted", async ({ page }, info) => {
  await page.setViewportSize({ width: 412, height: 800 });
  await openPhone(page, "funded", "light", "&textScale=1.3&lang=it", os(info.project.name));
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    const wallet = f.world.wallets[0];
    const c0 = wallet.coins[0];
    wallet.coins = [{ ...c0, outpoint: { ...c0.outpoint, vout: 900 }, amount: 100_000_000, spendable: true, confirmations: 10, coinjoinDenominated: false, coinjoinRounds: null }];
    f.emit({ kind: "coinJoin", network: f.world.launch.network.dirName, walletId: wallet.summary.walletId } as never);
  });
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await page.getByTestId("pay-address").fill("yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf");
  await page.getByTestId("compact-title").tap();
  await settle(page);
  await sendFromDash(page);
  await page.getByTestId("pay-amount").tap().catch(() => undefined);
  await keys(page, "1");
  await expect(page.locator(".pay-amount-row .field-error")).toHaveText(/[0-9][.,][0-9]{5,8}/, { timeout: 15_000 });
  await settle(page);
  const stop = await sampleFrames(page, "line");
  await page.setViewportSize({ width: 360, height: 740 });
  await settle(page);
  asSettled(await stop(), "narrowed");
});

test("the amount row's refusal with its fee, in Russian at 360 wide, as the text size goes from 1 to 1.3: its step is taken before the larger frame is painted", async ({ page }, info) => {
  await page.setViewportSize({ width: 360, height: 740 });
  await openPhone(page, "funded", "light", "&lang=ru", os(info.project.name));
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    const wallet = f.world.wallets[0];
    const c0 = wallet.coins[0];
    wallet.coins = [{ ...c0, outpoint: { ...c0.outpoint, vout: 900 }, amount: 100_000_000, spendable: true, confirmations: 10, coinjoinDenominated: false, coinjoinRounds: null }];
    f.emit({ kind: "coinJoin", network: f.world.launch.network.dirName, walletId: wallet.summary.walletId } as never);
  });
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await page.getByTestId("pay-address").fill("yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf");
  await page.getByTestId("compact-title").tap();
  await settle(page);
  await sendFromDash(page);
  await page.getByTestId("pay-amount").tap().catch(() => undefined);
  await keys(page, "1");
  await expect(page.locator(".pay-amount-row .field-error")).toHaveText(/[0-9][.,][0-9]{5,8}/, { timeout: 15_000 });
  await settle(page);
  const stop = await sampleFrames(page, "line");
  // Only the frames from the change on: the ones before it are at the old size, as they should be.
  await page.evaluate(() => {
    (window as unknown as { __ff: { frames: Map<number, string> } }).__ff.frames.clear();
    document.documentElement.style.setProperty("--compact-text-scale", "1.3");
  });
  await settle(page);
  asSettled(await stop(), "text size 1.3");
});
