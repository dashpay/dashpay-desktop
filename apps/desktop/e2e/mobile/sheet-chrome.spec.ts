import { expect, test, type Page } from "./base";
import { fromMore, keyboardHeight, openActivity, openPhone, raiseKeyboard, settle } from "./phone";
import { expectIdentifiersOneLine, firstHeight, footerState, grabbersShown, identifierLines, osOf, sheetFades, targetMisses, targetSize, watchFirstHeight } from "./sheetGeometry";
import { failOnResizeLoops } from "../resizeLoops";

failOnResizeLoops();

// The design audit's sheet findings, each held by its own measurement: sheets slide in opaque at
// their own height (A-31), one grabber however many sheets are stacked (A-29), a pinned footer
// says when content runs on under it and covers nothing at the end (A-56), a dropdown hangs from
// its whole row (A-30), every sheet closes from one × that the drag also closes (A-47, D-14, A-54,
// D-59), presses reach the platform's target (D-24, D-26), and long identifiers keep to one line
// with one cut (A-26, A-27, A-57).

async function openDetail(page: Page, nth = 0) {
  await openActivity(page);
  await settle(page);
  await page.locator("[data-txid]").nth(nth).tap();
  await page.getByTestId("tx-detail-facts").waitFor();
  await settle(page);
}

test("A-31: a sheet slides in opaque, its backdrop alone fading, at the height it ends at", async ({ page }) => {
  await openPhone(page);
  await openActivity(page);
  await settle(page);
  await watchFirstHeight(page, '[data-testid="tx-detail"]');
  await page.locator("[data-txid]").first().tap();
  await page.getByTestId("tx-detail").waitFor();
  expect(await sheetFades(page)).toEqual([]);
  const first = await firstHeight(page);
  await settle(page);
  const settled = (await page.getByTestId("tx-detail").boundingBox())!.height;
  expect(Math.abs(first - settled)).toBeLessThanOrEqual(1);
});

test("A-29: a sheet opened over another leaves one grabber on screen", async ({ page }) => {
  await openPhone(page);
  await openDetail(page);
  expect(await grabbersShown(page)).toBe(1);
  await page.getByTestId("tx-detail-technical").tap();
  await page.getByTestId("tx-detail-technical-sheet").waitFor();
  await settle(page);
  expect(await grabbersShown(page)).toBe(1);
  await expect(page.getByTestId("tx-detail")).toHaveAttribute("data-covered", "true");
  // The sheet on top keeps its own place: full width, flush with the screen's foot.
  const top = (await page.getByTestId("tx-detail-technical-sheet").boundingBox())!;
  expect(top.x).toBeCloseTo(0, 0);
  expect(top.width).toBeCloseTo(page.viewportSize()!.width, 0);
  expect(top.y + top.height).toBeCloseTo(page.viewportSize()!.height, 0);
  await page.getByTestId("tx-detail-technical-sheet").getByRole("button", { name: "Close", exact: true }).tap();
  await settle(page);
  expect(await grabbersShown(page)).toBe(1);
  await expect(page.getByTestId("tx-detail")).not.toHaveAttribute("data-covered");
});

for (const textScale of ["1", "1.3"])
  test(`A-56: at text size ${textScale}, the filters' pinned footer draws its edge over content that runs on, and covers nothing at the end`, async ({ page }) => {
    await openPhone(page, "funded", "light", `&textScale=${textScale}`);
    await openActivity(page);
    await page.getByTestId("tx-filter-open").tap();
    const sheet = page.getByTestId("tx-filter-sheet");
    await sheet.waitFor();
    await page.getByTestId("tx-filter-more").tap();
    await expect(page.getByTestId("tx-filter-more-groups")).not.toHaveAttribute("style", /height/);
    await settle(page);
    await sheet.locator(":scope > .sheet-body").evaluate((b) => b.scrollTop > 0 && new Promise((done) => (b.addEventListener("scroll", () => requestAnimationFrame(done), { once: true }), b.scrollTo(0, 0))));
    const start = await footerState(sheet);
    expect(start.length, "the filters pin their footer").toBe(1);
    const [f] = start;
    // At the larger size the Minimum amount runs on under the footer (the audit's state).
    if (textScale === "1.3") expect(f.moreBelow).toBe(true);
    expect(f.covers, "marked over content").toBe(f.moreBelow);
    expect(f.edge, "its edge drawn").toBe(f.moreBelow);
    if (!f.moreBelow) expect(f.under, "covers nothing").toEqual([]);
    await sheet.locator(":scope > .sheet-body").evaluate((b) => b.scrollTo(0, b.scrollHeight));
    await expect.poll(async () => (await footerState(sheet)).every((x) => !x.moreBelow && !x.covers && !x.edge)).toBe(true);
    expect((await footerState(sheet))[0].under, "at the end it covers nothing").toEqual([]);
  });

