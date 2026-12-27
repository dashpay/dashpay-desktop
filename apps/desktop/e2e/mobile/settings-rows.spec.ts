import { expect, test, type Locator, type Page } from "./base";
import { fromMore, horizontalOverflow, openPhone, settle } from "./phone";

// Settings on a phone as the OS draws its own: grouped rows with a glyph, a value and a chevron,
// switches for on and off, destructive rows red in a group of their own; General kept to how
// amounts look, the rest in Advanced; every picker drawn over the screen without moving it.

const boxes = (all: Locator) => all.evaluateAll((els) => els.map((el) => JSON.stringify(el.getBoundingClientRect())));

async function noSideways(page: Page) {
  await settle(page);
  expect(await horizontalOverflow(page)).toEqual([]);
}

test("Security, Wallets, Backups and About are rows, not buttons or links, and no row trails an ellipsis", async ({ page }) => {
  await openPhone(page);
  for (const tab of ["security", "wallets", "backups", "about", "coinjoin", "general", "advanced"]) {
    await fromMore(page, `settings-${tab}`);
    const settings = page.getByTestId("page-settings");
    await settings.waitFor();
    await expect(settings).not.toContainText("…");
    // Security's Advanced options (the PIN's other ways to protect the wallet) holds a button of its own.
    if (tab !== "advanced") await expect(settings.locator(".settings-card .dash-button:visible:not(.settings-advanced *)")).toHaveCount(0);
    await noSideways(page);
    await page.getByTestId("compact-back").tap();
  }
});

test("a pushed Settings page is a plain section its top bar names, not the panel of a tab no one sees", async ({ page }) => {
  await openPhone(page);
  for (const tab of ["general", "security", "advanced"]) {
    await fromMore(page, `settings-${tab}`);
    const panel = page.getByTestId("page-settings").locator(".tab-panel");
    await expect(panel).toBeVisible();
    await expect(panel).not.toHaveAttribute("role", "tabpanel");
    await expect(panel).not.toHaveAttribute("aria-labelledby");
    await expect(panel).not.toHaveAttribute("id");
    await expect(page.getByRole("tabpanel")).toHaveCount(0);
    await page.getByTestId("compact-back").tap();
  }
});

test("Security: rows with a glyph and a chevron, auto-lock a value, Wipe a red row alone at the bottom", async ({ page }) => {
  await openPhone(page);
  await fromMore(page, "settings-security");
  const phrase = page.getByTestId("settings-security-recovery-phrase");
  await expect(phrase).toHaveClass(/settings-action/);
  await expect(phrase.locator(".more-row-icon")).toHaveCount(1);
  await expect(phrase.locator(".choice-row-chevron")).toHaveCount(1);
  await expect(page.getByTestId("settings-auto-lock")).toContainText("1 minute");
  const wipe = page.getByTestId("settings-wipe");
  await expect(wipe).toHaveClass(/is-destructive/);
  await expect(wipe.locator(".more-row-icon, .choice-row-chevron")).toHaveCount(0);
  await expect(page.getByTestId("settings-wipe-card").locator("button")).toHaveCount(1);
  await expect(page.locator(".page-settings .settings-card").last()).toHaveAttribute("data-testid", "settings-wipe-card");
  await expect(page.getByTestId("page-settings")).not.toContainText("don't ask again");
});

test("auto-lock's values open over the page: nothing on it moves, and a pick saves", async ({ page }) => {
  await openPhone(page);
  await fromMore(page, "settings-security");
  await page.getByTestId("settings-wipe").waitFor();
  await settle(page);
  const cards = page.locator(".page-settings .settings-card");
  const before = await boxes(cards);
  await page.getByTestId("settings-auto-lock").tap();
  const sheet = page.getByTestId("settings-auto-lock-sheet");
  await sheet.waitFor();
  await settle(page);
  expect(await boxes(cards)).toEqual(before);
  await sheet.getByRole("radio", { name: "5 minutes" }).tap();
  await expect(sheet).toHaveCount(0);
  await expect(page.getByTestId("settings-auto-lock")).toContainText("5 minutes");
  expect(await boxes(cards)).toEqual(before);
});

