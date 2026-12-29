import { expect, test, type Page } from "@playwright/test";
import type { World } from "../src/fixture/scenarios";
import { fiatText } from "../src/format/fiat";
import { homeBalance } from "../src/format/homeBalance";
import { shieldedReading } from "../src/api/queries";
import type { ShieldedStatus } from "../src/api/generated/types";
import { MAIN_PHRASE } from "../src/fixture/vault";
import { seriousAxeViolations } from "./axe";
import { fillSearch, fixtureUrl, fontsReady, THEMES, trackPageErrors, type Theme } from "./helpers";
import type { TxRow } from "../src/api/generated/types";

// MP-01 on the fixture backend (src/fixture/rates.ts): the Home hero and breakdown in fiat, the
// stale, volatile and unavailable lines, discreet mode, prices on by default without a question
// (fiat/consent.tsx), Settings ▸ General ▸ Local currency, and Activity with the transaction detail
// (the value now, and the price stamp a payment was first seen with). Prices are Mainnet's; Testnet
// shows them too (`fiat-testnet`), unstamped; the other testnet scenarios never turned them on.

async function open(page: Page, scenario: string, theme: Theme = "light") {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl(scenario, theme));
  await page.locator("[data-testid=onboarding], [data-testid=hero]").first().waitFor();
  return errors;
}

const world = <T>(page: Page, read: (w: World) => T) => page.evaluate(`(${read.toString()})(window.__dwFixture.world)`) as Promise<T>;
const navigate = (page: Page, route: "home" | "settings" | "activity") => page.evaluate((route) => window.__dwFixture!.shellCommand({ kind: "navigate", route }), route);

/** The hero's total and each pool in duffs, as Home adds them up from the same commands. */
async function totals(page: Page) {
  const [core, shielded, platform] = await page.evaluate(async () => {
    const w = window.__dwFixture!.world;
    const walletId = w.wallets[0].summary.walletId;
    const invoke = (window as unknown as { __TAURI_INTERNALS__: { invoke(c: string, a: unknown): Promise<unknown> } }).__TAURI_INTERNALS__.invoke;
    return [w.wallets[0].summary.balances!, await invoke("shielded_status", { walletId }), await invoke("platform_addresses", { walletId })] as const;
  });
  return homeBalance(core, shieldedReading(shielded as ShieldedStatus | null), (platform as { duffs: number } | null)?.duffs ?? "absent");
}

test("fresh USD: the hero and each breakdown row show their value, from the exact integer", async ({ page }) => {
  const errors = await open(page, "fiat");
  const home = await totals(page);
  await expect(page.getByTestId("hero-fiat")).toHaveText(fiatText(home.total, "49.0967", "USD", "en-US")!);
  await expect(page.getByTestId("breakdown-core-fiat")).toHaveText(fiatText(home.pools.core!, "49.0967", "USD", "en-US")!);
  await expect(page.getByTestId("hero-fiat")).not.toHaveClass(/is-stale/);
  await expect(page.getByTestId("hero-rates-note")).toHaveCount(0);
  // The band grows by the fiat line only.
  const band = await page.getByTestId("hero-band").boundingBox();
  expect(Math.round(band!.height)).toBe(236 + 18);
  const breakdown = (await page.getByTestId("hero-breakdown").boundingBox())!;
  const shortcuts = (await page.getByTestId("shortcut-card").boundingBox())!;
  expect(breakdown.y + breakdown.height).toBeLessThan(shortcuts.y);
  await expect(page.getByTestId("rates-consent-card")).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("testnet shows no fiat and keeps the band's height", async ({ page }) => {
  await open(page, "funded");
  await page.waitForTimeout(1_000);
  await expect(page.getByTestId("hero-fiat-row")).toHaveCount(0);
  await expect(page.locator(".fiat-line")).toHaveCount(0);
  await expect(page.getByTestId("rates-consent-card")).toHaveCount(0);
  const band = await page.getByTestId("hero-band").boundingBox();
  expect(Math.round(band!.height)).toBe(236);
  expect(await world(page, (w) => w.rates.requests)).toBe(0);
});

test("discreet mode hides every fiat line with the amounts", async ({ page }) => {
  await open(page, "fiat");
  await expect(page.getByTestId("hero-fiat")).toBeVisible();
  await page.getByTestId("hero-amount").click();
  await expect(page.getByTestId("hero-fiat")).toHaveCount(0);
  await expect(page.locator(".fiat-line")).toHaveCount(0);
  await page.getByTestId("hero-amount").click();
  await expect(page.getByTestId("hero-fiat")).toBeVisible();
});

test("a stale price shows with the caution line and its time", async ({ page }) => {
  await open(page, "fiat-stale");
  await expect(page.getByTestId("hero-fiat")).toHaveClass(/is-stale/);
  await expect(page.getByTestId("hero-fiat")).toHaveAttribute("title", /^Price from .+, may be out of date$/);
  await expect(page.getByTestId("hero-rates-note")).toHaveText("Prices are over 30 minutes old.");
});

test("a volatile price says so", async ({ page }) => {
  await open(page, "fiat-volatile");
  await expect(page.getByTestId("hero-fiat")).toBeVisible();
  await expect(page.getByTestId("hero-rates-note")).toHaveText("Prices moved more than 50% since the last update.");
});

test("unavailable prices show no number anywhere, only why", async ({ page }) => {
  await open(page, "fiat-unavailable");
  await expect(page.getByTestId("hero-rates-note")).toHaveText("Prices unavailable");
  await expect(page.getByTestId("hero-rates-note")).toHaveAttribute("title", /Couldn't get prices/);
  await expect(page.locator(".fiat-line")).toHaveCount(0);
  await expect(page.getByTestId("hero")).not.toContainText("$");
});

test("prices off: no fiat, no line, no attempt", async ({ page }) => {
  await open(page, "fiat-off");
  await expect(page.getByTestId("hero-fiat-row")).toHaveCount(0);
  await expect(page.locator(".fiat-line")).toHaveCount(0);
  expect(await world(page, (w) => w.rates.requests)).toBe(0);
});

/** Locks and unlocks again, so the shell mounts afresh. */
async function relock(page: Page) {
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }));
  await page.getByTestId("lock-field").fill("demo");
  await page.getByTestId("lock-field").press("Enter");
  await expect(page.getByTestId("hero")).toBeVisible();
  // Long enough for a default save, which would land within a frame or two.
  await page.waitForTimeout(1_000);
}