test("A-30: the tax category's list hangs from its whole row, as wide as the row, with no stray underline", async ({ page }) => {
  await openPhone(page);
  await openDetail(page);
  const row = page.getByTestId("tx-detail-tax");
  await page.getByTestId("tx-tax-select").tap();
  const menu = page.getByTestId("tx-tax-select-menu");
  await expect(menu).toBeVisible();
  await settle(page);
  const r = (await row.boundingBox())!;
  const m = (await menu.boundingBox())!;
  expect(Math.abs(m.x - r.x)).toBeLessThanOrEqual(1);
  expect(Math.abs(m.x + m.width - (r.x + r.width))).toBeLessThanOrEqual(1);
  const attached = Math.min(Math.abs(m.y + m.height - r.y), Math.abs(m.y - (r.y + r.height)));
  expect(attached).toBeLessThanOrEqual(6);
  expect(await row.evaluate((el) => getComputedStyle(el).boxShadow)).toBe("none");
});

test("A-47, D-14: the Wallets sheet has the shared header and its ×", async ({ page }, info) => {
  await openPhone(page, "two-wallets", "light", "", osOf(info));
  await page.getByTestId("toolbar-wallet-picker").tap();
  const menu = page.getByTestId("toolbar-wallet-menu");
  await expect(menu).toBeVisible();
  await settle(page);
  expect(await grabbersShown(page)).toBe(1);
  const close = page.getByTestId("toolbar-wallet-menu-close");
  expect(await targetMisses(close, targetSize(info))).toEqual([]);
  await close.tap();
  await expect(menu).toHaveCount(0);
});

test("D-14: the Wallets sheet's grabber drags it away, as every sheet's does", async ({ page }) => {
  test.skip(test.info().project.name === "iphone-webkit", "no Touch constructor in desktop WebKit");
  await openPhone(page, "two-wallets", "light", "", "android");
  await page.getByTestId("toolbar-wallet-picker").tap();
  const menu = page.getByTestId("toolbar-wallet-menu");
  await expect(menu).toBeVisible();
  await settle(page);
  const header = (await menu.locator(".sheet-header").boundingBox())!;
  await page.evaluate(
    async ({ x, y }) => {
      const target = document.elementFromPoint(x, y)!;
      const at = (py: number) => new Touch({ identifier: 1, target, clientX: x, clientY: py, pageX: x, pageY: py });
      const fire = (type: string, py: number, ended = false) =>
        target.dispatchEvent(new TouchEvent(type, { bubbles: true, cancelable: true, touches: ended ? [] : [at(py)], targetTouches: ended ? [] : [at(py)], changedTouches: [at(py)] }));
      fire("touchstart", y);
      for (let i = 1; i <= 10; i++) {
        await new Promise((r) => setTimeout(r, 16));
        fire("touchmove", y + 30 * i);
      }
      fire("touchend", y + 300, true);
    },
    { x: header.x + header.width / 2, y: header.y + 10 },
  );
  await expect(menu).toHaveCount(0);
});

