import { expect, test, type Locator, type Page } from "./base";
import { CHECKOUT_KINDS, expectCheckoutUnit, UNIT_NAMES, type CheckoutKind, type Unit } from "../giftCheckoutUnit";
import { stubMapTiles } from "../helpers";
import { groupedRows, expectGroupedRows } from "./listGeometry";
import { boxes, boxOf, expectOneBaseline, expectOneEdge, expectSameBox, expectTapRoom } from "./layoutChecks";
import { amountRowBoxes, expectAmountInTrack, expectSameAmountFrame } from "./moneyGeometry";
import { onePlainCoin } from "./fixtureCoins";
import { enableCoinJoin, fromMore, giftSignInOnPhone, openGiftOnPhone, openPhone, settle, tab } from "./phone";
import { EXPLORE_ROW, expectRowsCentred, rowCentres } from "./rowGeometry";

// The design audit's measurements for Spend & buy, gift cards, Swap and CoinJoin on a phone, each
// the entry's own: edges that are one, boxes that keep still between states, taps of a phone's
// size, figures read whole. Ids are the audit's (B-NN).

const os = () => (test.info().project.name.startsWith("android") ? "android" : "ios");

// No test here may see a ResizeObserver loop error: from the console, as a page error, or as the window's
// "error" event (reported through a binding, so it is heard across reloads).
const RESIZE_LOOP = /ResizeObserver loop/;
const resizeLoops = new WeakMap<Page, string[]>();
test.beforeEach(async ({ page }) => {
  const seen: string[] = [];
  resizeLoops.set(page, seen);
  page.on("console", (m) => {
    if (RESIZE_LOOP.test(m.text())) seen.push(`console: ${m.text()}`);
  });
  page.on("pageerror", (e) => {
    if (RESIZE_LOOP.test(e.message)) seen.push(`pageerror: ${e.message}`);
  });
  await page.exposeBinding("__dwResizeLoop", (_source, message: string) => {
    seen.push(`window error: ${message}`);
  });
  await page.addInitScript(() => {
    window.addEventListener(
      "error",
      (e) => {
        if (/ResizeObserver loop/.test(e.message)) (window as unknown as { __dwResizeLoop: (m: string) => void }).__dwResizeLoop(e.message);
      },
      true,
    );
  });
});
test.afterEach(async ({ page }) => {
  await page.waitForTimeout(50).catch(() => undefined);
  expect(resizeLoops.get(page), "no ResizeObserver loop error").toEqual([]);
});

test("the ResizeObserver loop guard hears a forced loop", async ({ page }) => {
  test.slow(); // a WebKit just started may draw no frame for many seconds, and no observer runs without one
  await openPhone(page, "funded", "light", "", os());
  await page.evaluate(() => {
    const box = document.createElement("div");
    box.style.width = "10px";
    document.body.append(box);
    let n = 0;
    new ResizeObserver(() => {
      if (n++ < 3) box.style.width = `${10 + n}px`;
    }).observe(box);
  });
  const seen = resizeLoops.get(page)!;
  await expect.poll(() => seen.join(" | "), { message: "heard as the window's error event", timeout: 60_000 }).toContain("window error: ");
  // These were forced: the check after the test gets a list of its own, which none that comes late is added to.
  resizeLoops.set(page, []);
});

async function phone(page: Page, scenario = "funded", extra = "&network=mainnet") {
  await stubMapTiles(page);
  await openPhone(page, scenario, "light", extra, os());
}

/** A money-sheet tile's screen: Stores, ATMs or Buy Dash. */
async function tile(page: Page, id: "stores" | "atms" | "buy") {
  await page.getByTestId("tab-money").tap();
  await page.getByTestId(`money-${id}`).tap();
  await page.getByTestId("page-explore").waitFor();
  await settle(page);
}

async function storesAll(page: Page, extra = "&network=mainnet") {
  await phone(page, "funded", extra);
  await tile(page, "stores");
  await page.getByTestId("explore-scope-all").tap();
  await expect(page.locator('[data-testid="explore-merchant-row"][data-gift-key]').first()).toBeVisible();
  await settle(page);
}

async function newYork(page: Page) {
  await page.getByTestId("explore-location").tap();
  await page.getByTestId("explore-place-input").fill("New");
  await page.getByTestId("explore-place-results").getByRole("button", { name: "New York, New York" }).tap();
  await expect(page.getByTestId("explore-merchant-row").first()).toBeVisible();
}

/** The map drawn: its markers placed and its credit's ⓘ shown. */
async function mapDrawn(page: Page) {
  await expect.poll(() => page.locator(".explore-map .maplibregl-marker").count(), { timeout: 15_000 }).toBeGreaterThan(2);
  await expect(page.locator(".explore-map .maplibregl-ctrl-attrib > summary.maplibregl-ctrl-attrib-button")).toBeVisible();
  await settle(page);
}

/** Hudson Market's $25 PiggyCards card, paid and delivered; `long`, its number is 34 digits. */
async function piggyCard(page: Page, long = false) {
  await phone(page);
  await piggyCardFromHere(page, long);
}

/** Hudson Market's card, as `piggyCard`, on a phone already open. */
async function piggyCardFromHere(page: Page, long = false) {
  if (long) await page.evaluate(() => void (window.__dwFixture!.world.giftCardLongCode = true));
  await fromMore(page, "settings-advanced");
  await page.getByTestId("settings-gift-cards-piggycards").check();
  await page.getByTestId("compact-back").tap();
  await fromMore(page, "explore-spend");
  await giftSignInOnPhone(page);
  await openGiftOnPhone(page, "hudson market");
  await page.getByTestId("gift-amount-2500").tap();
  await page.getByTestId("gift-quote-submit").tap();
  await page.getByRole("button", { name: "Continue to Pay" }).tap();
  await page.getByTestId("pay-confirm").waitFor();
  const passphrase = page.getByTestId("pay-confirm-passphrase");
  if (await passphrase.isVisible()) await passphrase.fill("demo");
  await page.getByTestId("pay-confirm-send").tap();
  await page.getByTestId("gift-redeem").waitFor();
  await settle(page);
}

// ------------------------------------------------------------------ Stores, ATMs, Buy Dash

// The merchant a card is bought from is named whole on screen: in the top bar when it fits there, else
// also on the card under it; once when it fits.
for (const name of ["Midtown Dental Studio", "Barnes & Noble Booksellers", "Dave & Buster's Entertainment", "Corner Roast Coffee"])
  for (const [width, height] of [[360, 740], [390, 844]] as const)
    for (const textScale of ["1", "1.3"])
      test(`B-58: buying from "${name}" names it whole on screen (${width} wide, text size ${textScale})`, async ({ page }) => {
        await page.setViewportSize({ width, height });
        await phone(page, "funded", `&network=mainnet&textScale=${textScale}`);
        await page.evaluate((name) => void (window.__dwFixture!.world.ctxMerchantNames = { "ctx-2": name }), name);
        await fromMore(page, "settings-advanced");
        await page.getByTestId("settings-gift-cards-ctx").check();
        await page.getByTestId("compact-back").tap();
        await fromMore(page, "explore-spend");
        await page.getByTestId("explore-scope-all").tap();
        // The gift card's row (a directory merchant may share the name).
        await page.locator('[data-testid="explore-merchant-row"][data-gift-key]').filter({ hasText: name }).first().tap();
        const pane = page.getByTestId("gift-purchase-pane");
        const buy = page.getByTestId("explore-merchant-sheet").getByTestId("explore-buy-gift-card");
        await expect(pane.or(buy)).toBeVisible();
        if (!(await pane.isVisible())) await buy.tap();
        await expect(pane).toBeVisible();
        await expect(page.getByTestId("compact-title")).toHaveText(name);
        await settle(page);
        const shown = await page.evaluate(() => {
          const whole = (e: HTMLElement | null) => {
            if (!e) return null;
            const r = e.getBoundingClientRect();
            if (r.width === 0 || getComputedStyle(e).display === "none" || getComputedStyle(e).visibility === "hidden") return null;
            return { text: e.textContent, whole: e.scrollWidth <= e.clientWidth && e.scrollHeight <= e.clientHeight + 1 };
          };
          return { bar: whole(document.querySelector('[data-testid="compact-title"]')), card: whole(document.querySelector('[data-testid="gift-purchase-pane"] .gift-detail-title-group > h2')) };
        });
        // The decision agrees with what the bar draws: the card shows the name exactly when the bar cuts it.
        const agrees = await page.evaluate(() => {
          const bar = document.querySelector<HTMLElement>('[data-testid="compact-title"]')!;
          return { drawnCut: bar.scrollWidth > bar.clientWidth, marked: document.querySelector(".explore-buying.is-name-cut") !== null };
        });
        expect(agrees.marked, `the card shows the name exactly when the bar cuts it: ${JSON.stringify(agrees)}`).toBe(agrees.drawnCut);
        const named = [shown.bar, shown.card].filter((n) => n?.text === name && n.whole);
        expect(named.length, `a whole "${name}": ${JSON.stringify(shown)}`).toBeGreaterThan(0);
        if (shown.bar?.whole) expect(shown.card, "the top bar names it whole: the card does not again").toBeNull();
        if (name === "Corner Roast Coffee" && width === 390 && textScale === "1") expect(shown.bar?.whole, "a short name fits the top bar").toBe(true);
      });

for (const [width, height, textScale] of [[360, 740, "1.3"], [390, 844, "1"]] as const)
  test(`B-76: the place the list is near stays whole beside its count; the count gives way first (${width} wide, text size ${textScale})`, async ({ page }) => {
    await page.setViewportSize({ width, height });
    await phone(page, "funded", `&network=mainnet&textScale=${textScale}`);
    await tile(page, "stores");
    await newYork(page);
    await settle(page);
    const bar = page.getByTestId("explore-location");
    await expect(bar.locator(".explore-location-text")).toHaveText("New York, New York");
    const text = await bar.locator(".explore-location-text").evaluate((e) => ({ scroll: e.scrollWidth, room: e.clientWidth }));
    expect(text.scroll, "New York, New York whole").toBeLessThanOrEqual(text.room);
    const fits = await bar.evaluate((b) => b.scrollWidth <= b.clientWidth);
    expect(fits, "the bar's own line holds it").toBe(true);
  });

