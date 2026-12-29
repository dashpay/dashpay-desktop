import { expect, test, type Page } from "./base";
import { FIXTURE_WALLET_ID } from "../../src/fixture/scenarios";
import { openActivity, openPhone, settle, tab } from "./phone";

// Small fixes from the side-by-side with the official phone wallets (Home's backup card, the top
// bar's bell, the money sheet's Swap, Activity's filter note).

test("A04: a phrase wallet's Home asks for no backup file, its reminder long due; the phrase restores its funds", async ({ page }) => {
  await page.addInitScript((walletId) => localStorage.setItem("dashwallet.backup-reminders", JSON.stringify({ [walletId]: { fundedAt: 1 } })), FIXTURE_WALLET_ID);
  await openPhone(page, "funded");
  await page.getByTestId("hero").waitFor();
  await settle(page);
  await expect(page.getByTestId("home-backup-reminder")).toHaveCount(0);
  await expect(page.getByTestId("shortcut-file-backup")).toHaveCount(0);
  await expect(page.getByTestId("shortcut-phrase-backup")).toHaveCount(0);
});

test("A13, A34: the bell is on Home only and the profile button on Home and DashPay, not on Activity or More; Notifications stays reachable", async ({ page }) => {
  await openPhone(page, "dashpay-registered");
  await expect(page.getByTestId("compact-bell")).toBeVisible();
  await expect(page.getByTestId("compact-profile")).toBeVisible();
  await tab(page, "contacts");
  await page.getByTestId("page-contacts").waitFor();
  await expect(page.getByTestId("compact-bell")).toHaveCount(0);
  await expect(page.getByTestId("compact-profile")).toBeVisible();
  await openActivity(page);
  await expect(page.getByTestId("compact-bell")).toHaveCount(0);
  await expect(page.getByTestId("compact-profile")).toHaveCount(0);
  await tab(page, "more");
  await page.getByTestId("page-more").waitFor();
  await expect(page.getByTestId("compact-bell")).toHaveCount(0);
  await expect(page.getByTestId("compact-profile")).toHaveCount(0);
  await page.getByTestId("more-search").fill("Notifications");
  await page.getByTestId("more-results").getByTestId("more-notifications").tap();
  await expect(page.getByTestId("page-notifications")).toBeVisible();
  await tab(page, "home");
  await page.getByTestId("compact-bell").tap();
  await expect(page.getByTestId("page-notifications")).toBeVisible();
});

for (const [network, swap] of [["testnet", false], ["mainnet", true]] as const)
  test(`A30: on ${network} the money sheet ${swap ? "offers" : "does not offer"} Swap, and its tiles fill the row`, async ({ page }) => {
    await openPhone(page, "funded", "light", network === "mainnet" ? "&network=mainnet" : "");
    await page.getByTestId("tab-money").tap();
    const products = page.getByTestId("money-products");
    await products.waitFor();
    await settle(page);
    const ids = await products.locator("button").evaluateAll((els) => els.map((e) => e.getAttribute("data-testid")));
    expect(ids).toEqual(["money-stores", "money-atms", "money-buy", ...(swap ? ["money-swap"] : [])]);
    // No hole: the tiles share the row's width, the last one ends where the row's content does.
    const row = await products.evaluate((el) => {
      const r = el.getBoundingClientRect();
      const s = getComputedStyle(el);
      return { left: r.left + parseFloat(s.paddingLeft), right: r.right - parseFloat(s.paddingRight) };
    });
    const tiles = await products.locator("li").evaluateAll((els) => els.map((e) => e.getBoundingClientRect()).map((r) => ({ left: r.left, right: r.right, width: r.width })));
    expect(Math.abs(tiles[0].left - row.left)).toBeLessThanOrEqual(1);
    expect(Math.abs(tiles.at(-1)!.right - row.right)).toBeLessThanOrEqual(1);
    for (const t of tiles) expect(Math.abs(t.width - tiles[0].width)).toBeLessThanOrEqual(0.5);
  });

test("A33: Activity's minimum-amount note is out of the accessibility tree until it says something", async ({ page }) => {
  await openPhone(page);
  await openActivity(page);
  await page.getByTestId("tx-filter-open").tap();
  await page.getByTestId("tx-filter-more").tap();
  const field = page.getByTestId("tx-filter-min");
  const note = page.getByTestId("tx-filter-min-note");
  await field.waitFor();
  await expect(field).not.toHaveAttribute("aria-describedby");
  await expect(note).toHaveAttribute("aria-hidden", "true");
  expect(await page.getByTestId("tx-filter-sheet").or(page.locator('[role="dialog"]')).first().ariaSnapshot()).not.toContain("tx-filter-min-note");
  await field.fill("abc");
  await expect(note).not.toHaveAttribute("aria-hidden");
  await expect(field).toHaveAccessibleDescription(/^Not an amount in /);
});

