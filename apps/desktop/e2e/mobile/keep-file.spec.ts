import { expect, test, type Page } from "./base";
import { FIXTURE_FILES } from "../../src/fixture/settings";
import { fixtureUrl } from "../helpers";
import { fromMore, leaveAndReturn, openPhone, settle } from "./phone";
import { enterPin, FIXTURE_PIN_DIGITS } from "./pin";

// A wallet from a file or keys, with no recovery phrase, on a phone whose PIN or lock opens it: the line
// that says to keep the file is read once, at the end of the import or on Home (app/keepFile.ts).

const TEXT = "Its backup is the file or keys you added it with. Keep them.";
const notice = (page: Page) => page.getByTestId("keep-file-notice");
const read = (page: Page) => page.evaluate(() => Object.keys(JSON.parse(localStorage.getItem("dashwallet.keep-file-read") ?? "{}") as object));

const pickDump = (page: Page) =>
  page.evaluate((path) => {
    const { settings, tools } = window.__dwFixture!.world;
    settings.files[path] = { ...settings.files[path], info: { ...settings.files[path].info, hasMnemonic: false } as never, report: undefined };
    tools.files.open = { name: path, data: "" };
  }, FIXTURE_FILES.dumpwallet);
const hold = async (page: Page, command: string) => {
  const release = await page.evaluateHandle((c) => window.__dwFixture!.hold(c as never, undefined, true), command);
  return () => release.evaluate((answer) => answer());
};
/** The first `n` wallets came from keys: no phrase brings them back. */
const withoutPhrase = (page: Page, n: number) =>
  page.evaluate((n) => {
    const { world, emit } = window.__dwFixture!;
    for (const { summary } of world.wallets.slice(0, n)) {
      summary.hasMnemonic = false;
      emit({ kind: "walletCreated", network: world.launch.network.dirName, walletId: summary.walletId });
    }
  }, n);
const startImport = async (page: Page) => {
  await fromMore(page, "settings-backups");
  await page.getByTestId("settings-import-file").tap();
  await pickDump(page);
  await page.getByTestId("settings-import-browse").tap();
  await page.getByTestId("settings-import-inspect").tap();
  await page.getByTestId("settings-import-run").waitFor();
};

test("Backups says what to do when that file or those keys are lost", async ({ page }) => {
  const lost = page.getByTestId("settings-backups-keys-lost");
  await openPhone(page, "funded");
  await fromMore(page, "settings-backups");
  await page.getByTestId("settings-phrase-card").waitFor();
  await expect(lost).toHaveCount(0);
  await withoutPhrase(page, 1);
  await expect(lost).toHaveText(
    "If you no longer have them, make a dumpwallet file (Settings ▸ Advanced ▸ Export for Dash Core). DashPay can import that file. It has no password: anyone who gets it can take your Dash.",
  );
});

test("a first run that locks during the import says it on Home, once", async ({ page }) => {
  await openPhone(page, "no-wallet");
  await page.getByTestId("onboarding-advanced").tap();
  await page.getByTestId("onboarding-restore-file").tap();
  await pickDump(page);
  await page.getByTestId("restore-file-choose").tap();
  await page.getByTestId("restore-file-restore").tap();
  const imports = await hold(page, "import_dump_wallet");
  await enterPin(page, "onboarding-pin", FIXTURE_PIN_DIGITS);
  await enterPin(page, "onboarding-pin", FIXTURE_PIN_DIGITS);
  await page.getByTestId("onboarding-biometric-no").tap();
  await expect.poll(() => page.evaluate(() => window.__dwFixture!.calls.includes("import_dump_wallet"))).toBe(true);
  await imports();
  await page.getByTestId("onboarding-keep-file").waitFor();
  await page.evaluate(() => (window as unknown as { __TAURI_INTERNALS__: { invoke: (c: string) => Promise<unknown> } }).__TAURI_INTERNALS__.invoke("lock"));
  await page.getByTestId("lock-screen").waitFor();
  await enterPin(page, "lock-pin", FIXTURE_PIN_DIGITS);
  await expect(page.getByTestId("onboarding-done")).toHaveCount(0);
  await expect(notice(page)).toBeVisible();
  expect(await read(page)).toEqual([]);
  await notice(page).getByRole("button").tap();
  await expect(page.getByTestId("keep-file-text")).toHaveText(TEXT);
  await page.getByTestId("keep-file-sheet").locator(".sheet-close").tap();
  await expect(notice(page)).toHaveCount(0);
  await page.evaluate(() => {
    (window as unknown as { __before: boolean }).__before = true;
    window.__dwFixture!.relaunch();
  });
  await page.waitForFunction(() => !(window as unknown as { __before?: boolean }).__before);
  await page.getByTestId("lock-screen").or(page.getByTestId("hero")).first().waitFor();
  if (await page.getByTestId("lock-screen").count()) await enterPin(page, "lock-pin", FIXTURE_PIN_DIGITS);
  await page.getByTestId("hero").waitFor();
  await settle(page);
  await expect(notice(page)).toHaveCount(0);
});

