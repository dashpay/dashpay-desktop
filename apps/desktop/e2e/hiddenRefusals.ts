import { expect, type Page, type Locator, type test as Test } from "@playwright/test";
import type { AppError, CommandName } from "../src/api/generated/commands";
import { FIXTURE_NOW } from "../src/fixture/wallet";
import { FIXTURE_PASSPHRASE } from "../src/fixture/scenarios";
import { SH_TEXT } from "../src/fixture/shared";
import { SIGN_LINKS, SIGN_HOST } from "../src/fixture/sign";
import { deliverConnect } from "./connect";
import { authorize, fixtureUrl, openTransfer } from "./helpers";
import { toAdvanced } from "./identities";
import { enterPin, FIXTURE_PIN_DIGITS } from "./mobile/pin";
import { SH_ROW } from "./masternodeSheets";
import { payFromDashWallet } from "./dashpay";
import { cardsrelayOrder, dashWalletHolds, pricesOn } from "./giftShielded";
import { fromMore, openGiftOnPhone, openPhone, settle, tab } from "./mobile/phone";

const toggle = (page: Page) => page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "toggleDiscreet" }));
const fail = (page: Page, command: CommandName, code: AppError["code"], data: AppError["data"]) =>
  page.evaluate(({ command, code, data }) => window.__dwFixture!.fail(command, { code, data, message: code }), { command, code, data });