for (const textScale of ["1", "1.3"])
  test(`B-11, B-76: every Stores row ends in its chevron at one x, the star before it, the units centred (text size ${textScale})`, async ({ page }) => {
    await storesAll(page, `&network=mainnet&textScale=${textScale}`);
    // The place's label stays whole; at large text the count gives way first.
    const where = await page.getByTestId("explore-location").locator(".explore-location-text").evaluate((e) => ({ cut: e.scrollWidth > e.clientWidth + 0.5 }));
    expect(where.cut, "the location label is not cut").toBe(false);
    const list = page.getByTestId("explore-merchants");
    expectOneEdge(await boxes(list.locator(".explore-row .explore-chevron")), "right", "chevrons");
    const pairs = await list.locator(".explore-row-item.has-star").evaluateAll((items) =>
      items.map((li) => ({ star: li.querySelector(".gift-star")!.getBoundingClientRect().right, chevron: li.querySelector(".explore-chevron")!.getBoundingClientRect().left })),
    );
    expect(pairs.length).toBeGreaterThan(0);
    for (const p of pairs) expect(p.star, "star before its chevron").toBeLessThanOrEqual(p.chevron + 0.5);
    expectRowsCentred(await rowCentres(list, '[data-testid="explore-merchant-row"]', EXPLORE_ROW));
    // A name takes two lines before it is cut.
    const cut = await list.locator(".explore-row-title").evaluateAll((titles) =>
      titles.filter((t) => t.scrollHeight > t.clientHeight + 1 && t.clientHeight < 2.5 * parseFloat(getComputedStyle(t).lineHeight)).map((t) => t.textContent),
    );
    expect(cut, "names cut on one line").toEqual([]);
  });

test("B-58: each tile opens its own screen titled by its name", async ({ page }) => {
  await phone(page);
  for (const [id, title] of [["stores", "Stores"], ["atms", "ATMs"], ["buy", "Buy Dash"]] as const) {
    await tile(page, id);
    await expect(page.getByTestId("compact-title")).toHaveText(title);
    await expect(page.getByTestId("explore-tabs")).toBeHidden();
    await expect(page.locator(".page-explore .segmented")).toHaveCount(id === "buy" ? 0 : 1);
    if (id === "atms") await expect(page.getByTestId("explore-atm-filter").getByRole("button")).toHaveText(["All", "Buy", "Sell"]);
    await page.getByTestId("compact-back").tap();
  }
});

test("B-58: More's Spend & buy lists the same four as the money sheet; back returns there", async ({ page }) => {
  await phone(page);
  await page.getByTestId("tab-money").tap();
  const money = await page.getByTestId("money-products").locator(".money-product-title").allTextContents();
  await page.getByTestId("money-sheet").locator(".sheet-close").tap();
  await tab(page, "more");
  await page.getByTestId("more-explore").tap();
  await expect(page.getByTestId("compact-title")).toHaveText("Spend & buy");
  const list = page.getByTestId("more-list-spend");
  expect(await list.locator(".more-row-title").allTextContents()).toEqual(money);
  expectGroupedRows(await groupedRows(list));
  await page.getByTestId("more-explore-atms").tap();
  await expect(page.getByTestId("compact-title")).toHaveText("ATMs");
  await page.getByTestId("compact-back").tap();
  await expect(page.getByTestId("more-list-spend")).toBeVisible();
});

test("B-58: Buy Dash's Find ATMs opens ATMs over it: back is Buy Dash", async ({ page }) => {
  await phone(page);
  await tab(page, "more");
  await page.getByTestId("more-explore").tap();
  await page.getByTestId("more-explore-buy").tap();
  await page.getByTestId("explore-buy-atms-open").tap();
  await expect(page.getByTestId("compact-title")).toHaveText("ATMs");
  await page.getByTestId("compact-back").tap();
  await expect(page.getByTestId("compact-title")).toHaveText("Buy Dash");
});

test("B-56, B-57: Buy Dash is titled groups of rows, each title above its card at the rows' inset; no Swap inside it", async ({ page }) => {
  await phone(page);
  await tile(page, "buy");
  await expect(page.getByTestId("explore-buy-swap")).toHaveCount(0);
  const groups = await page.locator(".explore-buy-group").evaluateAll((els) =>
    els.map((g) => {
      const title = g.querySelector(".explore-section-title")!;
      const card = g.querySelector(".explore-list")!.getBoundingClientRect();
      const tb = title.getBoundingClientRect();
      return { above: card.top - tb.bottom, inset: tb.left + parseFloat(getComputedStyle(title).paddingInlineStart) - card.left, size: parseFloat(getComputedStyle(title).fontSize) };
    }),
  );
  expect(groups.length).toBe(2);
  for (const g of groups) {
    expect(g.above, "title above its card").toBeGreaterThanOrEqual(0);
    expect(Math.abs(g.inset - 16), "title at the rows' inset").toBeLessThanOrEqual(1);
    expect(g.size).toBe(groups[0].size);
  }
  // Every provider's logo is a tile with the same edge as the others (Topper's too).
  const edges = await page.locator(".explore-buy .explore-logo").evaluateAll((els) => els.map((e) => `${getComputedStyle(e).borderTopWidth} ${getComputedStyle(e).borderTopColor}`));
  expect(new Set(edges).size).toBe(1);
});

test("B-59, B-82: no Dash merchant row repeats a Dash chip; every logo tile, picture or monogram, has the one edge", async ({ page }) => {
  await storesAll(page);
  await expect(page.getByTestId("explore-merchants")).not.toContainText("Dash accepted");
  const edges = await page.locator('[data-testid="explore-merchant-row"] > :first-child').evaluateAll((els) => els.map((e) => `${getComputedStyle(e).borderTopWidth} ${getComputedStyle(e).borderTopStyle} ${getComputedStyle(e).borderTopColor}`));
  expect(edges.length).toBeGreaterThan(3);
  expect(new Set(edges).size, edges.join(" | ")).toBe(1);
  expect(edges[0]).not.toMatch(/^0px/);
});

test("B-59: a machine that buys Dash wears a colour of its own, not the gift card's", async ({ page }) => {
  await storesAll(page);
  const colour = (selector: string) => page.locator(selector).first().evaluate((e) => `${getComputedStyle(e).color} ${getComputedStyle(e).backgroundColor}`);
  const gift = await colour(".explore-badge.is-gift");
  await page.getByTestId("compact-back").tap();
  await tile(page, "atms");
  await expect(page.locator(".explore-badge.is-sell").first()).toBeVisible();
  expect(await colour(".explore-badge.is-sell")).not.toBe(gift);
});

test("B-60, B-61, B-83: Where are you? keeps its chevron at the row's end; the empty card repeats no button; a search for nothing counts nothing; the footer starts at the cards' edge", async ({ page }) => {
  await phone(page);
  await tile(page, "stores");
  const chevron = page.getByTestId("explore-location").locator(".explore-chevron");
  const empty = await boxOf(chevron);
  await expect(page.getByTestId("explore-need-place").getByRole("button")).toHaveCount(0);
  await page.getByTestId("explore-scope-all").tap();
  await expect(page.getByTestId("explore-location-count")).toBeVisible();
  await settle(page);
  expectSameBox(empty, await boxOf(chevron), "the location row's chevron");
  const card = await boxOf(page.getByTestId("explore-merchants"));
  const footer = await page.getByTestId("explore-footer").evaluate((f) => f.getBoundingClientRect().left + parseFloat(getComputedStyle(f).paddingInlineStart));
  expect(Math.abs(footer - card.left), "footer text at the cards' edge").toBeLessThanOrEqual(1);
  await page.getByTestId("explore-search").fill("zzzzqq");
  await expect(page.getByTestId("explore-empty")).toHaveText("No merchants match “zzzzqq”.");
  await expect(page.getByTestId("explore-empty").getByRole("heading")).toHaveCount(0);
  await expect(page.getByTestId("explore-location-count")).toHaveCount(0);
});

test("B-62, B-85, B-84: one place's directions and call show once, in slots centred as a group; an ATM's address is the same place row; the map's credit is clear of its ⓘ", async ({ page }) => {
  await phone(page);
  await tile(page, "stores");
  await newYork(page);
  const credit = page.getByTestId("explore-map").locator(".maplibregl-ctrl-attrib");
  await expect(credit.locator(".maplibregl-ctrl-attrib-button")).toBeVisible();
  const c = await credit.evaluate((a) => {
    const text = a.querySelector(".maplibregl-ctrl-attrib-inner")!.getBoundingClientRect();
    const button = a.querySelector(".maplibregl-ctrl-attrib-button")!;
    const look = getComputedStyle(button);
    const glyph = getComputedStyle(button, "::after");
    return {
      gap: button.getBoundingClientRect().left - text.right,
      chevron: getComputedStyle(button, "::before").maskImage ?? "",
      picture: look.backgroundImage,
      buttonMask: look.maskImage || look.webkitMaskImage || "none",
      ink: glyph.backgroundColor,
      glyphMask: glyph.maskImage || glyph.webkitMaskImage || "",
      text: getComputedStyle(a).color,
    };
  });
  expect(c.gap, "credit text clear of its ⓘ").toBeGreaterThanOrEqual(0);
  expect(c.chevron).not.toContain("svg");
  // B2-46: the ⓘ is the chip's text colour, not MapLibre's black disc, drawn beside the button so
  // the button is unmasked and keeps its focus ring.
  expect(c.picture).toBe("none");
  expect(c.buttonMask).toBe("none");
  expect(c.glyphMask).toContain("svg");
  expect(c.ink).toBe(c.text);
  // Its keyboard focus is the app's ring (an outline, kept in forced colours), not only MapLibre's glow.
  for (const forced of ["none", "active"] as const) {
    await page.emulateMedia({ forcedColors: forced });
    const toggle = credit.locator(".maplibregl-ctrl-attrib-button");
    // Keyboard focus, back and forth by Tab; on a loaded machine the map may take a key first, so again until it lands.
    await expect(async () => {
      await toggle.focus();
      await page.keyboard.press("Shift+Tab");
      await page.keyboard.press("Tab");
      expect(await toggle.evaluate((b) => b.matches(":focus-visible"))).toBe(true);
    }).toPass({ timeout: 10_000 });
    const ring = await toggle.evaluate((b) => ({ style: getComputedStyle(b).outlineStyle, width: parseFloat(getComputedStyle(b).outlineWidth) }));
    expect(ring, `focus ring, forced colours ${forced}`).toEqual({ style: "solid", width: 2 });
  }
  await page.emulateMedia({ forcedColors: "none" });
  await page.getByTestId("explore-merchant-row").first().tap();
  const sheet = page.getByTestId("explore-merchant-sheet");
  await expect(sheet.getByTestId("explore-locations").locator(".explore-location-row")).toHaveCount(1);
  await settle(page);
  await expect(sheet.getByTestId("explore-detail-actions")).toBeVisible();
  await expect(sheet.locator(".explore-location-row .explore-row-actions")).toHaveCount(0);
  const slots = await boxes(sheet.getByTestId("explore-detail-actions").locator(".explore-round-action"));
  const widths = slots.map((s) => s.width);
  expect(Math.max(...widths) - Math.min(...widths), "slots of one width").toBeLessThanOrEqual(1);
  const group = { left: Math.min(...slots.map((s) => s.left)), right: Math.max(...slots.map((s) => s.right)) };
  const body = await boxOf(sheet);
  expect(Math.abs((group.left + group.right) / 2 - (body.left + body.right) / 2), "actions centred as a group").toBeLessThanOrEqual(1);
  await sheet.locator(".sheet-close").tap();
  await page.getByTestId("compact-back").tap();
  await tile(page, "atms");
  await page.getByTestId("explore-atm-row").first().tap();
  await expect(page.getByTestId("explore-atm-sheet").getByTestId("explore-atm-place").locator(".explore-location-row")).toHaveCount(1);
});

