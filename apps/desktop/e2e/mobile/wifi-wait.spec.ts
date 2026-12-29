import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { FIXTURE_PASSPHRASE } from "../../src/fixture/scenarios";
import { MAIN_PHRASE } from "../../src/fixture/vault";
import { expectLanguagesFit } from "../languageFit";
import { authorize, fixtureUrl } from "../helpers";
import { expect, test, type Page } from "./base";
import { fromMore, openPhone, protectWallet, settle } from "./phone";

// What a phone says around "Wait for Wi-Fi" holds its text in every shipped language, on a narrow one at a large text
// size too. DW_LANG_SHOTS=<dir> also writes a picture per language, as languages-fit.spec.ts does.

type Waits = "waits" | "paused" | "waitsLater";
/** The app's sync waits for Wi-Fi, `how`. */
const waitForWifi = (page: Page, how: Waits = "waits") =>
  page.evaluate((how) => {
    const { world, shellEvent } = window.__dwFixture!;
    world.tools.wait = { number: 1, waits: how !== "waitsLater", paused: how === "paused", waitsLater: how === "waitsLater" };
    shellEvent({ kind: "syncWait" });
  }, how);

interface State {
  name: string;
  scenario?: string;
  extra?: string;
  open: (page: Page) => Promise<void>;
}

const RESTORE: State[] = [
  {
    name: "first-used",
    scenario: "no-wallet-mainnet",
    open: async (p) => {
      await p.getByTestId("onboarding-restore").tap();
      await p.getByTestId("restore-first-used").waitFor();
    },
  },
  {
    name: "download",
    scenario: "no-wallet-mainnet",
    extra: "&metered=1",
    open: async (p) => {
      await p.getByTestId("onboarding-restore").tap();
      await p.getByTestId("restore-input").fill(MAIN_PHRASE);
      await p.getByTestId("restore-finish").tap();
      await p.getByTestId("restore-download-text").waitFor();
    },
  },
  ...(["waits", "paused", "waitsLater"] as const).map((how) => ({
    name: `home-${how}`,
    open: async (p: Page) => {
      await waitForWifi(p, how);
      await p.getByTestId("wifi-wait").waitFor();
    },
  })),
];

for (const state of RESTORE)
  for (const narrow of [false, true])
    test(`${state.name} holds every language's text${narrow ? ", 360 wide at text size 1.3" : ""}`, async ({ page }, info) => {
      test.slow();
      if (narrow) await page.setViewportSize({ width: 360, height: 740 });
      await openPhone(page, state.scenario ?? "funded", "light", `${state.extra ?? ""}${narrow ? "&textScale=1.3" : ""}`, info.project.name.startsWith("android") ? "android" : "ios");
      await state.open(page);
      await settle(page);
      const dir = process.env.DW_LANG_SHOTS ? join(process.env.DW_LANG_SHOTS, narrow ? "narrow" : "phone", state.name) : null;
      if (dir) mkdirSync(dir, { recursive: true });
      await expectLanguagesFit(page, dir ? (lang) => page.screenshot({ path: join(dir, `${info.project.name}-${lang}.png`), animations: "disabled" }) : undefined);
    });

test("the date hint pushes Continue no further than a scroll, in the longest languages at a large text size", async ({ page }, info) => {
  await page.setViewportSize({ width: 360, height: 740 });
  await openPhone(page, "no-wallet-mainnet", "light", "&textScale=1.3", info.project.name.startsWith("android") ? "android" : "ios");
  await RESTORE[0].open(page);
  for (const lang of ["es", "fr", "pt-BR", "ru", "uk"]) {
    await page.evaluate((tag) => window.__dwFixture!.setLanguage(tag), lang);
    await expect(page.locator("html")).toHaveAttribute("lang", lang);
    const go = page.getByTestId("restore-finish");
    await go.scrollIntoViewIfNeeded();
    await expect(go, lang).toBeInViewport({ ratio: 1 });
  }
});