test("Off on Mainnet stays off: the default is never applied over it", async ({ page }) => {
  await open(page, "fiat-off");
  await relock(page);
  expect(await world(page, (w) => w.rates.settings)).toEqual({ enabled: false, currency: "USD", disclosed: true });
  expect(await world(page, (w) => w.rates.requests)).toBe(0);
});

// The engine deletes rates.json when it cannot save an Off, and reads the missing file as never
// disclosed: the default, applied once per install, does not come back over it.
test("a settings file the engine lost does not turn prices back on", async ({ page }) => {
  await open(page, "fiat");
  await expect(page.getByTestId("hero-fiat")).toBeVisible();
  await page.evaluate(() => void (window.__dwFixture!.world.rates.settings = { enabled: true, currency: null, disclosed: false }));
  await relock(page);
  expect(await world(page, (w) => w.rates.settings)).toEqual({ enabled: true, currency: null, disclosed: false });
  await expect(page.getByTestId("hero-fiat-row")).toHaveCount(0);
});

test("yen has no minor unit", async ({ page }) => {
  await open(page, "fiat-jpy");
  const home = await totals(page);
  await expect(page.getByTestId("hero-fiat")).toHaveText(fiatText(home.total, "7873.9517", "JPY", "en-US")!);
  await expect(page.getByTestId("hero-fiat")).toHaveText(/^¥[\d,]+$/);
});

// Prices are on by default and nothing asks (the owner's call, wave 4; fiat/consent.tsx): the default is
// saved once, so the engine, which fetches nothing before that, starts.
test("a 0.1 install on Mainnet: prices turn on in the locale's currency without asking", async ({ page }) => {
  await open(page, "fiat-disclosure");
  await expect(page.getByTestId("hero")).toBeVisible();
  await expect(page.getByTestId("rates-consent-card")).toHaveCount(0);
  await expect.poll(() => world(page, (w) => w.rates.settings)).toEqual({ enabled: true, currency: "USD", disclosed: true });
});

test("a new wallet on Mainnet is not asked about prices: they are on once it opens", async ({ page }) => {
  await open(page, "fiat-first-run");
  // Nothing is saved, so nothing is asked for, before there is a wallet.
  await page.waitForTimeout(1_000);
  expect(await world(page, (w) => w.rates.settings.disclosed)).toBe(false);
  expect(await world(page, (w) => w.rates.requests)).toBe(0);
  // Restoring is the shortest path to the last step.
  await page.getByTestId("onboarding-restore").click();
  await page.getByTestId("restore-input").fill(MAIN_PHRASE);
  await page.getByTestId("restore-finish").click();
  await page.getByTestId("onboarding-choosePassphrase").waitFor();
  await page.getByTestId("onboarding-passphrase-new").fill("restored pass");
  await page.getByTestId("onboarding-passphrase-repeat").fill("restored pass");
  await page.getByTestId("onboarding-passphrase-submit").click();
  await expect(page.getByTestId("onboarding-done")).toBeVisible();
  await expect(page.getByTestId("onboarding-rates")).toHaveCount(0);
  await page.getByTestId("onboarding-open").click();
  await expect(page.getByTestId("hero")).toBeVisible();
  await expect.poll(() => world(page, (w) => w.rates.settings)).toEqual({ enabled: true, currency: "USD", disclosed: true });
});