test("the gift-card country opens over the cards: nothing moves, and a pick changes the country", async ({ page }) => {
  await openPhone(page, "funded", "light", "&network=mainnet");
  await fromMore(page, "settings-advanced");
  await page.getByTestId("settings-gift-cards-bitrefill").check();
  await page.getByTestId("compact-back").tap();
  await fromMore(page, "explore-spend");
  await page.getByTestId("explore-filters").tap();
  const country = page.getByTestId("gift-country-select");
  await expect(country).toContainText("United States (USD)");
  await settle(page);
  const shown = page.locator('[data-testid="gift-country-select"], [data-testid="explore-filter-apply"]');
  const before = await boxes(shown);
  await country.tap();
  const sheet = page.getByTestId("gift-country-select-menu");
  await sheet.waitFor();
  await settle(page);
  expect(await boxes(shown)).toEqual(before);
  await expect(page.locator("main select")).toHaveCount(0);
  await sheet.getByTestId("gift-country-select-DE").tap();
  await expect(sheet).toHaveCount(0);
  await expect(country).toContainText("Germany");
});

test("the gift-card country starts as the system's region, and a pick is there again after a restart", async ({ page }) => {
  const open = async () => {
    await openPhone(page, "funded", "light", "&network=mainnet&region=DE");
    await fromMore(page, "explore-spend");
    await page.getByTestId("explore-filters").tap();
  };
  await open();
  const country = page.getByTestId("gift-country-select");
  await expect(country).toContainText("Germany (EUR)");
  await country.tap();
  await page.getByTestId("gift-country-select-ES").tap();
  await page.getByTestId("explore-filter-apply").tap();
  await expect(page.getByTestId("explore-filter-sheet")).toHaveCount(0);
  await open();
  await expect(country).toContainText("Spain (EUR)");
});

test("General keeps the look and the language; Local currency is its own page; how amounts look, the wallet's behaviour, gift cards and the network are in Advanced", async ({ page }) => {
  await openPhone(page, "fiat");
  await fromMore(page, "settings-general");
  const general = page.getByTestId("page-settings");
  for (const id of ["settings-theme-row", "settings-language-row"]) await expect(page.getByTestId(id)).toHaveCount(1);
  for (const id of ["settings-unit-row", "settings-decimals-row", "settings-currency-on", "settings-subtract-fee", "settings-show-masternodes-row", "settings-spend-unconfirmed", "settings-dust-on", "settings-gift-cards-piggycards", "settings-network-choice", "settings-username-in-requests", "settings-reset"])
    await expect(page.getByTestId(id)).toHaveCount(0);
  await expect(general).not.toContainText("Update now");
  await expect(page.getByTestId("settings-currency-status")).toHaveCount(0);
  await page.getByTestId("compact-back").tap();
  await fromMore(page, "settings-currency");
  await expect(page.getByTestId("settings-currency-on")).toHaveCount(1);
  await page.getByTestId("compact-back").tap();
  await fromMore(page, "settings-advanced");
  for (const id of ["settings-unit-row", "settings-decimals-row", "settings-subtract-fee", "settings-show-masternodes-row", "settings-spend-unconfirmed", "settings-dust-on", "settings-gift-cards-piggycards", "settings-network-choice", "settings-username-in-requests", "settings-reset"])
    await expect(page.getByTestId(id)).toHaveCount(1);
  const advanced = page.getByTestId("page-settings");
  await expect(advanced).not.toContainText("experimental");
  await expect(advanced).not.toContainText("Testnet coins have no value");
  await noSideways(page);
});

