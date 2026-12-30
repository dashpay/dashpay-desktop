import { expect, test, type Page } from "@playwright/test";
import { expectWhole, fixtureUrl, SHELL_WIDTHS, sendFromDash } from "./helpers";

// A payment's review in the window shows the recipient's address whole, every character drawn (as
// before the phone layout): wrapped if it must, never with its middle elided. A phone keeps it to one
// line (mobile/confirm-address.spec.ts).

const FIRST = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";
const SECOND = "yXdjeVZqmWp4ZcVJ2Hh8hcFhUzFE8wD1Cd";
const SHIELDED = "tdash1zq0k8yv6m2e3x9n4c5w7a8s0d2f4g6h8j0k2l4m6n8p0q2r4s6t8u0v2w4x6y8z0a2c4e6g8j0m2";
const CORE_TO = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";

const whole = expectWhole;

async function review(page: Page, extra: (p: Page) => Promise<void> = async () => undefined) {
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("hero-amount").waitFor();
  await page.getByTestId("sidebar-pay").click();
  await page.getByTestId("pay-address").fill(FIRST);
  await sendFromDash(page);
  await page.getByTestId("pay-amount").fill("0.3");
  await extra(page);
  await page.getByTestId("pay-continue").and(page.locator(":enabled")).click();
  await page.getByTestId("pay-confirm").waitFor();
}

for (const [size, viewport] of [["default", SHELL_WIDTHS.default], ["minimum", SHELL_WIDTHS.narrow]] as const) {
  test.describe(`${size} window`, () => {
    test.use({ viewport });

    test("one recipient: the review shows the whole address", async ({ page }) => {
      await review(page);
      await whole(page.getByTestId("pay-confirm-address"), FIRST);
    });

    test("two recipients: each review row shows its whole address", async ({ page }) => {
      await review(page, async (p) => {
        await p.getByTestId("pay-add-recipient").click();
        await p.getByTestId("pay-more-2-address").fill(SECOND);
        await p.getByTestId("pay-more-2-amount").fill("0.2");
      });
      await whole(page.getByTestId("pay-confirm-recipient-0"), FIRST);
      await whole(page.getByTestId("pay-confirm-recipient-1"), SECOND);
    });

    test("Receive's request shows its link and address whole", async ({ page }) => {
      await page.goto(fixtureUrl("funded", "light"));
      await page.getByTestId("hero-amount").waitFor();
      await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "receive" }));
      await page.getByTestId("request-label").fill("Rent for the flat on the corner");
      await page.getByTestId("request-amount").fill("0.25");
      await page.getByTestId("request-create").and(page.locator(":enabled")).click();
      await page.getByTestId("request-qr").waitFor();
      await whole(page.getByTestId("request-uri"));
      await whole(page.getByTestId("request-address"));
    });

    test("Shielded's receive address shows whole", async ({ page }) => {
      await page.goto(fixtureUrl("shielded-syncing", "light"));
      await page.getByTestId("sidebar-receive").click();
      await page.getByTestId("shielded-receive-open").click();
      await whole(page.getByTestId("shielded-receive-address"));
    });

    test("a payment from Shielded: the route's review shows the whole address", async ({ page }) => {
      // A slow engine, as on a busy machine: the route's quote is still being read after Shielded is picked.
      await page.goto(fixtureUrl("funded", "light", "&delay=300"));
      await page.getByTestId("hero-amount").waitFor();
      await page.getByTestId("sidebar-pay").click();
      await page.getByTestId("pay-amount").fill("0.1");
      await page.getByTestId("pay-address").fill(CORE_TO);
      await expect(page.getByText("Checking recipient…")).toHaveCount(0);
      await page.getByTestId("pay-from-shielded").getByRole("radio").check();
      // Review stays off, saying why, until the quote is in; Enter before then submits nothing.
      await expect(page.getByTestId("pay-continue")).toBeEnabled();
      await page.getByTestId("pay-amount").press("Enter");
      await page.getByTestId("pay-route-sheet").waitFor();
      await whole(page.getByTestId("pay-route-confirm-to"), CORE_TO);
    });
  });
}

test("a long Shielded address wraps whole in the route's review at the minimum window", async ({ page }) => {
  await page.setViewportSize(SHELL_WIDTHS.narrow);
  // A wallet with no Shielded balance pays a Shielded address from the Dash wallet, through the route's review.
  await page.goto(fixtureUrl("shielded-empty", "light"));
  await page.getByTestId("hero-amount").waitFor();
  await page.getByTestId("sidebar-pay").click();
  await page.getByTestId("pay-amount").fill("0.1");
  await page.getByTestId("pay-address").fill(SHIELDED);
  await expect(page.getByText("Checking recipient…")).toHaveCount(0);
  await page.getByTestId("pay-continue").click();
  await whole(page.getByTestId("pay-route-confirm-to"), SHIELDED);
});

test("beside the Dash sheet's Finish the recipient wraps whole, a long translation too", async ({ page }) => {
  for (const lang of ["en", "en-XA"]) {
    await page.goto(fixtureUrl("two-step-ready", "light", `&lang=${lang}`));
    await page.getByTestId("hero-amount").waitFor();
    await page.getByTestId("breakdown-core").click();
    await whole(page.getByTestId("balance-info-sheet").getByTestId("route-finish-row"));
  }
});
