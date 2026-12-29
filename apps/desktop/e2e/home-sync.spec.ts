import { expect, test, type Page } from "@playwright/test";
import type { DashPayStatus } from "../src/api/generated/types";
import { fixtureUrl, fontsReady } from "./helpers";

async function sync(page: Page, progress: number, status: DashPayStatus) {
  await page.evaluate(({ progress, status }) => {
    const f = window.__dwFixture!;
    const { world } = f;
    const network = world.launch.network.dirName;
    world.dashpay.status = status;
    world.sync = {
      ...world.sync,
      phases: world.sync.phases.map((p) => p.phase === "filters" ? { ...p, currentHeight: Math.round(p.targetHeight! * progress) } : p),
    };
    f.emit({ kind: "sync", network, status: world.sync });
    f.emit({ kind: "historyChanged", network, walletId: world.wallets[0].summary.walletId, txids: [] });
  }, { progress, status });
}

test("Home keeps the DashPay card and History in place across sync snapshots", async ({ page }) => {
  await page.goto(fixtureUrl("dashpay-waiting-for-sync", "light"));
  const card = page.getByTestId("dashpay-card");
  const join = card.getByTestId("dashpay-card-action");
  const note = card.getByTestId("dashpay-card-note");
  await expect(join).toBeEnabled();
  await page.getByTestId("see-all").waitFor();
  await fontsReady(page);
  const positions = () => page.locator('[data-testid="dashpay-card"], [data-testid="history-header"], .tx-group-day, [data-testid="see-all"]').evaluateAll((els) =>
    els.map((el) => [el.getBoundingClientRect().top, el.getBoundingClientRect().height]));
  const original = await positions();
  await expect(note).toContainText("%");
  for (const progress of [0.7, 0.8, 0.9]) {
    const previous = await note.innerText();
    await sync(page, progress, { kind: "startupIncomplete", startup: "noIdentity" });
    await expect(join).toBeDisabled();
    await expect(note).not.toHaveText(previous);
    expect(await positions()).toEqual(original);
    await sync(page, progress, { kind: "noIdentity", reason: "waitingForSync" });
    await expect(join).toBeEnabled();
    expect(await positions()).toEqual(original);
  }
  await sync(page, 0.95, { kind: "startupIncomplete", startup: "starting" });
  await expect(join).toBeDisabled();
  await sync(page, 0.96, { kind: "ready", main: "found" });
  await expect(card).toHaveCount(0);
});

test("a second wallet starts with its own lookup", async ({ page }) => {
  await page.goto(fixtureUrl("two-wallets", "light"));
  await expect(page.getByTestId("dashpay-card-action")).toBeEnabled();
  await sync(page, 1, { kind: "startupIncomplete", startup: "noIdentity" });
  await expect(page.getByTestId("dashpay-card-action")).toBeDisabled();
  await page.getByTestId("toolbar-wallet-picker").click();
  await page.getByTestId("toolbar-wallet-menu").getByRole("menuitemradio", { name: /Savings/ }).click();
  await expect(page.getByTestId("dashpay-card")).toHaveAttribute("data-state", "looking");
  await expect(page.getByTestId("dashpay-card-action")).toHaveCount(0);
});

test("the first lookup after waiting for the network still shows Looking", async ({ page }) => {
  await page.goto(fixtureUrl("platform-waits-for-network", "light"));
  const card = page.getByTestId("dashpay-card");
  await expect(card).toHaveAttribute("data-state", "waitsForNetwork");
  await sync(page, 0.7, { kind: "startupIncomplete", startup: "starting" });
  await expect(card).toHaveAttribute("data-state", "looking");
  await expect(page.getByTestId("dashpay-card-action")).toHaveCount(0);
  await sync(page, 0.8, { kind: "noIdentity", reason: "waitingForSync" });
  await expect(card).toHaveAttribute("data-state", "joinWaiting");
});

test("the phone Join row waits for a live answer too", async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto(fixtureUrl("platform-waits-for-network", "dark", "&device=ios&lang=de"));
  await expect(page.getByTestId("dashpay-card")).toHaveAttribute("data-state", "waitsForNetwork");
  await sync(page, 0.7, { kind: "startupIncomplete", startup: "starting" });
  await expect(page.getByTestId("home-looking-row")).toBeVisible();
  const join = page.getByTestId("home-join-open");
  await expect(join).toHaveCount(0);
  await sync(page, 1, { kind: "noIdentity", reason: null });
  await expect(join).toBeEnabled();
  await sync(page, 1, { kind: "startupIncomplete", startup: "noIdentity" });
  await expect(join).toBeDisabled();
  await expect(page.getByTestId("home-looking-row")).toHaveCount(0);
});
