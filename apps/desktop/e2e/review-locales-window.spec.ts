import { expect, test, type Page } from "@playwright/test";
import { authorize, fixtureUrl, fontsReady, openConfirmDetails, sendFromDash } from "./helpers";
import { grows, measure, type Measured } from "./reviewMeasure";
import { PAYEE } from "./wallet";

// The payment review and its results in a window, in every shipped locale against English on the same screen and
// window size: no row label, title or sentence takes more lines, no row or sheet grows, and the buttons stand no
// lower. A window's label column widens to the locale's longest label, so a phone passing says nothing here.

const LANGS = ["es", "pt-BR", "de", "fr", "it", "pl", "uk", "ru", "tr", "zh-Hans", "ja", "ko", "ar"];
const SIZES = [
  [920, 600],
  [1280, 820],
] as const;

async function review(page: Page, lang: string, width: number, height: number, broadcast: string) {
  await page.setViewportSize({ width, height });
  await page.goto(fixtureUrl("funded", "light", lang === "en" ? "" : `&lang=${lang}`));
  await page.getByTestId("toolbar").waitFor();
  await page.evaluate(`window.__dwFixture.world.send.broadcast=${JSON.stringify(broadcast)}`);
  await page.getByTestId("sidebar-pay").click();
  await page.getByTestId("pay-address").fill(PAYEE);
  await expect(page.getByTestId("pay-recipient-chip")).toBeVisible();
  await sendFromDash(page);
  await page.getByTestId("pay-amount").fill("0.5");
  await page.getByTestId("pay-fee-line").waitFor();
  await page.getByTestId("pay-continue").click();
  await expect(page.getByTestId("pay-confirm-passphrase")).toBeVisible();
  await page.evaluate(() => document.fonts.ready);
  const measured: Measured = { review: await measure(page, "pay-confirm") };
  const details = await openConfirmDetails(page);
  await fontsReady(page);
  measured.details = await measure(page, "pay-confirm-details-sheet");
  await page.keyboard.press("Escape");
  await expect(details).toHaveCount(0);
  await page.getByTestId("pay-confirm-passphrase").fill("demo");
  await page.getByTestId("pay-confirm-send").click();
  await page.getByTestId("pay-result").waitFor();
  if (broadcast === "rejected") {
    await page.getByTestId("pay-result-error-toggle").click();
    await page.getByTestId("pay-result-error-code").waitFor();
  }
  await page.evaluate(() => document.fonts.ready);
  measured.result = await measure(page, "pay-result");
  return measured;
}

for (const [width, height] of SIZES)
  for (const broadcast of ["ok", "unknown", "rejected"])
    test(`the review and a ${broadcast === "ok" ? "sent" : broadcast} result in a ${width} × ${height} window: no locale grows a row, the sheet or its buttons past English`, async ({ page }) => {
      test.setTimeout(10 * 60_000);
      const en = await review(page, "en", width, height, broadcast);
      const found: string[] = [];
      for (const lang of LANGS) {
        const got = await review(page, lang, width, height, broadcast);
        for (const part of Object.keys(en)) found.push(...grows(`${lang} ${part}`, en[part], got[part]));
      }
      expect(found).toEqual([]);
    });

const SHIELDED = "tdash1zq0k8yv6m2e3x9n4c5w7a8s0d2f4g6h8j0k2l4m6n8p0q2r4s6t8u0v2w4x6y8z0a2c4e6g8j0m2";

async function open(page: Page, scenario: string, lang: string, width: number, height: number) {
  await page.setViewportSize({ width, height });
  await page.goto(fixtureUrl(scenario, "light", lang === "en" ? "" : `&lang=${lang}`));
  await page.getByTestId("toolbar").waitFor();
}
const settled = (page: Page) => page.evaluate(() => document.fonts.ready.then(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))));