test("B-62: with several places, each place's Directions and Call say which place they act on: its address and how far, as its row reads", async ({ page }) => {
  await phone(page);
  await tile(page, "stores");
  await newYork(page);
  await page.getByTestId("explore-merchant-row").filter({ hasText: "Slice of Liberty" }).first().tap();
  const rows = page.getByTestId("explore-merchant-sheet").getByTestId("explore-locations").locator(".explore-location-row");
  await expect(rows.first()).toBeVisible();
  const count = await rows.count();
  expect(count, "a merchant with several places").toBeGreaterThan(1);
  const seen: string[] = [];
  for (let i = 0; i < count; i++) {
    const row = rows.nth(i);
    const address = [await row.locator(".explore-location-address").innerText(), await row.locator(".explore-row-distance").innerText()].join(" ").replace(/\s+/g, " ").trim();
    const actions = row.locator(".explore-round-action");
    expect(await actions.count(), `place ${i + 1} has its own actions`).toBeGreaterThan(0);
    for (const action of await actions.all()) await expect(action).toHaveAccessibleDescription(address);
    seen.push(address);
  }
  expect(new Set(seen).size, "no two places described alike").toBe(count);
});

/** `expectTapRoom`, failing when `controls` match nothing on screen (a check of nothing passes). */
async function expectTapRoomOn(page: Page, controls: Locator, what: string) {
  await expect(controls.first(), `${what}: on screen`).toBeVisible();
  await expectTapRoom(page, controls, what);
}

/** Taps that land on a control matched by `selector` although they fall on another control or a word
 * beside it: the control's widened tap room reaching over its neighbours. Sampled every 2 px. */
const tapsStolen = (page: Page, selector: string) =>
  page.evaluate((selector) => {
    const found: string[] = [];
    if (!document.getElementById("dw-no-tap-room")) {
      const style = document.createElement("style");
      style.id = "dw-no-tap-room";
      style.textContent = ".dw-no-tap-room::before, .dw-no-tap-room::after { pointer-events: none !important; }";
      document.head.append(style);
    }
    const controls = [...document.querySelectorAll<HTMLElement>(selector)].filter((c) => c.getBoundingClientRect().width > 0);
    if (controls.length === 0) found.push(`no ${selector} on screen`);
    const interactive = "a, button, input, summary, select, textarea, [role=button], [tabindex]:not([tabindex='-1'])";
    const words = [...document.querySelectorAll<HTMLElement>("body *")].filter((e) => [...e.childNodes].some((n) => n.nodeType === Node.TEXT_NODE && n.textContent!.trim() !== ""));
    // The map's own surface is no target a tap aims at beside a control; its pins are controls.
    const neighbours = [...new Set([...document.querySelectorAll<HTMLElement>(interactive), ...words])].filter((e) => !e.matches(".maplibregl-canvas"));
    const name = (e: Element) => `${e.tagName.toLowerCase()}${e.getAttribute("data-testid") ? `[${e.getAttribute("data-testid")}]` : ""}${e.className && typeof e.className === "string" ? `.${e.className.split(" ")[0]}` : ""} "${(e.textContent ?? "").trim().slice(0, 24)}"`;
    for (const c of controls) {
      const own = c.getBoundingClientRect();
      for (const n of neighbours) {
        if (n === c || n.contains(c) || c.contains(n) || n.closest("[aria-hidden=true]")) continue;
        const r = n.getBoundingClientRect();
        if (r.width === 0 || r.height === 0 || r.right < own.left - 30 || r.left > own.right + 30 || r.bottom < own.top - 30 || r.top > own.bottom + 30) continue;
        let stolen = 0;
        for (let x = r.left + 1; x < r.right - 1; x += 2)
          for (let y = r.top + 1; y < r.bottom - 1; y += 2) {
            if (x >= own.left && x <= own.right && y >= own.top && y <= own.bottom) continue;
            const hit = document.elementFromPoint(x, y);
            if (!hit || !c.contains(hit)) continue;
            // Without its widened room, would this tap have reached the neighbour?
            c.classList.add("dw-no-tap-room");
            const bare = document.elementFromPoint(x, y);
            c.classList.remove("dw-no-tap-room");
            if (bare && n.contains(bare)) stolen++;
          }
        if (stolen > 0) found.push(`${name(c)} takes ${stolen} taps of ${name(n)}`);
      }
    }
    return found;
  }, selector);

for (const [width, height, textScale] of [[360, 740, "1.3"], [390, 844, "1"]] as const)
  test(`B-74: a control's widened tap room never takes a tap from a control or word beside it (${width} wide, text size ${textScale})`, async ({ page }) => {
    // It hit-tests every pixel round each control, over a drawn map: near 30 s on a busy machine.
    test.slow();
    await page.setViewportSize({ width, height });
    await phone(page, "funded", `&network=mainnet&textScale=${textScale}`);
    await tile(page, "stores");
    await newYork(page);
    await mapDrawn(page);
    expect(await tapsStolen(page, ".explore-scope > .segment"), "Stores' scope").toEqual([]);
    expect(await tapsStolen(page, ".explore-map .maplibregl-ctrl-attrib > summary.maplibregl-ctrl-attrib-button"), "the map credit's ⓘ").toEqual([]);
    await page.getByTestId("explore-merchant-row").filter({ hasText: "Slice of Liberty" }).first().tap();
    await page.getByTestId("explore-merchant-sheet").getByTestId("explore-locations").waitFor();
    await settle(page);
    expect(await tapsStolen(page, ".explore-location-row .explore-round-action"), "a place's actions").toEqual([]);
    await page.getByTestId("explore-merchant-sheet").locator(".sheet-close").tap();
    await page.getByTestId("compact-back").tap();
    await page.getByTestId("tab-money").tap();
    await page.getByTestId("money-swap").tap();
    await page.getByTestId("dex-start-sell").tap();
    await page.locator(".page-swap .segmented > .segment").first().waitFor();
    await settle(page);
    expect(await tapsStolen(page, ".page-swap .segmented > .segment"), "Swap's segments").toEqual([]);
  });

for (const textScale of ["1", "1.3"])
  test(`B-74: a paid card's copy icons, widened to a tap, never take a tap from the number, PIN or row beside them (text size ${textScale})`, async ({ page }) => {
    await page.setViewportSize({ width: 360, height: 740 });
    await stubMapTiles(page);
    await openPhone(page, "funded", "light", `&network=mainnet&textScale=${textScale}`, os());
    await piggyCardFromHere(page);
    expect(await tapsStolen(page, ".gift-redeem-row .copy-button"), "the card's copy icons").toEqual([]);
    await page.getByTestId("gift-order-details").tap();
    await page.getByTestId("gift-order-details-sheet").waitFor();
    await settle(page);
    expect(await tapsStolen(page, ".gift-order-details-body .copy-button"), "Details' copy icons").toEqual([]);
  });

test("B-85: every map pin sits on the point the map projects its place to", async ({ page }) => {
  await phone(page);
  await tile(page, "stores");
  await newYork(page);
  await mapDrawn(page);
  // MapLibre places each marker at the map's origin and moves it by its projected point: the marker's
  // centre is that point, measured from the map's own box.
  const off = await page.locator(".explore-map .maplibregl-marker").evaluateAll((els) =>
    els.map((el) => {
      const moves = [...(el as HTMLElement).style.transform.matchAll(/translate\((-?[\d.]+)px,\s*(-?[\d.]+)px\)/g)];
      const [, x, y] = moves[moves.length - 1];
      const box = el.getBoundingClientRect();
      const map = el.parentElement!.getBoundingClientRect();
      return { label: el.getAttribute("aria-label") ?? el.textContent, dx: box.left + box.width / 2 - (map.left + Number(x)), dy: box.top + box.height / 2 - (map.top + Number(y)) };
    }),
  );
  expect(off.length).toBeGreaterThan(2);
  for (const o of off) expect(Math.hypot(o.dx, o.dy), `${o.label}: ${JSON.stringify(o)}`).toBeLessThanOrEqual(1.5);
});

for (const [width, height] of [[360, 740], [390, 844]] as const)
  for (const textScale of ["1", "1.3"])
    test(`B2-09: Swap ▸ Buy shows an 18-decimal amount whole beside its unit (${width} wide, text size ${textScale})`, async ({ page }) => {
      await page.setViewportSize({ width, height });
      await openPhone(page, "funded", "light", `&network=mainnet&textScale=${textScale}`, os());
      await fromMore(page, "swap");
      await page.getByTestId("dex-start-buy").tap();
      await page.getByTestId("dex-asset-fold").tap();
      const sheet = page.getByTestId("dex-asset-fold-sheet");
      await sheet.getByLabel("Search coins").fill("eth");
      await sheet.getByTestId("dex-asset-ETH.ETH").tap();
      const field = page.getByTestId("dex-buy-amount");
      await field.tap();
      await page.getByTestId("amount-keypad").waitFor();
      for (const k of "0.123456789012345678") await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
      await expect(field).toHaveValue("0.123456789012345678");
      await settle(page);
      const whole = () => field.evaluate((el: HTMLInputElement) => ({ field: el.scrollWidth <= el.clientWidth, sizer: el.parentElement!.scrollWidth <= el.parentElement!.clientWidth + 0.5 }));
      expect(await whole(), "while typed").toEqual({ field: true, sizer: true });
      await page.getByTestId("compact-title").tap();
      await settle(page);
      expect(await whole(), "once the field lets go").toEqual({ field: true, sizer: true });
    });

