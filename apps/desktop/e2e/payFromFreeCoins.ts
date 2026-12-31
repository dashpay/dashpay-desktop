import { expect, type Page, type test as Test } from "@playwright/test";
import { authorize, fixtureUrl, openTransfer } from "./helpers";
import { payFromDashWallet } from "./dashpay";
import { fromMore, openPhone, tab } from "./mobile/phone";

export function payFromFreeCoins(test: typeof Test, phone: boolean) {
  const open = async (page: Page, lang = "en", scenario = "funded") => {
    const extra = `&lang=${lang}`;
    if (phone) await openPhone(page, scenario, "light", extra, test.info().project.name.startsWith("android") ? "android" : "ios");
    else await page.goto(fixtureUrl(scenario, "light", extra));
    await page.getByTestId("hero-amount").waitFor();
  };

  const lock = (page: Page, all: boolean) =>
    page.evaluate((all) => {
      const coins = window.__dwFixture!.world.wallets[0].coins;
      if (all) {
        for (const coin of coins) coin.userLocked = true;
      } else {
        const coin = coins.find((c) => c.spendable);
        if (!coin) throw new Error("fixture needs a spendable coin");
        coin.userLocked = true;
      }
    }, all);

  for (const action of ["username", "top-up"]) {
    for (const short of [false, true]) {
      test(`${action} with ${short ? "all coins held" : "one coin held"}`, async ({ page }) => {
        const username = action === "username";
        await open(page, "en", username ? "dashpay-no-identity" : "dashpay-registered");
        const id = (name: string) => page.getByTestId(name);
        if (!short) await lock(page, false);
        if (username) {
          if (phone) await tab(page, "contacts");
          else await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "joinDashPay" }));
          await id("join-create").click();
          if (!phone) await payFromDashWallet(page);
          await id("registration-name-field").fill("free-coins-77");
          await id("registration-next").click();
          if (phone) {
            await id("registration-source").click();
            await id("registration-source-sheet").getByTestId("pay-with-core").click();
          }
          await expect(id("registration-pay")).toBeEnabled();
          if (short) await lock(page, true);
          await authorize(page, id("registration-pay"));
          if (!short) await expect(id("registration-screen")).toHaveAttribute("data-kind", "progress");
        } else {
          if (phone) {
            await fromMore(page, "profile");
            await id("profile-balance-row").tap();
          } else await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "profile" }));
          await id("profile-top-up").click();
          await id("topup-preset-10000000").click();
          if (short) await lock(page, true);
          await id("topup-next").click();
          if (!short) {
            await authorize(page, id("topup-pay"));
            await expect(id("topup-outcome-title")).toHaveText("Funds added");
            await id("topup-done").click();
          }
        }
        if (short) {
          const message = id(username ? "registration-error" : "topup-quote-error");
          await expect(message).toContainText("You can unlock coins in Coin selection.");
          await expect(message).toContainText("0.00 tDASH available");
          await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "toggleDiscreet" }));
          await expect(message).toContainText(`Another ${phone ? "••••" : "#.##"} is locked or held.`);
          await expect(message).not.toContainText("available");
        }
        expect(await page.evaluate(() => window.__dwFixture!.world.wallets[0].coins.some((c) => c.userLocked))).toBe(true);
      });
    }
  }

  test("funds Platform and Shielded from free coins while another coin is locked", async ({ page }) => {
    await open(page);
    await lock(page, false);

    for (const [route, action] of [
      ["coreToPlatform", "platform-fund-go"],
      ["coreToShielded", "shielded-go"],
    ] as const) {
      await openTransfer(page, route);
      await page.getByTestId("transfer-amount").fill("0.001");
      await page.getByTestId("transfer-continue").click();
      await authorize(page, page.getByTestId(action));
      await page.getByTestId(route === "coreToPlatform" ? "platform-fund-done" : "shielded-done").click();
      await expect(page.getByTestId("transfer-sheet")).toHaveCount(0);
      await expect.poll(() => page.evaluate(() => window.__dwFixture!.world.wallets[0].coins.some((c) => c.userLocked))).toBe(true);
    }
  });

  for (const route of ["coreToPlatform", "coreToShielded"] as const) {
    test(`${route} explains the held Dash when free coins cannot cover funding`, async ({ page }) => {
      await open(page);
      await openTransfer(page, route);
      await lock(page, true);
      await page.getByTestId("transfer-amount").fill("0.001");
      if (route === "coreToPlatform") await page.getByTestId("transfer-continue").click();
      const error = page.getByTestId(route === "coreToPlatform" ? "platform-fund-quote-error" : "transfer-fee");
      await expect(error).toContainText("is locked or held. You can unlock coins in Coin selection.");
    });
  }

  for (const lang of ["en", "de", "ru", "fr"]) {
    for (const held of [false, true]) {
      test(`${lang} fits the ${held ? "held total" : "set aside"} refusal`, async ({ page }) => {
        await open(page, lang);
        await openTransfer(page, "coreToPlatform");
        await page.getByTestId("transfer-amount").fill("0.1");
        await page.evaluate((short) => {
          window.__dwFixture!.fail("platform_fund_quote", short
            ? { code: "credits.funding_insufficient", message: "", data: { kind: "duffs", needed: 10_001_000, available: 5_000_000, held: 12_345_678, heldReason: "reserved" } }
            : { code: "credits.coins_locked", message: "", data: null });
        }, held);
        await page.getByTestId("transfer-continue").click();
        const error = page.getByTestId("platform-fund-quote-error");
        await expect(error).toContainText(held ? "0.12345678 tDASH" : "tDASH");
        if (!held && lang === "en") await expect(error).toHaveText("A coin of 1,000 or 4,000 tDASH is set aside for a payment or a masternode. Try again once that is finished.");
        await error.scrollIntoViewIfNeeded();
        await expect(error).toBeInViewport();
        expect(await error.evaluate((el) => el.scrollWidth <= el.clientWidth + 1 && el.scrollHeight <= el.clientHeight + 1)).toBe(true);
      });
    }
  }
}