test("a restore on mobile data asks, waits, and Home starts it on a tap", async ({ page }) => {
  await openPhone(page, "no-wallet-mainnet", "light", "&metered=1");
  await page.getByTestId("onboarding-restore").tap();
  await page.getByTestId("restore-input").fill(MAIN_PHRASE);
  await page.getByTestId("restore-finish").tap();
  await expect(page.getByTestId("restore-download-text")).toContainText("Your connection may charge for data.");
  await page.getByTestId("restore-download-wait").tap();
  await protectWallet(page);
  const calls = await page.evaluate(() => window.__dwFixture!.calls.filter((c) => ["answer_wifi", "import_wallet", "wifi_import_ended"].includes(c)));
  expect(calls).toEqual(["answer_wifi", "import_wallet", "wifi_import_ended"]);
  const row = page.getByTestId("wifi-wait");
  await expect(row).toContainText("Waiting for Wi-Fi");
  await page.getByTestId("wifi-wait-now").tap();
  await expect(row).toHaveCount(0);
  expect(await page.evaluate(() => window.__dwFixture!.world.sync.running)).toBe(true);
});

test("a reset of the chain data on mobile data asks first, over its own question", async ({ page }) => {
  await openPhone(page, "funded", "light", "&network=mainnet&metered=1");
  const resets = () => page.evaluate(() => window.__dwFixture!.world.tools.resets);
  const reset = async () => {
    await page.getByTestId("repair-advanced").tap();
    await page.getByTestId("repair-reset-chain").tap();
    await page.getByTestId("repair-confirm-ok").tap();
  };
  await fromMore(page, "tools-repair");
  await reset();
  await page.getByTestId("restore-download").locator(".sheet-close").tap();
  await settle(page);
  expect(await resets()).toBe(0);
  await reset();
  await page.getByTestId("restore-download-wait").tap();
  await expect(page.getByTestId("repair-outcome")).toContainText("It syncs again on Wi-Fi.");
  expect(await resets()).toBe(1);
});

test("a rescan from before the stored blocks asks on mobile data; one of what is stored doesn't", async ({ page }) => {
  await openPhone(page, "funded", "light", "&network=mainnet&metered=1");
  const from = () => page.evaluate(() => window.__dwFixture!.world.tools.rescan?.fromHeight ?? null);
  await fromMore(page, "tools-repair");
  await page.getByTestId("repair-from").tap();
  await page.getByTestId("repair-from-genesis").tap();
  await page.getByTestId("repair-rescan-start-button").tap();
  await expect(page.getByTestId("restore-download-text")).toContainText("This may download up to 1.8 GB.");
  await expect(page.getByTestId("restore-download-holds")).toHaveText("You can't send from your Dash balance until it's done.");
  await page.getByTestId("restore-download").locator(".sheet-close").tap();
  await settle(page);
  expect(await from()).toBeNull();
  await page.getByTestId("repair-rescan-start-button").tap();
  await page.getByTestId("restore-download-wait").tap();
  await expect.poll(from).toBe(0);
  expect(await page.evaluate(() => window.__dwFixture!.world.tools.wait?.waits)).toBe(true);

  await openPhone(page, "funded", "light", "&network=mainnet&metered=1");
  await fromMore(page, "tools-repair");
  await page.getByTestId("repair-rescan-start-button").tap();
  await expect.poll(from).toBe(1_200_000);
  await expect(page.getByTestId("restore-download")).toHaveCount(0);
});

test("an import in Settings on mobile data asks before it begins", async ({ page }) => {
  await openPhone(page, "funded", "light", "&network=mainnet&metered=1&unlock=passphrase");
  await fromMore(page, "settings-backups");
  await page.getByTestId("settings-import-keys").tap();
  await page.getByTestId("settings-keys-hdSeed").tap();
  const keys = page.getByTestId("settings-keys-text");
  await keys.fill("5e".repeat(64));
  const imported = () => page.evaluate(() => window.__dwFixture!.calls.filter((c) => ["answer_wifi", "import_key_material", "wifi_import_ended"].includes(c)));
  await page.getByTestId("settings-keys-import").tap();
  await page.getByTestId("restore-download").locator(".sheet-close").tap();
  await settle(page);
  expect(await imported()).toEqual([]);
  await expect(keys, "closed: still there to go on with").toHaveValue("5e".repeat(64));
  await page.getByTestId("settings-keys-import").tap();
  await page.getByTestId("restore-download-now").tap();
  await expect(page.getByTestId("settings-import-done-0")).toBeVisible();
  expect(await imported()).toEqual(["answer_wifi", "import_key_material", "wifi_import_ended"]);
});

