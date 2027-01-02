import { expect, type Page } from "@playwright/test";
import { FIXTURE_WALLET_ID } from "../src/fixture/scenarios";
import { armed, authorize, fixtureUrl, trackPageErrors } from "./helpers";

// Resume on the card of a two-step payment that was read before another payment to the same address went out
// (src/screens/pay/sendRouteFlow.ts, `finish`): the payment is read again before the question about that one.

const ROW = '[data-txid="route:route-1"]';
const EARLIER = ["ab", "ac"].map((byte) => byte.repeat(32));

/** What became of the payment since its card was read, or of the other one (`answered`). */
type Since = "its own" | "sent" | "cancelled" | "answered" | "nothing";

async function open(page: Page) {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl("two-step-ready", "light"));
  await page.locator(ROW).first().click();
  await expect(page.getByTestId("route-sheet-finish")).toBeVisible();
  return errors;
}

/** Presses Resume at once after `since`, which the card has not heard of. */
async function resume(page: Page, since: Since, presses = 1, others = 1) {
  await armed(page.getByTestId("route-sheet-finish"));
  await page.evaluate(
    ([since, presses, walletId, txids]) => {
      const { world } = window.__dwFixture!;
      const [route] = world.sendRoutes![walletId];
      world.send.abandoned = txids.map((txid) => ({ txid, duffs: 50_000_000, to: route.recipient }));
      if (since === "its own") route.auto = { kind: "armed" };
      if (since === "sent") route.state = { kind: "sent", txid: "cd".repeat(32) };
      if (since === "cancelled") route.state = { kind: "cancelled", moved: true };
      // It has its answer by the time the payment was read again.
      if (since === "answered")
        Object.defineProperty(world.sendRoutes!, walletId, { configurable: true, get: () => ((world.send.abandoned = []), [route]) });
      const button = document.querySelector<HTMLButtonElement>('[data-testid="route-sheet-finish"]')!;
      for (let n = 0; n < presses; n++) button.click();
    },
    [since, presses, FIXTURE_WALLET_ID, EARLIER.slice(0, others)] as const,
  );
}

/** The other payments but the first `left` get their answer, which the app tells. */
const answered = (page: Page, left: number) =>
  page.evaluate(
    ([left, walletId]) => {
      const { world, emit } = window.__dwFixture!;
      world.send.abandoned!.length = left;
      emit({ kind: "historyChanged", network: world.launch.network.dirName, walletId, txids: [] });
    },
    [left, FIXTURE_WALLET_ID] as const,
  );

const calls = (page: Page, of: string) => page.evaluate((of) => window.__dwFixture!.calls.filter((c) => c === of).length, of);

async function nothingAsked(page: Page) {
  await expect(page.getByTestId("earlier-warning-text")).toHaveCount(0);
  expect([await calls(page, "send_route_finish"), await calls(page, "authorize")]).toEqual([0, 0]);
}

export const RESUME_QUESTION: Record<string, (page: Page) => Promise<void>> = {
  "Resume asks nothing once the payment goes by itself, and its card says so": async (page) => {
    const errors = await open(page);
    await resume(page, "its own");
    await expect(page.getByTestId("route-sheet-facts")).toHaveAttribute("data-auto", "armed");
    await expect(page.getByTestId("route-sheet-pending")).toBeVisible();
    await expect(page.getByTestId("route-sheet-finish")).toHaveCount(0);
    await expect(page.getByTestId("route-sheet-cancel")).toBeEnabled();
    await nothingAsked(page);
    expect(errors).toEqual([]);
  },
  "Resume asks nothing about a payment that was sent or cancelled meanwhile": async (page) => {
    for (const since of ["sent", "cancelled"] as const) {
      await open(page);
      await resume(page, since);
      await expect(page.getByTestId("route-sheet-finish"), since).toHaveCount(0);
      await nothingAsked(page);
    }
  },
  "Resume pays without the question once the other payment has its answer": async (page) => {
    await open(page);
    await authorize(page, () => resume(page, "answered"));
    await expect.poll(() => calls(page, "send_route_finish")).toBe(1);
    await expect(page.getByTestId("earlier-warning-text")).toHaveCount(0);
  },
  "an open question goes once the other payment has its answer, and pays nothing": async (page) => {
    await open(page);
    await resume(page, "nothing", 1, 2);
    const asks = page.getByTestId("earlier-warning-text");
    await expect(asks).toHaveCount(1);
    await expect(asks).not.toContainText("0.5");
    await answered(page, 1);
    await expect(asks).toContainText("0.5");
    await answered(page, 0);
    await expect(asks).toHaveCount(0);
    await nothingAsked(page);
    await authorize(page, page.getByTestId("route-sheet-finish"));
    await expect.poll(() => calls(page, "send_route_finish")).toBe(1);
  },
  "an earlier step into Shielded that is open beside it adds nothing to the question": async (page) => {
    await open(page);
    await page.evaluate(() => void (window.__dwFixture!.world.pending.shielded!.shieldUnknown = true));
    await resume(page, "nothing");
    await expect(page.getByTestId("earlier-warning-text")).toHaveCount(1);
    await expect(page.getByTestId("route-sheet-refused")).toHaveCount(0);
    await authorize(page, page.getByTestId("earlier-go"));
    await expect.poll(() => calls(page, "send_route_finish")).toBe(1);
    await expect(page.getByTestId("route-sheet-refused")).toHaveCount(0);
  },
  "two presses of Resume open one question, and its answer pays once": async (page) => {
    await open(page);
    await resume(page, "nothing", 2);
    await expect(page.getByTestId("earlier-warning-text")).toHaveCount(1);
    await authorize(page, page.getByTestId("earlier-go"));
    await expect.poll(() => calls(page, "send_route_finish")).toBe(1);
    await expect(page.getByTestId("earlier-warning-text")).toHaveCount(0);
  },
};
