import { expect, test, type Page } from "./base";
import { NAMED_CURRENCIES } from "../../src/format/currencies";
import { fromMore, openPhone, settle, startPaintedTops, stopPaintedTops, tab } from "./phone";

// A phone's Settings hub (More ▸ Settings) lists each settings page once: Security is More's own row
// (one entry, one tap), not the hub's too. Local currency is a hub row of its own, showing what is
// shown (a currency's code, or Off), and opens a page holding only its card; General keeps the look
// and the language, and how amounts look is Advanced's first card (Amounts). Every way into a Settings
// page lands on that page.

// CoinJoin's row is there only for a wallet that asked for CoinJoin (more-hub.spec.ts).
const HUB = ["general", "currency", "wallets", "backups", "advanced", "about"];
const title = (page: Page) => page.getByTestId("compact-title");

async function settingsHub(page: Page) {
  await tab(page, "more");
  await page.getByTestId("more-settings").tap();
  await expect(page.getByTestId("more-list-settings")).toBeVisible();
}

test("the Settings hub lists each page once, Local currency second, and no Security", async ({ page }) => {
  await openPhone(page, "funded");
  await settingsHub(page);
  const ids = await page.getByTestId("more-list-settings").locator(".more-row").evaluateAll((rows) => rows.map((r) => (r as HTMLElement).dataset.testid));
  expect(ids).toEqual(HUB.map((id) => `more-settings-${id}`));
  // Each row opens its page, named by it, and Back is the hub again.
  for (const id of HUB) {
    const row = page.getByTestId(`more-settings-${id}`);
    const name = (await row.locator(".more-row-title").innerText()).trim();
    await row.tap();
    await expect(title(page)).toHaveText(name);
    await page.getByTestId("compact-back").tap();
    await expect(page.getByTestId("more-list-settings")).toBeVisible();
  }
});

test("Security is one tap from More, and Back from it is More", async ({ page }) => {
  await openPhone(page, "funded");
  await tab(page, "more");
  await page.getByTestId("more-settings-security").tap();
  await expect(title(page)).toHaveText("Security");
  await page.getByTestId("compact-back").tap();
  await expect(page.getByTestId("page-more")).toBeVisible();
  await expect(page.getByTestId("more-list-settings")).toHaveCount(0);
  // The search finds it once, and it opens the same page.
  await page.getByTestId("more-search").fill("Security");
  await expect(page.getByTestId("more-results").getByTestId("more-settings-security")).toHaveCount(1);
  await page.getByTestId("more-results").getByTestId("more-settings-security").tap();
  await expect(title(page)).toHaveText("Security");
});

test("Local currency: its row says the currency shown, or Off, and opens a page with only its card", async ({ page }) => {
  await openPhone(page, "funded");
  await settingsHub(page);
  const row = page.getByTestId("more-settings-currency");
  const value = row.locator(".more-row-value bdi");
  await expect(value).toHaveText(/^[A-Z]{3}$/);
  const code = (await value.innerText()).trim();
  await row.tap();
  await expect(title(page)).toHaveText("Local currency");
  await expect(page.getByTestId("settings-currency")).toBeVisible();
  const main = page.getByTestId("page-settings");
  const cards = await main.locator(".settings-card").evaluateAll((cs) => cs.filter((c) => c.getClientRects().length > 0 || [...c.children].some((k) => k.getClientRects().length > 0)).map((c) => (c as HTMLElement).dataset.testid));
  expect(cards).toEqual(["settings-currency"]);
  await expect(page.getByTestId("settings-currency-fold")).toContainText(code);
  // Off: the row says so.
  await page.getByTestId("settings-currency-on").uncheck();
  await page.getByTestId("compact-back").tap();
  await expect(value).toHaveText("Off");
});