test("A-54, D-59, A-53: a sheet's only close is its ×; no Cancel, Later or Close beside it", async ({ page }) => {
  await openPhone(page);
  await openActivity(page);
  await page.getByTestId("tx-export-open").tap();
  await page.getByTestId("tx-export-sheet").waitFor();
  await expect(page.getByTestId("tx-export-cancel")).toBeHidden();
  await expect(page.getByTestId("tx-export-run")).toBeVisible();
  // An invitation shows as Home's card alone: no sheet over it.
  await openPhone(page, "invitation-valid");
  await expect(page.getByTestId("home-invitation-card")).toBeVisible();
  await page.waitForTimeout(1500);
  await expect(page.getByTestId("saved-links")).toHaveCount(0);
});

test("D-24, D-26: the sheet's × and a copy button take the platform's whole target, overlapping nothing", async ({ page }, info) => {
  await openPhone(page, "funded", "light", "", osOf(info));
  await openDetail(page);
  const size = targetSize(info);
  expect(await targetMisses(page.getByTestId("tx-detail").locator(".sheet-close"), size)).toEqual([]);
  const copy = page.getByTestId("tx-detail-facts").locator(".copy-button").first();
  expect(await targetMisses(copy, size)).toEqual([]);
});

for (const textScale of ["1", "1.3"])
  test(`A-26, A-27, A-57: at text size ${textScale} every identifier in a transaction is one line, cut once in its middle`, async ({ page }) => {
    await openPhone(page, "funded", "light", `&textScale=${textScale}`);
    await openDetail(page);
    expectIdentifiersOneLine(await identifierLines(page.getByTestId("tx-detail-facts")));
    // A label beside its value stays one line, or goes over it whole (A-57).
    for (const label of await page.getByTestId("tx-detail-facts").locator(".detail-label").all()) {
      const lines = await label.evaluate((el) => Math.round(el.getBoundingClientRect().height / parseFloat(getComputedStyle(el).lineHeight)));
      expect(lines).toBe(1);
    }
    await page.getByTestId("tx-detail-technical").tap();
    const tech = page.getByTestId("tx-detail-technical-sheet");
    await tech.waitFor();
    await settle(page);
    expectIdentifiersOneLine(await identifierLines(tech));
    // An output's own address is marked by a chip on the address's line.
    const own = tech.locator(".io-own").first();
    if (await own.count()) {
      const line = (await own.locator("xpath=..").locator(".address-line").boundingBox())!;
      const chip = (await own.boundingBox())!;
      expect(Math.abs(chip.y + chip.height / 2 - (line.y + line.height / 2))).toBeLessThanOrEqual(1);
    }
  });

test("A-21, D-56: a search that finds nothing names the search and offers to clear it; no count under it", async ({ page }) => {
  await openPhone(page);
  await openActivity(page);
  await page.getByTestId("tx-search").fill("xyzabc999");
  const empty = page.getByTestId("tx-empty");
  await expect(empty).toContainText("No results for “xyzabc999”");
  await expect(page.getByTestId("tx-empty-clear")).toHaveText("Clear search");
  await expect(page.getByTestId("tx-footer")).toHaveCount(0);
  await page.getByTestId("tx-empty-clear").tap();
  await expect(page.getByTestId("tx-search")).toHaveValue("");
  await expect(page.getByTestId("tx-list")).toBeVisible();
});

test("A-55: one word and one colour per state, in the list and the detail", async ({ page }) => {
  await openPhone(page);
  await openActivity(page);
  // A list row: Pending while it waits; InstantSend is final and quiet, as Confirmed is.
  await expect(page.locator(".tx-row").filter({ hasText: "InstantSend" })).toHaveCount(0);
  const pending = page.locator("[data-txid]").filter({ hasText: "Pending" }).first();
  await pending.tap();
  const status = page.getByTestId("tx-detail-status");
  await expect(status).toHaveText("Pending");
  await expect(status).toHaveAttribute("data-tone", "progress");
  const chip = await page.locator(".tx-row .chip").filter({ hasText: "Pending" }).first().evaluate((el) => getComputedStyle(el).backgroundColor);
  const pill = await status.evaluate((el) => getComputedStyle(el).backgroundColor);
  expect(pill).toBe(chip);
  // An InstantSend-locked receipt (the fixture's Coffee refund) is final: Confirmed, in green.
  await page.getByTestId("tx-detail").getByRole("button", { name: "Close", exact: true }).tap();
  await page.locator("[data-txid]").filter({ hasText: "Coffee refund" }).first().tap();
  await expect(status).toHaveText("Confirmed");
  await expect(status).toHaveAttribute("data-tone", "final");
});

