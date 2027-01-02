import { expect, test, type Page } from "@playwright/test";
import { fixtureUrl, network, syncReading } from "./helpers";

// Linux can say "offline" of a network that NetworkManager doesn't manage. What sync finds afterwards outweighs it;
// peers that were there before do not, as they linger after the cable is pulled.

const line = (page: Page) => page.getByTestId("hero-sync-line");
const offlineFromTheStart = (page: Page) => page.addInitScript(() => Object.defineProperty(navigator, "onLine", { configurable: true, value: false }));

test("Home doesn't say there is no connection when the system says so from the start and there are peers", async ({ page }) => {
  await offlineFromTheStart(page);
  await page.goto(fixtureUrl("funded", "light"));
  await expect(page.getByTestId("hero")).toContainText("32.04");
  await expect(line(page)).toHaveText("");
});

test("a network that goes is said at once, until a new block or another peer shows it is there", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light"));
  await expect(line(page)).toHaveText("");
  const { connectedPeers: peers, tipHeight: tip } = await syncReading(page);
  for (const back of [{ tipHeight: tip! + 1 }, { connectedPeers: peers + 1 }]) {
    await network(page, false);
    await expect(line(page)).toHaveText("No connection");
    await syncReading(page, { secondsSinceProgress: 1 });
    await syncReading(page, { connectedPeers: peers - 1 });
    await expect(line(page)).toHaveText("No connection");
    await syncReading(page, { connectedPeers: peers - 1, ...back });
    await expect(line(page)).toHaveText("");
    await syncReading(page, { connectedPeers: peers });
  }
});

test("blocks read from the disk are no connection; the first peer is", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light"));
  await expect(line(page)).toHaveText("");
  await network(page, false);
  await syncReading(page, { connectedPeers: 0, tipHeight: null });
  await syncReading(page, { connectedPeers: 0, tipHeight: 100 });
  await expect(line(page)).toHaveText("No connection");
  await syncReading(page, { connectedPeers: 1, tipHeight: 100 });
  await expect(line(page)).not.toHaveText("No connection");
});

test("a network that really goes later is said after a while, and its return at once", async ({ page }) => {
  await offlineFromTheStart(page);
  await page.clock.install();
  await page.goto(fixtureUrl("funded", "light"));
  await expect(line(page)).toHaveText("");
  await syncReading(page, { connectedPeers: 0, secondsSinceProgress: 0 });
  await page.clock.runFor(10_000);
  await expect(line(page)).not.toHaveText("No connection");
  await page.clock.runFor(6_000);
  await expect(line(page)).toHaveText("No connection");
  await syncReading(page, { connectedPeers: 1 });
  await expect(line(page)).not.toHaveText("No connection");
});