test("a link that opens during an import in Settings: Home says it, and leads to Backups", async ({ page }) => {
  await openPhone(page, "funded");
  await startImport(page);
  const imports = await hold(page, "import_dump_wallet");
  await page.getByTestId("settings-import-run").tap();
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "home" }));
  await page.getByTestId("hero").waitFor();
  await imports();
  await expect(notice(page)).toBeVisible();
  await notice(page).getByRole("button").tap();
  await page.getByTestId("keep-file-backups").tap();
  await page.getByTestId("settings-import-card").waitFor();
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "home" }));
  await settle(page);
  await expect(notice(page)).toHaveCount(0);
  expect(await read(page)).toHaveLength(1);
});

/** The two wallets of the fixture: the first is open and has its phrase, the second came from keys. */
const secondFromKeys = (page: Page) =>
  page.evaluate(() => {
    const { world, emit } = window.__dwFixture!;
    const [, { summary }] = world.wallets;
    summary.hasMnemonic = false;
    emit({ kind: "walletCreated", network: world.launch.network.dirName, walletId: summary.walletId });
    return { id: summary.walletId, name: summary.name };
  });

for (const unlock of ["pin", "passphrase"] as const)
  test(`Backups opens for the wallet the line names, not for the one that is open (${unlock})`, async ({ page }) => {
    await openPhone(page, "two-wallets", "light", `&unlock=${unlock}`);
    const named = await secondFromKeys(page);
    await notice(page).getByRole("button").tap();
    await expect(page.getByTestId("keep-file-sheet")).toContainText(named.name);
    await page.getByTestId("keep-file-backups").tap();
    if (unlock === "pin") {
      await expect(page.getByTestId("settings-phrase-card")).toContainText(TEXT);
      await expect(page.getByTestId("settings-phrase-card")).not.toContainText("Your recovery phrase is this wallet's backup.");
      await expect(page.getByTestId("settings-backups-phrase")).toHaveCount(0);
    } else {
      await page.getByTestId("settings-backup").tap();
      await expect(page.getByTestId("settings-backup-sheet")).toContainText(named.name);
    }
    expect(await read(page)).toEqual([named.id]);
  });

test("Backups opens for the named wallet though another one was picked there before", async ({ page }) => {
  await openPhone(page, "two-wallets", "light", "&unlock=passphrase");
  const [open, other] = await page.evaluate(() => window.__dwFixture!.world.wallets.map(({ summary }) => summary));
  await fromMore(page, "settings-backups");
  await page.getByTestId("settings-backup-wallet").tap();
  await page.getByTestId(`settings-backup-wallet-${other.walletId.slice(0, 8)}`).tap();
  await expect(page.getByTestId("settings-backup-wallet")).toContainText(other.name);
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "home" }));
  await withoutPhrase(page, 1);
  await notice(page).getByRole("button").tap();
  await page.getByTestId("keep-file-backups").tap();
  await expect(page.getByTestId("settings-backup-wallet")).toContainText(open.name);
  await page.getByTestId("settings-backup").tap();
  await expect(page.getByTestId("settings-backup-sheet")).toContainText(open.name);
});

for (const tablet of [false, true])
  test(`each of several wallets has its own way to its backups, and only its line counts as read${tablet ? ", on a tablet too" : ""}`, async ({ page }) => {
    if (tablet) {
      await page.setViewportSize({ width: 1024, height: 768 });
      await page.goto(fixtureUrl("two-wallets", "light", "&device=ios"));
      await page.getByTestId("hero").waitFor();
    } else await openPhone(page, "two-wallets");
    await withoutPhrase(page, 2);
    await notice(page).waitFor();
    if (!tablet) await notice(page).getByRole("button").tap();
    const names = await page.evaluate(() => window.__dwFixture!.world.wallets.map(({ summary }) => [summary.walletId, summary.name]));
    const ways = page.getByTestId("keep-file-backups");
    await expect(ways).toHaveCount(2);
    for (const [i, [, name]] of names.entries()) await expect(ways.nth(i)).toHaveAccessibleDescription(name);
    await ways.nth(1).tap();
    await page.getByTestId("settings-phrase-card").waitFor();
    expect(await read(page)).toEqual([names[1][0]]);
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "home" }));
    await expect(notice(page)).toContainText(`Keep the file or keys of ${names[0][1]}`);
  });