for (const textScale of ["1", "1.3"])
  test(`B-87: a provider's long field label wraps in its column; the card's values keep their room (text size ${textScale})`, async ({ page }) => {
    await page.setViewportSize({ width: 360, height: 740 });
    await stubMapTiles(page);
    await openPhone(page, "funded", "light", `&network=mainnet&textScale=${textScale}`, os());
    await page.evaluate(() => void (window.__dwFixture!.world.giftCardExtras = [{ label: "Redeem page challenge answer for online orders", value: "FIXTURE-42" }]));
    await piggyCardFromHere(page);
    const rows = page.locator(".gift-redeem-rows");
    await expect(page.getByTestId("gift-extra-field")).toBeVisible();
    const m = await rows.evaluate((g) => {
      const w = g.getBoundingClientRect().width;
      return {
        labels: [...g.querySelectorAll(".gift-redeem-label")].map((l) => l.getBoundingClientRect().width / w),
        values: [...g.querySelectorAll(".gift-redeem-row .copy-value")].map((v) => {
          const text = v.querySelector(".mono")!;
          return { text: text.textContent, room: v.getBoundingClientRect().width / w, cut: text.scrollWidth > text.clientWidth + 1 };
        }),
      };
    });
    for (const l of m.labels) expect(l, "a label takes at most two fifths of the row").toBeLessThanOrEqual(0.41);
    for (const v of m.values) expect(v.room, `"${v.text}" keeps at least half the row`).toBeGreaterThanOrEqual(0.5);
    expect(m.values.filter((v) => v.cut), "no value cut").toEqual([]);
  });

test("B-60: Where are you? is one search sheet: the field, then Use my location as the list's first row; typing moves nothing", async ({ page }) => {
  await phone(page);
  await tile(page, "stores");
  await page.getByTestId("explore-location").tap();
  const sheet = page.getByTestId("explore-place-sheet");
  await sheet.waitFor();
  await settle(page);
  const field = await boxOf(sheet.getByTestId("explore-place-input"));
  const locate = await boxOf(sheet.getByTestId("explore-locate"));
  expect(locate.top, "Use my location under the field").toBeGreaterThan(field.bottom - 1);
  const before = await boxOf(sheet);
  await sheet.getByTestId("explore-place-input").fill("New");
  await expect(sheet.getByTestId("explore-place-results").getByRole("button").first()).toBeVisible();
  expectSameBox(before, await boxOf(sheet), "the sheet");
});

test("B-74: the scope segments, the search field, the map's credit and a place's small actions take a phone's tap", async ({ page }) => {
  await phone(page);
  await tile(page, "stores");
  await expectTapRoomOn(page, page.locator(".explore-scope > .segment"), "scope");
  await expectTapRoomOn(page, page.getByTestId("explore-search"), "search");
  await newYork(page);
  await mapDrawn(page);
  await expectTapRoomOn(page, page.locator(".explore-map .maplibregl-ctrl-attrib > summary.maplibregl-ctrl-attrib-button"), "the map credit's ⓘ");
  await page.getByTestId("explore-merchant-row").filter({ hasText: "Slice of Liberty" }).first().tap();
  await page.getByTestId("explore-merchant-sheet").getByTestId("explore-locations").waitFor();
  await settle(page);
  // The first two places: clear of the pinned Pay bar once scrolled to.
  await expectTapRoomOn(page, page.locator(".explore-location-row:nth-child(-n+2) .explore-round-action"), "a place's actions");
  await page.getByTestId("explore-merchant-sheet").locator(".sheet-close").tap();
  await page.getByTestId("compact-back").tap();
  await tile(page, "atms");
  await expectTapRoomOn(page, page.locator(".explore-scope > .segment"), "ATM kind");
  await page.getByTestId("compact-back").tap();
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-swap").tap();
  await page.getByTestId("dex-start-sell").tap();
  await settle(page);
  await expectTapRoomOn(page, page.locator(".page-swap .segmented > .segment"), "Swap's segments");
});

test("B-74: a paid card's copy icons take a phone's tap", async ({ page }) => {
  await piggyCard(page);
  await expectTapRoomOn(page, page.locator(".gift-redeem-row .copy-button"), "the card's copy icons");
  await page.getByTestId("gift-order-details").tap();
  await page.getByTestId("gift-order-details-sheet").waitFor();
  await settle(page);
  await expectTapRoomOn(page, page.locator(".gift-order-details-body .copy-button"), "Details' copy icons");
});

test("right to left, a store's Latin name reads in its own order as the sheet's title", async ({ page }) => {
  // On one line: a wrapped name could hide words that changed places.
  await storesAll(page, "&network=mainnet&lang=ar");
  await page.getByTestId("explore-merchant-row").filter({ hasText: "Bean & Barrel Coffee" }).first().tap();
  const title = page.getByTestId("explore-merchant-sheet").locator(".sheet-title");
  await expect(title).toHaveText("Bean & Barrel Coffee");
  const words = await title.evaluate((h) => {
    const walk = document.createTreeWalker(h, NodeFilter.SHOW_TEXT);
    const out: { word: string; left: number; top: number }[] = [];
    for (let n = walk.nextNode(); n; n = walk.nextNode())
      for (const m of n.textContent!.matchAll(/\w+/g)) {
        const range = document.createRange();
        range.setStart(n, m.index);
        range.setEnd(n, m.index + m[0].length);
        const r = range.getBoundingClientRect();
        out.push({ word: m[0], left: r.left, top: Math.round(r.top / 8) });
      }
    return out.sort((a, b) => a.top - b.top || a.left - b.left).map((w) => w.word);
  });
  expect(words).toEqual(["Bean", "Barrel", "Coffee"]);
  expect(new Set(await title.evaluate((h) => { const r = document.createRange(); r.selectNodeContents(h); return [...r.getClientRects()].map((x) => Math.round(x.top / 8)); })).size, "one line").toBe(1);
});

test("B-75: right to left, Stores' chevrons point to the row's end and a place's address reads in its own order", async ({ page }) => {
  await storesAll(page, "&network=mainnet&lang=ar");
  const flipped = await page.locator(".explore-row .explore-chevron").evaluateAll((els) => els.map((e) => new DOMMatrix(getComputedStyle(e).transform).a));
  expect(flipped.length).toBeGreaterThan(2);
  for (const a of flipped) expect(a).toBe(-1);
  await expect(page.locator(".explore-row-sub > bdi").first()).toBeAttached();
});

// ------------------------------------------------------------------ gift cards

test("B-64: the cashier view draws the bars as wide as the screen allows in whole device pixels, edge to edge of its sheet; the number and PIN one card on one baseline each", async ({ page }) => {
  await piggyCard(page);
  const card = await boxOf(page.getByTestId("gift-redeem-code").getByTestId("gift-barcode-bars"));
  await page.getByTestId("gift-redeem-code").tap();
  const sheet = page.getByTestId("gift-cashier-sheet");
  await sheet.getByTestId("gift-barcode-bars").waitFor();
  await settle(page);
  const m = await sheet.evaluate((s) => {
    const paper = s.querySelector(".gift-barcode-paper")!.getBoundingClientRect();
    const svg = s.querySelector<SVGSVGElement>('[data-testid="gift-barcode-bars"]')!;
    const modules = svg.viewBox.baseVal.width;
    const dpr = window.devicePixelRatio;
    const most = (Math.floor((paper.width * dpr) / modules) / dpr) * modules;
    return { sheet: s.getBoundingClientRect(), paper, bars: svg.getBoundingClientRect().width, most };
  });
  expect(Math.abs(m.paper.left - m.sheet.left), "paper from the sheet's edge").toBeLessThanOrEqual(1);
  expect(Math.abs(m.paper.right - m.sheet.right), "paper to the sheet's edge").toBeLessThanOrEqual(1);
  expect(Math.abs(m.bars - m.most), `bars ${m.bars}, the most whole pixels allow ${m.most}`).toBeLessThanOrEqual(0.5);
  // Never narrower than on the card; wider wherever the screen's width allows another whole pixel.
  expect(m.bars, "no narrower than on the card").toBeGreaterThanOrEqual(card.width - 0.5);
  expect(await sheet.locator(".gift-cashier-rows").count()).toBe(1);
  for (const id of ["gift-cashier-code", "gift-cashier-pin"]) await expectOneBaseline(sheet.getByTestId(id).locator("span"), sheet.getByTestId(id).locator("code"), id);
});

test("B-63: a card's values start at one x after one column of labels, a divider under every row and over Details", async ({ page }) => {
  await piggyCard(page);
  const redeem = page.getByTestId("gift-redeem");
  expectOneEdge(await boxes(redeem.locator(".gift-redeem-row .copy-value > .mono")), "left", "values");
  const details = await page.getByTestId("gift-order-details").evaluate((d) => {
    const prev = d.previousElementSibling!.querySelector(".gift-redeem-rows")!.lastElementChild!.getBoundingClientRect();
    return { gap: d.getBoundingClientRect().top - prev.bottom, border: getComputedStyle(d).borderTopWidth };
  });
  expect(details.border).not.toBe("0px");
  expect(Math.abs(details.gap), "Details continues the rows").toBeLessThanOrEqual(1);
});

test("a 34-digit card number is shown whole and wraps, on the card and to the cashier; never elided", async ({ page }) => {
  await piggyCard(page, true);
  const number = page.getByTestId("gift-redeem-number").locator(".copy-value > .mono");
  await expect(number).toHaveText("6006491234567890123456789012345678");
  const clipped = await number.evaluate((e) => e.scrollWidth > e.clientWidth + 1 || getComputedStyle(e).textOverflow === "ellipsis");
  expect(clipped).toBe(false);
  await page.getByTestId("gift-redeem-code").tap();
  const code = page.getByTestId("gift-cashier-code").locator("code");
  await expect(code).toHaveText("6006491234567890123456789012345678");
  expect(await code.evaluate((e) => e.scrollWidth <= e.clientWidth + 1)).toBe(true);
});

