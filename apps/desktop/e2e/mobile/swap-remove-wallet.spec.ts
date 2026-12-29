import { seedSwaps } from "../hiddenSwaps";
import { expect, test, type Page } from "./base";
import { fromMore, horizontalOverflow, openPhone, settle } from "./phone";

// Remove wallet and Wipe name a swap that may not be finished, and what reaches Dash that still arrives: a
// backup file only where one brings the wallet back, which it does not on a phone whose PIN, biometric or
// lock protects the wallet.
const GOES = "A swap may not be finished, and its details are deleted with the wallet. Copy them first.";
const PHRASE = "Any Dash that still arrives here needs the recovery phrase.";
const KEYS = "Any Dash that still arrives here needs the file or keys you added the wallet with.";
const BACKUP = "Any Dash that still arrives here needs the recovery phrase or a backup.";
const PHONES = [
  { unlock: "pin", reach: PHRASE },
  { unlock: "pin-nobio", reach: PHRASE },
  { unlock: "device", reach: PHRASE },
  { unlock: "passphrase", reach: BACKUP },
  { unlock: "biometric", reach: BACKUP },
] as const;

const note = (page: Page, sheet: "remove" | "wipe") => page.getByTestId(`settings-${sheet}-sheet`).getByTestId("unfinished-swaps");

async function open(page: Page, sheet: "remove" | "wipe", { extra = "", swaps, keysOnly = false }: { extra?: string; swaps?: readonly string[]; keysOnly?: boolean } = {}) {
  await page.setViewportSize({ width: 360, height: 740 });
  await openPhone(page, "funded", "light", `&network=mainnet${extra}`);
  if (keysOnly)
    await page.evaluate(() => {
      const { world, emit } = window.__dwFixture!;
      const { summary } = world.wallets[0];
      summary.hasMnemonic = false;
      emit({ kind: "walletLoadChanged", network: world.launch.network.dirName, walletId: summary.walletId, loaded: true });
    });
  await seedSwaps(page, swaps);
  await fromMore(page, sheet === "remove" ? "settings-wallets" : "settings-security");
  await (sheet === "remove" ? page.locator(".settings-wallet").first().getByText("Remove wallet") : page.getByTestId("settings-wipe")).tap();
}

for (const { unlock, reach } of PHONES)
  test(`both sheets name what brings a wallet back that opens with ${unlock}`, async ({ page }) => {
    for (const sheet of ["remove", "wipe"] as const) {
      await open(page, sheet, { extra: `&unlock=${unlock}`, swaps: ["buy-swapping"] });
      await expect(note(page, sheet).locator("p")).toHaveText(`${GOES} ${reach}`);
      // The whole sheet speaks of one way back.
      if (reach === PHRASE) await expect(page.getByTestId(`settings-${sheet}-sheet`)).not.toContainText(/\ba backup\b/i);
      else await expect(page.getByTestId(`settings-${sheet}-sheet`)).toContainText(sheet === "remove" ? "or a backup can bring it back" : ", a backup, or");
    }
  });

test("a wallet with no phrase is told the file or keys it was added with", async ({ page }) => {
  for (const sheet of ["remove", "wipe"] as const) {
    await open(page, sheet, { swaps: ["sell-swapping"], keysOnly: true });
    await expect(note(page, sheet).locator("p")).toHaveText(`${GOES} ${KEYS}`);
    await expect(page.getByTestId(`settings-${sheet}-sheet`)).not.toContainText(/\ba backup\b/i);
  }
});

for (const [name, first, second, reach] of [
  ["both have swaps", ["sell-swapping"], ["buy-swapping"], `Any Dash that still arrives here needs its wallet's recovery phrase. A wallet its phrase can't fully bring back needs the file or keys you added it with.`],
  ["only the one with a phrase has", ["sell-swapping"], ["buy-completed"], PHRASE],
  ["only the one without has", ["sell-completed"], ["buy-swapping"], KEYS],
] as const)
  test(`Wipe is right for every wallet whose swaps it names, one with a phrase and one without: ${name}`, async ({ page }) => {
    await page.setViewportSize({ width: 360, height: 740 });
    await openPhone(page, "two-wallets", "light", "&network=mainnet&unlock=pin");
    await page.evaluate(() => {
      const { world, emit } = window.__dwFixture!;
      const { summary } = world.wallets[1];
      summary.hasMnemonic = false;
      emit({ kind: "walletLoadChanged", network: world.launch.network.dirName, walletId: summary.walletId, loaded: true });
    });
    await seedSwaps(page, first, 0);
    await seedSwaps(page, second, 1);
    await fromMore(page, "settings-security");
    await page.getByTestId("settings-wipe").tap();
    const goes = name === "both have swaps" ? "2 swaps may not be finished, and their details are deleted with the wallet. Copy them first." : GOES;
    await expect(note(page, "wipe").locator("p")).toHaveText(`${goes} ${reach}`);
    await expect(page.getByTestId("settings-wipe-sheet")).not.toContainText(/\ba backup\b/i);
  });

test("until the phone has said how the wallet opens, no backup is named", async ({ page }) => {
  await open(page, "remove", { extra: "&unlock=passphrase&hold=device_unlock_status", swaps: ["buy-swapping"] });
  await expect(note(page, "remove").locator("p")).toHaveText(`${GOES} ${PHRASE}`);
  await page.evaluate(() => window.__dwFixture!.release("device_unlock_status"));
  await expect(note(page, "remove").locator("p")).toHaveText(`${GOES} ${BACKUP}`);
});

test("both sheets fit the narrowest phone at the largest text", async ({ page }) => {
  for (const sheet of ["remove", "wipe"] as const) {
    await open(page, sheet, { extra: "&textScale=1.5", keysOnly: true });
    await expect(note(page, sheet)).toContainText("8 swaps may not be finished");
    await expect(note(page, sheet).getByTestId("unfinished-swaps-copy")).toBeVisible();
    await settle(page);
    expect(await horizontalOverflow(page)).toEqual([]);
  }
});