/** A screenshot's first pixel, decoded by the page itself. */
async function rgb(page: Page, png: Buffer): Promise<number[]> {
  return page.evaluate(async (data) => {
    const img = new Image();
    img.src = `data:image/png;base64,${data}`;
    await img.decode();
    const canvas = document.createElement("canvas");
    canvas.width = img.width;
    canvas.height = img.height;
    const ctx = canvas.getContext("2d")!;
    ctx.drawImage(img, 0, 0);
    return [...ctx.getImageData(0, 0, 1, 1).data].slice(0, 3);
  }, png.toString("base64"));
}

/** Two pixels read alike: gradients are dithered, and a layer drawn again may land a level apart. */
const alike = (a: number[], b: number[]) => a.every((v, i) => Math.abs(v - b[i]) <= 3);

for (const theme of ["light", "dark"] as const)
  for (const notice of [false, true])
    for (const hidden of [false, true])
  test(`L03 ${theme}${notice ? ", with a notice" : ""}: at its top, Home's scroller paints the band's colour where a pull past the top would show it, and nowhere else${hidden ? " (balances hidden)" : ""}`, async ({ page }) => {
    // A notice under the action card: history that could not all be read.
    await openPhone(page, notice ? "history-gap" : "fiat-testnet-dash-only", theme);
    if (notice) await page.getByTestId("history-gap-notice").waitFor();
    await expect(page.getByTestId("hero-amount")).not.toHaveAttribute("data-settling");
    if (hidden) await page.getByTestId("compact-discreet").tap();
    await settle(page);
    // At rest nothing of it shows: beside the action card, under the band's solid part, the page reads
    // the same with it and without it.
    const rest = await page.evaluate(() => {
      const scroller = document.querySelector<HTMLElement>('[data-testid="page-home"]')!;
      const band = document.querySelector<HTMLElement>('[data-testid="hero-band"]')!.getBoundingClientRect();
      const overlap = parseFloat(getComputedStyle(scroller).getPropertyValue("--ph-card-overlap"));
      return { y: Math.round(band.bottom - overlap / 2), bottom: Math.floor(band.bottom - overlap), top: scroller.getBoundingClientRect().top };
    });
    const gutter = (y: number) => page.screenshot({ clip: { x: 2, y, width: 1, height: 1 } });
    const shown = await rgb(page, await gutter(rest.y));
    await page.getByTestId("page-home").evaluate((el) => (el.style.boxShadow = "none"));
    const without = await rgb(page, await gutter(rest.y));
    expect(alike(shown, without), `the band's foot at rest: ${shown} against ${without}`).toBe(true);
    await page.getByTestId("page-home").evaluate((el) => (el.style.boxShadow = ""));
    // What a rubber band reveals is the scroller's own background (WebKit paints nothing scrolled above
    // the top): take what scrolls away and read that background where the band's solid part rests,
    // against the same spots with the scroller painted the band's top colour.
    const spots = await page.evaluate(({ bottom, top }) => {
      const scroller = document.querySelector<HTMLElement>('[data-testid="page-home"]')!;
      const bar = document.querySelector('[data-testid="compact-topbar"]')!.getBoundingClientRect();
      for (const el of document.querySelectorAll<HTMLElement>('[data-testid="hero-band"], [data-testid="shortcut-card"], .home-notices, .page-column')) el.style.visibility = "hidden";
      return { x: Math.round(scroller.getBoundingClientRect().width / 2), ys: [Math.ceil(Math.max(top, bar.bottom)) + 2, bottom - 3] };
    }, rest);
    const pixels = async () => {
      const out: number[][] = [];
      for (const y of spots.ys) out.push(await rgb(page, await page.screenshot({ clip: { x: spots.x, y, width: 1, height: 1 } })));
      return out;
    };
    const drawn = await pixels();
    await page.getByTestId("page-home").evaluate((el) => {
      el.style.boxShadow = "none";
      el.style.background = "var(--ph-hero-top)";
    });
    const blue = await pixels();
    spots.ys.forEach((y, i) => expect(alike(drawn[i], blue[i]), `the scroller's background at y ${y}: ${drawn[i]} against ${blue[i]}`).toBe(true));
  });

test("L14: Request an amount's Create waits for an amount", async ({ page }) => {
  await openPhone(page, "funded");
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-receive").tap();
  await page.getByTestId("request-fold").tap();
  await expect(page.getByTestId("amount-keypad")).toBeVisible();
  const create = page.getByTestId("request-create");
  await expect(create).toBeDisabled();
  await page.getByTestId("amount-key-0").tap();
  await expect(create).toBeDisabled();
  await page.getByTestId("amount-key-point").tap();
  await page.getByTestId("amount-key-5").tap();
  await expect(create).toBeEnabled();
  for (let i = 0; i < 3; i++) await page.getByTestId("amount-key-delete").tap();
  await expect(create).toBeDisabled();
});
