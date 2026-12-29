import { expect, test, type Page } from "./base";
import { openPhone, settle } from "./phone";

// While a wallet syncs, a balance with no figure yet has no row: no label, no skeleton, no "…", only
// empty room in its own slot. Each row appears in its slot when its figure is first read, so no row
// changes place and the action card, the DashPay card and History never move.
// (funded: Dash 30.39, Shielded 1.25, Platform 0.40.)

/** Where the parts under the band are, and what the band shows. */
function look(page: Page) {
  return page.evaluate(() => {
    const top = (sel: string) => Math.round(document.querySelector(sel)?.getBoundingClientRect().top ?? -1);
    const rows = [...document.querySelectorAll<HTMLElement>('[data-testid="hero-breakdown"] .breakdown-cell:not(.breakdown-room)')].map((c) => c.dataset.testid);
    const digits = (t: string | null | undefined) => (t ?? "").replace(/[^\d.]/g, "");
    return {
      card: top('[data-testid="shortcut-card"]'),
      dashpay: Math.round([...document.querySelectorAll<HTMLElement>(".page-overview .page-column > *")].find((e) => e.getBoundingClientRect().height > 0)?.getBoundingClientRect().top ?? -1),
      history: top('[data-testid="history-header"]'),
      amount: top('[data-testid="hero-amount"]'),
      rows,
      shown: [...document.querySelectorAll('[data-testid="hero-breakdown"] .breakdown-amount')].map((a) => digits(a.textContent)),
      total: digits(document.querySelector('[data-testid="hero-amount"]')?.textContent),
      room: document.querySelectorAll('[data-testid="hero-breakdown"] .breakdown-room').length,
    };
  });
}

const steps = (d: string) => Math.round(Number(d) * 100);

for (const size of [
  { name: "390", width: 390, height: 844 },
  { name: "SE", width: 375, height: 667 },
])
  test(`${size.name}: syncing with room for two rows → the first row read → every row, and nothing under the band moves`, async ({ page }) => {
    await page.setViewportSize(size);
    await openPhone(page, "funded", "light", "&safeTop=47&safeBottom=34&hold=shielded_status&hold=platform_addresses");
    await page.getByTestId("hero-amount").waitFor();
    await page.locator('[data-testid="hero-breakdown"] .breakdown-room').nth(1).waitFor({ state: "attached" });
    await settle(page);
    const none = await look(page);
    expect(none.rows).toEqual(["breakdown-core"]);
    expect(none.room).toBe(2);
    await expect(page.getByTestId("hero")).not.toContainText("…");

    await page.evaluate(() => window.__dwFixture!.release("platform_addresses"));
    await expect(page.getByTestId("breakdown-platform")).toBeVisible();
    await settle(page);
    const first = await look(page);
    // Platform's row appears in its own slot; Shielded's room stays between Dash and Platform.
    expect(first.rows).toEqual(["breakdown-core", "breakdown-platform"]);
    expect(first.room).toBe(1);
    expect(first.shown.reduce((n, d) => n + steps(d), 0)).toBe(steps(first.total));

    await page.evaluate(() => window.__dwFixture!.release("shielded_status"));
    await expect(page.getByTestId("breakdown-shielded")).toBeVisible();
    await settle(page);
    const all = await look(page);
    expect(all.rows).toEqual(["breakdown-core", "breakdown-shielded", "breakdown-platform"]);
    expect(all.shown.reduce((n, d) => n + steps(d), 0)).toBe(steps(all.total));

    for (const part of ["card", "dashpay", "history", "amount"] as const) {
      expect(first[part], `${part}: first row`).toBe(none[part]);
      expect(all[part], `${part}: every row`).toBe(none[part]);
    }
  });

