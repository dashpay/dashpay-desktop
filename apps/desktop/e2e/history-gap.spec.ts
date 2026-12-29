import { mkdirSync } from "node:fs";
import { expect, test, type Page } from "@playwright/test";
import { fixtureUrl, fontsReady, FUNCTIONAL_THEMES, trackPageErrors, type Theme } from "./helpers";

// #172: an open wallet whose history starts before the block data this install keeps. Home says its
// older payments aren't shown and offers Repair's reset; "Not now" hides it until the next start.
// DW_ROUTE_SHOTS=<dir> (passed through by scripts/e2e-docker.sh) also writes each screenshot there.

const shots = process.env.DW_ROUTE_SHOTS;

async function open(page: Page, scenario: string, theme: Theme, extra = "") {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl(scenario, theme, extra));
  await page.getByTestId("hero").waitFor();
  return errors;
}

async function shoot(page: Page, name: string) {
  if (!shots) return;
  mkdirSync(shots, { recursive: true });
  await fontsReady(page);
  await page.screenshot({ path: `${shots}/${name}.png` });
}

for (const theme of FUNCTIONAL_THEMES) {
  test(`Home says a wallet's older payments aren't shown yet (${theme})`, async ({ page }) => {
    const errors = await open(page, "history-gap", theme);
    const notice = page.getByTestId("history-gap-notice");
    await expect(notice).toBeVisible();
    await expect(notice.getByRole("heading")).toHaveText("Older payments aren't shown yet");
    await expect(page.getByTestId("history-gap-text")).toHaveText(/^Payments in “[^”]+” before block 1100000 aren't shown yet/);
    await expect(page.getByTestId("history-gap-action")).toHaveText(
      "Reset chain data and resync to fetch them. Your wallets and keys are kept. You can't send until it finishes.",
    );
    await expect(page.getByTestId("history-gap-reset")).toHaveText("Reset chain data and resync");
    await expect(page.getByTestId("history-gap-not-now")).toHaveText("Not now");
    await shoot(page, `home-history-gap-${theme}`);
    expect(errors).toEqual([]);
  });

  test(`the reset asks, works, and says why it was refused (${theme})`, async ({ page }) => {
    const errors = await open(page, "history-gap", theme);
    await page.getByTestId("history-gap-reset").click();
    await expect(page.getByTestId("history-gap-confirm-ok")).toBeVisible();
    await shoot(page, `home-history-gap-confirm-${theme}`);

    await open(page, "history-gap", theme, "&hold=reset_chain_data");
    await page.getByTestId("history-gap-reset").click();
    await page.getByTestId("history-gap-confirm-ok").click();
    await expect(page.getByTestId("history-gap-reset")).toBeDisabled();
    await expect(page.getByTestId("history-gap-not-now")).toBeDisabled();
    await shoot(page, `home-history-gap-working-${theme}`);

    for (const [scenario, name] of [
      ["history-gap-mixing", "mixing"],
      ["history-gap-settling", "settling"],
    ]) {
      await open(page, scenario, theme);
      await page.getByTestId("history-gap-reset").click();
      await page.getByTestId("history-gap-confirm-ok").click();
      await expect(page.getByTestId("history-gap-error")).toBeVisible();
      await shoot(page, `home-history-gap-refused-${name}-${theme}`);
    }
    expect(errors).toEqual([]);
  });

  test(`two wallets are counted (${theme})`, async ({ page }) => {
    await open(page, "history-gap-two-wallets", theme);
    await expect(page.getByTestId("history-gap-text")).toHaveText(/^Payments in 2 wallets before block 1100000/);
    await shoot(page, `home-history-gap-two-${theme}`);
  });
}

test("the reset asks as Repair does, and the notice goes once it has run", async ({ page }) => {
  const errors = await open(page, "history-gap", "light");
  await page.getByTestId("history-gap-reset").click();
  const sheet = page.getByTestId("history-gap-confirm");
  await expect(sheet).toContainText("This deletes the blocks DashPay downloaded and downloads them again, which can take a while. Your wallets, keys and settings stay as they are.");
  await page.getByTestId("history-gap-confirm-cancel").click();
  await expect(sheet).toHaveCount(0);
  await expect(page.getByTestId("history-gap-notice")).toBeVisible();
  await page.getByTestId("history-gap-reset").click();
  await page.getByTestId("history-gap-confirm-ok").click();
  await expect(page.getByTestId("history-gap-notice")).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("a reset refused while mixing says so, and sync runs again", async ({ page }) => {
  const errors = await open(page, "history-gap-mixing", "light");
  await page.getByTestId("history-gap-reset").click();
  await page.getByTestId("history-gap-confirm-ok").click();
  await expect(page.getByTestId("history-gap-error")).toHaveText("CoinJoin is mixing. Stop mixing first, then try again.");
  await expect(page.getByTestId("history-gap-notice")).toBeVisible();
  await expect(page.getByTestId("history-gap-reset")).toBeEnabled();
  await expect(page.getByTestId("status-bar")).toContainText("8 peers");
  expect(errors).toEqual([]);
});

test("a reset refused while a mixing round settles says to wait, and sync runs again", async ({ page }) => {
  const errors = await open(page, "history-gap-settling", "light");
  await page.getByTestId("history-gap-reset").click();
  await page.getByTestId("history-gap-confirm-ok").click();
  await expect(page.getByTestId("history-gap-error")).toHaveText(
    "A mixing round is still settling. Try again in up to an hour.",
  );
  await expect(page.getByTestId("history-gap-notice")).toBeVisible();
  await expect(page.getByTestId("history-gap-reset")).toBeEnabled();
  await expect(page.getByTestId("status-bar")).toContainText("8 peers");
  expect(errors).toEqual([]);
});

test("Not now hides the notice until the app starts again", async ({ page }) => {
  await open(page, "history-gap", "light");
  await page.getByTestId("history-gap-not-now").click();
  await expect(page.getByTestId("history-gap-notice")).toHaveCount(0);
  await page.getByTestId("sidebar-pay").click();
  await page.getByTestId("sidebar-home").click();
  await page.getByTestId("hero").waitFor();
  await expect(page.getByTestId("history-gap-notice")).toHaveCount(0);
  await page.reload();
  await page.getByTestId("hero").waitFor();
  await expect(page.getByTestId("history-gap-notice")).toBeVisible();
});

test("a wallet with no gap shows no notice", async ({ page }) => {
  await open(page, "funded", "light");
  await expect(page.getByTestId("hero")).toBeVisible();
  await expect(page.getByTestId("history-gap-notice")).toHaveCount(0);
});