test("B-86, B-87: the card has no second close under the top bar's back; Details' Delete starts where Order ID does, one hairline between", async ({ page }) => {
  await piggyCard(page);
  await expect(page.locator(".gift-voucher-hero .gift-icon-close")).toBeHidden();
  await page.getByTestId("gift-order-details").tap();
  const sheet = page.getByTestId("gift-order-details-sheet");
  await sheet.waitFor();
  await settle(page);
  const id = await boxOf(sheet.getByTestId("gift-order-id").locator(".gift-redeem-label"));
  const del = await sheet.getByTestId("gift-order-delete").evaluate((b) => {
    const r = b.getBoundingClientRect();
    const range = document.createRange();
    range.selectNodeContents(b);
    return { text: range.getBoundingClientRect().left, height: r.height, border: getComputedStyle(b.closest(".gift-detail-footer")!).borderTopWidth };
  });
  expect(Math.abs(del.text - id.left), "Delete order's text at Order ID's x").toBeLessThanOrEqual(1);
  expect(del.border).toBe("0px");
  await expectTapRoomOn(page, sheet.locator(".copy-button"), "copy");
});

test("B-66, B-67, B-89: the purchase names the merchant once; its values are pills; its summary is rows of the card", async ({ page }) => {
  await phone(page);
  await fromMore(page, "settings-advanced");
  await page.getByTestId("settings-gift-cards-piggycards").check();
  await page.getByTestId("compact-back").tap();
  await fromMore(page, "explore-spend");
  await giftSignInOnPhone(page);
  await openGiftOnPhone(page, "hudson market");
  // B2-36: the saving chip reads the same, at one width, before and after a value is picked.
  const saving = page.getByTestId("gift-detail-discount");
  const savingBefore = { text: await saving.textContent(), box: await boxOf(saving) };
  await page.getByTestId("gift-amount-2500").tap();
  await settle(page);
  expect(await saving.textContent()).toBe(savingBefore.text);
  expectSameBox(savingBefore.box, await boxOf(saving), "the saving chip");
  const pane = page.getByTestId("gift-purchase-pane");
  await expect(pane.locator(".gift-detail-title-group > h2")).toBeHidden();
  const chip = await page.getByTestId("gift-fixed-chips").locator(".gift-chip-btn").first().evaluate((c) => ({ radius: parseFloat(getComputedStyle(c).borderTopLeftRadius), h: c.getBoundingClientRect().height, border: getComputedStyle(c).borderTopColor }));
  expect(chip.radius, "a pill").toBeGreaterThanOrEqual(chip.h / 2 - 1);
  const summary = await page.getByTestId("gift-summary").evaluate((s) => ({ bg: getComputedStyle(s).backgroundColor, border: getComputedStyle(s).borderTopWidth }));
  expect(summary).toEqual({ bg: "rgba(0, 0, 0, 0)", border: "0px" });
  // B-67: the total says its currency once.
  await expect(page.getByTestId("gift-summary")).not.toContainText("USD");
});

test("B-88: no cards says so once, under the title that names them; Accounts is a row", async ({ page }) => {
  await phone(page);
  await fromMore(page, "settings-advanced");
  await page.getByTestId("settings-gift-cards-piggycards").check();
  await page.getByTestId("compact-back").tap();
  await fromMore(page, "explore-spend");
  await page.getByTestId("explore-scope-all").tap();
  await page.getByTestId("explore-my-cards").tap();
  await expect(page.getByTestId("gift-orders-empty")).toHaveText("No gift cards yet");
  const row = page.getByTestId("gift-accounts-toggle");
  await expect(row).toHaveClass(/ph-item/);
  expectGroupedRows(await groupedRows(page.locator(".gift-accounts-group")));
});

// ------------------------------------------------------------------ Swap

test("B-55: Swap's landing is two rows of one group, no title repeating its button", async ({ page }) => {
  await phone(page);
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-swap").tap();
  const rows = page.getByTestId("dex-portal-rows");
  await expect(rows.getByTestId("dex-start-buy")).toHaveText("Buy Dash");
  await expect(rows.getByTestId("dex-start-sell")).toHaveText("Sell Dash");
  await expect(page.getByTestId("dex-portal").locator("h2")).toHaveCount(0);
  expectGroupedRows(await groupedRows(rows));
});

// ------------------------------------------------------------------ CoinJoin

async function coinJoin(page: Page, scenario = "funded") {
  await openPhone(page, scenario, "light", "&coinjoin=on", os());
  await fromMore(page, "coinJoin");
  await page.getByTestId("coinjoin-status").waitFor();
  await settle(page);
}

/** Mix's form, on CoinJoin's page or in Transfer ▸ To Mixing; returns what must stand still (the
 * page's card; the sheet's line slot, since the sheet's own top is the Transfer lane's). */
async function openMix(page: Page, place: "page" | "transfer") {
  if (place === "page") {
    await fromMore(page, "coinJoin");
    await page.getByTestId("coinjoin-status").waitFor();
    return page.getByTestId("coinjoin-mix-amount");
  }
  await tab(page, "home");
  await enableCoinJoin(page);
  await page.getByTestId("shortcut-transfer").tap();
  await page.getByTestId("transfer-from").waitFor();
  await page.getByTestId("transfer-to").tap();
  await page.getByTestId("transfer-picker-mixing").tap();
  return page.locator(".mix-amount-slot");
}

// CoinJoin's page only: Transfer's sheet draws Mix's form as main does (its own line, no held cell), box for box.
for (const place of ["page"] as const)
  for (const textScale of ["1", "1.3"])
    for (const wallet of ["funded", "odd"] as const)
      test(`B-24: Mix's line keeps its place empty, typed, at an 8-decimal cap and refused (${place}, ${wallet} wallet, text size ${textScale})`, async ({ page }) => {
        await openPhone(page, "funded", "light", `&coinjoin=on&textScale=${textScale}`, os());
        if (wallet === "odd") await onePlainCoin(page, 1_234_567_891);
        const still = await openMix(page, place);
        const field = page.getByTestId("mix-amount-amount");
        const line = page.getByTestId("mix-amount-line");
        // Screen readers hear the line alone: the sentence holding its place is hidden from them.
        expect(await page.locator(".mix-amount-sizer").evaluateAll((els) => els.map((e) => e.getAttribute("aria-hidden")))).toEqual(["true", "true"]);
        if (place === "page" && wallet === "odd") {
          // At rest the page states the most it can mix; the cap ("up to") is written to the duff.
          await expect(line).toHaveText("Mixes until 12.00 tDASH is mixed. Moves up to 12.34567891 tDASH into CoinJoin, plus fees.");
        }
        await field.tap();
        await settle(page);
        const measure = async () => (place === "page" ? boxOf(still) : { ...(await boxOf(still)), top: 0 });
        const empty = await measure();
        await page.keyboard.type("3");
        await expect(line).toHaveText(/^Mixes until 3\.00 tDASH is mixed\. Moves up to [\d.]+ tDASH into CoinJoin, plus fees\.$/);
        if (wallet === "odd") await expect(line).toContainText("Moves up to 12.34567891 tDASH");
        await settle(page);
        expectSameBox(empty, await measure(), "typed");
        await field.fill("5.25");
        await expect(line).toHaveClass(/form-problem/);
        await settle(page);
        expectSameBox(empty, await measure(), "refused");
      });

for (const [unit, name, typed, said] of [
  ["milliDash", "mtDASH", "3000", "3000.00 mtDASH"],
  ["duffs", "tduffs", "300000000", "300 000 000 tduffs"],
] as const)
  for (const textScale of ["1", "1.3"])
    test(`B2-09: in ${name} Mix's amount writes its unit, never the Dash glyph; the line states the figure typed in it; the row keeps its box (text size ${textScale})`, async ({ page }) => {
      await openPhone(page, "funded", "light", `&coinjoin=on&textScale=${textScale}`, os());
      await fromMore(page, "settings-advanced");
      await page.getByTestId("settings-unit-row").tap();
      await page.getByTestId(`settings-unit-${unit}`).tap();
      await page.getByTestId("compact-back").tap();
      await openMix(page, "page");
      const card = page.getByTestId("coinjoin-mix-amount");
      const mark = card.locator(".ph-amount-row .amount-unit");
      await expect(mark).toHaveText(name);
      await expect(mark.locator("svg")).toHaveCount(0);
      await settle(page);
      const empty = await amountRowBoxes(card);
      expectAmountInTrack(empty);
      await page.getByTestId("mix-amount-amount").tap();
      await page.keyboard.type(typed);
      // The figure the line states is the one typed, in the same unit: Mix starts from it.
      await expect(page.getByTestId("mix-amount-line")).toHaveText(new RegExp(`^Mixes until ${said.replace(/ /g, "[\\s\\u2009\\u202f]")} is mixed\\. `));
      await settle(page);
      const after = await amountRowBoxes(card);
      expectAmountInTrack(after);
      expectSameAmountFrame(empty, after);
    });

/** The amount field's text is whole: nothing scrolled out of the field or cut by its sizer. */
const wholeAmount = (page: Page) =>
  page.getByTestId("mix-amount-amount").evaluate((el: HTMLInputElement) => {
    const sizer = el.parentElement!;
    return { text: el.value || el.placeholder, field: el.scrollWidth <= el.clientWidth, sizer: sizer.scrollWidth <= sizer.clientWidth + 0.5 };
  });

