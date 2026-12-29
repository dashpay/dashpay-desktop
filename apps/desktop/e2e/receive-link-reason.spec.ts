import { expect, test, type Page } from "@playwright/test";
import { fixtureUrl } from "./helpers";
import { expectReasonFadesIn, REASON, watchReason } from "./reasonFade";

// Receive in a window: while the payment link is not built, the code's tile says why once that lasts (after 400 ms),
// and Copy link's own reason line takes no room in the button row. A link built in a few frames leaves the tile blank
// as before, so the rotation after a payment moves the card once (the Received line leaving), and the first open
// does not drop the reason row after the address comes.

/** From now, every frame and every 8 ms: the card's height, the request column's top, and the tile's reason. */
async function watchCard(page: Page) {
  await page.evaluate(() => {
    const w = window as unknown as { __card: { t: number; card: number; column: number; reason: number | null; address: string }[] };
    w.__card = [];
    const t0 = performance.now();
    const read = () => {
      const card = document.querySelector('[data-testid="receive-card"]');
      const column = document.querySelector('[data-testid="receive-request-column"]');
      if (!card || !column) return;
      const label = document.querySelector<HTMLElement>(".receive-card .qr-placeholder-waiting .qr-placeholder-label");
      w.__card.push({
        t: performance.now() - t0,
        card: Math.round(card.getBoundingClientRect().height * 10) / 10,
        column: Math.round(column.getBoundingClientRect().top * 10) / 10,
        reason: label ? Number(getComputedStyle(label).opacity) : null,
        address: (document.querySelector('[data-testid="receive-address"]')?.textContent ?? "").replace(/\s/g, ""),
      });
    };
    setInterval(read, 8);
    const loop = () => {
      read();
      requestAnimationFrame(loop);
    };
    requestAnimationFrame(loop);
  });
}
const cardFrames = (page: Page) => page.evaluate(() => (window as unknown as { __card: { t: number; card: number; column: number; reason: number | null; address: string }[] }).__card);
const pay = (page: Page, to: string) => page.evaluate(`window.__dwFixture.receivePayment(150000000, undefined, ${JSON.stringify(to)}, "live")`);

async function openReceive(page: Page, width: number, extra = "") {
  await page.setViewportSize({ width, height: 900 });
  await page.goto(fixtureUrl("fiat-testnet-dash-only", "light", extra));
  await page.getByTestId("sidebar-receive").click();
}