test("A-50, A-51: the balance and sync sheets are label | value lists on cards, titled for what they hold", async ({ page }) => {
  await openPhone(page);
  await page.getByTestId("hero").waitFor();
  await page.getByTestId("breakdown-shielded").tap();
  const balances = page.getByTestId("balance-info-sheet");
  await expect(balances.locator(".sheet-title")).toHaveText("Balances");
  await balances.getByRole("button", { name: "Close", exact: true }).tap();
  await openPhone(page, "empty-syncing");
  await page.getByTestId("hero-sync").tap();
  const sync = page.getByTestId("sync-sheet");
  await sync.waitFor();
  await settle(page);
  // Its one line is the pill's figure, not the title said again.
  await expect(page.getByTestId("sync-sheet-state")).not.toContainText("Synchronizing");
  for (const row of await sync.locator(".detail-row").all()) {
    const [label, value] = await row.evaluate((el) => [el.querySelector(".detail-label")!.getBoundingClientRect(), el.querySelector(".detail-value")!.getBoundingClientRect()].map((r) => ({ top: r.top, left: r.left, right: r.right })));
    expect(value.left).toBeGreaterThan(label.right - 1);
  }
});

test("A-48, A-49: notifications put each list's title over its card, on its edge, a step under the bar", async ({ page }) => {
  await openPhone(page, "dashpay-registered");
  await page.getByTestId("compact-bell").tap();
  const list = page.getByTestId("notifications");
  await list.waitFor();
  await settle(page);
  const bar = (await page.getByTestId("compact-topbar").boundingBox())!;
  const firstTitle = (await list.locator(".bell-section-title").first().boundingBox())!;
  expect(firstTitle.y - (bar.y + bar.height)).toBeGreaterThanOrEqual(15);
  for (const section of await list.locator(".bell-section").all()) {
    const title = (await section.locator(":scope > .bell-section-title").boundingBox())!;
    const card = (await section.locator(":scope > .bell-rows").boundingBox())!;
    expect(title.y + title.height).toBeLessThanOrEqual(card.y + 1);
    // A-27 (re-audit): the title's words start on the card's edge, as History's day headings do.
    const words = await section.locator(":scope > .bell-section-title").evaluate((el) => {
      const range = document.createRange();
      range.selectNodeContents(el);
      return range.getBoundingClientRect().left;
    });
    expect(Math.abs(words - card.x)).toBeLessThanOrEqual(1);
  }
  // Every event says its time as the rows of a day do, the new ones too.
  const times = await list.locator('[data-testid="bell-event"] .bell-row-sub').allTextContents();
  expect(times.length).toBeGreaterThan(0);
  expect(times.filter((when) => !/^(?:\S+ · )?\d{1,2}:\d\d\s?[AP]M$/.test(when))).toEqual([]);
  await expect(page.getByTestId("notifications-new")).toHaveCount(1);
});

test("D-65: an Android sheet's title starts at the content's edge in the platform's size", async ({ page }) => {
  await openPhone(page, "funded", "light", "", "android");
  await openDetail(page);
  // The words' own start, not the title box's padding.
  const words = await page.getByTestId("tx-detail").locator(".sheet-title").evaluate((el) => {
    const range = document.createRange();
    range.selectNodeContents(el);
    const r = range.getBoundingClientRect();
    return { left: r.left, size: parseFloat(getComputedStyle(el).fontSize) };
  });
  const card = (await page.getByTestId("tx-detail-facts").boundingBox())!;
  expect(Math.abs(words.left - card.x)).toBeLessThanOrEqual(1.5);
  expect(words.size).toBeCloseTo(22, 0);
});

