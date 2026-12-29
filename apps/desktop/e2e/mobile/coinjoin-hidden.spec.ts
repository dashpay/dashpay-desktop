import { expect, test, type Page } from "./base";
import { fromMore, openPhone, openShortcutEditor, settle, tab } from "./phone";

// On a phone CoinJoin's starting points are there only for a wallet that asked for it (app/coinJoinAsked.ts);
// every wallet finds it under Settings ▸ Advanced, and a CoinJoin shortcut already placed stays. A wallet that never
// asked is `funded-no-coinjoin`: no CoinJoin in its history, as the engine would read it.

const NEVER = "funded-no-coinjoin";

/** The tops of the choices under CoinJoin's place and the editor's buttons, from the choice list's top (the sheet
 * may scroll), in every frame from now. */
async function watchBelow(page: Page) {
  await page.evaluate(() => {
    const w = window as unknown as { __below: string[]; __watch: boolean };
    w.__below = [];
    w.__watch = true;
    const ids = ["shortcut-choice-shielded", "shortcut-choice-backup", "shortcut-choice-activity", "shortcut-editor-reset", "shortcut-editor-done"];
    const tick = () => {
      if (!w.__watch) return;
      const top = document.querySelector('[data-testid="shortcut-choices"]')?.getBoundingClientRect().top ?? 0;
      w.__below.push(ids.map((id) => Math.round((document.querySelector(`[data-testid="${id}"]`)?.getBoundingClientRect().top ?? -1) - top)).join(","));
      requestAnimationFrame(tick);
    };
    requestAnimationFrame(tick);
  });
  return async () => {
    const frames = await page.evaluate(() => {
      const w = window as unknown as { __below: string[]; __watch: boolean };
      w.__watch = false;
      return w.__below;
    });
    return [...new Set(frames)];
  };
}

async function relaunchWithBar(page: Page, bar: string[]) {
  await page.waitForFunction(() => !!window.__dwFixture?.world);
  await page.evaluate((b) => {
    const world = window.__dwFixture!.world;
    world.settings.ui = { ...world.settings.ui, homeShortcuts: { [world.wallets[0].summary.walletId]: b } };
    (window as unknown as { b?: true }).b = true;
    window.__dwFixture!.relaunch();
  }, bar);
  await page.waitForFunction(() => !(window as unknown as { b?: true }).b && !!document.querySelector('[data-testid="hero"]'));
}

test("a wallet that never asked: no CoinJoin in the shortcut editor; Settings ▸ Advanced opens CoinJoin", async ({ page }) => {
  await openPhone(page, NEVER);
  await openShortcutEditor(page);
  await expect(page.getByTestId("shortcut-choices").getByTestId("shortcut-choice-receive")).toBeVisible();
  await expect(page.getByTestId("shortcut-choice-coinJoin")).toHaveCount(0);
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("shortcut-editor")).toHaveCount(0);
  await tab(page, "more");
  await page.getByTestId("more-settings").tap();
  await page.getByTestId("more-settings-advanced").tap();
  const row = page.getByTestId("settings-coinjoin-open");
  await expect(row).toHaveText("CoinJoin");
  await row.tap();
  await expect(page.getByTestId("page-coinJoin")).toBeVisible();
});

test("a CoinJoin shortcut already placed stays on the bar, opens CoinJoin, and stays offered", async ({ page }) => {
  await openPhone(page, NEVER);
  await relaunchWithBar(page, ["coinJoin", "receive", "send", "scan"]);
  await expect(page.getByTestId("shortcut-coinJoin")).toBeVisible();
  await openShortcutEditor(page);
  await expect(page.getByTestId("shortcut-choice-coinJoin")).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("shortcut-editor")).toHaveCount(0);
  await page.getByTestId("shortcut-coinJoin").tap();
  await expect(page.getByTestId("page-coinJoin")).toBeVisible();
});

test("a wallet that asked (it holds CoinJoin coins): CoinJoin is in the shortcut editor", async ({ page }) => {
  await openPhone(page, "tools-coinjoin");
  await openShortcutEditor(page);
  await expect(page.getByTestId("shortcut-choice-coinJoin")).toBeVisible();
});

test("CoinJoin's page from a wallet that never asked reaches its settings", async ({ page }) => {
  await openPhone(page, NEVER);
  await fromMore(page, "settings-coinjoin");
  await expect(page.getByTestId("settings-coinjoin")).toBeVisible();
});

test("a placed CoinJoin shortcut replaced in the editor stays offered until it closes: put back, nothing under it moves", async ({ page }) => {
  await openPhone(page, NEVER);
  await relaunchWithBar(page, ["coinJoin", "receive", "send", "scan"]);
  await openShortcutEditor(page);
  await page.getByTestId("shortcut-slot-0").tap();
  await settle(page);
  let below = await watchBelow(page);
  await page.getByTestId("shortcut-choice-stores").tap();
  await expect(page.getByTestId("shortcut-slot-0")).toContainText("Stores");
  await settle(page);
  expect(await below(), "the rows under CoinJoin's place as Stores replaces it").toHaveLength(1);
  await expect(page.getByTestId("shortcut-choice-coinJoin")).toBeVisible();
  below = await watchBelow(page);
  await page.getByTestId("shortcut-choice-coinJoin").tap();
  await expect(page.getByTestId("shortcut-slot-0")).toContainText("CoinJoin");
  await settle(page);
  expect(await below(), "the rows under CoinJoin's place as it is put back").toHaveLength(1);
});

test("Use the defaults in the same visit keeps CoinJoin offered; the next visit does not offer it", async ({ page }) => {
  await openPhone(page, NEVER);
  await relaunchWithBar(page, ["coinJoin", "receive", "send", "scan"]);
  await openShortcutEditor(page);
  await settle(page);
  const below = await watchBelow(page);
  await page.getByTestId("shortcut-editor-reset").tap();
  await expect(page.getByTestId("shortcut-slot-0")).toContainText("Receive");
  await settle(page);
  expect(await below(), "the rows under CoinJoin's place as the defaults return").toHaveLength(1);
  await expect(page.getByTestId("shortcut-choice-coinJoin")).toBeVisible();
  await page.getByTestId("shortcut-editor-done").tap();
  await expect(page.getByTestId("shortcut-editor")).toHaveCount(0);
  await openShortcutEditor(page);
  await expect(page.getByTestId("shortcut-choice-receive")).toBeVisible();
  await expect(page.getByTestId("shortcut-choice-coinJoin")).toHaveCount(0);
});

for (const query of ["mixing", "coinjoin settings", "coinjoin", "mix"])
  test(`More's search for "${query}" lands a wallet that never asked on Settings ▸ Advanced's CoinJoin row`, async ({ page }) => {
    await openPhone(page, NEVER);
    await tab(page, "more");
    await page.getByTestId("more-search").fill(query);
    await page.getByTestId("more-results").getByTestId("more-find-coinjoin").tap();
    await expect(page.getByTestId("settings-coinjoin-open")).toBeInViewport();
  });