for (const [unit, longest, largest] of [
  ["dash", "30.19698287", "21000000.00000000"],
  ["milliDash", "30196.98287", "21000000000.00000"],
  ["microDash", "30196982.87", "21000000000000.00"],
  ["duffs", "3019698287", "2100000000000000"],
] as const)
  for (const place of ["page", "transfer"] as const)
    for (const textScale of ["1", "1.3"])
      test(`B2-09: Mix's amount in ${unit}, its longest figure and its placeholder, is never cut by the written unit (${place}, text size ${textScale})`, async ({ page }) => {
        await openPhone(page, "funded", "light", `&coinjoin=on&textScale=${textScale}`, os());
        if (unit !== "dash") {
          await fromMore(page, "settings-advanced");
          await page.getByTestId("settings-unit-row").tap();
          await page.getByTestId(`settings-unit-${unit}`).tap();
          await page.getByTestId("compact-back").tap();
        }
        await openMix(page, place);
        // The form settled: its figures read (Max is there) and the sheet's motion over, twice in a row.
        await expect(page.getByTestId("mix-amount-max")).toBeVisible();
        await expect(page.getByTestId("mix-amount-line")).not.toHaveText(/Reading/);
        await settle(page);
        await settle(page);
        const rest = await wholeAmount(page);
        expect(rest, `placeholder "${rest.text}"`).toMatchObject({ field: true, sizer: true });
        await page.getByTestId("mix-amount-amount").tap();
        await page.keyboard.type(longest);
        await settle(page);
        const typed = await wholeAmount(page);
        expect(typed.text).toBe(longest);
        expect(typed, `typed "${typed.text}"`).toMatchObject({ field: true, sizer: true });
        // The largest amount the unit can write (all the Dash there will be), typed key by key: no frame
        // shows a digit cut.
        await page.getByTestId("mix-amount-amount").fill("");
        await page.evaluate(() => {
          const w = window as unknown as { __cut: string[]; __watch: boolean };
          w.__cut = [];
          w.__watch = true;
          const tick = () => {
            const el = document.querySelector<HTMLInputElement>('[data-testid="mix-amount-amount"]');
            const sizer = el?.parentElement;
            if (el && sizer && (el.scrollWidth > el.clientWidth || sizer.scrollWidth > sizer.clientWidth + 0.5)) w.__cut.push(el.value || el.placeholder);
            if (w.__watch) requestAnimationFrame(tick);
          };
          requestAnimationFrame(tick);
        });
        await page.keyboard.type(largest, { delay: 40 });
        await settle(page);
        const cut = await page.evaluate(() => {
          const w = window as unknown as { __cut: string[]; __watch: boolean };
          w.__watch = false;
          return w.__cut;
        });
        expect(cut, "frames with a cut digit").toEqual([]);
        const biggest = await wholeAmount(page);
        expect(biggest, `largest "${biggest.text}"`).toMatchObject({ text: largest, field: true, sizer: true });
        if (unit === "duffs") {
          // A refused figure (not whole Dash) stays whole too.
          await page.getByTestId("mix-amount-amount").fill("250000000");
          await expect(page.getByTestId("mix-amount-line")).toHaveClass(/form-problem/);
          await settle(page);
          const refused = await wholeAmount(page);
          expect(refused, `refused "${refused.text}"`).toMatchObject({ text: "250000000", field: true, sizer: true });
        }
      });

/** Logs, every frame from the page's start, the Mix cell's height and the line's text (once they exist). */
const logFrames = (page: Page) =>
  page.addInitScript(() => {
    const w = window as unknown as { __mixFrames: { h: number; text: string }[] };
    w.__mixFrames = [];
    const tick = () => {
      const cell = document.querySelector(".mix-amount-slot");
      const line = document.querySelector('[data-testid="mix-amount-line"]');
      if (cell) w.__mixFrames.push({ h: Math.round(cell.getBoundingClientRect().height * 10) / 10, text: line?.textContent ?? "" });
      requestAnimationFrame(tick);
    };
    requestAnimationFrame(tick);
  });
const frames = (page: Page) => page.evaluate(() => (window as unknown as { __mixFrames: { h: number; text: string }[] }).__mixFrames.splice(0));

// CoinJoin's page only: Transfer's sheet draws Mix's form as main does (its own line, no held cell), box for box.
for (const place of ["page"] as const)
  for (const textScale of ["1", "1.3"])
    test(`B-24: Mix's cell has its final height from its first frame, and the line never blanks between keys (${place}, text size ${textScale})`, async ({ page }) => {
      await logFrames(page);
      await openPhone(page, "funded", "light", `&coinjoin=on&textScale=${textScale}`, os());
      await openMix(page, place);
      await expect(page.getByTestId("mix-amount-line")).not.toHaveText(/Reading/);
      await settle(page);
      const first = await frames(page);
      expect(first.length, "frames logged").toBeGreaterThan(0);
      expect(new Set(first.map((f) => f.h)).size, `heights from the first frame: ${[...new Set(first.map((f) => f.h))].join(", ")}`).toBe(1);
      await page.getByTestId("mix-amount-amount").tap();
      for (const k of ["1", "2", "3"]) {
        await page.keyboard.type(k);
        await page.waitForTimeout(150);
      }
      await settle(page);
      const typing = await frames(page);
      expect(typing.filter((f) => f.text === "").length, "frames with an empty line while typing").toBe(0);
      expect(new Set(typing.map((f) => f.h)).size, "the cell's height while typing").toBe(1);
      expect(typing[0].h).toBe(first[0].h);
    });

test("B-24: while mixing, the line's cell keeps its room and says nothing", async ({ page }) => {
  await coinJoin(page);
  await page.getByTestId("coinjoin-explainer-open").tap();
  await page.getByTestId("coinjoin-explainer").locator(".sheet-close").tap();
  const cell = page.locator(".mix-amount-slot");
  await settle(page);
  const rest = await boxOf(cell);
  await page.getByTestId("mix-amount-start").tap();
  await expect(page.getByTestId("coinjoin-status")).toHaveAttribute("data-state", /^(starting|mixing)$/);
  await expect(page.getByTestId("mix-amount-line")).toHaveText("");
  await settle(page);
  expect((await boxOf(cell)).height).toBe(rest.height);
  expect(await cell.innerText()).toBe("");
});

test("B2-09: Mix's amount re-fits when its room narrows after it is drawn (Transfer, μDASH, text size 1.3)", async ({ page }) => {
  await page.setViewportSize({ width: 412, height: 800 });
  await openPhone(page, "funded", "light", "&coinjoin=on&textScale=1.3", os());
  await fromMore(page, "settings-advanced");
  await page.getByTestId("settings-unit-row").tap();
  await page.getByTestId("settings-unit-microDash").tap();
  await page.getByTestId("compact-back").tap();
  await openMix(page, "transfer");
  await expect(page.getByTestId("mix-amount-max")).toBeVisible();
  await settle(page);
  // The phone turns narrower with the form on screen: the placeholder and a typed figure stay whole, read
  // once two frames have been drawn at the new width (a headless engine may skip frames for a while).
  await page.setViewportSize({ width: 360, height: 740 });
  await settle(page);
  await page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))));
  const rest = await wholeAmount(page);
  expect(rest, `placeholder "${rest.text}" after the room narrowed`).toMatchObject({ field: true, sizer: true });
  await page.getByTestId("mix-amount-amount").tap();
  await page.keyboard.type("30196982.87");
  await settle(page);
  expect(await wholeAmount(page)).toMatchObject({ text: "30196982.87", field: true, sizer: true });
});

// In Transfer's sheet Mix's field is main's (no written unit, its box the figure's width): 30196982.8 in μDASH at text
// size 1.3 keeps main's size, 30 px, at 412, 360 and 375 wide and back at 412, whole each time.
test("B2-09: in Transfer's sheet Mix's amount keeps main's size as the room narrows and widens (Transfer, μDASH, text size 1.3)", async ({ page }) => {
  await page.setViewportSize({ width: 412, height: 800 });
  await openPhone(page, "funded", "light", "&coinjoin=on&textScale=1.3", os());
  await fromMore(page, "settings-advanced");
  await page.getByTestId("settings-unit-row").tap();
  await page.getByTestId("settings-unit-microDash").tap();
  await page.getByTestId("compact-back").tap();
  await openMix(page, "transfer");
  await expect(page.getByTestId("mix-amount-max")).toBeVisible();
  await page.getByTestId("mix-amount-amount").tap();
  await page.keyboard.type("30196982.8");
  const field = page.getByTestId("mix-amount-amount");
  await expect(field.locator("xpath=..").locator(".amount-unit")).toHaveCount(0);
  for (const [width, height] of [[412, 800], [360, 740], [375, 667], [412, 800]] as const) {
    await page.setViewportSize({ width, height });
    await settle(page);
    await settle(page);
    expect(await field.evaluate((el) => getComputedStyle(el).fontSize), `${width} wide: main's size`).toBe("30px");
    expect(await wholeAmount(page), `${width} wide: whole`).toMatchObject({ text: "30196982.8", field: true, sizer: true });
  }
});

// Transfer's sheet fits itself round the Mix amount row as round its own: in the sheet that row is one height at every
// size, text size and tight level (Transfer's `data-tight`, forced here and read before any observer runs), as on main.
for (const [width, height] of [[360, 640], [360, 740], [375, 667], [390, 844]] as const)
  for (const textScale of ["1", "1.3"])
    test(`B2-09: Transfer ▸ To Mixing's amount row is 60 px at every tight level (${width}×${height}, text size ${textScale})`, async ({ page }) => {
      await page.setViewportSize({ width, height });
      await openPhone(page, "funded", "light", `&coinjoin=on&textScale=${textScale}`, os());
      await openMix(page, "transfer");
      await expect(page.getByTestId("mix-amount-max")).toBeVisible();
      await settle(page);
      const heights = await page.evaluate(() => {
        const sheet = document.querySelector<HTMLElement>('[data-testid="transfer-sheet"]')!;
        const row = sheet.querySelector<HTMLElement>(".transfer-amount-row")!;
        const was = sheet.dataset.tight;
        const read = () => Math.round(row.getBoundingClientRect().height * 10) / 10;
        const out: Record<string, number> = { settled: read() };
        for (const level of ["0", "1", "2", "3", "4"]) {
          if (level === "0") delete sheet.dataset.tight;
          else sheet.dataset.tight = level;
          out[`tight ${level}`] = read();
        }
        if (was === undefined) delete sheet.dataset.tight;
        else sheet.dataset.tight = was;
        return out;
      });
      expect(heights).toEqual({ settled: 60, "tight 0": 60, "tight 1": 60, "tight 2": 60, "tight 3": 60, "tight 4": 60 });
    });