test("Reset options asks first, as the window does, and leaves the user where they were; CoinJoin's Restore defaults asks first too", async ({ page }) => {
  await openPhone(page);
  await fromMore(page, "settings-advanced");
  await page.getByTestId("settings-reset").tap();
  // Nothing is reset until the sheet's Reset.
  await expect(page.getByTestId("settings-reset-sheet")).toBeVisible();
  await expect(page.getByTestId("settings-reset-done")).toHaveCount(0);
  // A phone's sheet closes by its × (C2-14).
  await page.getByTestId("settings-reset-sheet").getByRole("button", { name: "Close", exact: true }).tap();
  await expect(page.getByTestId("settings-reset-sheet")).toHaveCount(0);
  await expect(page.getByTestId("settings-reset-done")).toHaveCount(0);
  await page.getByTestId("settings-reset").tap();
  await page.getByTestId("settings-reset-confirm").tap();
  await expect(page.getByTestId("settings-reset-sheet")).toHaveCount(0);
  await expect(page.getByTestId("settings-reset-done")).toBeVisible();
  // The early-release notice once acknowledged stays acknowledged: Settings stays on screen.
  await expect(page.getByRole("button", { name: "I understand" })).toHaveCount(0);
  await expect(page.getByTestId("page-settings")).toBeVisible();
  await page.getByTestId("compact-back").tap();
  await fromMore(page, "settings-coinjoin");
  await page.getByTestId("settings-coinjoin-restore").tap();
  await page.getByTestId("settings-coinjoin-restore-confirm").tap();
  await expect(page.getByTestId("settings-coinjoin-restore-sheet")).toHaveCount(0);
  await expect(page.getByTestId("settings-coinjoin-done")).toBeVisible();
});

test("Wallets: each wallet's rows, and Remove wallet red in a group of its own that still asks", async ({ page }) => {
  await openPhone(page, "two-wallets");
  await fromMore(page, "settings-wallets");
  const wallets = page.locator(".settings-wallet");
  await expect(wallets).toHaveCount(2);
  const first = wallets.first();
  await expect(first.locator(".settings-wallet-actions .settings-action").first()).toBeVisible();
  await expect(first.locator(".settings-wallet-danger [data-testid$='-remove']")).toHaveClass(/is-destructive/);
  await expect(page.locator(".settings-wallet-actions [data-testid$='-remove']")).toHaveCount(0);
  await noSideways(page);
  // Remove still asks first.
  const remove = page.locator(".settings-wallet-danger [data-testid$='-remove']:enabled").first();
  await remove.tap();
  await expect(page.getByTestId("settings-remove-sheet")).toBeVisible();
});

test("About names the release and its commit; the whole build is one tap away to copy; no desktop user agent anywhere", async ({ page }) => {
  await openPhone(page);
  await fromMore(page, "settings-about");
  const version = page.getByTestId("settings-about-version");
  await expect(version).toContainText(/\d+\.\d+\.\d+/);
  await expect(version).not.toContainText("-dev");
  await expect(version).toContainText("0.1.0 · 1a2b3c4");
  await version.tap();
  const build = page.getByTestId("settings-about-build");
  await expect(build).toContainText(/\d+\.\d+\.\d+/);
  await expect(build.getByRole("button")).toHaveCount(1);
  await expect(page.getByTestId("page-settings")).not.toContainText("dashpay-desktop");
  await page.goBack();
  await expect(page.getByTestId("settings-about-links")).toHaveCount(0);
  await page.getByTestId("compact-back").tap();
  await fromMore(page, "tools-information");
  await page.getByTestId("tools-information").waitFor();
  await expect(page.getByTestId("tools-information")).not.toContainText("User Agent");
});

test("a few values open in a dropdown over the sheet: Report a problem's kind", async ({ page }) => {
  await openPhone(page);
  await fromMore(page, "help-contact");
  const kind = page.getByTestId("contact-support-kind");
  await expect(kind).toContainText("Issue");
  const below = page.getByTestId("contact-support-diagnostics");
  await settle(page);
  const before = await below.boundingBox();
  await kind.tap();
  await page.getByTestId("contact-support-kind-menu").waitFor();
  expect(await below.boundingBox()).toEqual(before);
  await page.getByRole("option").nth(1).tap();
  await expect(page.getByTestId("contact-support-kind-menu")).toHaveCount(0);
  await expect(page.getByTestId("contact-support-diagnostics")).toContainText(/feature/i);
});

