import { mkdirSync } from "node:fs";
import { expect, test, type Page } from "@playwright/test";
import type { CoreP2pkOmission } from "../src/api/generated/types";
import { FIXTURE_FILES } from "../src/fixture/settings";
import { fixtureUrl, fontsReady, type Theme } from "./helpers";
import { fromMore, openPhone } from "./mobile/phone";

test.use({ hasTouch: true });

const omits: CoreP2pkOmission[] = [
  { kind: "amount", duffs: 50_000_000_000 },
  { kind: "unknownAmount" },
];

async function pickWallet(page: Page, omission: CoreP2pkOmission, scripts: number) {
  await page.evaluate(({ path, omission, scripts }) => {
    const { settings, tools } = window.__dwFixture!.world;
    settings.files[path].report = {
      labelsImported: 0, labelsNotImported: 0, keysNotImported: 0,
      scriptsNotImported: scripts, p2pkOmission: omission,
    };
    tools.files.open = { name: path, data: "" };
  }, { path: FIXTURE_FILES.walletDatBdb, omission, scripts });
}

async function capture(page: Page, name: string) {
  const dir = process.env.DW_ROUTE_SHOTS;
  if (!dir || test.info().project.name !== "chromium") return;
  await fontsReady(page);
  mkdirSync(dir, { recursive: true });
  await page.screenshot({ path: `${dir}/${name}.png` });
}

for (const theme of ["light", "dark"] as const satisfies readonly Theme[]) {
  for (const compact of [false, true]) {
    const layout = compact ? "compact" : "desktop";
    for (const omission of omits) {
      const name = `${layout}-${theme}-${omission.kind}`;
      const message = omission.kind === "amount" ? /500\.00 t?DASH.*unspent coins/ : /doesn’t establish how much is unspent/;

      test(`Settings import shows the wallet file's P2PK omission (${name})`, async ({ page }) => {
        if (compact) {
          await page.setViewportSize({ width: 390, height: 844 });
          await openPhone(page, "funded", theme);
          await fromMore(page, "settings-backups");
        } else {
          await page.goto(fixtureUrl("funded", theme));
          await page.getByTestId("toolbar").waitFor();
          await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "settings" }));
          await page.getByTestId("settings-tabs-backups").click();
        }
        await page.getByTestId("settings-import-file").click();
        await pickWallet(page, omission, 0);
        await page.getByTestId("settings-import-browse").click();
        await page.getByTestId("settings-import-inspect").click();
        await page.getByTestId("settings-import-run").click();
        const line = page.getByTestId("settings-import-done-1");
        await expect(line).toContainText(message);
        await expect(line).toContainText("this wallet’s Receive screen");
        await capture(page, `settings-${name}`);
      });

      test(`Onboarding restore shows the wallet file's P2PK omission (${name})`, async ({ page }) => {
        if (compact) {
          await page.setViewportSize({ width: 390, height: 844 });
          await openPhone(page, "no-wallet-vault", theme);
          await page.getByTestId("onboarding-advanced").click();
        } else {
          await page.goto(fixtureUrl("no-wallet-vault", theme));
        }
        await page.getByTestId("onboarding-restore-file").click();
        await pickWallet(page, omission, 1);
        await page.getByTestId("restore-file-choose").click();
        await page.getByTestId("restore-file-restore").click();
        const line = page.getByTestId("onboarding-file-p2pk");
        await expect(line).toContainText(message);
        await expect(line).toContainText("this wallet’s Receive screen");
        await expect(page.getByTestId("onboarding-file-skipped")).toBeVisible();
        await expect(page.getByTestId("onboarding-open")).toBeEnabled();
        await capture(page, `onboarding-${name}`);
      });
    }
  }
}