export function hiddenRefusals(test: typeof Test, phone: boolean) {
  const mask = phone ? "••••" : "#.##";
  const open = async (page: Page, scenario = "funded", extra = "") => {
    if (phone) await openPhone(page, scenario, "light", extra, test.info().project.name.startsWith("android") ? "android" : "ios");
    else await page.goto(fixtureUrl(scenario, "light", extra));
    await page.getByTestId("hero-amount").waitFor();
    await toggle(page);
    await expect(page.getByTestId("hero-amount")).toContainText(mask);
  };

  async function check(at: Locator, hidden: string, clear: string, privateAmount: string) {
    const page = at.page();
    for (const [index, text] of [hidden, clear, hidden].entries()) {
      await expect(at).toBeVisible();
      await expect(at).toHaveText(text);
      await at.scrollIntoViewIfNeeded();
      await expect(at).toBeInViewport();
      if (text === hidden) {
        const attrs = await at.evaluate((el) => [el, ...el.querySelectorAll("*")].flatMap((node) =>
          [...node.attributes].filter((a) => /^(title|aria-.*|data-testid)$/.test(a.name)).map((a) => a.value)));
        const figures = clear.match(/\d+\.\d+/g) ?? [];
        for (const value of [privateAmount, ...figures.filter((n) => !hidden.includes(n))]) {
          expect(attrs.join(" ")).not.toContain(value);
        }
      }
      if (index < 2) await toggle(page);
    }
  }

  test.describe("discreet refusals", () => {
    for (const sheet of ["vote", "name-vote", "create", "pay-confirm"]) {
      test(`discreet form updates a refusal already on the ${sheet} sheet`, async ({ page }) => {
        const id = (name: string) => page.getByTestId(name);
        const refuse = (command: CommandName) => fail(page, command, "send.insufficient_mixed_funds", {
          kind: "duffs", needed: null, available: 12_345_678,
        });
        await page.clock.setFixedTime(FIXTURE_NOW);
        if (sheet === "pay-confirm") {
          await open(page, "fiat", "&unlock=passphrase");
          if (phone) await id("tab-money").tap();
          await id(phone ? "money-send" : "sidebar-pay").click();
          await id("pay-address").fill("XXdjeVZqmWp4ZcVJ2Hh8hcFhUzFE8wD1Cd");
          if (phone) {
            await id("compact-title").tap();
            await settle(page);
            await id("pay-from-fold").tap();
          }
          await id("pay-from-core").click();
          await id("pay-amount").pressSequentially("0.25");
          await expect(id("pay-continue")).toBeEnabled();
          await refuse("lock_status");
          await id("pay-continue").click();
        } else {
          await open(page, sheet === "name-vote" ? "names-check-fails" : "governance", "&unlock=passphrase");
          if (phone) {
            await fromMore(page, "masternodes");
            if (sheet !== "name-vote") await id("masternodes-tabs-governance").tap();
          } else await id("sidebar-masternodes").click();
          if (sheet === "create") {
            await id("governance-create").click();
            await id("create-name").fill("desktop-translations");
            await id("create-url").fill("https://www.dashcentral.org/p/desktop-translations");
            await id("create-continue").click();
            await id("create-amount").pressSequentially("10");
            await id("create-continue").click();
            await refuse("governance_create_proposal");
          } else if (sheet === "name-vote") {
            await id("masternodes-tabs-names").click();
            if (phone) await id("name-row-a11ce").tap();
            await id("name-vote").click();
            await id("name-choice-abstain").click();
            await refuse("governance_vote_name");
          } else {
            await id("proposal-row-dashcon-2027-venue").click();
            await id("proposal-vote").click();
            await id("vote-outcome-yes").click();
            await refuse("governance_vote");
          }
          await id(sheet + "-passphrase").fill(FIXTURE_PASSPHRASE);
          await id(sheet === "create" ? "create-pay" : sheet + "-send").click();
        }
        const clear = `Not enough fully mixed funds: 0.12345678 ${sheet === "pay-confirm" ? "DASH" : "tDASH"} available.`;
        await check(id(sheet + "-error"), `Not enough fully mixed funds: ${mask} available.`, clear, "0.12345678");
      });
    }

    for (const route of ["coreToPlatform", "platformToShielded"] as const) {
      test(`balance changed after Max ${route}`, async ({ page }) => {
        await open(page);
        await openTransfer(page, route);
        const field = page.getByTestId("transfer-amount");
        await page.getByTestId("transfer-max").click();
        await expect(field).toHaveValue(mask);
        const core = route === "coreToPlatform";
        const reads = () => page.evaluate((core) => window.__dwFixture!.calls.filter((c) => c === (core ? "utxos" : "platform_addresses")).length, core);
        const quotes = () => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "platform_shield_quote").length);
        const before = await reads();
        const quoted = await quotes();
        await page.evaluate((core) => {
          const f = window.__dwFixture!;
          const wallet = f.world.wallets[0];
          const network = f.world.launch.network.dirName;
          const { walletId, balances } = wallet.summary;
          if (core) {
            wallet.coins.find((c) => c.spendable && c.amount > 100_000_000)!.amount -= 30_000;
            balances!.confirmed -= 30_000;
            balances!.total -= 30_000;
            f.emit({ kind: "balances", network, walletId, balances: balances! });
          } else {
            const address = f.world.pending.platform!.addresses.find((a) => BigInt(a.credits) > 0n)!;
            address.credits = String(BigInt(address.credits) + 5_000_000n);
            f.emit({ kind: "platform", network, walletId, change: { domain: "platformAddresses" } });
          }
        }, core);
        await expect.poll(reads).toBeGreaterThan(before);
        if (phone) await expect(page.getByTestId("transfer-max")).toHaveAttribute("aria-pressed", "false");
        await expect(field).toHaveValue(mask);
        if (!core) {
          // The form's own quote of the new amount is not the one to be refused.
          await expect.poll(quotes).toBeGreaterThan(quoted);
          await fail(page, "platform_shield_quote", "platform.insufficient_credits", { kind: "credits", needed: "40000000000", available: "39999000000" });
        }
        await page.getByTestId("transfer-continue").click();
        const words = (n: string, a: string) => `Not enough ${core ? "Dash in your wallet" : "on Platform"}: ${n} needed with the fee, ${a} available.`;
        const need = core ? "30.19671787" : "0.40";
        const has = core ? "30.19668287" : "0.39999";
        const held = (amount: string) => core ? ` Another ${amount} isn't available yet. Try again later.` : "";
        await check(page.getByTestId(core ? "platform-fund-quote-error" : "platform-shield-quote-error"),
          words(mask, mask) + held(mask), words(need + " tDASH", has + " tDASH") + held("0.20 tDASH"), has);
      });
    }
    test("Shielded send refusal after Max", async ({ page }) => {
      await open(page);
      if (phone) {
        await page.getByTestId("tab-money").tap();
        await page.getByTestId("money-send").click();
      } else await page.getByTestId("sidebar-pay").click();
      await page.getByTestId("pay-address").fill("tdash1zq0k8yv6m2e3x9n4c5w7a8s0d2f4g6h8j0k2l4m6n8p0q2r4s6t8u0v2w4x6y8z0a2c4e6g8j0m2");
      if (phone) {
        await page.getByTestId("compact-title").tap();
        await page.getByTestId("pay-from-fold").tap();
        await page.getByTestId("pay-from-shielded").tap();
        await expect(page.getByTestId("pay-from-fold-sheet")).toHaveCount(0);
        await expect(page.getByTestId("pay-from-fold")).toContainText("Shielded");
        await page.getByTestId("pay-amount").tap();
      } else {
        await page.getByTestId("pay-from-shielded").getByRole("radio").check();
        await expect(page.getByTestId("pay-shielded-memo")).toBeVisible();
      }
      await page.getByTestId("pay-max").click();
      await expect(page.getByTestId("pay-amount")).toHaveValue(mask);
      if (!phone) await expect(page.getByTestId("pay-total")).toContainText(mask);
      await page.getByTestId("pay-continue").click();
      await fail(page, "shielded_send", "shielded.insufficient_funds", { kind: "credits", needed: "125000000000", available: "5000000000" });
      await authorize(page, page.getByTestId("shielded-go"));
      const words = (n: string, a: string) => `Not enough in Shielded: ${n} needed with the fee, ${a} available.`;
      await check(page.getByTestId("shielded-refusal"), words(mask, mask), words("1.25 tDASH", "0.05 tDASH"), "0.05");
    });
    test("paused registration", async ({ page }) => {
      await open(page, "dashpay-registering-paused");
      const cost = "Not enough Dash to pay for the username: 0.030412 tDASH needed";
      const at = page.getByTestId("dashpay-card-lines").getByText(/^Not enough Dash/);
      await check(at, cost + ".", cost + ", 0.01 tDASH available.", "0.01");
    });
    test("Shielded last step under minimum", async ({ page }) => {
      await open(page);
      await fail(page, "unshield_quote", "shielded.below_minimum", { kind: "creditRange", min: "1190000", max: "10000000000" });
      await openTransfer(page, "shieldedToCore");
      const field = page.getByTestId("transfer-amount");
      await field.fill("0.10000001");
      await expect(field).toHaveValue("0.10000001");
      await check(page.getByTestId("transfer-fee"), `Move up to ${mask}.`, "Move up to 0.10 tDASH.", "0.10");
    });
    for (const [kind, amount, id] of [["connect", "0.0001975", "connect-quote-error"], ["sign", "0.01", "sign-broadcast-failed"], ["disconnect", "0.00011", "disconnect-error"]] as const) {
      test(kind, async ({ page }) => {
        await open(page, kind === "disconnect" ? "dashpay-connected-apps" : "dashpay-registered");
        if (kind === "connect") await deliverConnect(page, "credits");
        if (kind === "sign") {
          await page.evaluate((r) => window.__dwFixture!.deliverLinks([r]), { kind: "appSign", linkId: SIGN_LINKS.credits, returnsTo: SIGN_HOST } as const);
          await authorize(page, page.getByTestId("sign-approve"));
        }
        if (kind === "disconnect") {
          await page.evaluate(() => (window.__dwFixture!.world.disconnectOutcome = "credits"));
          if (phone) await fromMore(page, "settings-advanced");
          else await toAdvanced(page);
          await page.getByTestId("connected-app-disconnect").first().click();
        }
        await page.getByTestId("topup-back").click();
        const words = (n: string) => `You need ${n} more in your DashPay balance${kind === "disconnect" ? " to disable these keys" : ""}. Top up, then try again.`;
        await check(page.getByTestId(id), words(mask), words(amount + " tDASH"), amount);
      });
    }

    for (const route of ["coreToShielded", "coreToPlatform"] as const) {
      test(`held funding after typing ${route}`, async ({ page }) => {
        await open(page);
        await openTransfer(page, route);
        await page.getByTestId("transfer-amount").fill("0.1");
        const shield = route === "coreToShielded";
        if (shield) await expect(page.getByTestId("transfer-fee")).toContainText(/0\.0/);
        await fail(page, shield ? "shield_quote" : "platform_fund_quote", shield ? "shielded.funding_insufficient" : "credits.funding_insufficient", {
          kind: "duffs", needed: 10_041_200, available: 5_000_000, held: 12_345_678, heldReason: "userLocked",
        });
        await page.getByTestId("transfer-continue").click();
        const words = (has: string) => `Not enough Dash in your wallet: 0.100412 tDASH needed with the fee, ${has} available.`;
        await check(page.getByTestId(shield ? "shielded-quote-error" : "platform-fund-quote-error"),
          words(mask) + ` Another ${mask} is locked or held. You can unlock coins in Coin selection.`,
          words("0.05 tDASH") + " Another 0.12345678 tDASH is locked or held. You can unlock coins in Coin selection.", "0.12345678");
      });
    }

    for (const [route, typed, need, has] of [
      ["shieldedToCore", "1.249", "1.25175191", "1.25"],
      ["shieldedToPlatform", "1.2499", "1.25158934", "1.25"],
      ["platformToShielded", "0.39999999", "0.40003999", "0.40"],
      ["coreToShielded", "30.19698287", "30.19739487", "30.19698287"],
      ["coreToPlatform", "30.19698287", "30.19739487", "30.19698287"],
    ] as const) {
      test(`typed ${route}`, async ({ page }) => {
        await open(page);
        await openTransfer(page, route);
        const field = page.getByTestId("transfer-amount");
        await field.fill(typed);
        const source = route.startsWith("core") ? "Dash in your wallet" : route === "platformToShielded" ? "on Platform" : "in Shielded";
        const words = (n: string) => phone && source === "in Shielded" ? "Not enough in Shielded." : `Not enough ${source}: ${need} tDASH needed with the fee, ${n} available.`;
        await expect(field).toHaveValue(typed);
        if (route === "coreToPlatform") await page.getByTestId("transfer-continue").click();
        const held = route.startsWith("core");
        await check(page.getByTestId(route === "coreToPlatform" ? "platform-fund-quote-error" : "transfer-fee"),
          words(mask) + (held ? ` Another ${mask} isn't available yet. Try again later.` : ""),
          words(has + " tDASH") + (held ? " Another 0.20 tDASH isn't available yet. Try again later." : ""), has);
      });
    }
    for (const route of ["shieldedToCore", "shieldedToPlatform"] as const) {
      test(`refused Max ${route}`, async ({ page }) => {
        await open(page);
        await page.evaluate(() => {
          const f = window.__dwFixture!;
          f.world.pending.shielded!.balance = "123456000";
          f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "platformAddresses" } });
        });
        await openTransfer(page, route);
        await page.getByTestId("transfer-max").click();
        const words = (n: string, a: string) => phone ? "Not enough in Shielded." : `Not enough in Shielded: ${n} needed with the fee, ${a} available.`;
        const need = route === "shieldedToCore" ? "0.00398647" : "0.0029239";
        await check(page.getByTestId("transfer-fee"), words(mask, mask), words(need + " tDASH", "0.00123456 tDASH"), "0.00123456");
      });
    }
    for (const route of ["coreToShielded", "coreToPlatform", "coreToMixing"] as const) {
      test(`confirming ${route}`, async ({ page }) => {
        const mixing = route === "coreToMixing";
        await open(page, mixing ? "coinjoin-enabled" : "funded", mixing ? "&coinjoin=on" : "");
        if (mixing) {
          await page.evaluate(() => {
            const f = window.__dwFixture!;
            const { walletId, balances } = f.world.wallets[0].summary;
            balances!.unconfirmed = 100_000_000;
            balances!.total = balances!.confirmed + balances!.unconfirmed;
            f.emit({ kind: "balances", network: f.world.launch.network.dirName, walletId, balances });
          });
          if (phone) await fromMore(page, "coinJoin");
          else await openTransfer(page, route);
        } else await openTransfer(page, route);
        const field = page.getByTestId(mixing ? "mix-amount-amount" : "transfer-amount");
        const typed = mixing ? "30" : "30.3";
        await field.fill(typed);
        const words = (n: string) => `${n} is still confirming. Try again in a few minutes.`;
        await check(page.getByTestId(mixing ? "mix-amount-line" : "transfer-fee"), words(mask), words(mixing ? "1.00 tDASH" : "0.20 tDASH"), mixing ? "1.00" : "0.20");
        await expect(field).toHaveValue(typed);
      });
    }
    test("cancel held payment", async ({ page }) => {
      await open(page, "platform-payout-too-small-may-land");
      if (phone) await tab(page, "activity");
      else await page.getByTestId("sidebar-activity").click();
      await page.locator('[data-txid="platform:contactPayment:cp-small:mayland"]').click();
      await page.getByTestId("source-detail-cancel").click();
      const words = "This payment of 0.00015 tDASH to Bob Builder (@bob) is too small to cancel. You can move the same funds to your Dash wallet instead. Only one of the two can go through: if the move does, Bob Builder (@bob) isn't paid, and the amount, less fees, goes to your Dash wallet.";
      await check(page.getByTestId("platform-cancel-quote-error"), words, words, "0.40");
    });
    test("Platform Max minimum", async ({ page }) => {
      await open(page);
      await fail(page, "platform_fund_quote", "credits.below_minimum", { kind: "maxMinimum", min: 56001, duffs: 3852, leftDuffs: 0, arrivingDuffs: 0, arrivingClears: false, arrivingBlock: null, heldDuffs: 0, otherArrivingDuffs: 0 });
      await openTransfer(page, "coreToPlatform");
      await page.getByTestId("transfer-max").click();
      const words = (n: string) => `Max can move only ${n}, which is less than the smallest amount, 0.00056001 tDASH.`;
      await check(page.getByTestId("transfer-fee"), words(mask), words("0.00003852 tDASH"), "0.00003852");
    });
    test("Platform Max minimum beside held Dash", async ({ page }) => {
      await open(page);
      await fail(page, "platform_fund_quote", "credits.below_minimum", { kind: "maxMinimum", min: 56001, duffs: 3852, leftDuffs: 0, arrivingDuffs: 0, arrivingClears: false, arrivingBlock: null, heldDuffs: 700000, heldReason: "userLocked", otherArrivingDuffs: 0 });
      await openTransfer(page, "coreToPlatform");
      await page.getByTestId("transfer-max").click();
      const words = (n: string, held: string) => `Max can move only ${n}, which is less than the smallest amount, 0.00056001 tDASH. Another ${held} is locked or held. You can unlock coins in Coin selection.`;
      await check(page.getByTestId("transfer-fee"), words(mask, mask), words("0.00003852 tDASH", "0.007 tDASH"), "0.007");
    });
    for (const [route, go] of [["coreToPlatform", "platform-fund-go"], ["coreToShielded", "shielded-go"]] as const)
      test(`what Max leaves, in the review: ${route}`, async ({ page }) => {
        await open(page, "transfer-max-held-user");
        await openTransfer(page, route);
        await page.getByTestId("transfer-max").click();
        await page.getByTestId("transfer-continue").click();
        await expect(page.getByTestId(go)).toBeEnabled();
        const words = (n: string) => `${n} stays in your Dash wallet because it's locked or held. You can unlock coins in Coin selection.`;
        await check(page.getByTestId("core-max-note"), words(mask), words("0.100001 tDASH"), "0.100001");
      });
    test("Shielded spend minimum", async ({ page }) => {
      await open(page);
      await fail(page, "unshield_quote", "shielded.below_minimum", { kind: "number", value: 1190000 });
      await openTransfer(page, "shieldedToCore");
      await page.getByTestId("transfer-amount").fill("0.00000001");
      await expect(page.getByTestId("transfer-amount")).toHaveValue("0.00000001");
      const words = "Too small: the smallest amount is 0.0000119 tDASH.";
      await check(page.getByTestId("transfer-fee"), words, words, "1.25");
    });
    test("Dash wallet Max minimum", async ({ page }) => {
      await open(page);
      await fail(page, "shield_quote", "shielded.below_minimum", { kind: "number", value: 10000 });
      await openTransfer(page, "coreToShielded");
      await page.getByTestId("transfer-max").click();
      const words = "Too small to add: the smallest amount is 0.0001 tDASH.";
      await check(page.getByTestId("transfer-fee"), words, words, "30.19");
    });
    for (const route of ["shieldedToCore", "platformToShielded"] as const) {
      for (const max of [true, false]) {
        test(`new quote ${route} ${max ? "Max" : "typed"}`, async ({ page }) => {
          await open(page);
          await openTransfer(page, route);
          const field = page.getByTestId("transfer-amount");
          if (max) {
            await page.getByTestId("transfer-max").click();
            await expect(field).toHaveValue(mask);
          } else {
            await field.fill("0.1");
            await expect(page.getByTestId("transfer-fee")).toContainText(/0\.0/);
            await expect(field).toHaveValue("0.1");
          }
          const shielded = route === "shieldedToCore";
          const needed = max ? (shielded ? "125000000000" : "40000000000") : "10200000000";
          await fail(page, shielded ? "unshield_quote" : "platform_shield_quote", shielded ? "shielded.insufficient_funds" : "platform.insufficient_credits", { kind: "credits", needed, available: "5000000000" });
          await page.getByTestId("transfer-continue").click();
          const words = (n: string, a: string) => `Not enough ${shielded ? "in Shielded" : "on Platform"}: ${n} needed with the fee, ${a} available.`;
          const cost = max ? (shielded ? "1.25 tDASH" : "0.40 tDASH") : "0.102 tDASH";
          await check(page.getByTestId(shielded ? "shielded-quote-error" : "platform-shield-quote-error"), words(max ? mask : cost, mask), words(cost, "0.05 tDASH"), "0.05");
        });
      }
    }
    test("Shielded notes", async ({ page }) => {
      await open(page);
      await fail(page, "unshield_quote", "shielded.too_many_notes", { kind: "spendNotes", notes: 51, max: 50, most: "10000000000" });
      await openTransfer(page, "shieldedToCore");
      await page.getByTestId("transfer-amount").fill("1");
      await expect(page.getByTestId("transfer-amount")).toHaveValue("1");
      const words = (n: string) => phone ? `Move up to ${n}.` : `That's too many Shielded amounts for one move. Move up to ${n} first, then the rest.`;
      await check(page.getByTestId("transfer-fee"), words(mask), words("0.10 tDASH"), "0.10");
    });
    for (const kind of ["confirming", "exceeds", "empty Max"] as const) {
      test(`swap ${kind}`, async ({ page }) => {
        await open(page, "funded", "&network=mainnet");
        if (kind === "empty Max") {
          await page.evaluate(() => {
            const f = window.__dwFixture!;
            f.world.pending.shielded!.balance = "0";
            f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "platformAddresses" } });
          });
          await dashWalletHolds(page, 0);
        }
        if (phone) await fromMore(page, "swap");
        else await page.getByTestId("sidebar-swap").click();
        await page.getByTestId("dex-start-sell").click();
        if (kind === "empty Max") await page.getByTestId("dex-sell-max").click();
        else {
          const typed = kind === "confirming" ? "31.5" : "500";
          const field = page.getByTestId("dex-sell-amount");
          await field.fill(typed);
          await expect(field).toHaveValue(typed);
        }
        if (kind === "exceeds") {
          const words = "More than your available balance.";
          await check(page.getByText(words, { exact: true }), words, words, "31.44");
        } else {
          await check(page.getByText(/is still confirming/), `${mask} is still confirming. Try again in a few minutes.`, "0.20 DASH is still confirming. Try again in a few minutes.", "0.20");
        }
      });
    }
    test("swap paid from Shielded alone", async ({ page }) => {
      await open(page, "funded", "&network=mainnet");
      await dashWalletHolds(page, 0);
      if (phone) await fromMore(page, "swap");
      else await page.getByTestId("sidebar-swap").click();
      await page.getByTestId("dex-start-sell").click();
      await page.getByTestId("dex-sell-amount").fill("0.5");
      await page.getByTestId("dex-sell-next-dest").click();
      await page.getByTestId("dex-sell-address").fill("bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4");
      await page.getByTestId("dex-sell-next-review").click();
      await page.getByTestId("dex-sell-confirm").click();
      await expect(page.getByTestId("pay-confirm")).toBeVisible();
      if (!phone) await expect(page.getByTestId("pay-confirm-using")).toContainText("Shielded balance");
      await fail(page, "unshield_to_core", "shielded.insufficient_funds", { kind: "credits", needed: "50475000000", available: "10000000000" });
      const pass = page.getByTestId("pay-confirm-passphrase");
      if (await pass.isVisible()) await pass.fill(FIXTURE_PASSPHRASE);
      await page.getByTestId("pay-confirm-send").click();
      const words = (need: string, has: string) => `Not enough in Shielded: ${need} needed with the fee, ${has} available.`;
      await check(page.getByText(/^Not enough in Shielded:/), words(mask, mask), words("0.50475 DASH", "0.10 DASH"), "0.10");
    });
    async function mn(page: Page, scenario: string) {
      await open(page, scenario, phone && (scenario.startsWith("sh-close-out") || ["sh-detail", "sh-participant-combined", "sh-coordinator-send"].includes(scenario)) ? "&unlock=pin-nobio" : "");
      if (phone) await fromMore(page, "masternodes");
      else await page.getByTestId("sidebar-masternodes").click();
    }
    async function shared(page: Page) {
      if (phone) {
        await page.getByTestId("mn-page-more").click();
        await page.getByTestId("mn-page-more-shared").click();
      } else await page.getByTestId("mn-shared").click();
    }
    test("shared reply", async ({ page }) => {
      await mn(page, "sh-coordinator-draft");
      await shared(page);
      await page.getByTestId("sh-in-progress").getByRole("button").first().click();
      for (const reply of ["damaged", SH_TEXT.bobReply]) {
        await page.getByTestId("sh-reply").fill(reply);
        await page.getByTestId("sh-reply-read").click();
        if (reply === "damaged") {
          const words = "This isn't a shared-masternode message.";
          await check(page.getByTestId("sh-error"), words, words, "30.19");
        }
      }
      await expect(page.getByTestId("sh-reply")).toHaveValue("");
      await expect(page.getByTestId("sh-error")).toBeEmpty();
    });
    const sharedWords = (n: string) => `This wallet doesn't have enough coins for this: ${n} available.`;
    test("shared key change", async ({ page }) => {
      await mn(page, "sh-detail");
      await page.getByTestId(SH_ROW).click();
      await page.getByTestId("sh-keychange-open").click();
      await page.getByTestId("sh-keychange-voting-keychain").locator("input").check();
      await fail(page, "mn_shared_start_key_change", "send.amount_with_fee_exceeds_balance", { kind: "fee", fee: 1000, available: 123 });
      if (!phone) await page.getByTestId("sh-keychange-credential-passphrase").fill(FIXTURE_PASSPHRASE);
      await page.getByTestId("sh-keychange-start").click();
      if (phone) await enterPin(page, "sh-keychange-credential-pin", FIXTURE_PIN_DIGITS);
      await check(page.getByTestId("sh-keychange-error"), sharedWords(mask), sharedWords("0.00000123 tDASH"), "0.00000123");
    });
    test("shared resend", async ({ page }) => {
      await mn(page, "sh-close-out-abandon-uncertain");
      await shared(page);
      const id = (s: string) => page.getByTestId("sh-" + s);
      await id("in-progress").getByRole("button").first().click();
      await id("abandon-button").click();
      if (!phone) await id("abandon-passphrase").fill(FIXTURE_PASSPHRASE);
      await id("abandon-understand").check();
      await id("abandon-abandon").click();
      if (phone) await enterPin(page, "sh-abandon-pin", FIXTURE_PIN_DIGITS);
      await id("spend-back-resend").click();
      await fail(page, "mn_shared_resend_abandon", "masternodes.shared_stage", { kind: "sharedStage", stage: "abandon_refused" });
      if (!phone) await id("resend-abandon-passphrase").fill(FIXTURE_PASSPHRASE);
      await id("resend-abandon-send").click();
      if (phone) await enterPin(page, "sh-resend-abandon-pin", FIXTURE_PIN_DIGITS);
      const words = "This changed since you opened it.";
      await check(id("resend-abandon-error"), words, words, "30.19");
    });
    test("shared fee", async ({ page }) => {
      await mn(page, "sh-coordinator-draft");
      await shared(page);
      await page.getByTestId("sh-in-progress").getByRole("button").first().click();
      await page.getByTestId("sh-more").click();
      await page.getByTestId("sh-more-fee").click();
      await fail(page, "mn_shared_set_fee", "send.amount_exceeds_balance", { kind: "duffs", needed: null, available: 123 });
      await page.getByTestId("sh-fee-input").fill("25000");
      await page.getByTestId("sh-fee-save").click();
      await expect(page.getByTestId("sh-fee-input")).toHaveValue("25000");
      await check(page.getByTestId("sh-fee").getByRole("alert"), sharedWords(mask), sharedWords("0.00000123 tDASH"), "0.00000123");
    });
    for (const [action, scenario] of [["sign", "sh-participant-combined"], ["send", "sh-coordinator-send"]] as const) {
      test(`shared ${action} confirm`, async ({ page }) => {
        await mn(page, scenario);
        await shared(page);
        const id = (s: string) => page.getByTestId(`sh-${s}`);
        await id("in-progress").getByRole("button").first().click();
        await fail(page, `mn_shared_${action}`, "send.amount_exceeds_balance", { kind: "duffs", needed: null, available: 123 });
        await id(action).click();
        const pass = id(`${action}-credential-passphrase`);
        await expect(id(`${action}-go`)).toBeVisible();
        if (await pass.isVisible()) await pass.fill(FIXTURE_PASSPHRASE);
        await id(`${action}-go`).click();
        if (phone) await enterPin(page, `sh-${action}-credential-pin`, FIXTURE_PIN_DIGITS);
        await check(id(`${action}-error`), sharedWords(mask), sharedWords("0.00000123 tDASH"), "0.00000123");
      });
    }
    test("registration collateral", async ({ page }) => {
      await mn(page, "reg");
      await page.getByTestId("mn-set-up").click();
      await page.getByTestId("reg-continue").click();
      await check(page.getByText(/^Available:/), "Available: " + mask + " tDASH", "Available: 10 530.19 tDASH", "530.19");
    });
    for (const action of ["start", "join", "abandon"] as const) {
      test(`shared ${action}`, async ({ page }) => {
        await mn(page, action === "abandon" ? "sh-close-out" : "sh-capability-active");
        const id = (s: string) => page.getByTestId("sh-" + s);
        await shared(page);
        if (action === "abandon") {
          await fail(page, "mn_shared_abandon", "send.amount_with_fee_exceeds_balance", { kind: "fee", fee: 250, available: 123 });
          await id("in-progress").getByRole("button").first().click();
          await id("abandon-button").click();
          if (!phone) await id("abandon-passphrase").fill(FIXTURE_PASSPHRASE);
          await id("abandon-understand").check();
          await id("abandon-abandon").click();
          if (phone) await enterPin(page, "sh-abandon-pin", FIXTURE_PIN_DIGITS);
        } else {
          await fail(page, `mn_shared_${action}`, "send.amount_exceeds_balance", { kind: "duffs", needed: null, available: 123 });
          if (action === "join") {
            await id("join").click();
            await id("start-continue").click();
            await id("start-continue").click();
            await id("paste").fill(SH_TEXT.invitation);
            await id("read").click();
            await id("join-button").click();
          } else {
            await id("start-continue").click();
            await id("setup-label-1").fill("Bob");
            await id("setup-amount-0").fill("500");
            await id("setup-amount-1").fill("500");
            await id("setup-continue").click();
            await id("setup-service").fill("1.2.3.30:19999");
            await id("setup-operator-self").check();
            await id("setup-operator-share").fill("5");
            await id("setup-continue").click();
            await id("setup-penalty").fill("20");
            await id("setup-continue").click();
            await id("setup-continue").click();
          }
        }
        const at = id(action === "start" ? "setup-problems" : action === "join" ? "error" : "abandon-error");
        const cancel = action === "abandon" && !phone ? id("abandon-cancel") : null;
        if (cancel) {
          await expect(at).toHaveText(sharedWords(mask));
          await cancel.focus();
        }
        await check(at, sharedWords(mask), sharedWords("0.00000123 tDASH"), "0.00000123");
        if (cancel) await expect(cancel).toBeFocused();
      });
    }
    for (const identity of [false, true]) {
      test(identity ? "identity funding" : "username funding", async ({ page }) => {
        await open(page, "dashpay-no-identity");
        await fail(page, "start_registration", "registration.funding_insufficient", { kind: "duffs", needed: 1000000, available: 123456 });
        if (phone) await tab(page, "contacts");
        else await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "joinDashPay" }));
        if (identity) {
          await page.getByTestId("join-advanced").click();
          await page.getByTestId("join-identity-only").click();
          if (!phone) {
            await page.getByTestId("pay-with-core").getByRole("radio").check();
            await page.getByTestId("registration-next").click();
            const more = page.getByTestId("mix-dash-first-continue");
            await expect(more.or(page.getByTestId("registration-confirm"))).toBeVisible();
            if (await more.isVisible()) await more.click();
          }
        } else {
          await page.getByTestId("join-create").click();
          if (!phone) await payFromDashWallet(page);
          await page.getByTestId("registration-name-field").fill("alice-77");
          await page.getByTestId("registration-next").click();
        }
        if (phone) {
          await page.getByTestId("registration-source").click();
          await page.getByTestId("registration-source-sheet").getByTestId("pay-with-core").click();
        }
        await authorize(page, page.getByTestId("registration-pay"));
        const cost = "You need at least 0.01 tDASH to create this identity.";
        const username = "Not enough Dash to pay for the username: 0.01 tDASH needed";
        await check(page.getByTestId("registration-error"), identity ? cost : username + ".", identity ? cost : username + ", 0.00123456 tDASH available.", "0.00123456");
      });
    }
    for (const stage of ["invoice", "funding", "payment"] as const) {
      test(`gift ${stage}`, async ({ page }) => {
        const direct = stage !== "funding";
        if (phone) {
          await open(page, "funded", "&network=testnet");
          await fromMore(page, "settings-advanced");
          await page.getByRole("switch", { name: "CardsRelay", exact: true }).check();
          await page.getByRole("button", { name: "Back" }).click();
          await fromMore(page, "explore-spend");
          await dashWalletHolds(page, 0);
          if (direct) await pricesOn(page, "200");
          await page.getByTestId("explore-scope-all").click();
          await openGiftOnPhone(page, "fixture barcode");
          await page.getByRole("button", { name: "$25" }).click();
          await page.getByTestId("gift-quote-submit").click();
          await page.getByTestId("cardsrelay-account-panel").getByLabel("Email", { exact: true }).fill("buyer@example.invalid");
          await page.getByRole("button", { name: "Send login code" }).click();
          await page.getByLabel("Verification code", { exact: true }).fill("123456");
          await page.getByRole("button", { name: "Verify" }).click();
          await expect(page.getByTestId("cardsrelay-account-panel")).toHaveCount(0);
          await page.getByTestId("gift-quote-submit").click();
        } else {
          await cardsrelayOrder(page, "light", 0, direct ? "200" : null);
          await toggle(page);
        }
        const pay = page.getByRole("button", { name: "Continue to Pay" });
        await expect(pay).toBeEnabled();
        await fail(page, stage === "invoice" ? "shielded_send_quote" : direct ? "cardsrelay_gift_card_pay_shielded" : "unshield_to_core", "shielded.insufficient_funds", { kind: "credits", needed: "12500000000", available: "10000000000" });
        if (stage === "invoice") await page.getByRole("button", { name: "Refresh order" }).click();
        else {
          await pay.click();
          await page.getByTestId("pay-confirm").waitFor();
          const pass = page.getByTestId("pay-confirm-passphrase");
          if (await pass.isVisible()) await pass.fill(FIXTURE_PASSPHRASE);
          await page.getByTestId("pay-confirm-send").click();
        }
        const words = (need: string, has: string) => `Not enough in Shielded: ${need} needed with the fee, ${has} available.`;
        await check(page.getByText(/^Not enough in Shielded:/), words(direct ? "0.125 tDASH" : mask, mask), words("0.125 tDASH", "0.10 tDASH"), "0.10");
      });
    }
  });
}