test("the gift-card sign-up asks for an email and nothing else", async ({ page }) => {
  await openPhone(page, "funded", "light", "&network=mainnet");
  await fromMore(page, "settings-advanced");
  await page.getByTestId("settings-gift-cards-piggycards").check();
  await page.getByTestId("compact-back").tap();
  await fromMore(page, "explore-spend");
  await page.getByTestId("explore-my-cards").tap();
  await page.getByTestId("gift-accounts-toggle").tap();
  const panel = page.getByTestId("piggy-account-panel");
  await expect(panel.locator("input:not([type=checkbox]), select, .select-trigger")).toHaveCount(1);
  await panel.getByLabel("Email", { exact: true }).fill("fixture@example.invalid");
  await panel.getByLabel("I accept the PiggyCards terms and conditions").check();
  await panel.getByRole("button", { name: "Send email code" }).tap();
  await expect(panel.getByLabel("Email code", { exact: true })).toBeVisible();
});

test("a long list's sheet scrolls to the values at the bottom, picks one and opens again at it", async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 600 });
  await openPhone(page, "governance");
  await fromMore(page, "masternodes");
  await page.getByTestId("masternodes-tabs-governance").tap();
  await page.getByTestId("governance-create").tap();
  await page.getByTestId("create-name").fill("desktop-translations");
  await page.getByTestId("create-url").fill("https://www.dashcentral.org/p/desktop-translations");
  await page.getByTestId("create-continue").tap();
  const count = page.getByTestId("create-count");
  await count.scrollIntoViewIfNeeded();
  await count.tap();
  const sheet = page.getByTestId("create-count-sheet");
  await sheet.waitFor();
  await settle(page);
  const body = sheet.locator(":scope > .sheet-body");
  const last = sheet.getByTestId("create-count-12");
  const lastInView = async () => {
    const [b, l] = [(await body.boundingBox())!, (await last.boundingBox())!];
    return l.y >= b.y - 1 && l.y + l.height <= b.y + b.height + 1;
  };
  const sizes = await body.evaluate((el) => ({ client: el.clientHeight, scroll: el.scrollHeight }));
  expect(sizes.scroll).toBeGreaterThan(sizes.client);
  expect(await lastInView()).toBe(false);
  await body.evaluate((el) => el.scrollTo(0, el.scrollHeight));
  expect(await lastInView()).toBe(true);
  await last.tap();
  await expect(sheet).toHaveCount(0);
  await expect(count).toHaveAttribute("data-value", "12");
  await count.tap();
  await sheet.waitFor();
  await settle(page);
  await expect(last).toHaveAttribute("aria-checked", "true");
  expect(await lastInView()).toBe(true);
});