test("D-25, D-29: a segment and the Advanced link reach the platform's target above and below their art", async ({ page }, info) => {
  const size = targetSize(info);
  await openPhone(page, "fiat-testnet", "light", "", osOf(info));
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-receive").tap();
  const segment = page.getByTestId("receive-select-dash");
  await expect(segment).toBeVisible();
  await settle(page);
  // Receive draws its control right under the bar, which keeps the top of the press (Receive's own
  // spacing); below the track the press reaches the platform's size.
  expect(await targetMisses(segment, size, ["bottom"])).toEqual([]);
  await openPhone(page, "no-wallet", "light", "", osOf(info));
  const advanced = page.getByTestId("onboarding-advanced");
  await expect(advanced).toBeVisible();
  await settle(page);
  expect((await advanced.boundingBox())!.height).toBeGreaterThanOrEqual(size - 0.5);
});

test("A-24, A-28: the detail says a thing once: no hero line repeating the note, no address in a dropped payment's words", async ({ page }) => {
  await openPhone(page);
  await openActivity(page);
  await page.locator("[data-txid]").filter({ hasText: "Coffee refund" }).first().tap();
  await page.getByTestId("tx-detail-facts").waitFor();
  await expect(page.getByTestId("tx-detail-label").locator("input")).toHaveValue("Coffee refund");
  await expect(page.getByTestId("tx-detail-who")).toHaveCount(0);
  await openPhone(page, "dropped-one");
  await openDetail(page);
  const why = page.getByTestId("tx-detail-dropped");
  await expect(why).toBeVisible();
  expect(await why.textContent()).not.toMatch(/\by[1-9A-HJ-NP-Za-km-z]{33}\b/);
  const lines = await why.evaluate((el) => Math.round(el.getBoundingClientRect().height / parseFloat(getComputedStyle(el).lineHeight)));
  expect(lines).toBeLessThanOrEqual(3);
});

test("A-58: a history that could not be read shows an alert in the warning colour", async ({ page }) => {
  await openPhone(page, "funded", "light", "&fail=history_page:rpc");
  await page.getByTestId("tab-activity").tap();
  const error = page.getByTestId("tx-error");
  await expect(error).toBeVisible();
  await expect(error).toHaveAttribute("data-art", "error");
  // One sentence and Try again: never what the read answered.
  await expect(error.locator(".empty-state-message")).toHaveCount(0);
  await expect(error).not.toContainText(/rpc|fixture/i);
  const [art, warning] = await error.evaluate((el) => {
    const probe = document.createElement("span");
    probe.style.color = "var(--dw-role-warning)";
    el.append(probe);
    const w = getComputedStyle(probe).color;
    probe.remove();
    return [getComputedStyle(el.querySelector(".empty-state-art")!).color, w];
  });
  expect(art).toBe(warning);
});