test("a wallet catching up shows its total as not final, never a bare figure, and no figure for a balance not read yet", async ({ page }) => {
  await openPhone(page, "catching-up-nothing-yet", "light", "&hold=shielded_status&hold=platform_addresses");
  const hero = page.getByTestId("hero-amount");
  await hero.waitFor();
  await settle(page);
  await expect(hero).toHaveAttribute("data-provisional", "true");
  await expect(hero).toContainText("syncing");
  await expect(page.getByTestId("hero-sync")).toBeVisible();
  for (const pool of ["shielded", "platform"]) await expect(page.getByTestId(`breakdown-${pool}`)).toHaveCount(0);
  await expect(page.getByTestId("hero-breakdown").getByText(/^(Shielded|Platform)$/)).toHaveCount(0);
  await expect(page.getByTestId("hero")).not.toContainText("…");
});

test("kept figures from an earlier session still show at a cold start, as not final, before their balances read", async ({ page }) => {
  await openPhone(page, "funded");
  await settle(page);
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    localStorage.setItem(`dw-fixture.home-pools:${f.world.launch.network.dirName}:${f.world.wallets[0].summary.walletId}`, JSON.stringify({ shielded: 125_000_000, platform: 40_000_000 }));
  });
  await openPhone(page, "funded", "light", "&hold=shielded_status&hold=platform_addresses");
  await expect(page.getByTestId("breakdown-shielded")).toContainText("1.25");
  await expect(page.getByTestId("breakdown-platform")).toContainText("0.40");
  await expect(page.getByTestId("breakdown-shielded")).toHaveAttribute("data-provisional", "true");
  await expect(page.getByTestId("hero-amount")).toHaveAttribute("data-provisional", "true");
});

test(`"Looking for your DashPay account…" becomes the join row in place: History does not move`, async ({ page }) => {
  await openPhone(page, "funded", "light", "&hold=dashpay_status");
  await page.getByTestId("hero-amount").waitFor();
  await settle(page);
  await expect(page.getByTestId("home-looking-row")).toContainText("Looking for your DashPay account");
  const history = () => page.getByTestId("history-header").evaluate((el) => Math.round(el.getBoundingClientRect().top));
  const before = await history();
  await page.evaluate(() => window.__dwFixture!.release("dashpay_status"));
  await expect(page.getByTestId("home-looking-row")).toHaveCount(0);
  await expect(page.getByTestId("home-join-row")).toBeVisible();
  await settle(page);
  expect(await history()).toBe(before);
});

test(`"Looking for your DashPay account…" resolving to nothing on first load leaves no empty band`, async ({ page }) => {
  await openPhone(page, "dashpay-registered", "light", "&hold=dashpay_status");
  await page.getByTestId("hero-amount").waitFor();
  await settle(page);
  await expect(page.getByTestId("home-looking-row")).toContainText("Looking for your DashPay account");
  const history = () => page.getByTestId("history-header").evaluate((el) => Math.round(el.getBoundingClientRect().top));
  const before = await history();
  await page.evaluate(() => window.__dwFixture!.release("dashpay_status"));
  await expect(page.getByTestId("home-looking-row")).toHaveCount(0);
  await settle(page);
  await expect(page.locator(".home-kept-room")).toHaveCount(0);
  expect(await history()).toBeLessThan(before);
});

for (const scenario of ["fiat-testnet-dash-only", "fiat-testnet-shielded-only"])
test(`${scenario}: hiding the balance and showing it again moves nothing and leaves no blank room`, async ({ page }) => {
  await openPhone(page, scenario);
  await page.getByTestId("hero-amount").waitFor();
  await settle(page);
  const card = () => page.getByTestId("shortcut-card").evaluate((el) => Math.round(el.getBoundingClientRect().top));
  const before = await card();
  const room = await page.getByTestId("hero-room").count();
  await page.getByTestId("hero-amount").tap();
  await expect(page.getByTestId("hero-amount")).toContainText("••••");
  await settle(page);
  expect(await card()).toBe(before);
  await page.getByTestId("hero-amount").tap();
  await expect(page.getByTestId("hero-amount")).not.toContainText("••••");
  await settle(page);
  await expect(page.getByTestId("hero-room")).toHaveCount(room);
  expect(await card()).toBe(before);
});