test("a date opens a calendar over the page: days after the last allowed are off, arrows move a day, the title jumps to a year", async ({ page }) => {
  await openPhone(page);
  await fromMore(page, "tools-repair");
  const field = page.getByTestId("repair-birth-day");
  await field.scrollIntoViewIfNeeded();
  await settle(page);
  const save = page.getByTestId("repair-birth-save");
  const before = await save.boundingBox();
  await field.tap();
  const sheet = page.getByTestId("repair-birth-day-sheet");
  await sheet.waitFor();
  await settle(page);
  expect(await save.boundingBox()).toEqual(before);
  await expect(page.locator("input[type=date]")).toHaveCount(0);
  // Six weeks always, whatever the month.
  const days = sheet.locator(".date-grid > .date-day");
  await expect(days).toHaveCount(42);
  // Nothing after today (the field's max) can be picked.
  const tomorrow = new Date(Date.now() + 86_400_000);
  const next = `${tomorrow.getFullYear()}-${String(tomorrow.getMonth() + 1).padStart(2, "0")}-${String(tomorrow.getDate()).padStart(2, "0")}`;
  const nextDay = sheet.getByTestId(`repair-birth-day-day-${next}`);
  if ((await nextDay.count()) > 0) await expect(nextDay).toBeDisabled();
  // A day reads its whole date.
  await expect(sheet.locator(".date-day[data-day]").first()).toHaveAttribute("aria-label", /\d{4}/);
  // Years, then months, then the day: three taps back to 2015.
  await sheet.getByTestId("repair-birth-day-title").tap();
  for (let i = 0; i < 3 && !(await sheet.getByTestId("repair-birth-day-year-2015").isVisible()); i++) await sheet.getByTestId("repair-birth-day-prev").tap();
  await sheet.getByTestId("repair-birth-day-year-2015").tap();
  await sheet.getByTestId("repair-birth-day-month-3").tap();
  await sheet.getByTestId("repair-birth-day-day-2015-03-10").focus();
  await page.keyboard.press("ArrowRight");
  await expect(sheet.getByTestId("repair-birth-day-day-2015-03-11")).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(sheet).toHaveCount(0);
  await expect(field).toHaveAttribute("data-value", "2015-03-11");
  await expect(field).toContainText("2015");
});

test("a date sheet opens on today when the latest day allowed is today; an arrow past it moves nothing, focus included", async ({ page }) => {
  await openPhone(page);
  await fromMore(page, "tools-repair");
  await page.getByTestId("repair-from").tap();
  await page.getByTestId("repair-from-date").tap();
  await page.getByTestId("repair-rescan-day").tap();
  const sheet = page.getByTestId("repair-rescan-day-sheet");
  const now = new Date();
  const text = `${now.getFullYear()}-${String(now.getMonth() + 1).padStart(2, "0")}-${String(now.getDate()).padStart(2, "0")}`;
  const day = sheet.getByTestId(`repair-rescan-day-day-${text}`);
  await expect(day).toHaveAttribute("aria-current", "date");
  await day.focus();
  await page.keyboard.press("ArrowRight");
  await expect(day).toBeFocused();
  const prev = sheet.getByTestId("repair-rescan-day-prev");
  await prev.focus();
  await page.keyboard.press("Enter");
  await expect(prev).toBeFocused();
  await expect(sheet.locator(".date-day[tabindex='0']")).toBeEnabled();
});

test("the currency sheet keeps its height while a search matches nothing", async ({ page }) => {
  await openPhone(page, "fiat");
  await fromMore(page, "settings-currency");
  await page.getByTestId("settings-currency-fold").tap();
  const sheet = page.getByTestId("settings-currency-fold-sheet");
  await sheet.waitFor();
  await settle(page);
  const before = await sheet.boundingBox();
  await page.getByTestId("settings-currency-search").fill("zzz");
  await expect(sheet.getByRole("status")).toHaveText("No match");
  await settle(page);
  expect(await sheet.boundingBox()).toEqual(before);
});

test("every currency in the picker has a name and a flag or its symbol, never its code twice or a stray letter", async ({ page }) => {
  await openPhone(page, "fiat-every-currency");
  await fromMore(page, "settings-currency");
  await page.getByTestId("settings-currency-fold").tap();
  const sheet = page.getByTestId("settings-currency-fold-sheet");
  await sheet.waitFor();
  const rows = await sheet.locator(".currency-choice").evaluateAll((els) =>
    els.map((el) => ({
      code: el.querySelector(".currency-choice-code")?.textContent ?? "",
      name: el.querySelector(".currency-choice-name")?.textContent ?? "",
      mark: el.querySelector(".currency-flag")?.textContent ?? "",
    })),
  );
  expect(rows.length).toBeGreaterThan(150);
  expect(rows.filter((r) => r.name === r.code || /^[A-Z]$/.test(r.mark) || r.mark === "").map((r) => r.code)).toEqual([]);
  for (const code of ["ANG", "AOA", "AWG", "XAF", "XOF"]) await expect(sheet.getByTestId(`settings-currency-${code}`).locator(".currency-choice-name")).not.toHaveText(code);
  await page.getByTestId("settings-currency-search").fill("franc");
  await expect(sheet.getByTestId("settings-currency-XOF")).toBeVisible();
});