test("General holds the look and the language, and nothing of Local currency or of how amounts look", async ({ page }) => {
  await openPhone(page, "funded");
  await fromMore(page, "settings-general");
  await expect(title(page)).toHaveText("General");
  await expect(page.getByTestId("settings-display")).toBeVisible();
  const main = page.getByTestId("page-settings");
  const cards = await main.locator(".settings-card").evaluateAll((cs) => cs.filter((c) => c.getClientRects().length > 0 || [...c.children].some((k) => k.getClientRects().length > 0)).map((c) => (c as HTMLElement).dataset.testid));
  expect(cards).toEqual(["settings-display"]);
  for (const id of ["settings-theme-row", "settings-language-row"]) await expect(page.getByTestId(id)).toBeVisible();
  for (const id of ["settings-unit-row", "settings-decimals-row"]) await expect(page.getByTestId(id)).toHaveCount(0);
  await expect(page.getByTestId("settings-currency")).toHaveCount(0);
  // No heading or empty room left after the card: the page ends with it.
  const gap = await main.evaluate((m) => {
    // A card is its children's boxes (an iPhone's card draws none of its own).
    const bottom = (e: Element) => Math.max(...[e, ...e.querySelectorAll("*")].flatMap((x) => [...x.getClientRects()].map((r) => r.bottom)));
    const card = m.querySelector<HTMLElement>('[data-testid="settings-display"]')!;
    const after = [...m.querySelectorAll<HTMLElement>("h2, h3, .settings-card, section")].filter((e) => !card.contains(e) && e.getClientRects().length > 0 && e.getBoundingClientRect().top > bottom(card));
    return after.map((e) => e.className);
  });
  expect(gap).toEqual([]);
});

test("the search finds Local currency, not General, and opens its page", async ({ page }) => {
  await openPhone(page, "funded");
  await tab(page, "more");
  await page.getByTestId("more-search").fill("currency");
  const results = page.getByTestId("more-results");
  await expect(results.getByTestId("more-settings-currency")).toHaveCount(1);
  await expect(results.getByTestId("more-settings-general")).toHaveCount(0);
  await results.getByTestId("more-settings-currency").tap();
  await expect(title(page)).toHaveText("Local currency");
  await expect(page.getByTestId("settings-currency")).toBeVisible();
  // The network setting is a screen down a phone's Advanced: "network" opens Advanced at it.
  await tab(page, "more");
  await page.getByTestId("more-search").fill("network");
  await expect(results.getByTestId("more-settings-advanced")).toHaveCount(0);
  await results.getByTestId("more-find-network").tap();
  await expect(title(page)).toHaveText("Advanced");
  await expect(page.getByTestId("settings-network")).toBeInViewport();
});

// The value cell keeps the room of its widest codes: no currency the picker offers draws wider, so
// none can wrap the row or move it when it loads.
test("every offered currency's code fits Local currency's reserved cell", async ({ page }) => {
  await openPhone(page, "fiat", "light", "&textScale=1.3");
  await settingsHub(page);
  const cell = page.getByTestId("more-settings-currency").locator(".more-row-value-room");
  await expect(cell.locator("bdi")).not.toHaveText("");
  const over = await cell.evaluate((room, codes) => {
    const width = (el: Element) => el.getBoundingClientRect().width;
    const reserved = Math.max(...[...room.querySelectorAll(".more-row-value-sizer")].map(width));
    const probe = room.querySelector("bdi")!.cloneNode() as HTMLElement;
    probe.style.cssText = "position:absolute;visibility:hidden;white-space:nowrap";
    room.append(probe);
    const wider = codes.filter((code) => {
      probe.textContent = code;
      return width(probe) > reserved + 0.01;
    });
    probe.remove();
    return wider;
  }, NAMED_CURRENCIES);
  expect(NAMED_CURRENCIES.length).toBeGreaterThan(100);
  expect(over).toEqual([]);
});