test.describe("Settings ▸ General ▸ Local currency", () => {
  async function openSettings(page: Page, scenario: string, theme: Theme = "light") {
    const errors = await open(page, scenario, theme);
    await navigate(page, "settings");
    await page.getByTestId("settings-currency").waitFor();
    return errors;
  }

  test("search and pick a currency: Home follows", async ({ page }) => {
    await openSettings(page, "fiat");
    await expect(page.getByTestId("settings-currency-on")).toBeChecked();
    // A fresh price says nothing: prices update by themselves.
    await expect(page.getByTestId("settings-currency-status")).toHaveCount(0);
    await expect(page.getByTestId("settings-currency-USD")).toHaveAttribute("aria-pressed", "true");
    await fillSearch(page.getByTestId("settings-currency-search"), "yen");
    await expect(page.locator(".currency-row")).toHaveCount(1);
    await page.getByTestId("settings-currency-JPY").click();
    await expect.poll(() => world(page, (w) => w.rates.settings.currency)).toBe("JPY");
    await fillSearch(page.getByTestId("settings-currency-search"), "zzz");
    await expect(page.getByTestId("settings-currency-picker")).toContainText("No currency matches the search.");
    await navigate(page, "home");
    await expect(page.getByTestId("hero-fiat")).toHaveText(/^¥/);
  });

  test("the switch off hides every fiat line and stops attempts", async ({ page }) => {
    await openSettings(page, "fiat");
    await page.getByTestId("settings-currency-on").uncheck();
    await expect.poll(() => world(page, (w) => w.rates.settings.enabled)).toBe(false);
    await expect(page.getByTestId("settings-currency-picker")).toHaveCount(0);
    await expect(page.getByTestId("settings-currency-refresh")).toHaveCount(0);
    await navigate(page, "home");
    await expect(page.getByTestId("hero")).toBeVisible();
    await expect(page.locator(".fiat-line")).toHaveCount(0);
    expect(await world(page, (w) => w.rates.requests)).toBe(0);
  });

  test("on testnet the switch asks for Mainnet's price, and the hero shows it", async ({ page }) => {
    await openSettings(page, "funded");
    await page.getByTestId("settings-currency-on").check();
    await expect.poll(() => world(page, (w) => w.rates.settings)).toEqual({ enabled: true, currency: "USD", disclosed: true });
    await expect(page.getByTestId("settings-currency-status")).toHaveCount(0);
    await expect(page.getByTestId("settings-currency-refresh")).toHaveCount(0);
  });

  test("testnet with a price: the hero shows fiat, and no row carries a price stamp", async ({ page }) => {
    await open(page, "fiat-testnet");
    const home = await totals(page);
    await expect(page.getByTestId("hero-fiat")).toHaveText(fiatText(home.total, "49.0967", "USD", "en-US")!);
    expect(await world(page, (w) => w.wallets[0].rows.filter((r) => r.fiatThen).length)).toBe(0);
  });

  for (const theme of THEMES) {
    test(`0 serious axe issues, ${theme}`, async ({ page }) => {
      await openSettings(page, "fiat", theme);
      await fontsReady(page);
      expect(await seriousAxeViolations(page)).toEqual([]);
      await navigate(page, "home");
      await page.getByTestId("hero-fiat").waitFor();
      expect(await seriousAxeViolations(page)).toEqual([]);
    });
  }
});

