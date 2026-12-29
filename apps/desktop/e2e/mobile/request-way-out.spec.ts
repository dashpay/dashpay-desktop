import { expect, test, type Page } from "./base";
import { openPhone, settle } from "./phone";
import { noShielded } from "./fixtureCoins";

// Each takes 20 to 30 s on a loaded runner: the slow budget, not the 30 s default.
test.slow();

// A merchant's payment request on a phone has its Back in the header while it can be paid (B2-10). Whatever the
// estimate is doing (still reading, failed, refused), the header's back and the system's back leave the request for
// Send's form, as the request's own Back does in a window and did on main: never a screen whose only button is a
// disabled Review.

const os = (name: string) => (name.startsWith("android") ? "android" : "ios");

type Case = { name: string; before: (page: Page) => Promise<void> };
const CASES: Case[] = [
  { name: "the estimate still reading", before: (page) => page.evaluate(() => void window.__dwFixture!.hold("draft_estimate" as never)) },
  { name: "the estimate failing", before: (page) => page.evaluate(() => window.__dwFixture!.fail("draft_estimate" as never, "none")) },
  {
    name: "the estimate refusing the amount",
    before: async (page) => {
      await noShielded(page);
      await page.evaluate(() => {
        const f = window.__dwFixture!;
        const wallet = f.world.wallets[0];
        const c0 = wallet.coins[0];
        wallet.coins = [{ ...c0, outpoint: { ...c0.outpoint, vout: 900 }, amount: 1_000_000, spendable: true, confirmations: 10, coinjoinDenominated: false, coinjoinRounds: null }];
        f.emit({ kind: "coinJoin", network: f.world.launch.network.dirName, walletId: wallet.summary.walletId } as never);
      });
    },
  },
];

async function openRequest(page: Page, project: string, c: Case) {
  await openPhone(page, "funded", "light", "", os(project));
  await c.before(page);
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "openUri" }));
  await page.getByTestId("open-uri-input").fill("dash:?r=https://shop.example/pr/1042");
  await page.getByTestId("open-uri-open").tap();
  await page.getByTestId("pay-request").waitFor();
  await expect(page.getByTestId("pay-request-review")).toBeDisabled();
  await settle(page);
}

for (const c of CASES)
  for (const way of ["the header's back", "the system's back"] as const)
    test(`${c.name}: ${way} leaves the request for Send's form`, async ({ page }, info) => {
      await openRequest(page, info.project.name, c);
      if (way === "the header's back") await page.getByTestId("compact-back").tap();
      else await page.goBack();
      await expect(page.getByTestId("pay-request")).toHaveCount(0);
      await expect(page.getByTestId("pay-address")).toBeVisible();
    });
