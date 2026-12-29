import { expect, test, type Page } from "./base";
import { LANGS } from "../languageFit";
import { openPhone, settle } from "./phone";

// Home's four shortcuts name where they lead. Each name is whole, at 11 px or more and clear of the next, at every text
// size, in every language, whatever the user put there; and a tile is never a smaller target for it.

/** Every destination a phone's bar can hold, in bars of four. */
const BARS = [
  ["receive", "send", "scan", "transfer"],
  ["payContact", "requestAmount", "swap", "stores"],
  ["atms", "buyDash", "shielded", "backup"],
  ["activity", "lock", "coinJoin", "walletConnect"],
];

/** Opens Home again with the bar as the user arranged it. */
async function setBar(page: Page, bar: string[]) {
  await page.evaluate((ids) => {
    const { world } = window.__dwFixture!;
    world.settings.ui = { ...world.settings.ui, homeShortcuts: { [world.wallets[0].summary.walletId]: ids }, walletConnectNetworks: [world.launch.network.dirName] };
    (window as unknown as { before?: true }).before = true;
    window.__dwFixture!.relaunch();
  }, bar);
  await page.waitForFunction(() => !(window as unknown as { before?: true }).before);
  await expect(page.locator('[data-testid="shortcut-card"] .shortcut-item')).toHaveCount(4);
  for (const id of bar) await expect(page.getByTestId(`shortcut-${id}`)).toBeVisible();
}

/** What is wrong with the names in `row`, and each tile's smallest side. */
const read = (page: Page, row: string) =>
  page.getByTestId(row).evaluate((el) => {
    const wrong: string[] = [];
    const drawn = [...el.querySelectorAll<HTMLElement>(".shortcut-title")].map((title) => {
      const range = document.createRange();
      range.selectNodeContents(title);
      const text = range.getBoundingClientRect();
      const tile = title.parentElement!.getBoundingClientRect();
      const says = `“${title.textContent}”`;
      const size = parseFloat(getComputedStyle(title).fontSize);
      if (text.left < tile.left - 0.5 || text.right > tile.right + 0.5) wrong.push(`${says} is ${Math.round(text.width)} px wide in a tile of ${Math.round(tile.width)}`);
      if (text.bottom > tile.bottom + 0.5) wrong.push(`${says} leaves its tile at the bottom`);
      if (getComputedStyle(title).overflowX !== "visible" && title.scrollWidth > title.clientWidth) wrong.push(`${says} is cut`);
      if (size < 10.99) wrong.push(`${says} is ${size} px high`);
      if (Math.min(tile.width, tile.height) < 44) wrong.push(`the tile of ${says} is ${Math.round(tile.width)} × ${Math.round(tile.height)}`);
      const lines = Math.round(text.height / parseFloat(getComputedStyle(title).lineHeight));
      if (lines > 1 && !/[\s\u00ad\u200b]/.test(title.textContent!)) wrong.push(`${says} is broken where no line may end`);
      return { says, text, size };
    });
    drawn.forEach((a, i) => drawn.slice(i + 1).forEach((b) => {
      const gap = Math.max(a.text.left, b.text.left) - Math.min(a.text.right, b.text.right);
      if (gap < 3.5) wrong.push(`${a.says} is ${Math.round(gap)} px from ${b.says}`);
    }));
    if (el.dataset.wraps === "anywhere") wrong.push("a name is broken inside a word");
    if (new Set(drawn.map((d) => d.size)).size > 1) wrong.push("the names have different sizes");
    return { wrong };
  });

/** `read`, once the names have their letters: a script's font may come a moment after its first word is drawn. */
async function readWhole(page: Page, row: string) {
  let now = await read(page, row);
  for (let tries = 0; now.wrong.length > 0 && tries < 15; tries++) {
    await page.waitForTimeout(100);
    now = await read(page, row);
  }
  return now;
}

for (const bar of BARS)
  for (const width of [320, 360, 390])
    for (const scale of [1, 1.3, 1.5])
      test(`the names of ${bar.join(", ")} are whole in every language, ${width} wide, text ×${scale}`, async ({ page }) => {
        await page.setViewportSize({ width, height: 640 });
        await openPhone(page, "dashpay-registered", "light", `&textScale=${scale}`);
        await setBar(page, bar);
        const found: string[] = [];
        for (const lang of ["en", ...LANGS]) {
          await page.evaluate((tag) => window.__dwFixture!.setLanguage(tag), lang);
          await expect(page.locator("html")).toHaveAttribute("lang", lang);
          await settle(page);
          const { wrong } = await readWhole(page, "shortcut-card");
          found.push(...wrong.map((what) => `${lang}: ${what}`));
        }
        expect(found).toEqual([]);
      });

// The second row is the editor's tightest: Russian's “Активность” has less than 1 px to spare at 320.
for (const [width, scale, bar] of [320, 390].flatMap((w) => [1, 1.5].flatMap((s) => [BARS[1], BARS[3]].map((b) => [w, s, b] as const))))
  test(`the editor's row of ${bar.join(", ")} has whole names too, ${width} wide, text ×${scale}`, async ({ page }) => {
    await page.setViewportSize({ width, height: 640 });
    await openPhone(page, "dashpay-registered", "light", `&textScale=${scale}`);
    await setBar(page, bar);
    await page.getByTestId("shortcut-edit").focus();
    await page.keyboard.press("Enter");
    await expect(page.getByTestId("shortcut-slots")).toBeVisible();
    const found: string[] = [];
    for (const lang of ["en", ...LANGS]) {
      await page.evaluate((tag) => window.__dwFixture!.setLanguage(tag), lang);
      await expect(page.locator("html")).toHaveAttribute("lang", lang);
      await settle(page);
      found.push(...(await readWhole(page, "shortcut-slots")).wrong.map((what) => `${lang}: ${what}`));
    }
    expect(found).toEqual([]);
  });

// An iPhone's own font sets Cyrillic wider than the one here: “Відправити” by 4 %.
for (const bar of BARS)
  test(`the names of ${bar.join(", ")} are whole in a wider font too, 320 wide, text ×1.5`, async ({ page }) => {
    await page.setViewportSize({ width: 320, height: 640 });
    await openPhone(page, "dashpay-registered", "light", "&textScale=1.5");
    await setBar(page, bar);
    await page.addStyleTag({ content: ".shortcut-title { letter-spacing: 0.022em; }" });
    const found: string[] = [];
    for (const lang of ["en", ...LANGS]) {
      await page.evaluate((tag) => window.__dwFixture!.setLanguage(tag), lang);
      await expect(page.locator("html")).toHaveAttribute("lang", lang);
      await settle(page);
      found.push(...(await readWhole(page, "shortcut-card")).wrong.map((what) => `${lang}: ${what}`));
    }
    expect(found).toEqual([]);
  });