test("the end of an import that was read and closed leaves Home nothing to say", async ({ page }) => {
  await openPhone(page, "funded");
  await startImport(page);
  await page.getByTestId("settings-import-run").tap();
  await page.getByTestId("settings-import-keep-file").waitFor();
  await page.getByTestId("settings-import-close").tap();
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "home" }));
  await settle(page);
  await expect(notice(page)).toHaveCount(0);
  expect(await read(page)).toHaveLength(1);
});

test("one notice for several wallets, which goes as they are removed or a phrase covers them", async ({ page }) => {
  await openPhone(page, "two-wallets");
  await expect(notice(page)).toHaveCount(0);
  await withoutPhrase(page, 2);
  await expect(notice(page)).toHaveCount(1);
  await expect(notice(page).locator(".home-join-title")).toHaveText("Keep the files or keys of 2 wallets");
  await notice(page).getByRole("button").tap();
  await expect(page.getByTestId("keep-file-text")).toHaveCount(2);
  for (const line of await page.getByTestId("keep-file-text").all()) await expect(line).toContainText(TEXT);
  // A lock closes the sheet by itself: nobody closed the line.
  await page.evaluate(() => (window as unknown as { __TAURI_INTERNALS__: { invoke: (c: string) => Promise<unknown> } }).__TAURI_INTERNALS__.invoke("lock"));
  await page.getByTestId("lock-screen").waitFor();
  await leaveAndReturn(page);
  await expect(notice(page).locator(".home-join-title")).toHaveText("Keep the files or keys of 2 wallets");
  expect(await read(page)).toEqual([]);
  // Its phrase came for one, and the other goes.
  const change = (covered: number, removed: number | null) =>
    page.evaluate(([covered, removed]) => {
      const { world, emit } = window.__dwFixture!;
      const network = world.launch.network.dirName;
      const { summary } = world.wallets[covered!];
      summary.hasMnemonic = true;
      emit({ kind: "walletCreated", network, walletId: summary.walletId });
      if (removed === null) return;
      const [gone] = world.wallets.splice(removed, 1);
      emit({ kind: "walletRemoved", network, walletId: gone.summary.walletId });
    }, [covered, removed]);
  await change(0, null);
  await expect(notice(page).locator(".home-join-title")).toHaveText(/^Keep the file or keys of /);
  await change(0, 1);
  await expect(notice(page)).toHaveCount(0);
});

test("imported keys whose end was never drawn are told of on Home", async ({ page }) => {
  await openPhone(page, "funded");
  await fromMore(page, "settings-backups");
  await page.getByTestId("settings-import-keys").tap();
  await page.getByTestId("settings-keys-text").fill("0f".repeat(64));
  await page.getByTestId("settings-keys-import").tap();
  await page.getByTestId("settings-import-keep-file").waitFor();
  // Behind a lock the window's protection fails: the sheet comes back without its lines.
  await page.evaluate(() => window.__dwFixture!.fail("shell_sync", "none"));
  await page.evaluate(() => (window as unknown as { __TAURI_INTERNALS__: { invoke: (c: string) => Promise<unknown> } }).__TAURI_INTERNALS__.invoke("lock"));
  await page.getByTestId("lock-screen").waitFor();
  await leaveAndReturn(page);
  await page.getByTestId("protection-failed").waitFor();
  await page.getByTestId("settings-import-keys-sheet").locator(".sheet-close").tap();
  expect(await read(page)).toEqual([]);
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "home" }));
  await expect(notice(page)).toBeVisible();
});

test("a wallet that a typed passphrase opens is told of too, and none is once their phrases bring them back", async ({ page }) => {
  await openPhone(page, "two-wallets", "light", "&unlock=passphrase");
  await settle(page);
  await expect(notice(page)).toHaveCount(0);
  await withoutPhrase(page, 1);
  await expect(notice(page)).toBeVisible();
  await page.evaluate(() => {
    const { world, emit } = window.__dwFixture!;
    const { summary } = world.wallets[0];
    summary.hasMnemonic = true;
    emit({ kind: "walletCreated", network: world.launch.network.dirName, walletId: summary.walletId });
  });
  await expect(notice(page)).toHaveCount(0);
});

test("a tablet's Home says it whole, with both buttons", async ({ page }) => {
  await page.setViewportSize({ width: 1024, height: 768 });
  await page.goto(fixtureUrl("two-wallets", "light", "&device=ios"));
  await page.getByTestId("hero").waitFor();
  await withoutPhrase(page, 1);
  await expect(notice(page).getByTestId("keep-file-text")).toHaveText(TEXT);
  await page.getByTestId("keep-file-close").tap();
  await expect(notice(page)).toHaveCount(0);
  expect(await read(page)).toHaveLength(1);
});