for (const width of [920, 1280]) {
  test(`${width}: a payment and the next address: the tile never says a reason for a link built in a few frames, and the card changes height once at the rotation`, async ({ page }) => {
    await openReceive(page, width);
    await page.getByTestId("receive-qr").waitFor();
    await page.waitForTimeout(500);
    const rest = await page.getByTestId("receive-card").evaluate((el) => Math.round(el.getBoundingClientRect().height * 10) / 10);
    await watchCard(page);
    const paidTo = (await page.getByTestId("receive-address").textContent())!.replace(/\s/g, "");
    await pay(page, paidTo);
    await expect(page.getByTestId("receive-received")).toBeVisible();
    await expect(page.getByTestId("receive-address")).not.toHaveText(paidTo, { timeout: 15_000 });
    await page.getByTestId("receive-qr").waitFor();
    await page.waitForTimeout(600);
    const frames = await cardFrames(page);
    expect(frames.filter((f) => f.reason !== null && f.reason > 0), "the reason never shows for a link built in frames").toEqual([]);
    // From the first frame with the new address on: the card is at its rest height, and stays there.
    const rotated = frames.findIndex((f) => f.address !== paidTo);
    expect(rotated).toBeGreaterThan(0);
    const after = [...new Set(frames.slice(rotated).map((f) => f.card))];
    expect(after, JSON.stringify(frames.slice(Math.max(0, rotated - 2), rotated + 6))).toEqual([rest]);
  });

  test(`${width}: a link that is not built: the tile says why after 400 ms, the row keeps its height, Copy link stays off and says why to a screen reader once`, async ({ page }) => {
    test.setTimeout(90_000);
    await watchReason(page);
    await openReceive(page, width, "&hold=build_payment_uri");
    await page.getByTestId("receive-address").waitFor();
    const reason = page.locator(REASON);
    await expectReasonFadesIn(page);
    // The fade's own curve, set to points on its clock: hidden through 400 ms, coming in after, whole at the end.
    const at = (ms: number) => reason.evaluate((el, t) => {
      const fade = el.getAnimations()[0]!;
      fade.pause();
      fade.currentTime = t;
      return Number(getComputedStyle(el).opacity);
    }, ms);
    expect(await at(0)).toBe(0);
    expect(await at(399)).toBe(0);
    expect(await at(480)).toBeGreaterThan(0);
    expect(await at(480)).toBeLessThan(1);
    expect(await at(560)).toBe(1);
    await expect(reason).toHaveText("The payment link is not ready yet.");
    // Inside the tile, whole.
    const fit = await reason.evaluate((el) => {
      const tile = el.parentElement!.getBoundingClientRect();
      const r = el.getBoundingClientRect();
      return r.top >= tile.top - 0.5 && r.bottom <= tile.bottom + 0.5 && r.left >= tile.left - 0.5 && r.right <= tile.right + 0.5 && el.scrollWidth <= el.clientWidth + 1;
    });
    expect(fit).toBe(true);
    // The tile is not read out; the button's description is, once.
    expect(await reason.evaluate((el) => el.closest("[aria-hidden='true']") !== null)).toBe(true);
    const copy = page.getByTestId("receive-copy-uri");
    await expect(copy).toBeDisabled();
    const describedBy = (await copy.getAttribute("aria-describedby"))!;
    const why = page.locator(`[id="${describedBy}"]`);
    await expect(why).toHaveText("The payment link is not ready yet.");
    expect(await why.evaluate((el) => el.getBoundingClientRect().height)).toBeLessThanOrEqual(1);
    expect(await copy.getAttribute("title")).toBe("The payment link is not ready yet.");
    // The row and the card are as tall as once the link is built.
    const waiting = await page.getByTestId("receive-card").evaluate((el) => el.getBoundingClientRect().height);
    await page.evaluate(() => window.__dwFixture!.release("build_payment_uri" as never));
    await page.getByTestId("receive-qr").waitFor();
    await expect(copy).toBeEnabled();
    expect(await page.getByTestId("receive-card").evaluate((el) => el.getBoundingClientRect().height)).toBeCloseTo(waiting, 1);
  });
}

test("the reason fits the tile in every language", async ({ page }) => {
  test.setTimeout(120_000);
  for (const lang of ["en", "es", "pt-BR", "de", "fr", "it", "ru", "tr", "zh-Hans", "ja", "ko", "ar"]) {
    await page.setViewportSize({ width: 920, height: 900 });
    await page.goto(fixtureUrl("fiat-testnet-dash-only", "light", `&lang=${lang}&hold=build_payment_uri`));
    await page.getByTestId("sidebar-receive").click();
    const reason = page.locator(REASON);
    await reason.waitFor({ state: "attached" });
    const fit = await reason.evaluate((el) => {
      const tile = el.parentElement!.getBoundingClientRect();
      const r = el.getBoundingClientRect();
      return { inside: r.top >= tile.top - 0.5 && r.bottom <= tile.bottom + 0.5 && r.left >= tile.left - 0.5 && r.right <= tile.right + 0.5, overflow: el.scrollWidth > el.clientWidth + 1 };
    });
    expect(fit, lang).toEqual({ inside: true, overflow: false });
  }
});

for (const width of [920, 1280])
  test(`${width}: the first open: once the address is in, the card does not change height again when its link is built`, async ({ page }) => {
    await openReceive(page, width, "&hold=current_receive_address");
    await page.getByTestId("receive-loading").waitFor();
    await watchCard(page);
    await page.evaluate(() => window.__dwFixture!.release("current_receive_address" as never));
    await page.getByTestId("receive-qr").waitFor();
    await page.waitForTimeout(500);
    const frames = (await cardFrames(page)).filter((f) => f.address !== "");
    expect(frames.length).toBeGreaterThan(0);
    expect([...new Set(frames.map((f) => f.card))], JSON.stringify(frames.slice(0, 8))).toHaveLength(1);
  });