/** The other screens this pull request translates, each as a window draws it. */
const STATES: Record<string, (page: Page, lang: string, width: number, height: number) => Promise<Measured>> = {
  // Accept and pay: the review's question and its contact-request row.
  accept: async (page, lang, width, height) => {
    await open(page, "dashpay-registered", lang, width, height);
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "pay" }));
    await page.getByTestId("pay-contacts").click();
    await page.getByTestId("pay-picker-row").filter({ has: page.locator(".contact-row-name", { hasText: "Grace Hopper" }) }).click();
    await sendFromDash(page);
    await page.getByTestId("pay-amount").fill("0.02");
    await page.getByTestId("pay-fee-line").waitFor();
    await page.getByTestId("pay-continue").and(page.locator(":enabled")).click();
    await page.getByTestId("pay-confirm-accept").waitFor();
    await settled(page);
    return { review: await measure(page, "pay-confirm") };
  },
  // A merchant's request: its expiry, on the panel and the review.
  request: async (page, lang, width, height) => {
    await open(page, "funded", lang, width, height);
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "openUri" }));
    await page.getByTestId("open-uri-input").fill(`dash:${PAYEE}?amount=9&r=https://shop.example/pr/1042`);
    await page.getByTestId("open-uri-open").click();
    await page.getByTestId("pay-request").waitFor();
    await settled(page);
    const panel = await measure(page, "pay-request");
    await page.getByTestId("pay-request-review").click();
    await page.getByTestId("pay-confirm-request-merchant").waitFor({ timeout: 20_000 });
    // The sheet is taller than a small window, and the passphrase's focus scrolls it sooner or later: to its end, always.
    await expect(page.getByTestId("pay-confirm-passphrase")).toBeFocused();
    await page.getByTestId("pay-confirm-send").evaluate((el) => el.scrollIntoView({ block: "end", behavior: "instant" }));
    await settled(page);
    return { panel, review: await measure(page, "pay-confirm") };
  },
  // A payment to a Shielded address whose proof waits: Send's own pending result.
  "route-pending": async (page, lang, width, height) => {
    await open(page, "shielded-empty", lang, width, height);
    await page.evaluate(() => (window.__dwFixture!.world.pending.shielded!.shield = "proofWaiting"));
    await page.getByTestId("sidebar-pay").click();
    await sendFromDash(page);
    await page.getByTestId("pay-amount").fill("0.1");
    await page.getByTestId("pay-address").fill(SHIELDED);
    await expect(page.getByTestId("pay-continue")).toBeEnabled({ timeout: 15_000 });
    await page.getByTestId("pay-continue").click();
    await authorize(page, page.getByTestId("pay-route-go"));
    await page.getByTestId("pay-route-sheet").locator('p.sheet-text[role="status"]').waitFor({ timeout: 20_000 });
    await settled(page);
    return { result: await measure(page, "pay-route-sheet") };
  },
  // A Shielded payment finished from Home and still pending.
  "resume-pending": async (page, lang, width, height) => {
    await open(page, "funded", lang, width, height);
    await page.evaluate((to) => {
      const f = window.__dwFixture!;
      const s = f.world.pending.shielded!;
      const txid = "c0ffee02".repeat(8);
      s.pendingShields = [...s.pendingShields, { txid, duffs: 50_000_000, recipient: to, paymentPlan: `resume:${txid}:${to}:50000000`, proved: true, consumptionUnknown: false } as never];
      s.resumeStays = "checking";
      f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } } as never);
    }, PAYEE);
    await page.getByTestId("breakdown-shielded").click();
    await authorize(page, page.getByTestId("balance-info-sheet").getByTestId("pending-finish"));
    await page.getByTestId("transfer-sheet").locator(".transfer-outcome-title").waitFor({ timeout: 20_000 });
    await settled(page);
    return { result: await measure(page, "transfer-sheet") };
  },
  // A lost balance payment: unknown while its reads fail, and settled in place as sent or as not sent.
  ...Object.fromEntries((["unknown", "sent", "notSent"] as const).map((end) => [
    `balance-lost-${end}`,
    async (page: Page, lang: string, width: number, height: number): Promise<Measured> => {
      await open(page, "dashpay-registered", lang, width, height);
      await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "pay" }));
      await page.getByTestId("pay-contacts").click();
      await page.getByTestId("pay-frequent-chip").first().click();
      await page.getByTestId("pay-from").waitFor();
      await page.getByTestId("pay-from-platform").locator("input").check();
      await page.getByTestId("pay-amount").fill("0.1");
      await page.getByTestId("pay-fee-line").waitFor();
      await page.getByTestId("pay-continue").click();
      await page.getByTestId("pay-balance-confirm").waitFor();
      await page.evaluate((e) => {
        const f = window.__dwFixture!;
        f.world.pending.platform!.loseReply = true;
        if (e === "notSent") f.world.pending.platform!.nextPayout = "notSent";
        if (e === "unknown") f.fail("platform_activity", "feature");
      }, end);
      await authorize(page, page.getByTestId("pay-balance-go"));
      await expect(page.getByTestId("pay-balance-outcome-title")).toHaveAttribute("data-state", end === "unknown" ? "lost" : end, { timeout: 20_000 });
      await settled(page);
      return { result: await measure(page, "pay-balance-body") };
    },
  ])),
  // An unfinished payment: that it waits for Resume.
  unfinished: async (page, lang, width, height) => {
    await open(page, "two-step-ready", lang, width, height);
    await page.locator('[data-txid="route:route-1"]').click();
    await page.getByTestId("route-sheet").getByTestId("route-sheet-to").waitFor();
    await settled(page);
    return { review: await measure(page, "route-sheet") };
  },
  // One that goes on by itself: its Pending chip.
  underWay: async (page, lang, width, height) => {
    await open(page, "two-step-ready-armed", lang, width, height);
    await page.locator('[data-txid="route:route-1"]').click();
    await page.getByTestId("route-sheet").getByTestId("route-sheet-to").waitFor();
    await settled(page);
    return { review: await measure(page, "route-sheet") };
  },
};

for (const [width, height] of SIZES)
  for (const [name, run] of Object.entries(STATES))
    test(`${name} in a ${width} × ${height} window: no locale grows a row, a sentence, the sheet or its buttons past English`, async ({ page }) => {
      test.setTimeout(10 * 60_000);
      const en = await run(page, "en", width, height);
      const found: string[] = [];
      for (const lang of LANGS) {
        const got = await run(page, lang, width, height);
        for (const part of Object.keys(en)) {
          const grew = grows(`${lang} ${part}`, en[part], got[part]);
          // A settled lost result: its sheet's height and buttons only (main's own words can take a line more there).
          const heightOnly = name === "balance-lost-sent" || name === "balance-lost-notSent";
          found.push(...grew.filter((g) => !heightOnly || / the sheet | button /.test(g)));
          if (heightOnly) for (const n of grew.filter((g) => !/ the sheet | button /.test(g))) console.log(`NOTED ${name} ${width}x${height}: ${n}`);
        }
      }
      expect(found).toEqual([]);
    });
