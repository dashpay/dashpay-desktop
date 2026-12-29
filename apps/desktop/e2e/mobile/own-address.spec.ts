import { expect, test, type Page } from "./base";
import { IDENTITY } from "../../src/fixture/dashpay";
import { authorize } from "../helpers";
import { openPhone, settle, tab } from "./phone";

// Home's notice, on a phone, that an own profile publishes a payment address that isn't this wallet's:
// one row with its button; × keeps the address.

const OTHER = { revision: "3", core: "y" + "x".repeat(33), platform: null, shielded: null };

async function open(page: Page, extra = "") {
  await openPhone(page, "dashpay-registered", "light", `&safeTop=47&safeBottom=34${extra}`);
  await page.getByTestId("hero-amount").waitFor();
  await page.evaluate(
    ([id, tips]) => {
      const { world, emit } = window.__dwFixture!;
      world.dashpay.tips![id] = tips;
      world.dashpay.unowned = { [id]: ["core"] };
      emit({ kind: "platform", network: world.launch.network.dirName, walletId: world.wallets[0].summary.walletId, change: { domain: "identities" } });
    },
    [IDENTITY.alice, OTHER] as const,
  );
  const row = page.getByTestId("own-address-notice");
  await expect(row).toBeVisible();
  return row;
}

test("× keeps the address, and it is not said again", async ({ page }) => {
  const row = await open(page);
  await page.getByTestId("own-address-keep").tap();
  await expect(row).toHaveCount(0);
  await tab(page, "activity");
  await tab(page, "home");
  await page.getByTestId("hero-amount").waitFor();
  await settle(page);
  await expect(row).toHaveCount(0);
  expect(await page.evaluate((id) => window.__dwFixture!.world.dashpay.tips![id].core, IDENTITY.alice)).toBe(OTHER.core);
});

for (const textScale of [1, 1.3])
  test(`one press puts the wallet's own address back (text scale ${textScale})`, async ({ page }) => {
    const row = await open(page, textScale === 1 ? "" : `&textScale=${textScale}`);
    await expect(row.locator(".home-join-title")).toHaveText("Payments to @alice may go to someone else");
    await settle(page);
    await expect(page.getByTestId("own-address-fix")).toHaveText("Use my address");
    // Nothing of the row is cut or runs past it.
    const cut = await row.evaluate((el) =>
      [...el.querySelectorAll<HTMLElement>(".home-join-title, .home-notice-action")].filter((n) => n.scrollWidth > n.clientWidth + 1 || (n.matches(".home-join-title") && n.scrollHeight > n.clientHeight + 1)).map((n) => n.className),
    );
    expect(cut).toEqual([]);
    await authorize(page, page.getByTestId("own-address-fix"));
    await expect(row).toHaveCount(0);
    expect(await page.evaluate((id) => window.__dwFixture!.world.dashpay.tips![id].core, IDENTITY.alice)).not.toBe(OTHER.core);
  });
