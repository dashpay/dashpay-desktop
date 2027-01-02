import { expect, test, type Locator, type Page } from "./base";
import { authorize } from "../helpers";
import { FIXTURE_NOW } from "../../src/fixture/wallet";
import { fromMore, openPhone, settle } from "./phone";

// Tools, the marketplace and masternode keys on a phone (audit C-47 … C-54): each test is the
// audit's own measurement.

const box = async (l: Locator) => (await l.boundingBox())!;
const lineHeight = (l: Locator) => l.evaluate((e) => parseFloat(getComputedStyle(e).lineHeight));

async function tool(page: Page, tab: string, ready: string, scenario = "funded") {
  await page.clock.setFixedTime(FIXTURE_NOW);
  await openPhone(page, scenario);
  await fromMore(page, `tools-${tab}`);
  await page.getByTestId(ready).first().waitFor();
  await settle(page);
}

test("Information: the block hash is one line with a copy button; heights have separators (C-47)", async ({ page }) => {
  await tool(page, "information", "tools-information");
  const chain = page.getByTestId("information-block-chain");
  await expect(chain).toContainText(/\d,\d{3},\d{3}/);
  const hash = chain.locator(".address-line");
  await expect(hash).toHaveCount(1);
  expect((await box(hash)).height).toBeLessThanOrEqual((await lineHeight(hash)) + 1);
  await expect(chain.locator(".copy-button")).toHaveCount(1);
});

test("a tool's group title is the small header above its card, as in Settings; Peers repeats no title (C-48)", async ({ page }) => {
  await tool(page, "information", "tools-information");
  for (const id of ["information-general", "information-network"]) {
    const title = page.getByTestId(id).locator(".ph-group-title");
    const card = page.getByTestId(id).locator(".tool-card");
    expect((await box(title)).y + (await box(title)).height).toBeLessThanOrEqual((await box(card)).y);
    expect(await title.evaluate((e) => [getComputedStyle(e).fontSize, getComputedStyle(e).fontWeight])).toEqual(["13px", "500"]);
  }
  await fromMore(page, "tools-peers");
  await page.getByTestId("peers-table").waitFor();
  await expect(page.getByTestId("peers-card").locator(".ph-group-title")).toHaveCount(0);
});

test("Sign/Verify: Sign is the full-width primary, Clear the quieter secondary under it, both 44 pt or more (C-49)", async ({ page }) => {
  await tool(page, "signVerify", "tools-signVerify");
  const sign = await box(page.getByTestId("sign-sign"));
  const card = await box(page.getByTestId("sign-card").locator(".tool-card"));
  expect(sign.width).toBeGreaterThanOrEqual(card.width - 2 * 16 - 1);
  expect(sign.height).toBeGreaterThanOrEqual(44);
  expect((await box(page.getByTestId("sign-clear"))).height).toBeGreaterThanOrEqual(44);
  // Enabled or not, the primary keeps the primary's fill; the secondary is the tinted one, under it.
  const fill = (id: string) => page.getByTestId(id).evaluate((e) => getComputedStyle(e).backgroundColor);
  expect(await fill("sign-sign")).not.toBe(await fill("sign-clear"));
  expect((await box(page.getByTestId("sign-clear"))).y).toBeGreaterThan(sign.y + sign.height - 1);
});