test("B2-09: CoinJoin's page draws Mix's amount as the app's amount row with its money line; Transfer's sheet as its own row", async ({ page }) => {
  // A wallet with a money rate, so the line under the amount has a figure to say.
  await openPhone(page, "fiat-testnet", "light", "&coinjoin=on", os());
  const form = await openMix(page, "page");
  await expect(form.locator(".transfer-amount-row")).toHaveClass(/\bph-amount-row\b/);
  await form.getByTestId("mix-amount-amount").tap();
  await page.keyboard.type("2");
  await expect(form.getByTestId("mix-amount-fiat")).toBeVisible();
  await page.getByTestId("compact-back").tap();
  await openMix(page, "transfer");
  const sheet = page.getByTestId("transfer-body");
  await expect(sheet.locator(".transfer-amount-row")).toBeVisible();
  await expect(sheet.locator(".transfer-amount-row")).not.toHaveClass(/\bph-amount-row\b/);
  await sheet.getByTestId("mix-amount-amount").tap();
  await page.keyboard.type("2");
  await expect(sheet.getByTestId("mix-amount-amount")).toHaveValue("2");
  await expect(sheet.getByTestId("mix-amount-fiat")).toHaveCount(0);
  // Main's form in the sheet: no held cell round the line, no written unit in the field.
  await expect(sheet.locator(".mix-amount-slot")).toHaveCount(0);
  await expect(sheet.locator(".transfer-amount-row .amount-unit")).toHaveCount(0);
});

// On CoinJoin's page, the app's amount row: the figure takes a smaller size at 360 than at 440 in every engine; at
// 440 it has the size its count gives. (Transfer's sheet keeps its own row, whose box is the figure's own width.)
for (const [typed, counted] of [["30196982.8", "s"]] as const)
  test(`B2-09: Mix's amount ${typed} resting in the field returns to its own size when the room widens again, three times, whole in every frame (CoinJoin, μDASH, text size 1.3)`, async ({ page }) => {
    await page.setViewportSize({ width: 440, height: 800 });
    await openPhone(page, "funded", "light", "&coinjoin=on&textScale=1.3", os());
    await fromMore(page, "settings-advanced");
    await page.getByTestId("settings-unit-row").tap();
    await page.getByTestId("settings-unit-microDash").tap();
    await page.getByTestId("compact-back").tap();
    await openMix(page, "page");
    await expect(page.getByTestId("mix-amount-max")).toBeVisible();
    await page.getByTestId("mix-amount-amount").tap();
    await page.keyboard.type(typed);
    await settle(page);
    await settle(page);
    const drawnAs = () =>
      page.getByTestId("mix-amount-amount").evaluate((el: HTMLInputElement) => `${el.closest(".amount-display")!.getAttribute("data-size")} ${getComputedStyle(el).fontSize}`);
    const wide = await drawnAs();
    expect(wide.split(" ")[0], "at 440 the size its count gives").toBe(counted);
    expect(await wholeAmount(page)).toMatchObject({ text: typed, field: true, sizer: true });
    // Every painted frame, read at the start of the next one, while the box has the width its observers saw.
    await page.evaluate(() => {
      const w = window as unknown as { __frames: { as: string; cut: boolean }[]; __watch: boolean };
      w.__frames = [];
      w.__watch = true;
      const input = document.querySelector<HTMLInputElement>('[data-testid="mix-amount-amount"]')!;
      let box = input.closest(".amount-display")!.parentElement!;
      while (getComputedStyle(box).display === "contents") box = box.parentElement!;
      let seen = box.getBoundingClientRect().width;
      new ResizeObserver(() => {
        seen = box.getBoundingClientRect().width;
      }).observe(box);
      const tick = () => {
        if (box.getBoundingClientRect().width === seen) {
          const sizer = input.parentElement!;
          w.__frames.push({
            as: `${input.closest(".amount-display")!.getAttribute("data-size")} ${getComputedStyle(input).fontSize}`,
            cut: input.scrollWidth > input.clientWidth || sizer.scrollWidth > sizer.clientWidth + 0.5,
          });
        }
        if (w.__watch) requestAnimationFrame(tick);
      };
      requestAnimationFrame(tick);
    });
    // The watcher has painted the resting size before the room changes.
    await expect.poll(() => page.evaluate(() => (window as unknown as { __frames: unknown[] }).__frames.length)).toBeGreaterThan(2);
    let narrow = "";
    // Each step waits for a frame painted at the new width (a headless engine may skip frames for a while).
    const painted = () => page.evaluate(() => (window as unknown as { __frames: { as: string }[] }).__frames.at(-1)?.as);
    for (let cycle = 1; cycle <= 3; cycle++) {
      await page.setViewportSize({ width: 360, height: 740 });
      await expect.poll(painted, `cycle ${cycle}: narrower, a smaller size`).not.toBe(wide);
      await page.waitForTimeout(300);
      if (cycle === 1) narrow = await drawnAs();
      expect(await painted(), `cycle ${cycle}: the same smaller size each time`).toBe(narrow);
      await page.setViewportSize({ width: 440, height: 800 });
      await expect.poll(painted, `cycle ${cycle}: wider again, the size its count gives`).toBe(wide);
      await page.waitForTimeout(300);
      expect(await painted(), `cycle ${cycle}: it stays at that size`).toBe(wide);
    }
    const frames = await page.evaluate(() => {
      const w = window as unknown as { __frames: { as: string; cut: boolean }[]; __watch: boolean };
      w.__watch = false;
      return w.__frames;
    });
    expect(frames.filter((f) => f.cut), "no frame with the amount cut").toEqual([]);
    const runs = frames.map((f) => f.as).filter((as, i, all) => i === 0 || as !== all[i - 1]);
    expect(runs, "the painted sizes: wide, narrow, three times over, and nothing between").toEqual([wide, narrow, wide, narrow, wide, narrow, wide]);
    expect(await wholeAmount(page)).toMatchObject({ text: typed, field: true, sizer: true });
  });

// CoinJoin's page only: Transfer's sheet draws Mix's form as main does (its own line, no held cell), box for box.
for (const place of ["page"] as const)
  for (const textScale of ["1", "1.3"])
    test(`B-24: Mix's button shows no hint of its own: at rest and across four keys its top and the sheet's stay put (${place}, text size ${textScale})`, async ({ page }) => {
      await openPhone(page, "funded", "light", `&coinjoin=on&textScale=${textScale}`, os());
      await openMix(page, place);
      const start = page.getByTestId("mix-amount-start");
      await expect(start).toBeVisible();
      await expect(page.getByTestId("mix-amount-line")).not.toHaveText(/Reading/);
      await settle(page);
      // No hint line beside the button; a screen reader hears the line under the amount instead.
      await expect(page.locator(".dash-button-why")).toHaveCount(0);
      const lineId = await page.getByTestId("mix-amount-line").getAttribute("id");
      if (await start.isDisabled()) await expect(start).toHaveAttribute("aria-describedby", new RegExp(`(^| )${lineId}$`));
      const watch = () =>
        page.evaluate(() => {
          const w = window as unknown as { __tops: string[]; __watch: boolean };
          w.__tops = [];
          w.__watch = true;
          const tick = () => {
            const b = document.querySelector('[data-testid="mix-amount-start"]')?.getBoundingClientRect().top;
            const sheet = document.querySelector('[data-testid="transfer-sheet"]')?.getBoundingClientRect().top;
            w.__tops.push(`${Math.round(b ?? -1)}/${Math.round(sheet ?? -1)}`);
            if (w.__watch) requestAnimationFrame(tick);
          };
          requestAnimationFrame(tick);
        });
      const seen = () =>
        page.evaluate(() => {
          const w = window as unknown as { __tops: string[]; __watch: boolean };
          w.__watch = false;
          return [...new Set(w.__tops)];
        });
      // At rest.
      await watch();
      await page.waitForTimeout(400);
      expect(await seen(), "at rest: the button's top / the sheet's top").toHaveLength(1);
      // The keypad up (it lifts a pinned button once), then four keys.
      await page.getByTestId("mix-amount-amount").tap();
      await settle(page);
      await watch();
      for (const k of ["3", "0", "5", "1"]) {
        await page.keyboard.type(k);
        await page.waitForTimeout(120);
      }
      await settle(page);
      expect(await seen(), "across four keys: the button's top / the sheet's top, every frame").toHaveLength(1);
    });

/** A gift card checkout of `kind` on a 360-wide phone at text size 1.3, with `unit` chosen in Settings. */
async function phoneCheckout(page: Page, kind: CheckoutKind, unit: Unit) {
  await page.setViewportSize({ width: 360, height: 740 });
  await openPhone(page, "funded", "light", "&network=mainnet&textScale=1.3", os());
  if (unit !== "dash") {
    await fromMore(page, "settings-advanced");
    await page.getByTestId("settings-unit-row").tap();
    await page.getByTestId(`settings-unit-${unit}`).tap();
    await page.getByTestId("compact-back").tap();
  }
  await fromMore(page, "settings-advanced");
  await page.getByTestId(`settings-gift-cards-${kind === "piggy" ? "piggycards" : kind === "bitrefill" ? "bitrefill" : "ctx"}`).check();
  await page.getByTestId("compact-back").tap();
  await fromMore(page, "explore-spend");
  if (kind === "piggy") {
    await giftSignInOnPhone(page);
    await openGiftOnPhone(page, "hudson market");
    await page.getByTestId("gift-amount-2500").tap();
    await page.getByTestId("gift-quote-submit").tap();
    return page.locator(".gift-checkout .gift-quote > .amount");
  }
  await page.getByTestId("explore-scope-all").tap();
  if (kind === "bitrefill") {
    await page.getByTestId("explore-filters").tap();
    await page.getByTestId("gift-country-select").tap();
    await page.getByTestId("gift-country-select-DE").tap();
    await page.getByTestId("explore-filter-apply").tap();
    await openGiftOnPhone(page, "amazon de");
    await page.getByTestId("gift-amount-2500").tap();
    await page.getByTestId("gift-quote-submit").tap();
    await page.getByTestId("bitrefill-guest-email-input").fill("guest@example.invalid");
    await page.getByTestId("bitrefill-guest-buy").tap();
    return page.locator(".gift-checkout .gift-quote > .amount");
  }
  if (kind === "ctx-request") await page.evaluate(() => void (window.__dwFixture!.world.ctxPaymentRequest = "acknowledged"));
  await openGiftOnPhone(page, "hudson market");
  await page.getByTestId("gift-purchase-pane").getByLabel("Card value (USD)").fill("25");
  await page.getByTestId("gift-quote-submit").tap();
  await page.getByTestId("ctx-account-panel").getByLabel("Email", { exact: true }).fill("ctx@example.invalid");
  await page.getByRole("button", { name: "Send login code" }).tap();
  await page.getByLabel("Verification code", { exact: true }).fill("123456");
  await page.getByRole("button", { name: "Verify" }).tap();
  await expect(page.getByTestId("ctx-account-panel")).toHaveCount(0);
  await page.getByTestId("gift-quote-submit").tap();
  const checkout = kind === "ctx-request" ? page.getByTestId("ctx-request-checkout") : page.locator(".gift-checkout:not([data-testid])");
  return checkout.locator(".gift-quote > .amount");
}

