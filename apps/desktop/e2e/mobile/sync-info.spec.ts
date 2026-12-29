import { expect, test, type Locator, type Page } from "./base";
import { fromMore, openPhone, settle } from "./phone";

// Sync progress on a phone (re-audit C2-08, A2-06): the sheet says what the wallet waits on and when
// it last heard of a block; the network's phases, its ChainLock and its peers are in Tools ▸
// Information. No figure in either breaks across lines, at either text size.

const CASES = [
  { project: "iphone-webkit", os: "ios" as const, extra: "&safeTop=47&safeBottom=34" },
  { project: "android-chromium", os: "android" as const, extra: "&safeTop=24&safeBottom=16" },
];

/** Every number in `values` (a run of digits with its separators) sits on one line. */
async function expectWholeFigures(values: Locator) {
  const broken = await values.evaluateAll((els) =>
    els.flatMap((el) => {
      const text = el.textContent ?? "";
      const out: string[] = [];
      const walker = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
      for (let node = walker.nextNode(); node; node = walker.nextNode()) {
        for (const m of (node.textContent ?? "").matchAll(/\d[\d,.  ]*\d|\d/g)) {
          const range = document.createRange();
          range.setStart(node, m.index!);
          range.setEnd(node, m.index! + m[0].length);
          const tops = new Set([...range.getClientRects()].map((r) => Math.round(r.top)));
          if (tops.size > 1) out.push(`${m[0]} in "${text}"`);
        }
      }
      return out;
    }),
  );
  expect(broken, "figures split across lines").toEqual([]);
}

async function syncSheet(page: Page, os: "ios" | "android", extra: string) {
  await openPhone(page, "empty-syncing", "light", extra, os);
  await page.getByTestId("hero-sync").tap();
  const sheet = page.getByTestId("sync-sheet");
  await sheet.waitFor();
  await settle(page);
  return sheet;
}

for (const c of CASES)
  for (const scale of [1, 1.3])
    test(`${c.os}: the sync sheet keeps to the syncs and the latest block, its figures whole, text ×${scale} (C2-08, A2-06)`, async ({ page }, info) => {
      test.skip(info.project.name !== c.project, `${c.project} only`);
      const sheet = await syncSheet(page, c.os, `${c.extra}${scale === 1 ? "" : `&textScale=${scale}`}`);
      await expect(sheet.getByTestId("sync-tip")).toBeVisible();
      await expect(sheet.locator('[data-testid^="sync-phase-"]')).toHaveCount(0);
      await expect(sheet.getByTestId("sync-chainlock")).toHaveCount(0);
      await expect(sheet.getByTestId("sync-peers")).toHaveCount(0);
      await expectWholeFigures(sheet.locator(".detail-value"));
      // Nothing runs past the card.
      for (const row of await sheet.locator(".detail-row").all()) {
        const over = await row.evaluate((r) => {
          const edge = r.getBoundingClientRect().right;
          return [...r.children].some((c) => c.getBoundingClientRect().right > edge + 0.5);
        });
        expect(over).toBe(false);
      }
    });

for (const c of CASES)
  test(`${c.os}: what the phone's sync sheet leaves out is in Tools ▸ Information: phases, ChainLocks, connections (C2-08)`, async ({ page }, info) => {
    test.skip(info.project.name !== c.project, `${c.project} only`);
    await openPhone(page, "empty-syncing", "light", `${c.extra}&textScale=1.3`, c.os);
    await fromMore(page, "tools-information");
    const phases = page.getByTestId("information-sync");
    await phases.waitFor();
    await settle(page);
    for (const phase of ["headers", "filters", "masternodes"]) await expect(page.getByTestId(`information-phase-${phase}`)).toBeVisible();
    await expect(page.getByTestId("information-network")).toContainText("Number of connections");
    await expect(page.getByTestId("information-masternodes")).toContainText("ChainLocks");
    await expectWholeFigures(page.getByTestId("tools-information").locator(".tool-figure"));
  });

for (const c of CASES)
  test(`${c.os}: the sync sheet asks to keep the app open for as long as the shell keeps the screen on`, async ({ page }, info) => {
    test.skip(info.project.name !== c.project, `${c.project} only`);
    const awake = (on: boolean) => page.evaluate((on) => window.__dwFixture!.shellEvent({ kind: "awake", on }), on);
    await openPhone(page, "empty-syncing", "light", c.extra, c.os);
    // Before the sheet is there to hear it.
    await awake(true);
    await page.getByTestId("hero-sync").tap();
    const line = page.getByTestId("sync-sheet-keep-open");
    await expect(line).toHaveText("Keep DashPay open until this finishes.");
    await expect(page.getByTestId("sync-sheet-scan")).toHaveCount(0);
    await awake(false);
    await expect(line).toHaveCount(0);
  });

// rc.63 field report: a long look through past blocks says so on the phone too, and Information carries
// where it is.
for (const c of CASES)
  test(`${c.os}: a long look through past blocks is explained in the sheet, its figures in Information, text ×1.3`, async ({ page }, info) => {
    test.skip(info.project.name !== c.project, `${c.project} only`);
    await openPhone(page, "sync-scan-went-back", "light", `${c.extra}&textScale=1.3`, c.os);
    await page.evaluate(() => window.__dwFixture!.shellEvent({ kind: "awake", on: true }));
    await page.getByTestId("hero-sync").waitFor();
    await expect(page.getByTestId("hero-sync")).toContainText("32");
    await page.getByTestId("hero-sync").tap();
    const sheet = page.getByTestId("sync-sheet");
    await sheet.waitFor();
    await settle(page);
    await expect(sheet.getByTestId("sync-sheet-scan")).toContainText("Keep DashPay open");
    await expect(sheet.getByTestId("sync-sheet-went-back")).toBeVisible();
    await expect(sheet.getByTestId("sync-sheet-keep-open"), "said once").toHaveCount(0);
    await openPhone(page, "sync-long-scan", "light", `${c.extra}&textScale=1.3`, c.os);
    await fromMore(page, "tools-information");
    await page.getByTestId("information-sync").waitFor();
    await settle(page);
    await expect(page.getByTestId("information-phase-filters")).toContainText("1,052,000 of 1,352,000");
    await expect(page.getByTestId("information-blocks-read")).toContainText("12,840");
    await expectWholeFigures(page.getByTestId("tools-information").locator(".tool-figure"));
  });