for (const [lang, edge] of [
  ["", "left"],
  ["ar", "right"],
] as const)
  test(`the language list lines up on one edge${lang ? ` in an app set to ${lang}` : ""}, each name in its own script`, async ({ page }) => {
    await openPhone(page, "funded", "light", lang ? `&lang=${lang}` : "");
    await fromMore(page, "settings-general");
    await page.getByTestId("settings-language-row").tap();
    const sheet = page.getByTestId("settings-language-row-sheet");
    await sheet.waitFor();
    await settle(page);
    const edges = await sheet.locator(".choice-option-label").evaluateAll(
      (els, side) => els.map((el) => {
        const text = el.firstElementChild ?? el;
        const range = document.createRange();
        range.selectNodeContents(text);
        const box = range.getBoundingClientRect();
        return Math.round(side === "left" ? box.left : box.right);
      }),
      edge,
    );
    expect(new Set(edges).size, edges.join(",")).toBe(1);
    await expect(sheet.locator('bdi[lang="ar"]')).toHaveAttribute("dir", "rtl");
  });

test("the currency list starts with the common ones, and a search finds a currency by any of its names", async ({ page }) => {
  await openPhone(page, "fiat-every-currency");
  await fromMore(page, "settings-currency");
  await page.getByTestId("settings-currency-fold").tap();
  const sheet = page.getByTestId("settings-currency-fold-sheet");
  const common = sheet.getByTestId("settings-currency-common").locator(".currency-choice-code");
  await expect(common.first()).toBeVisible();
  const codes = await common.allTextContents();
  for (const c of ["USD", "EUR", "GBP"]) expect(codes).toContain(c);
  expect(new Set(codes).size).toBe(codes.length);
  expect(codes.length).toBeLessThanOrEqual(5);
  await expect(sheet.getByTestId("settings-currency-all").locator(".currency-choice", { hasText: "US Dollar" })).toHaveCount(0);
  const search = page.getByTestId("settings-currency-search");
  await search.fill("dollar");
  await expect(sheet.getByTestId("settings-currency-USD")).toBeVisible();
  await expect(sheet.getByTestId("settings-currency-common")).toHaveCount(0);
  await search.fill("rial");
  await expect(sheet.getByTestId("settings-currency-OMR")).toBeVisible();
  await search.fill("kwd");
  await expect(sheet.getByTestId("settings-currency-KWD")).toBeVisible();
});

for (const [query, row, lands] of [
  ["xpub", "more-find-xpub", "settings-wallets"],
  ["extended public", "more-find-xpub", "settings-wallets"],
  ["masternode keys", "more-find-mn-keys", "mn-keys"],
  ["private key", "more-find-import-keys", "settings-import-card"],
] as const)
  test(`More's search finds "${query}" and opens it in two taps`, async ({ page }) => {
    await openPhone(page);
    await page.getByTestId("tab-more").tap();
    await page.getByTestId("more-search").fill(query);
    await page.getByTestId("more-results").getByTestId(row).tap();
    await expect(page.getByTestId(lands).first()).toBeVisible();
  });

test("More's search leaves the masternode keys out while Show Masternodes is Off", async ({ page }) => {
  await openPhone(page);
  await fromMore(page, "settings-advanced");
  await page.getByTestId("settings-show-masternodes-row").tap();
  await page.getByTestId("settings-show-masternodes-off").tap();
  await page.getByTestId("compact-back").tap();
  await page.getByTestId("more-list-settings").waitFor();
  await page.getByTestId("compact-back").tap();
  await page.getByTestId("more-search").fill("masternode keys");
  await expect(page.getByTestId("more-results").or(page.getByTestId("more-no-results")).first()).toBeVisible();
  await expect(page.getByTestId("more-find-mn-keys")).toHaveCount(0);
});

