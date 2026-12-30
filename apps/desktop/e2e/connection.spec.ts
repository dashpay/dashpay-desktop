import { expect, test, type Page } from "@playwright/test";
import { fixtureUrl, network } from "./helpers";

async function reading(page: Page, connectedPeers: number, advance = 0, tipHeight?: number | null) {
  await page.evaluate(({ connectedPeers, advance, tipHeight }) => {
    const { world, emit } = window.__dwFixture!;
    world.sync = { ...world.sync, connectedPeers, tipHeight: tipHeight === undefined ? (world.sync.tipHeight ?? 0) + advance : tipHeight };
    emit({ kind: "sync", network: world.launch.network.dirName, status: world.sync });
  }, { connectedPeers, advance, tipHeight });
}

test("Home clears its offline warning after sync proves a peer is connected", async ({ page }) => {
  await page.addInitScript(() => Object.defineProperty(navigator, "onLine", { configurable: true, value: false }));
  await page.goto(fixtureUrl("funded", "light"));
  await expect(page.getByTestId("hero-sync-line")).toHaveText("");
  await reading(page, 9);
  await expect(page.getByTestId("hero-sync-line")).toHaveText("");
});

test("an offline event wins over lingering peers until a new header or peer arrives", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light"));
  const line = page.getByTestId("hero-sync-line");
  await expect(line).toHaveText("");
  await network(page, false);
  await expect(line).toHaveText("No connection");
  await reading(page, 8);
  await expect(line).toHaveText("No connection");
  await reading(page, 8, 1);
  await expect(line).not.toHaveText("No connection");
  await network(page, false);
  await expect(line).toHaveText("No connection");
  await reading(page, 0);
  await expect(line).toHaveText("No connection");
  await reading(page, 1);
  await expect(line).not.toHaveText("No connection");
});

test("stored headers do not prove a connection, while a peer that joins does", async ({ page }) => {
  await page.addInitScript(() => Object.defineProperty(navigator, "onLine", { configurable: true, value: false }));
  await page.goto(fixtureUrl("funded", "light"));
  await network(page, false);
  await expect(page.getByTestId("hero-sync-line")).toHaveText("No connection");
  await page.evaluate(() => {
    const { world, emit } = window.__dwFixture!;
    world.sync = { ...world.sync, connectedPeers: 0, running: true, tipHeight: null };
    emit({ kind: "sync", network: world.launch.network.dirName, status: world.sync });
  });
  await reading(page, 0, 0, 100);
  await expect(page.getByTestId("hero-sync-line")).toHaveText("No connection");
  await reading(page, 1, 0, 100);
  await expect(page.getByTestId("hero-sync-line")).not.toHaveText("No connection");
});

test("a peer reconnecting after its old peers disappear proves the network", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light"));
  const line = page.getByTestId("hero-sync-line");
  await expect(line).toHaveText("");
  await network(page, false);
  await reading(page, 0);
  await expect(line).toHaveText("No connection");
  await reading(page, 5);
  await expect(line).not.toHaveText("No connection");
});