test.describe("Activity and the transaction detail", () => {
  const rowId = (r: Pick<TxRow, "txid" | "recordIndex">) => `tx-row-${r.txid.slice(0, 10)}-${r.recordIndex}`;
  const rows = (page: Page) => world(page, (w) => w.wallets[0].rows.slice(0, 5));

  async function openActivity(page: Page, scenario: string) {
    const errors = await open(page, scenario);
    await navigate(page, "activity");
    await page.getByTestId("tx-list").waitFor();
    return errors;
  }

  test("each row shows its value now, from the exact integer, and discreet mode hides it", async ({ page }) => {
    const errors = await openActivity(page, "fiat");
    const [first, , sent] = await rows(page);
    await expect(page.getByTestId(`${rowId(first)}-fiat`)).toHaveText(fiatText(first.amount, "49.0967", "USD", "en-US")!);
    await expect(page.getByTestId(`${rowId(sent)}-fiat`)).toHaveText(fiatText(sent.amount, "49.0967", "USD", "en-US")!);
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "toggleDiscreet" }));
    await expect(page.locator(".tx-row-fiat")).toHaveCount(0);
    await expect(page.getByTestId(rowId(first))).toBeVisible();
    expect(errors).toEqual([]);
  });

  test("the table has a value column only while a price shows", async ({ page }) => {
    await openActivity(page, "fiat-stale");
    await page.getByTestId("tx-mode-table").click();
    await expect(page.getByTestId("tx-table-value")).toHaveText("Value (USD)");
    const [first] = await rows(page);
    const cell = page.getByTestId(`table-${rowId(first)}-fiat`);
    await expect(cell).toHaveText(fiatText(first.amount, "49.0967", "USD", "en-US")!);
    await expect(cell).toHaveClass(/is-stale/);
    await expect(cell).toHaveAttribute("title", /^Price from .+, may be out of date$/);
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "toggleDiscreet" }));
    await expect(page.getByTestId("tx-table-value")).toHaveCount(0);
  });

  for (const scenario of ["funded", "fiat-off", "fiat-unavailable"]) {
    test(`${scenario}: no value column, no row value`, async ({ page }) => {
      await openActivity(page, scenario);
      await expect(page.locator(".tx-row-fiat")).toHaveCount(0);
      await page.getByTestId("tx-mode-table").click();
      await expect(page.getByTestId("tx-table")).toBeVisible();
      await expect(page.getByTestId("tx-table-value")).toHaveCount(0);
    });
  }

  test("the detail says what a payment was worth when first seen, in that stamp's currency, and its value now", async ({ page }) => {
    await openActivity(page, "fiat");
    const [received, unstamped, sent] = await rows(page);

    await page.getByTestId(rowId(received)).click();
    await expect(page.getByTestId("tx-detail-fiat-then")).toHaveText(`${fiatText(received.amount, "48.1203", "USD", "en-US")} when received`);
    await expect(page.getByTestId("tx-detail-fiat-then")).toHaveAttribute("title", /from rates\.ctx\.com$/);
    await expect(page.getByTestId("tx-detail-value-now-text")).toHaveText(fiatText(received.amount, "49.0967", "USD", "en-US")!);
    await page.keyboard.press("Escape");

    // A payment seen before prices were on keeps none: no back-filled price.
    await page.getByTestId(rowId(unstamped)).click();
    await expect(page.getByTestId("tx-detail-facts")).toBeVisible();
    await expect(page.getByTestId("tx-detail-fiat-then")).toHaveCount(0);
    await expect(page.getByTestId("tx-detail-value-now")).toBeVisible();
    await page.keyboard.press("Escape");

    // Stamped in euros before the switch to dollars: it keeps its own currency.
    await page.getByTestId(rowId(sent)).click();
    await expect(page.getByTestId("tx-detail-fiat-then")).toHaveText(`${fiatText(sent.amount, "41.2500", "EUR", "en-US")} when sent`);
    await expect(page.getByTestId("tx-detail-value-now-text")).toHaveText(/^\$/);

    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "toggleDiscreet" }));
    await expect(page.getByTestId("tx-detail-fiat-then")).toHaveCount(0);
    await expect(page.getByTestId("tx-detail-value-now")).toHaveCount(0);
  });

  test("prices off hide the stamp too; unavailable prices keep it, with no value now", async ({ page }) => {
    await openActivity(page, "fiat-off");
    const [received] = await rows(page);
    expect(received.fiatThen).toBeTruthy();
    await page.getByTestId(rowId(received)).click();
    await expect(page.getByTestId("tx-detail-facts")).toBeVisible();
    await expect(page.getByTestId("tx-detail-fiat-then")).toHaveCount(0);
    await expect(page.getByTestId("tx-detail-value-now")).toHaveCount(0);

    await openActivity(page, "fiat-unavailable");
    await page.getByTestId(rowId(received)).click();
    await expect(page.getByTestId("tx-detail-fiat-then")).toHaveText(`${fiatText(received.amount, "48.1203", "USD", "en-US")} when received`);
    await expect(page.getByTestId("tx-detail-value-now")).toHaveCount(0);
  });
});