test("Advanced lists no experimental features on a release phone", async ({ page }) => {
  await openPhone(page, "funded", "light", "&network=mainnet");
  await fromMore(page, "settings-advanced");
  await page.getByTestId("settings-reset").waitFor();
  await expect(page.getByTestId("settings-experimental")).toHaveCount(0);
});

for (const [feature, on] of [["protxSending", true], ["shieldedSpends", false]] as const)
  test(`Advanced shows them on a release phone whose ${feature} was turned ${on ? "on" : "off"}, and turns it back`, async ({ page }) => {
    await page.addInitScript(
      ([feature, on]) => {
        Object.defineProperty(window, "__dwFixture", {
          configurable: true,
          set(fixture: NonNullable<typeof window.__dwFixture>) {
            fixture.world.settings.ui = { ...fixture.world.settings.ui, experimentalOverrides: { mainnet: { [feature]: on } } };
            Object.defineProperty(window, "__dwFixture", { value: fixture, writable: true });
          },
        });
      },
      [feature, on] as const,
    );
    await openPhone(page, "funded", "light", "&network=mainnet");
    await fromMore(page, "settings-advanced");
    await page.getByTestId("settings-experimental-reset").tap();
    await expect(page.getByTestId(`settings-experimental-${feature}`)).toBeChecked({ checked: !on });
    await expect(page.getByTestId("settings-experimental")).toBeVisible();
  });

test("Advanced exposes experimental feature overrides and Restore defaults without sideways overflow", async ({ page }) => {
  await openPhone(page, "funded", "light", "&network=mainnet&experiments=1");
  await fromMore(page, "settings-advanced");
  const card = page.getByTestId("settings-experimental");
  await expect(card).toBeVisible();
  const protx = page.getByTestId("settings-experimental-protxSending");
  const reset = page.getByTestId("settings-experimental-reset");
  await expect(protx).not.toBeChecked();
  await expect(reset).toBeDisabled();
  await expect(page.getByTestId("settings-experimental-mainnet-warning")).toBeVisible();
  await protx.click();
  await expect(page.getByTestId("settings-experimental-confirm")).toBeVisible();
  await page.getByTestId("settings-experimental-confirm-confirm").tap();
  await expect(protx).toBeChecked();
  await expect(page.getByTestId("settings-experimental-active-warning")).toBeVisible();
  await expect(reset).toBeEnabled();
  await noSideways(page);
  await reset.tap();
  await expect(protx).not.toBeChecked();
  await expect(page.getByTestId("settings-experimental-active-warning")).toHaveCount(0);
  await expect(reset).toBeDisabled();
});

test("Backups: Off asks nothing, and a count chosen after it that would prune the backups kept meanwhile asks first", async ({ page }) => {
  await openPhone(page, "funded", "light", "&unlock=passphrase");
  await fromMore(page, "settings-backups");
  await page.getByTestId("page-settings").waitFor();
  const keep = () => page.evaluate(() => window.__dwFixture!.world.settings.keep);
  const pick = async (n: number) => {
    await page.getByTestId("settings-backup-keep").tap();
    await page.getByTestId(`settings-backup-keep-${n}`).tap();
  };
  const confirm = page.getByTestId("settings-backup-keep-confirm");
  await pick(0);
  await expect.poll(keep).toBe(0);
  await settle(page);
  await expect(confirm).toHaveCount(0);
  await pick(1);
  await expect(confirm).toHaveText("Keep 1");
  await expect(page.getByTestId("settings-backup-keep-sheet").filter({ has: confirm })).toContainText("Keep fewer automatic backups?");
  expect(await keep()).toBe(0);
  await confirm.tap();
  await expect.poll(keep).toBe(1);
  await noSideways(page);
});