test("A-67: in Arabic the detail's chevrons point the way the rows go and its date is Arabic throughout", async ({ page }) => {
  await openPhone(page, "funded", "light", "&lang=ar");
  await openDetail(page);
  const flips = await page.getByTestId("tx-detail-links").locator("svg").evaluateAll((list) => list.map((s) => getComputedStyle(s).transform));
  expect(flips.length).toBeGreaterThan(0);
  for (const f of flips) expect(f).toMatch(/^matrix\(-1, 0, 0, 1/);
  await expect(page.getByTestId("tx-detail-when")).not.toContainText(" at ");
});

test("D-57: an empty history has one title on Home and in Activity", async ({ page }) => {
  await openPhone(page, "empty-activity");
  await page.getByTestId("hero").waitFor();
  const home = (await page.getByTestId("history-empty").locator("p").first().textContent())!.trim();
  await page.getByTestId("tab-activity").tap();
  await expect(page.getByTestId("tx-empty").locator(".empty-state-title")).toHaveText(home);
});

test("B-91: a question sheet's Cancel is its ×; the × is a whole target, and stays on screen with the keyboard up", async ({ page }, info) => {
  const os = osOf(info);
  await openPhone(page, "coinjoin-mixing", "light", "&coinjoin=on", os);
  await fromMore(page, "coinJoin");
  await page.getByTestId("coinjoin-action").tap();
  const sheet = page.getByTestId("coinjoin-stop-sheet");
  await expect(sheet).toBeVisible();
  await settle(page);
  await expect(sheet.getByRole("button", { name: "Cancel", exact: true })).toHaveCount(0);
  await expect(page.getByTestId("coinjoin-stop-sheet-cancel")).toBeHidden();
  await expect(page.getByTestId("coinjoin-stop-confirm")).toBeVisible();
  const close = sheet.locator(".sheet-close");
  expect(await targetMisses(close, targetSize(info))).toEqual([]);
  await close.tap();
  await expect(sheet).toHaveCount(0);
  // With the keyboard up over a sheet that types, its × is still on screen and takes the whole press.
  await openActivity(page);
  await page.getByTestId("tx-filter-open").tap();
  const filters = page.getByTestId("tx-filter-sheet");
  await filters.waitFor();
  await page.getByTestId("tx-filter-more").tap();
  await expect(page.getByTestId("tx-filter-more-groups")).not.toHaveAttribute("style", /height/);
  await page.getByTestId("tx-filter-min").focus();
  const full = page.viewportSize()!;
  await raiseKeyboard(page, os, keyboardHeight(os, full.height), full);
  await settle(page);
  const x = filters.locator(".sheet-close");
  const box = (await x.boundingBox())!;
  expect(box.y).toBeGreaterThanOrEqual(0);
  expect(await targetMisses(x, targetSize(info))).toEqual([]);
});

test("A-23: the explorer link and Details are rows of one card, one height and one type", async ({ page }) => {
  await openPhone(page);
  await openDetail(page);
  const links = page.getByTestId("tx-detail-links");
  const rows = await links.locator(":scope > li > .tx-detail-link").evaluateAll((list) =>
    list.map((el) => {
      const s = getComputedStyle(el);
      return { h: el.getBoundingClientRect().height, size: s.fontSize, weight: s.fontWeight, color: s.color };
    }),
  );
  expect(rows.length).toBeGreaterThanOrEqual(2);
  for (const r of rows) expect(r).toEqual({ ...rows[0], h: expect.closeTo(rows[0].h, 0) });
  await expect(links.getByTestId("tx-detail-technical")).toBeVisible();
});

test("D-16: with nothing to show, the filters' bright button is Done, not a recommendation", async ({ page }) => {
  await openPhone(page);
  await openActivity(page);
  await page.getByTestId("tx-search").fill("xyzabc999");
  await expect(page.getByTestId("tx-empty")).toBeVisible();
  await page.getByTestId("tx-filter-open").tap();
  await expect(page.getByTestId("tx-filter-done")).toHaveText("Done");
  await page.getByTestId("tx-filter-done").tap();
  await expect(page.getByTestId("tx-filter-sheet")).toHaveCount(0);
});

test("a focused control that goes disabled leaves focus on its own sheet, never a covered one; Escape closes the top sheet", async ({ page }) => {
  await openPhone(page);
  await openDetail(page);
  await page.getByTestId("tx-detail-technical").tap();
  const top = page.getByTestId("tx-detail-technical-sheet");
  await top.waitFor();
  await settle(page);
  const button = top.locator(".copy-button").first();
  await button.focus();
  await expect(button).toBeFocused();
  await button.evaluate((el) => ((el as HTMLButtonElement).disabled = true));
  // WebKit takes focus off a disabled control only when it draws, which nothing on this still page makes it do.
  const focused = () =>
    page.evaluate(async () => {
      await new Promise(requestAnimationFrame);
      return (document.activeElement as HTMLElement | null)?.dataset.testid ?? document.activeElement?.tagName;
    });
  await expect.poll(focused).toBe("tx-detail-technical-sheet");
  // A hardware keyboard's Escape closes the sheet on top, and only it.
  await page.keyboard.press("Escape");
  await expect(top).toHaveCount(0);
  await expect(page.getByTestId("tx-detail")).toBeVisible();
});
