import { expect, test, type Page } from "@playwright/test";
import { IDENTITY } from "../src/fixture/dashpay";
import type { TipKindName } from "../src/api/generated/types";
import { seriousAxeViolations } from "./axe";
import { authorize, fixtureUrl, fontsReady, FUNCTIONAL_THEMES, type Theme } from "./helpers";

// Home's notice when an own profile publishes a payment address that isn't this wallet's: one press puts
// the wallet's own back, and Keep it is remembered for those addresses.

const OTHER = { revision: "3", core: "y" + "x".repeat(33), platform: "tdash1" + "z".repeat(38), shielded: null };

async function publish(page: Page, kinds: TipKindName[], core = OTHER.core) {
  await page.evaluate(
    ([id, tips, unowned]) => {
      const { world, emit } = window.__dwFixture!;
      const dp = world.dashpay!;
      dp.tips![id] = tips;
      dp.unowned = { [id]: unowned };
      emit({ kind: "platform", network: world.launch.network.dirName, walletId: world.wallets[0].summary.walletId, change: { domain: "identities" } });
    },
    [IDENTITY.alice, { ...OTHER, core }, kinds] as const,
  );
}

async function home(page: Page, theme: Theme) {
  await page.goto(fixtureUrl("dashpay-registered", theme));
  await page.getByTestId("home-notices").waitFor({ state: "attached" });
  await fontsReady(page);
  await expect(page.getByTestId("own-address-notice")).toHaveCount(0);
}

const shot = async (page: Page, name: string) => {
  if (process.env.DW_ROUTE_SHOTS) await page.screenshot({ path: `${process.env.DW_ROUTE_SHOTS}/${name}.png`, animations: "disabled" });
};

for (const theme of FUNCTIONAL_THEMES) {
  test(`another wallet's address in the profile is named, and one press puts the wallet's own back · ${theme}`, async ({ page }) => {
    await home(page, theme);
    await publish(page, ["core", "platform"]);
    const notice = page.getByTestId("own-address-notice");
    await expect(notice).toContainText("Payments to @alice may go to someone else");
    await expect(page.getByTestId("own-address-text")).toHaveText(
      "Your DashPay profile shows a payment address that isn't in this wallet. An app you connected may have changed it.",
    );
    expect(await seriousAxeViolations(page)).toEqual([]);
    await shot(page, `own-address-window-${theme}`);
    await authorize(page, page.getByTestId("own-address-fix"));
    await expect(notice).toHaveCount(0);
    const now = await page.evaluate((id) => window.__dwFixture!.world.dashpay!.tips![id], IDENTITY.alice);
    expect(now.revision).toBe("4");
    expect(now.core).not.toBe(OTHER.core);
    expect(now.platform).not.toBe(OTHER.platform);
    expect(await page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "dashpay_replace_tip_addresses").length)).toBe(1);
  });
}

test("a kept address is not said again, and a later one is", async ({ page }) => {
  await home(page, "light");
  await publish(page, ["core"]);
  await page.getByTestId("own-address-keep").click();
  const notice = page.getByTestId("own-address-notice");
  await expect(notice).toHaveCount(0);
  const reads = () => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "dashpay_unowned_tip_addresses").length);
  const before = await reads();
  await publish(page, ["core"]);
  await expect.poll(reads).toBeGreaterThan(before);
  await expect(notice).toHaveCount(0);
  await publish(page, ["core"], "y" + "w".repeat(33));
  await expect(notice).toBeVisible();
});

test("the notice stays while the PIN is asked, whatever a read says meanwhile", async ({ page }) => {
  await home(page, "light");
  await publish(page, ["core"]);
  await page.getByTestId("own-address-fix").click();
  await expect(page.getByTestId("grant-sheet")).toBeVisible();
  const reads = () => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "dashpay_unowned_tip_addresses").length);
  const before = await reads();
  await publish(page, []);
  await expect.poll(reads).toBeGreaterThan(before);
  await expect(page.getByTestId("grant-sheet")).toBeVisible();
  await expect(page.getByTestId("own-address-fix")).toBeDisabled();
  await page.getByTestId("grant-sheet").locator(".sheet-close").click();
  await expect(page.getByTestId("own-address-notice")).toHaveCount(0);
});

test("the profile is read again once the sync catches up", async ({ page }) => {
  await home(page, "light");
  const reads = () => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "dashpay_unowned_tip_addresses").length);
  const sync = (caughtUp: boolean) =>
    page.evaluate((up) => {
      const { world, emit } = window.__dwFixture!;
      world.sync = { ...world.sync, caughtUp: up };
      emit({ kind: "sync", network: world.launch.network.dirName, status: world.sync });
    }, caughtUp);
  await expect.poll(reads).toBeGreaterThan(0);
  await sync(false);
  await page.waitForTimeout(500);
  const before = await reads();
  await sync(true);
  await expect.poll(reads).toBeGreaterThan(before);
});

test("a failed update says why and keeps the notice", async ({ page }) => {
  await home(page, "light");
  await publish(page, ["core"]);
  await expect(page.getByTestId("own-address-notice")).toBeVisible();
  // The profile changed on Platform since the notice read it.
  await page.evaluate((id) => {
    window.__dwFixture!.world.dashpay!.tips![id].revision = "9";
  }, IDENTITY.alice);
  await authorize(page, page.getByTestId("own-address-fix"));
  await expect(page.getByTestId("own-address-error")).toHaveText("Your profile changed. Check the latest addresses and try again.");
  await authorize(page, page.getByTestId("own-address-fix"));
  await expect(page.getByTestId("own-address-notice")).toHaveCount(0);
});