for (const kind of CHECKOUT_KINDS)
  for (const unit of Object.keys(UNIT_NAMES) as Unit[])
    test(`the ${kind} checkout on a 360-wide phone at text size 1.3 states its Dash in ${unit}: the mark for a whole Dash only, a smaller unit written out, whole on its line`, async ({ page }) => {
      const amount = await phoneCheckout(page, kind, unit);
      await settle(page);
      await expectCheckoutUnit(amount, unit);
    });

for (const place of ["page", "transfer"] as const)
  test(`B-24: Mix's Start, off, is described by its reason and by the line under the amount; with a refusal, by the refusal once (${place})`, async ({ page }) => {
    await openPhone(page, "funded", "light", "&coinjoin=on", os());
    await openMix(page, place);
    const start = page.getByTestId("mix-amount-start");
    const line = page.getByTestId("mix-amount-line");
    await expect(line).not.toHaveText(/Reading/);
    const resting = ((await line.textContent()) ?? "").trim();
    // Transfer starts empty and off; the CoinJoin page starts on, at the most it can mix.
    if (place === "transfer") {
      await expect(start).toBeDisabled();
      await expect(start).toHaveAccessibleDescription(resting === "" ? "Enter an amount first." : `Enter an amount first. ${resting}`);
    } else {
      await expect(start).toBeEnabled();
      await expect(start).toHaveAccessibleDescription("");
    }
    await page.getByTestId("mix-amount-amount").tap();
    await page.keyboard.type("31");
    await expect(line).toHaveClass(/form-problem/);
    await expect(start).toBeDisabled();
    const refusal = ((await line.textContent()) ?? "").trim();
    expect(refusal).not.toBe("");
    await expect(start).toHaveAccessibleDescription(refusal);
  });

test("B2-09: Swap ▸ Buy's largest figure shrinks to fit beside its unit, never cut", async ({ page }) => {
  await phone(page);
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-swap").tap();
  await page.getByTestId("dex-start-buy").tap();
  const field = page.getByTestId("dex-buy-amount");
  await field.tap();
  await page.keyboard.type("1234567.12345678");
  await settle(page);
  const r = await field.evaluate((el: HTMLInputElement) => {
    const sizer = el.parentElement!;
    return { text: el.value, field: el.scrollWidth <= el.clientWidth, sizer: sizer.scrollWidth <= sizer.clientWidth + 0.5, unit: el.closest(".amount-display")?.querySelector(".amount-unit")?.textContent };
  });
  expect(r).toEqual({ text: "1234567.12345678", field: true, sizer: true, unit: "BTC" });
});

test("B-24: the line states the plan's target, what is already in CoinJoin plus the amount", async ({ page }) => {
  await openPhone(page, "funded", "light", "&coinjoin=on", os());
  // 20 tDASH, 2 of them already mixed.
  await onePlainCoin(page, 2_000_000_000);
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    const id = f.world.wallets[0].summary.walletId;
    f.world.coinjoin.mixers[id] = { state: "idle", stopReason: null, status: { kind: "idle" }, progress: { overallPercent: 10, denominatedPercent: 10, partiallyMixedPercent: 0, mixedPercent: 10, averageRounds: 4 }, sessions: [], queueSize: 0 };
    f.emit({ kind: "coinJoin", network: f.world.launch.network.dirName, walletId: id });
  });
  await openMix(page, "page");
  await page.getByTestId("mix-amount-amount").tap();
  await page.keyboard.type("3");
  await expect(page.getByTestId("mix-amount-line")).toHaveText(/^Mixes until 5\.00 tDASH is mixed\. /);
});

test("B-50: in discreet mode an empty Mix field shows the hidden figure, not a zero", async ({ page }) => {
  await openPhone(page, "funded", "light", "&coinjoin=on", os());
  await page.getByTestId("compact-discreet").tap();
  await fromMore(page, "coinJoin");
  await page.getByTestId("coinjoin-status").waitFor();
  await settle(page);
  await expect(page.getByTestId("mix-amount-amount")).toHaveAttribute("placeholder", "••••");
  await expect(page.getByTestId("mix-amount-start")).toHaveText("Mix");
});

test("B-51, B-72: CoinJoin's links are one group of rows; its cards are the app's one card", async ({ page }) => {
  await coinJoin(page, "tools-coinjoin");
  expectGroupedRows(await groupedRows(page.getByTestId("coinjoin-more")));
  const looks = await page.locator(".page-coinJoin :is(.coinjoin-status, .coinjoin-in, .coinjoin-mix-amount)").evaluateAll((els) => els.map((e) => `${getComputedStyle(e).borderTopLeftRadius} ${getComputedStyle(e).boxShadow}`));
  expect(looks.length).toBe(3);
  expect(new Set(looks).size, looks.join(" | ")).toBe(1);
  expect(looks[0]).toMatch(/^16px /);
});

test("B-53: what CoinJoin holds is its figure on one line, what it is under it, beside its button", async ({ page }) => {
  await coinJoin(page, "tools-coinjoin");
  const figure = page.getByTestId("coinjoin-in-amount").locator(".coinjoin-in-figure");
  const lines = await figure.evaluate((e) => e.getBoundingClientRect().height / parseFloat(getComputedStyle(e).lineHeight));
  expect(lines).toBeLessThan(1.5);
  await expect(page.getByTestId("coinjoin-in-amount")).toHaveText(/^\d[\d.,]* tDASH in CoinJoin$/);
});

test("B-52, B-91: running, the title stands alone on the centre line over its progress; the explainer closes by its × alone", async ({ page }) => {
  await coinJoin(page);
  await page.getByTestId("coinjoin-explainer-open").tap();
  const explainer = page.getByTestId("coinjoin-explainer");
  await explainer.waitFor();
  await expect(explainer.getByTestId("coinjoin-explainer-close")).toBeHidden();
  await explainer.locator(".sheet-close").tap();
  await page.getByTestId("mix-amount-amount").fill("3");
  await page.getByTestId("mix-amount-start").tap();
  // The explainer was seen above: the press starts mixing at once.
  await expect(page.getByTestId("coinjoin-status")).toHaveAttribute("data-state", /^(starting|mixing)$/);
  await expect(page.getByTestId("coinjoin-facts-room")).toHaveCount(0);
  const m = await page.getByTestId("coinjoin-status").evaluate((s) => {
    const title = s.querySelector('[data-testid="coinjoin-status-title"]')!;
    const range = document.createRange();
    range.selectNodeContents(title);
    const t = range.getBoundingClientRect();
    const c = s.getBoundingClientRect();
    return { title: (t.left + t.right) / 2, card: (c.left + c.right) / 2, spinnerInTitle: title.querySelector(".spinner") !== null };
  });
  expect(m.spinnerInTitle).toBe(false);
  expect(Math.abs(m.title - m.card), "title centred").toBeLessThanOrEqual(1);
});

// ------------------------------------------------------------------ amounts (the shared amount row)

test("B-50: CoinJoin's amount is the one amount row with its unit; the button says Mix whatever the field holds; what it may take is said once", async ({ page }) => {
  await coinJoin(page);
  const card = page.getByTestId("coinjoin-mix-amount");
  const empty = await amountRowBoxes(card);
  expectAmountInTrack(empty);
  expect(empty.unit, "the amount carries its unit").not.toBeNull();
  await expect(page.getByTestId("mix-amount-start")).toHaveText("Mix");
  await expect(page.getByTestId("mix-amount-line")).toHaveText(/^Mixes until [\d.]+ tDASH is mixed\. Moves up to [\d.]+ tDASH into CoinJoin, plus fees\.$/);
  await page.getByTestId("mix-amount-amount").fill("5");
  await expect(page.getByTestId("mix-amount-start")).toHaveText("Mix");
  const typed = await amountRowBoxes(card);
  expectAmountInTrack(typed);
  expectSameAmountFrame(empty, typed);
  await page.getByTestId("mix-amount-max").tap();
  await expect(page.getByTestId("mix-amount-max")).toHaveAttribute("aria-pressed", "true");
});

test("B-54: Swap's sell and buy amounts are the one amount row: the amount centred in its track, Max at the row's end", async ({ page }) => {
  await phone(page);
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-swap").tap();
  await page.getByTestId("dex-start-sell").tap();
  const sell = await amountRowBoxes(page.getByTestId("dex-sell-step1"));
  expectAmountInTrack(sell);
  expect(sell.max, "Max at the row's end").not.toBeNull();
  const sellCentre = sell.display.x + sell.display.width / 2 - (sell.track.x + sell.track.width / 2);
  expect(Math.abs(sellCentre), "sell amount centred in its track").toBeLessThanOrEqual(1);
  // A step hides the tab bar: the buy step starts from a fresh landing.
  await phone(page);
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-swap").tap();
  await page.getByTestId("dex-start-buy").tap();
  const buy = await amountRowBoxes(page.locator(".dex-amount-part").first());
  expectAmountInTrack(buy);
  // B2-09: what is paid is named in the field, as Dash is by its glyph on the sell step.
  await expect(page.locator(".dex-amount-part").first().locator(".amount-unit")).toHaveText("BTC");
  // Buy has no Max: its track is the row's whole width (an asset's 18 decimals, B2-09), centred where sell's is.
  const centre = (r: typeof buy) => r.track.x + r.track.width / 2;
  expect(Math.abs(centre(buy) - centre(sell)), "the amount's track centred alike on both steps").toBeLessThanOrEqual(1);
  expect(buy.track.width, "buy's track at least as wide as sell's").toBeGreaterThanOrEqual(sell.track.width - 1);
});

test("B-67, B-86: a gift card's value and its purchase's total say the currency once", async ({ page }) => {
  await piggyCard(page);
  await expect(page.getByTestId("gift-order-amount")).toHaveText("$25.00");
});