// Every language, at the smallest phone and the largest text, with prices on (a code), Off, on by
// default on a first run, and with the first read of the setting held: from the first frame the
// hub is drawn to the last, no hub row moves or changes height (Local currency's value cell keeps
// the room of the widest value it can show), and Local currency's row is one line, its title and
// value whole.
const LANGS = ["en", "ar", "de", "es", "fr", "it", "pl", "uk", "ja", "ko", "pt-BR", "ru", "tr", "zh-Hans"];
const STATES = [
  { name: "prices on", scenario: "fiat", extra: "" },
  { name: "prices off", scenario: "fiat-off", extra: "" },
  { name: "a first run", scenario: "funded", extra: "" },
  { name: "its first read held", scenario: "funded", extra: "&hold=rates_status" },
];
for (const lang of LANGS)
  for (const state of STATES)
    test(`${lang}, ${state.name}, 360×640 at text ×1.3: no hub row moves, and Local currency's row is one line, whole`, async ({ page }, info) => {
      await page.setViewportSize({ width: 360, height: 640 });
      const os = info.project.name.startsWith("android") ? "android" : "ios";
      await openPhone(page, state.scenario, "light", `&lang=${lang}&textScale=1.3&safeTop=24&safeBottom=16${state.extra}`, os);
      await tab(page, "more");
      // Each frame the hub is drawn in: every row's top (from the list's) and height.
      await page.evaluate(() => {
        const w = window as unknown as { __hub: string[]; __on: boolean };
        w.__hub = [];
        w.__on = true;
        const look = () => {
          const list = document.querySelector('[data-testid="more-list-settings"]');
          if (list) {
            const top = list.getBoundingClientRect().top;
            w.__hub.push(
              [...list.querySelectorAll<HTMLElement>(".more-row")]
                .map((r) => ((b) => `${r.dataset.testid}:${Math.round(b.top - top)},${Math.round(b.height)}`)(r.getBoundingClientRect()))
                .join(" "),
            );
          }
          if (w.__on) requestAnimationFrame(look);
        };
        requestAnimationFrame(look);
      });
      await page.getByTestId("more-settings").tap();
      await expect.poll(() => page.evaluate(() => (window as unknown as { __hub: string[] }).__hub.length)).toBeGreaterThan(0);
      const value = page.getByTestId("more-settings-currency").locator(".more-row-value bdi");
      if (state.extra) {
        await page.waitForTimeout(300);
        await expect(value).toHaveText("");
        await page.evaluate(() => window.__dwFixture!.release("rates_status"));
      }
      await expect(value).toHaveText(/\S/, { timeout: 20_000 });
      await settle(page);
      const frames = await page.evaluate(() => {
        const w = window as unknown as { __hub: string[]; __on: boolean };
        w.__on = false;
        return w.__hub;
      });
      expect([...new Set(frames)], "the hub's rows, frame by frame").toEqual([frames[0]]);
      const fit = await page.getByTestId("more-settings-currency").evaluate((r) => {
        const t = r.querySelector<HTMLElement>(".more-row-title")!;
        const v = r.querySelector<HTMLElement>(".more-row-value")!;
        const lines = (e: HTMLElement) => {
          const range = document.createRange();
          range.selectNodeContents(e);
          return new Set([...range.getClientRects()].map((x) => Math.round(x.top))).size;
        };
        const general = document.querySelector<HTMLElement>('[data-testid="more-settings-general"]')!;
        return { title: lines(t), titleWhole: t.scrollWidth <= t.clientWidth + 1, valueWhole: v.scrollWidth <= v.clientWidth + 1, height: Math.round(r.getBoundingClientRect().height) === Math.round(general.getBoundingClientRect().height) };
      });
      expect(fit).toEqual({ title: 1, titleWhole: true, valueWhole: true, height: true });
    });