test("a lock takes the question away unanswered, and what it was asked for does not run", async ({ page }) => {
  await openPhone(page, "funded", "light", "&network=mainnet&metered=1&unlock=passphrase");
  await fromMore(page, "tools-repair");
  await page.getByTestId("repair-advanced").tap();
  await page.getByTestId("repair-reset-chain").tap();
  await page.getByTestId("repair-confirm-ok").tap();
  await page.getByTestId("restore-download").waitFor();
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }));
  await page.getByTestId("lock-screen").waitFor();
  await expect(page.getByTestId("restore-download")).toHaveCount(0);
  await page.getByTestId("lock-field").fill(FIXTURE_PASSPHRASE);
  await page.getByTestId("lock-submit").tap();
  await page.getByTestId("lock-screen").waitFor({ state: "detached" });
  await settle(page);
  await expect(page.getByTestId("restore-download")).toHaveCount(0);
  expect(await page.evaluate(() => [window.__dwFixture!.world.tools.resets, window.__dwFixture!.world.tools.wait ?? null])).toEqual([0, null]);
});

for (const where of ["on Home", "with Home left behind"])
  test(`a move left to finish is not tried once the sync waits for Wi-Fi, ${where}, and is when it goes on`, async ({ page }) => {
    await openPhone(page, "shielded-nine-notes-stops");
    if (where === "on Home") await waitForWifi(page);
    await page.getByTestId("shortcut-transfer").tap();
    await page.getByTestId("transfer-from").tap();
    await page.getByTestId("transfer-picker-shielded").tap();
    await page.getByTestId("transfer-max").tap();
    await page.getByTestId("transfer-continue").tap();
    await expect(page.getByTestId("shielded-quote")).toBeVisible();
    // Home read "no wait" before: nothing reads the new answer until the move is there, and it comes late.
    const late = where !== "on Home";
    if (late) {
      await page.evaluate(() => Object.assign(window, { answerWait: window.__dwFixture!.hold("sync_wait", undefined, true) }));
      await waitForWifi(page);
    }
    await authorize(page, page.getByTestId("shielded-go"));
    await settle(page);
    await expect.poll(() => page.evaluate(() => window.__dwFixture!.world.pending.shielded!.moves?.length)).toBe(1);
    // Its own try is what makes the row ask for the user: the fixture's vault wants the credential.
    const row = page.getByTestId("shielded-move-needsUser");
    await page.waitForTimeout(500);
    await expect(row).toHaveCount(0);
    if (late) await page.evaluate(() => (window as unknown as { answerWait: () => void }).answerWait());
    await expect(page.getByTestId("wifi-wait")).toBeVisible();
    await page.waitForTimeout(500);
    await expect(row).toHaveCount(0);
    await page.getByTestId("wifi-wait-now").tap();
    await expect(row).toBeVisible();
  });

test("a tablet says it in the banner a window's notices have, and goes on with its button", async ({ page }) => {
  await page.setViewportSize({ width: 1180, height: 820 });
  await page.goto(fixtureUrl("funded", "light", "&device=ios"));
  await page.getByTestId("hero").waitFor();
  await waitForWifi(page);
  const banner = page.getByTestId("wifi-wait");
  await expect(banner).toHaveText("Waiting for Wi-FiDownload now");
  await expect(banner).toHaveClass(/protocol-advisory-banner/);
  const box = (await banner.boundingBox())!;
  const button = (await page.getByTestId("wifi-wait-now").boundingBox())!;
  expect(box.x + box.width - (button.x + button.width), "the button at the banner's end").toBeLessThanOrEqual(24);
  await page.getByTestId("wifi-wait-now").tap();
  await expect(banner).toHaveCount(0);
});
