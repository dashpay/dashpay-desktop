import { expect, type Page, type test as Test } from "@playwright/test";
import { IDENTITY } from "../src/fixture/dashpay";
import { authorize, fixtureUrl } from "./helpers";
import { openPhone } from "./mobile/phone";
import { pick } from "./sendFunds";
import { PAYEE } from "./wallet";

const USERNAME = `dashpay://user?id=${IDENTITY.mallory}&username=mallory`;
const CONTACT = `dashpay://user?id=${IDENTITY.bob}&username=bob`;
const CORE = "@mallory receives this at a public Dash address. Payments to it can be linked.";
const SHIELDED = "tdash1zq0k8yv6m2e3x9n4c5w7a8s0d2f4g6h8j0k2l4m6n8p0q2r4s6t8u0v2w4x6y8z0a2c4e6g8j0m2";
const PLATFORM = "@mallory receives this at a public Platform address. Payments to it can be linked.";

type Published = Partial<Record<"core" | "platform" | "shielded", string | null>>;
/** What mallory publishes from now on, which the open app hears of. */
const publishes = (page: Page, over: Published) =>
  page.evaluate(([id, over]) => {
    const f = window.__dwFixture!;
    const dp = f.world.dashpay;
    dp.tips![id] = { ...dp.tips![id], ...over };
    f.emit({ kind: "platform", network: "testnet", walletId: f.world.wallets[0].summary.walletId, change: { domain: "contacts", identity: dp.identities[0].identity } });
  }, [IDENTITY.mallory, over] as const);

// Before a username is paid at a public address, the review says so, as the form does: of the address it pays.
export function reviewPublic(test: typeof Test, phone: boolean) {
  const note = (page: Page) => page.getByTestId("review-public-recipient");
  const sheet = (page: Page) => page.locator(".sheet").last();
  async function form(page: Page, to: string, over: Published = {}) {
    if (phone) await openPhone(page, "dashpay-registered", "light", "", "ios");
    else await page.goto(fixtureUrl("dashpay-registered", "light"));
    await page.getByTestId("hero-amount").waitFor();
    await publishes(page, over);
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "pay" }));
    await page.getByTestId("pay-address").fill(to);
    await expect(page.getByTestId("pay-amount")).toBeVisible();
    await page.getByTestId("pay-amount").fill("0.01");
  }
  async function from(page: Page, source: "shielded" | "core" | "platform") {
    if (phone) await page.getByTestId("pay-from").locator(".fold-row").click();
    await pick(page, source);
  }
  const review = async (page: Page) => {
    await page.locator('[data-testid="pay-continue"]:enabled, [data-testid="platform-pay-continue"]:enabled').click();
    await expect(sheet(page)).toContainText(/Total/);
  };

  for (const [name, source, over, says] of [
    ["the Dash wallet pays their Dash address", "core", {}, CORE],
    ["Shielded pays their Dash address", "shielded", { platform: null, shielded: null }, CORE],
    ["Platform pays their Platform address", "platform", {}, PLATFORM],
  ] as const)
    test(`${name}: the review says that it is public`, async ({ page }) => {
      await form(page, USERNAME, over);
      await from(page, source);
      await review(page);
      await expect(note(page)).toHaveText(says);
      await expect(note(page)).toBeInViewport({ ratio: 1 });
      await expect(page.getByTestId("pay-route-confirm")).toHaveCount(0);
    });

  for (const [name, to] of [["a username paid in Shielded", USERNAME], ["a contact", CONTACT], ["a Dash address", PAYEE]] as const)
    test(`${name}: the review says nothing of a public address`, async ({ page }) => {
      await form(page, to);
      await from(page, to === USERNAME ? "shielded" : "core");
      await review(page);
      await expect(note(page)).toHaveCount(0);
      await expect(sheet(page)).not.toContainText("public");
    });

  // The review of a payment to a Shielded address pays a username in Shielded alone, so it has no line to show.
  test("a username paid in Shielded from the Dash wallet: the review pays their Shielded address", async ({ page }) => {
    await form(page, USERNAME, { core: null, platform: null, shielded: SHIELDED });
    await from(page, "core");
    await review(page);
    await expect(page.getByTestId("pay-route-confirm-to")).toHaveText("@mallory");
    await expect(note(page)).toHaveCount(0);
    await authorize(page, page.getByTestId("pay-route-go"));
    await expect.poll(() => page.evaluate(() => (window.__dwFixture!.world.pending.shielded!.activity.find((a) => a.kind === "sent" || a.counterparty) ?? null)?.counterparty)).toBe(SHIELDED);
  });

  test("the review keeps its line as the form behind it changes: they publish a Shielded address alone now", async ({ page }) => {
    await form(page, USERNAME, { platform: null, shielded: null });
    await from(page, "core");
    await review(page);
    await expect(note(page)).toHaveText(CORE);
    await publishes(page, { core: null, shielded: "tdash1z" + "p".repeat(76) });
    await expect(page.getByTestId("pay-recipient-note")).toHaveCount(0);
    await expect(note(page)).toHaveText(CORE);
  });

  test("the line is there from the review's first frame, and nothing in it moves after", async ({ page }) => {
    await form(page, USERNAME);
    await from(page, "core");
    await page.evaluate(() => {
      const w = window as unknown as { __frames: ([top: number, line: number, facts: number] | null)[] };
      w.__frames = [];
      const top = (el: Element) => el.getBoundingClientRect().top;
      // In WebKit a read can move the sheet's slide on, so two reads in a row may be of two moments: the line is read
      // before and after the facts, until both agree.
      const below = (line: Element, facts: Element) => {
        for (let tries = 0; tries < 10; tries++) {
          const before = top(line);
          const from = top(facts);
          if (top(line) === before) return before - from;
        }
        return Number.NaN;
      };
      const look = () => {
        const facts = document.querySelector<HTMLElement>('[data-testid="pay-confirm-facts"]');
        if (facts) {
          const line = document.querySelector<HTMLElement>('[data-testid="review-public-recipient"]');
          w.__frames.push(line && [below(line, facts), line.offsetHeight, facts.offsetHeight]);
        }
        requestAnimationFrame(look);
      };
      requestAnimationFrame(look);
    });
    await review(page);
    await page.waitForTimeout(1_200);
    const frames = await page.evaluate(() => (window as unknown as { __frames: ([top: number, line: number, facts: number] | null)[] }).__frames);
    expect(frames.length).toBeGreaterThan(10);
    expect(frames).not.toContain(null);
    const seen = frames.map((f) => f!);
    expect(new Set(seen.map(([, line, facts]) => `${line} ${facts}`)).size).toBe(1);
    // A sheet that slides in is drawn between pixels.
    const tops = seen.map(([top]) => top);
    expect(Math.max(...tops) - Math.min(...tops)).toBeLessThan(1);
  });
}