test("Verify Message picks a sending address and keeps the address field full width", async ({ page }) => {
  await tool(page, "signVerify", "tools-signVerify");
  const address = page.getByTestId("verify-address");
  const choose = page.getByTestId("verify-choose");
  expect((await box(address)).width).toBeCloseTo((await box(page.getByTestId("verify-message"))).width, 0);
  expect((await box(choose)).height).toBeGreaterThanOrEqual(44);
  await choose.tap();
  const picker = page.getByRole("dialog", { name: "Sending addresses" });
  const bob = picker.getByTestId(/^address-book-entry-/).filter({ hasText: "Bob's shop" });
  const entry = (await bob.getAttribute("data-testid"))!.replace("address-book-entry-", "");
  await bob.getByRole("button", { name: /^Bob's shop/ }).tap();
  await expect(picker).toHaveCount(0);
  await expect(address).toHaveValue(entry);
});

test("Coin Selection's dates read as the app's dates (C-50)", async ({ page }) => {
  await tool(page, "coinSelection", "coin-table");
  const text = await page.getByTestId("coin-table").innerText();
  expect(text).not.toMatch(/\d{1,2}\/\d{1,2}\/\d{2}/);
  expect(text).toMatch(/[A-Z][a-z]{2} \d{1,2}, \d{1,2}:\d{2}/);
});

test("Coin selection states every coin exactly, with its unit, in figures that line up; a change coin says so once (C2-35)", async ({ page }) => {
  await tool(page, "coinSelection", "coin-table");
  const titles = page.getByTestId("coin-table").locator(".data-list-title .coin-amount-exact");
  expect(await titles.count()).toBeGreaterThan(2);
  for (const title of await titles.all()) {
    await expect(title).toHaveText(/^\d[\d,]*\.\d{8}\s*t?DASH$/);
    expect(await title.evaluate((e) => getComputedStyle(e).fontVariantNumeric)).toContain("tabular-nums");
  }
  for (const total of await page.locator(".coin-group-total .coin-amount-exact").all()) await expect(total).toHaveText(/^\d[\d,]*\.\d{8}\s*t?DASH$/);
  const subtitles = await page.getByTestId("coin-table").locator(".data-list-subtitle").allInnerTexts();
  expect(subtitles.filter((s) => /change/i.test(s)).length).toBeGreaterThan(0);
  for (const s of subtitles) expect(s).not.toMatch(/\(change\)/);
});

/** No coin's exact figure is cut: each amount ends inside its row's title. */
async function coinsWhole(page: Page) {
  const cut = await page.getByTestId("coin-table").first().locator(".coin-amount-exact").evaluateAll((els) =>
    els.filter((e) => e.closest(".data-list-title")).filter((e) => {
      const title = e.closest(".data-list-title")!;
      return title.scrollWidth > title.clientWidth + 0.5 || e.getBoundingClientRect().right > title.getBoundingClientRect().right + 0.5;
    }).map((e) => e.textContent),
  );
  expect(cut).toEqual([]);
}

for (const scale of [1, 1.3])
  test(`Coin selection never cuts a coin's exact figure, 360 wide, text ×${scale} (C2-35)`, async ({ page }) => {
    await page.setViewportSize({ width: 360, height: 740 });
    await page.clock.setFixedTime(FIXTURE_NOW);
    await openPhone(page, "funded", "light", scale === 1 ? "" : `&textScale=${scale}`);
    await fromMore(page, "tools-coinSelection");
    await page.getByTestId("coin-table").first().waitFor();
    await settle(page);
    await coinsWhole(page);
  });

// One table of coins, one figure form: Send ▸ Coin control draws the same table as Tools ▸ Coin
// selection, so its coins are stated the same way, padded to every place, decimals aligned.
test("Send ▸ Coin control states every coin exactly, as Coin selection does (C2-35)", async ({ page }) => {
  await page.clock.setFixedTime(FIXTURE_NOW);
  await openPhone(page, "fiat-testnet-dashpay");
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await page.getByTestId("pay-address").fill("yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf");
  await page.getByTestId("pay-options-fold").tap();
  await page.getByTestId("pay-more-options-toggle").tap();
  await page.getByTestId("coin-choice-row").tap();
  await page.getByTestId("coin-choice-selected").tap();
  await page.getByTestId("coins-sheet").waitFor();
  await settle(page);
  const amounts = page.getByTestId("coin-table").locator(".data-list-title .coin-amount-exact");
  expect(await amounts.count()).toBeGreaterThan(0);
  for (const amount of await amounts.all()) {
    await expect(amount).toHaveText(/^\d[\d,]*\.\d{8}\s*t?DASH$/);
    expect(await amount.evaluate((e) => getComputedStyle(e).fontVariantNumeric)).toContain("tabular-nums");
  }
  await coinsWhole(page);
});

test("Coin selection: a locked change coin keeps its change mark beside its status (C2-35)", async ({ page }) => {
  await page.clock.setFixedTime(FIXTURE_NOW);
  await openPhone(page, "funded");
  await page.evaluate(() => {
    const coin = window.__dwFixture!.world.wallets[0].coins.find((u) => u.isChange)!;
    Object.assign(coin, { userLocked: true, spendable: false });
    window.__dwFixture!.relaunch();
  });
  await page.locator('[data-testid="compact-topbar"]').waitFor();
  await fromMore(page, "tools-coinSelection");
  await page.getByTestId("coin-table").first().waitFor();
  await settle(page);
  const subtitles = await page.getByTestId("coin-table").locator(".data-list-subtitle").allInnerTexts();
  expect(subtitles.some((s) => /\(change\)/.test(s) && /Locked/.test(s)), subtitles.join(" | ")).toBe(true);
});

test("Repair's rescan start is one value row that opens its choices (C-51)", async ({ page }) => {
  await tool(page, "repair", "repair-rescan-choices");
  await expect(page.getByTestId("repair-rescan-choices").locator('input[type="radio"]')).toHaveCount(0);
  await page.getByTestId("repair-from").tap();
  await page.getByTestId("repair-from-sheet").waitFor();
  await page.getByTestId("repair-from-year").tap();
  await expect(page.getByTestId("repair-from")).toContainText("year");
});

test("Console's log is as tall as what it holds (C-52)", async ({ page }) => {
  await tool(page, "console", "console-log");
  const log = page.getByTestId("console-log");
  const fill = await log.evaluate((e) => e.scrollHeight - [...e.children].reduce((h, c) => h + c.getBoundingClientRect().height, 0));
  expect(fill).toBeLessThanOrEqual(60);
});

// A PSBT is signed and broadcast from what this screen shows: each output's address is whole, never
// with its middle elided, so the user can check who is paid (an address shortened for show is not a
// prompt that authorises paying it). It takes a line of its own when it fits there, as main's text
// did, and wraps in reading order only when it cannot.
const UNSIGNED = Buffer.from("psbt\xffunsigned", "latin1").toString("base64");

async function loadPsbt(page: Page, width: number, scale: number, longAddress?: string) {
  await page.setViewportSize({ width, height: 740 });
  await page.clock.setFixedTime(FIXTURE_NOW);
  await openPhone(page, "funded", "light", scale === 1 ? "" : `&textScale=${scale}`);
  if (longAddress)
    await page.evaluate(
      ([psbt, address]) => {
        window.__dwFixture!.world.tools.psbts[psbt]!.outputs[0]!.address = address;
      },
      [UNSIGNED, longAddress],
    );
  await fromMore(page, "tools-psbt");
  await page.getByTestId("psbt-paste").fill(UNSIGNED);
  await page.getByTestId("psbt-load-text").tap();
  await page.getByTestId("psbt-lines").waitFor();
  await settle(page);
}

/** Each output address as drawn: its text, its lines, whether a part of it is cut, and whether its
 * tail starts after its head's last line (one run of text in reading order). */
async function outputAddresses(page: Page) {
  const lines = page.getByTestId("psbt-lines").locator(".address-line");
  expect(await lines.count()).toBeGreaterThan(0);
  return lines.evaluateAll((els) =>
    els.map((el) => {
      const rects = (node: Element) => {
        const range = document.createRange();
        range.selectNodeContents(node);
        return [...range.getClientRects()].filter((r) => r.width > 0);
      };
      const head = rects(el.querySelector(".address-line-head")!).at(-1)!;
      const tail = rects(el.querySelector(".address-line-tail")!)[0];
      return {
        full: el.getAttribute("title") ?? "",
        text: el.textContent ?? "",
        rows: new Set(rects(el).map((r) => Math.round(r.top))).size,
        clipped: [...el.querySelectorAll("span")].some((s) => s.scrollWidth > s.clientWidth + 0.5),
        cut: el.querySelector("[data-cut]") !== null,
        inOrder: !tail || tail.top > head.top + 1 || (Math.abs(tail.top - head.top) <= 1 && tail.left >= head.right - 1),
      };
    }),
  );
}

// The narrowest phone of each kind: a 360 dp Android, a 375 pt iPhone (SE); then a 390 pt one.
for (const size of ["narrowest", 390] as const)
  for (const scale of [1, 1.3])
    test(`a loaded PSBT states every output's address whole, ${size === 390 ? "390" : "the narrowest phone's"} width, text ×${scale}${scale === 1 ? ", each on one line" : ""}; its one step is the primary (C-52)`, async ({ page }, info) => {
      await loadPsbt(page, size === 390 ? 390 : info.project.name.startsWith("android") ? 360 : 375, scale);
      for (const a of await outputAddresses(page)) {
        expect(a.text).toBe(a.full);
        expect(a.inOrder, `${a.full} drawn out of order`).toBe(true);
        expect(a.clipped, `${a.full} cut on screen`).toBe(false);
        expect(a.cut).toBe(false);
        if (scale === 1) expect(a.rows, `${a.full} on one line`).toBe(1);
      }
      await expect(page.getByTestId("psbt-lines").locator("..").locator(".psbt-footer > .dash-button-filledBlue")).toHaveCount(1);
    });

test("a PSBT output address longer than a line wraps whole, in reading order (C-52)", async ({ page }) => {
  const long = `y${"L".repeat(61)}`;
  await loadPsbt(page, 360, 1, long);
  const [first] = await outputAddresses(page);
  expect(first!.full).toBe(long);
  expect(first!.text).toBe(long);
  expect(first!.rows).toBeGreaterThan(1);
  expect(first!.inOrder).toBe(true);
  expect(first!.clipped).toBe(false);
});

test("the marketplace's view switch runs the width, its segments equal (C-53)", async ({ page }) => {
  await page.clock.setFixedTime(FIXTURE_NOW);
  await openPhone(page, "dashpay-registered");
  await fromMore(page, "marketplace");
  const view = page.getByTestId("marketplace-view");
  await view.waitFor();
  await settle(page);
  const search = await box(page.getByTestId("marketplace-search"));
  const v = await box(view);
  expect(Math.abs(v.width - search.width)).toBeLessThanOrEqual(48);
  const widths = await view.locator(".segment").evaluateAll((els) => els.map((e) => Math.round(e.getBoundingClientRect().width)));
  expect(Math.max(...widths) - Math.min(...widths)).toBeLessThanOrEqual(1);
});

async function masternodeKeys(page: Page, extra = "") {
  await page.clock.setFixedTime(FIXTURE_NOW);
  await openPhone(page, "mn-list", "light", extra);
  await fromMore(page, "masternodes");
  await page.getByTestId("mn-page-more").tap();
  await page.getByRole("menuitem", { name: /Masternode keys/ }).tap();
  await page.getByTestId("mn-keys").waitFor();
  await settle(page);
}

for (const width of [360, 390])
  for (const scale of [1, 1.3])
    test(`masternode keys: every role's label lies inside its segment and the track, ${width} wide, text ×${scale} (C-54)`, async ({ page }) => {
      await page.setViewportSize({ width, height: 800 });
      await masternodeKeys(page, scale === 1 ? "" : `&textScale=${scale}`);
      const out = await page.getByTestId("mn-keys-roles").evaluate((track) => {
        const edge = track.getBoundingClientRect();
        return [...track.querySelectorAll(".segment")].flatMap((seg) => {
          const box = seg.getBoundingClientRect();
          const range = document.createRange();
          range.selectNodeContents(seg);
          return [...range.getClientRects()]
            .filter((r) => r.width > 0 && (r.left < Math.max(box.left, edge.left) - 0.5 || r.right > Math.min(box.right, edge.right) + 0.5))
            .map((r) => `${seg.textContent}: text ${Math.round(r.left)}–${Math.round(r.right)}, segment ${Math.round(box.left)}–${Math.round(box.right)}`);
        });
      });
      expect(out).toEqual([]);
    });

test("masternode keys: the roles run the track, whole rows with a chevron, Reveal full width without an ellipsis (C-54)", async ({ page }) => {
  await masternodeKeys(page);
  const track = await box(page.getByTestId("mn-keys-roles"));
  const segs = await page.getByTestId("mn-keys-roles").locator(".segment").evaluateAll((els) => els.map((e) => e.getBoundingClientRect()).map((r) => ({ left: r.left, right: r.right })));
  expect(segs[segs.length - 1]!.right - segs[0]!.left).toBeGreaterThanOrEqual(track.width - 8);
  const row = await box(page.getByTestId("mn-key-0"));
  const show = await box(page.getByTestId("mn-key-0-show"));
  expect(show.width).toBeGreaterThanOrEqual(row.width - 1);
  await expect(page.getByTestId("mn-key-0-show").locator(".ph-item-chevron")).toBeVisible();
  await page.getByTestId("mn-key-0-show").tap();
  const reveal = page.getByTestId("mn-key-0-reveal");
  await reveal.waitFor();
  await expect(reveal).not.toHaveText(/…|\.\.\.$/);
  // As wide as the panel's own column.
  const room = await reveal.evaluate((e) => e.parentElement!.clientWidth - parseFloat(getComputedStyle(e.parentElement!).paddingLeft) - parseFloat(getComputedStyle(e.parentElement!).paddingRight));
  expect((await box(reveal)).width).toBeGreaterThanOrEqual(room - 1);
});

test("Send's Address book picker: titled by the row that opened it, on one line, over the one 44 pt search (C2-44)", async ({ page }) => {
  await page.clock.setFixedTime(FIXTURE_NOW);
  await openPhone(page, "funded");
  await page.getByTestId("shortcut-send").tap();
  await page.getByTestId("pay-address").tap();
  await page.getByTestId("pay-shortcut-address-book").tap();
  await page.getByTestId("address-book-picker").waitFor();
  await settle(page);
  const title = page.locator("#address-book-picker-title");
  await expect(title).toHaveText("Address book");
  const lines = await title.evaluate((e) => e.getBoundingClientRect().height / parseFloat(getComputedStyle(e).lineHeight));
  expect(Math.round(lines)).toBe(1);
  const search = (await page.getByTestId("address-book-search").boundingBox())!;
  expect(search.height).toBeGreaterThanOrEqual(44);
});

/** Where each coin's decimal point is drawn, left to right, in a table's rows. */
const points = (page: Page) =>
  page.getByTestId("coin-table").first().locator(".data-list-title .amount-number").evaluateAll((els) =>
    els.map((e) => {
      const text = e.firstChild!;
      const at = (text.textContent ?? "").indexOf(".");
      const r = document.createRange();
      r.setStart(text, at);
      r.setEnd(text, at + 1);
      return { figure: e.textContent, x: Math.round(r.getBoundingClientRect().left * 10) / 10 };
    }),
  );

for (const scale of [1, 1.3])
  test(`Coin selection's decimal points share one column, 360 wide, text ×${scale} (C2-35)`, async ({ page }) => {
    await page.setViewportSize({ width: 360, height: 740 });
    await page.clock.setFixedTime(FIXTURE_NOW);
    await openPhone(page, "funded", "light", scale === 1 ? "" : `&textScale=${scale}`);
    await fromMore(page, "tools-coinSelection");
    await page.getByTestId("coin-table").first().waitFor();
    await settle(page);
    const drawn = await points(page);
    // Coins of more than one size: "20.00000000" and "7.50000000".
    expect(new Set(drawn.map((d) => (d.figure ?? "").indexOf("."))).size).toBeGreaterThan(1);
    expect(new Set(drawn.map((d) => d.x)), JSON.stringify(drawn)).toHaveProperty("size", 1);
  });

test("Console: after each command the newest entry is in view above the pinned command line", async ({ page }) => {
  await page.setViewportSize({ width: 360, height: 640 });
  await page.clock.setFixedTime(FIXTURE_NOW);
  await openPhone(page, "funded");
  await fromMore(page, "tools-console");
  const line = page.getByTestId("console-line");
  await line.waitFor();
  const bar = page.locator(".action-bar").filter({ has: line });
  const top = await page.getByTestId("compact-topbar").evaluate((e) => e.getBoundingClientRect().bottom);
  const entries = page.locator(".console-entry");
  for (let i = 0; i < 12; i++) {
    const before = await entries.count();
    await line.fill(i % 2 ? "getblockcount" : "help");
    await line.press("Enter");
    await expect.poll(() => entries.count()).toBeGreaterThan(before);
    await settle(page);
    const newest = (await entries.last().boundingBox())!;
    const floor = (await bar.boundingBox())!.y;
    // Its start is in view, and its end too where it fits above the command line.
    expect(newest.y, `command ${i + 1}: the newest entry's start`).toBeGreaterThanOrEqual(top - 0.5);
    if (newest.height <= floor - top) expect(newest.y + newest.height, `command ${i + 1}: the newest entry's end`).toBeLessThanOrEqual(floor + 0.5);
  }
  // The log grew taller than the screen: the page scrolled to follow it.
  expect(await page.locator(".console-log").evaluate((e) => e.getBoundingClientRect().height)).toBeGreaterThan(640);
});

/** Each coin row as drawn: its figure's and unit's text boxes against its date's and its label's, where
 * its unit sits against its figure, and whether rows meet. */
const coinRows = (page: Page) =>
  page.getByTestId("coin-table").first().locator(".data-list-row").evaluateAll((rows) => {
    const boxes = (el: Element | null) => {
      if (!el) return [];
      const r = document.createRange();
      r.selectNodeContents(el);
      return [...r.getClientRects()].filter((b) => b.width > 0);
    };
    // What an amount draws: its figure, its unit written out, or the glyph (never its name for a screen reader).
    const drawn = (amount: Element | null) =>
      amount ? [...boxes(amount.querySelector(".amount-number")), ...boxes(amount.querySelector(".amount-unit")), ...[...amount.querySelectorAll(".glyph")].map((g) => g.getBoundingClientRect())] : [];
    const meet = (a: DOMRect[], b: DOMRect[]) => a.some((x) => b.some((y) => x.left < y.right - 0.5 && y.left < x.right - 0.5 && x.top < y.bottom - 0.5 && y.top < x.bottom - 0.5));
    return rows.map((row, i) => {
      const amount = row.querySelector(".coin-amount-exact");
      const number = amount?.querySelector(".amount-number")?.getBoundingClientRect();
      const unit = amount?.querySelector(".amount-unit")?.getBoundingClientRect();
      const next = rows[i + 1]?.getBoundingClientRect();
      return {
        text: amount?.textContent ?? "",
        overDate: meet(drawn(amount), boxes(row.querySelector(".data-list-trailing"))),
        overLabel: meet(drawn(amount), boxes(row.querySelector(".data-list-text > .data-list-subtitle"))),
        // A unit that goes under its figure sits under it, inside the figure's span.
        unitApart: !!number && !!unit && unit.top >= number.bottom - 0.5 && (unit.right > number.right + 1 || unit.left < number.left - 1),
        overNext: !!next && row.getBoundingClientRect().bottom > next.top + 0.5,
      };
    });
  });

const UNIT_CASES = [
  { unit: "dash", name: "tDASH", lang: "" },
  { unit: "microDash", name: "μtDASH", lang: "" },
  { unit: "duffs", name: "tduffs", lang: "" },
  { unit: "duffs", name: "tduffs", lang: "ar" },
] as const;

for (const c of UNIT_CASES)
  for (const scale of [1, 1.3])
    test(`Coin selection in ${c.name}${c.lang ? `, ${c.lang}` : ""}: no coin's figure meets its date, its label or the next row, 360 wide, text ×${scale} (C2-35)`, async ({ page }) => {
      await page.setViewportSize({ width: 360, height: 740 });
      await page.clock.setFixedTime(FIXTURE_NOW);
      await openPhone(page, "funded", "light", `${scale === 1 ? "" : `&textScale=${scale}`}${c.lang ? `&lang=${c.lang}` : ""}`);
      await page.evaluate((unit) => {
        const f = window.__dwFixture!;
        f.world.settings.ui = { ...f.world.settings.ui, unit };
        f.relaunch();
      }, c.unit);
      await page.locator('[data-testid="compact-topbar"]').first().waitFor();
      if (c.lang) await expect(page.locator("html")).toHaveAttribute("dir", "rtl");
      await fromMore(page, "tools-coinSelection");
      await page.getByTestId("coin-table").first().waitFor();
      await settle(page);
      const rows = await coinRows(page);
      expect(rows.length).toBeGreaterThan(2);
      for (const r of rows) {
        expect(r, r.text).toMatchObject({ overDate: false, overLabel: false, unitApart: false, overNext: false });
        // Read as one amount: the figure, then its unit, once.
        if (c.unit !== "dash") expect(r.text.split(c.name).length - 1, r.text).toBe(1);
      }
      await coinsWhole(page);
      // The figures still end in one column (a unit may go under its figure).
      const ends = await page.getByTestId("coin-table").first().locator(".data-list-title .amount-number").evaluateAll((els) => els.map((e) => Math.round(e.getBoundingClientRect().right)));
      expect(new Set(ends).size, ends.join(",")).toBe(1);
    });

test("Repair: while a stuck payment is settled its button is busy in its place, also on coming back", async ({ page }) => {
  await page.clock.setFixedTime(FIXTURE_NOW);
  await openPhone(page, "coinjoin-move");
  await page.evaluate(() => void (window.__dwFixture!.world.pending.platform!.fundUnknown = "recorded"));
  await fromMore(page, "tools-repair");
  const button = page.getByTestId("repair-resolve-paddr/0/funding");
  const outcome = page.getByTestId("repair-outcome");
  await button.scrollIntoViewIfNeeded();
  await settle(page);
  const before = await box(button);
  const release = await page.evaluateHandle(() => window.__dwFixture!.hold("resolve_stuck_funding"));
  await button.tap();
  await authorize(page, page.getByTestId("repair-confirm-ok"));
  await expect(outcome).toHaveText("Stopping…");
  await expect(button).toHaveAttribute("aria-busy", "true");
  await settle(page);
  expect(await box(button)).toEqual(before);
  await fromMore(page, "tools-peers");
  await page.getByTestId("peers-table").waitFor();
  await fromMore(page, "tools-repair");
  await expect(outcome).toHaveText("Stopping…");
  await expect(button).toHaveAttribute("aria-busy", "true");
  await button.scrollIntoViewIfNeeded();
  await fromMore(page, "tools-peers");
  await page.getByTestId("peers-table").waitFor();
  await release.evaluate((go) => go());
  await fromMore(page, "tools-repair");
  await expect(outcome).toContainText("Its coins come back once");
  await expect(outcome).toBeInViewport({ ratio: 1 });
});