// Every jump into a Settings page lands on it.
test("Settings jumps land on their page: Wallets' and Backups' finds, Home's backup reminder, CoinJoin's settings", async ({ page }) => {
  await openPhone(page, "funded");
  await tab(page, "more");
  await page.getByTestId("more-search").fill("xpub");
  await page.getByTestId("more-results").locator(".more-row").first().tap();
  await expect(title(page)).toHaveText("Wallets");
  await tab(page, "more");
  await page.getByTestId("more-search").fill("Import");
  await page.getByTestId("more-results").getByTestId("more-find-import-keys").tap();
  await expect(title(page)).toHaveText("Backups");
  await fromMore(page, "coinJoin");
  await page.getByTestId("coinjoin-open-settings").tap();
  await expect(title(page)).toHaveText("CoinJoin");
  await expect(page.getByTestId("settings-coinjoin")).toBeVisible();
});

test("Edit profile's Open Settings, with pictures off, lands on the setting it names", async ({ page }) => {
  await openPhone(page, "dashpay-pictures-off");
  await fromMore(page, "profile");
  await page.getByTestId("profile-edit").tap();
  await page.getByTestId("edit-profile-open-settings").tap();
  await expect(page.getByTestId("settings-contact-pictures")).toBeVisible();
  await expect(page.getByTestId("settings-contact-pictures")).toBeInViewport();
});

// Cold (Settings not yet opened), on a slow engine, and with the reads behind the Wallet and Dust cards above
// it held until the card has landed, Open Settings lands with the privacy card on screen in every frame it is
// drawn, and holds it there while those cards fill in above. Each frame is read as it was painted.
const HELD = ["spend_unconfirmed_change", "dust_protection"];
for (const [name, extra] of [
  ["cold", ""],
  ["slow engine", "&delay=400"],
  ["the cards above it read late", HELD.map((c) => `&hold=${c}`).join("")],
] as const)
  test(`Edit profile's Open Settings lands on the privacy card and holds it (${name})`, async ({ page }) => {
    await openPhone(page, "dashpay-pictures-off", "light", extra);
    await fromMore(page, "profile");
    await page.getByTestId("profile-edit").tap();
    const open = page.getByTestId("edit-profile-open-settings");
    await open.waitFor();
    await settle(page);
    // Each frame as it is painted (read just before paint).
    await startPaintedTops(page, "settings-privacy");
    await open.tap();
    await expect(page.getByTestId("settings-contact-pictures")).toBeVisible({ timeout: 15_000 });
    if (extra.includes("hold=")) {
      // Five frames with the card drawn, then the cards above it arrive.
      await page.waitForFunction(() => (window as unknown as { __painted: (number | null)[] }).__painted.filter((t) => t !== null).length >= 5);
      await expect(page.getByTestId("settings-dust")).toHaveCount(0);
      await page.evaluate((held) => held.forEach((c) => window.__dwFixture!.release(c as never)), HELD);
      await page.getByTestId("settings-dust").waitFor();
    }
    await settle(page);
    await page.waitForTimeout(1000);
    const tops = (await stopPaintedTops(page)).filter((t): t is number => t !== null);
    const view = page.viewportSize()!.height;
    const bar = (await page.getByTestId("compact-topbar").boundingBox())!;
    expect(tops.length).toBeGreaterThan(10);
    expect(tops.filter((t) => t < bar.y + bar.height - 1 || t > view - 40), `tops ${[...new Set(tops)].join(", ")}`).toEqual([]);
    expect([...new Set(tops)], "the card never moves once drawn").toEqual([tops[0]]);
  });

test("a Local currency page open as the window widens out of the phone layout shows General, where a window keeps it", async ({ page }) => {
  await openPhone(page, "funded");
  await fromMore(page, "settings-currency");
  await expect(page.getByTestId("settings-currency")).toBeVisible();
  await page.setViewportSize({ width: 1280, height: 820 });
  await expect(page.locator("html")).not.toHaveAttribute("data-layout", "compact");
  await expect(page.getByTestId("settings-tabs-general")).toHaveAttribute("aria-selected", "true");
  await expect(page.getByTestId("settings-currency")).toBeVisible();
  await expect(page.getByTestId("settings-display")).toBeVisible();
});
