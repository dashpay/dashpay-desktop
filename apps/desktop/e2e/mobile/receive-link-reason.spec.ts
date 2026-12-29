import { expect, test } from "./base";
import { expectReasonFadesIn, REASON, watchReason } from "../reasonFade";
import { openPhone, settle } from "./phone";

// Receive on a phone while its payment link is not built: the code's tile says why after 400 ms, inside the tile in
// every language at text ×1.3, and nothing on the page moves when it does.
for (const lang of ["en", "es", "pt-BR", "de", "fr", "it", "ru", "tr", "zh-Hans", "ja", "ko", "ar"])
  test(`a link that is not built (${lang}, text ×1.3, 360 wide): the reason in the tile, whole, and nothing moves`, async ({ page }) => {
    test.setTimeout(90_000);
    await page.setViewportSize({ width: 360, height: 640 });
    await watchReason(page);
    await openPhone(page, "fiat-testnet-dash-only", "light", `&lang=${lang}&textScale=1.3&hold=build_payment_uri`);
    await settle(page);
    await page.getByTestId("tab-money").tap();
    await page.getByTestId("money-receive").tap();
    await page.getByTestId("receive-address").waitFor();
    const reason = page.locator(REASON);
    await reason.waitFor({ state: "attached" });
    const boxes = () =>
      page.evaluate(() => [...document.querySelectorAll("main.page [data-testid]")].map((el) => {
        const r = el.getBoundingClientRect();
        return `${el.getAttribute("data-testid")} ${Math.round(r.top)} ${Math.round(r.height)}`;
      }));
    const before = await boxes();
    await expectReasonFadesIn(page);
    expect(await boxes()).toEqual(before);
    const fit = await reason.evaluate((el) => {
      const tile = el.parentElement!.getBoundingClientRect();
      const r = el.getBoundingClientRect();
      return { inside: r.top >= tile.top - 0.5 && r.bottom <= tile.bottom + 0.5 && r.left >= tile.left - 0.5 && r.right <= tile.right + 0.5, overflow: el.scrollWidth > el.clientWidth + 1 };
    });
    expect(fit).toEqual({ inside: true, overflow: false });
    await page.evaluate(() => window.__dwFixture!.release("build_payment_uri" as never));
    await page.getByTestId("receive-qr").waitFor();
  });
