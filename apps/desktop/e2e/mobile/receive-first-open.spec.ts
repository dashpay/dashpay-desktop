import { expect, test, type Page } from "./base";
import { openPhone, settle } from "./phone";

// Receive's first open on a phone: while the address is read, the Dash or Platform card keeps the room the address
// line, the status slot and Share take once it comes, so nothing below the card moves when it does, with or without
// a share sheet, at any text size.

/** From now, every frame (read before its paint, and again in a task after it), and every 8 ms: the request column's
 * top on screen, and whether the `kind` card waits for its address or has it. */
async function watchBelow(page: Page, kind: "dash" | "platform") {
  await page.evaluate((kind) => {
    const w = window as unknown as { __below: { top: number; loading: boolean; loaded: boolean }[] };
    w.__below = [];
    const probe = document.createElement("div");
    probe.style.cssText = "position:fixed;left:0;top:0;width:1px;height:1px;pointer-events:none;opacity:0";
    document.body.appendChild(probe);
    const read = () => {
      const column = document.querySelector('[data-testid="receive-request-column"]');
      if (!column) return;
      w.__below.push({
        top: column.getBoundingClientRect().top,
        loading: !!document.querySelector(`.receive-card .receive-qr > [data-testid="${kind === "dash" ? "receive-loading" : "platform-receive-loading"}"]`),
        loaded: !!document.querySelector(`.receive-card [data-testid="${kind === "dash" ? "receive-copy-address" : "platform-receive-copy"}"]`),
      });
    };
    new ResizeObserver(read).observe(probe);
    // Headless WebKit may stop a page's frames for a while: a timed read keeps watching then.
    setInterval(read, 8);
    let n = 0;
    const tick = () => {
      probe.style.width = `${1 + (++n % 2)}px`;
      setTimeout(read, 0);
      requestAnimationFrame(tick);
    };
    requestAnimationFrame(tick);
  }, kind);
}
const below = (page: Page) => page.evaluate(() => (window as unknown as { __below: { top: number; loading: boolean; loaded: boolean }[] }).__below);

const KINDS = [
  { kind: "dash", command: "current_receive_address", loaded: "receive-copy-address" },
  { kind: "platform", command: "platform_receive_address", loaded: "platform-receive-copy" },
] as const;

for (const { kind, command, loaded } of KINDS)
  for (const share of [true, false])
    for (const scale of [1, 1.3])
      test(`${kind}, ${share ? "with" : "without"} a share sheet, text ×${scale}: nothing below the card moves from the first loading frame through the address coming`, async ({ page }) => {
        if (share) await page.addInitScript(() => void (navigator.share = async () => undefined));
        await page.setViewportSize({ width: 360, height: 640 });
        await openPhone(page, "funded", "light", `&hold=${command}${scale !== 1 ? `&textScale=${scale}` : ""}`);
        await settle(page);
        await watchBelow(page, kind);
        await page.getByTestId("tab-money").tap();
        await page.getByTestId("money-receive").tap();
        if (kind === "platform") await page.getByTestId("platform-receive-toggle").tap();
        await page.getByTestId(kind === "dash" ? "receive-loading" : "platform-receive-loading").waitFor();
        await page.waitForTimeout(300);
        await page.evaluate((c) => window.__dwFixture!.release(c as never), command);
        await page.getByTestId(loaded).waitFor();
        await settle(page);
        const all = await below(page);
        const frames = all.filter((f) => f.loading || f.loaded);
        const said = `${all.length} frames, last ${JSON.stringify(all.slice(-3))}, now ${JSON.stringify(await page.evaluate(() => ({ column: !!document.querySelector('[data-testid="receive-request-column"]'), cards: [...document.querySelectorAll(".receive-card")].map((c) => c.getAttribute("data-testid")), copy: [...document.querySelectorAll('[data-testid="receive-copy-address"], [data-testid="platform-receive-copy"]')].map((c) => c.closest(".receive-card")?.getAttribute("data-testid") ?? "outside") })))}`;
        expect(frames.some((f) => f.loading), `frames while the address is read: ${said}`).toBe(true);
        expect(frames.some((f) => f.loaded), `frames once it came: ${said}`).toBe(true);
        // Never both at once: the room is the address's, not added to it.
        expect(frames.filter((f) => f.loading && f.loaded)).toEqual([]);
        const first = frames[0].top;
        for (const f of frames) expect(f.top, JSON.stringify(frames.map((x) => [Math.round(x.top * 10) / 10, x.loading ? "L" : x.loaded ? "A" : "-"]))).toBeCloseTo(first, 1);
      });

for (const share of [true, false])
  test(`the share sheet's mark is on <html> before Receive first draws: ${share ? "there" : "absent"} ${share ? "with" : "without"} a share sheet`, async ({ page }) => {
    await page.addInitScript((share) => {
      if (share) navigator.share = async () => undefined;
      const w = window as unknown as { __marked: boolean[] };
      w.__marked = [];
      new MutationObserver(() => {
        if (document.querySelector(".receive-card") && w.__marked.length === 0) w.__marked.push(document.documentElement.hasAttribute("data-share"));
      }).observe(document, { childList: true, subtree: true });
    }, share);
    await openPhone(page, "funded", "light", "&hold=current_receive_address");
    await page.getByTestId("tab-money").tap();
    await page.getByTestId("money-receive").tap();
    await page.getByTestId("receive-loading").waitFor();
    expect(await page.evaluate(() => (window as unknown as { __marked: boolean[] }).__marked)).toEqual([share]);
    await page.evaluate(() => window.__dwFixture!.release("current_receive_address" as never));
  });
