import { expect, type Page, type test as Test } from "@playwright/test";
import { fixtureUrl } from "./helpers";
import { CLUB } from "../src/fixture/masternodes";
import { confirmSend, fromMore, openPhone, settle } from "./mobile/phone";
import { dashWalletHolds } from "./sendFunds";

const DASH = "XXdjeVZqmWp4ZcVJ2Hh8hcFhUzFE8wD1Cd";
const BTC = "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4";
const coin = 234_567_891;
const toggle = (page: Page) => page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "toggleDiscreet" }));

/** None of `figures` is anywhere in the page: not shown, not in a field, not in what a screen reader is given. */
export async function privatePage(page: Page, figures: string[]) {
  const leaks = await page.evaluate((figures) => {
    const values = [document.body.textContent, ...[...document.querySelectorAll("*")].flatMap((el) => [
      ...(el instanceof HTMLInputElement ? [el.value] : []),
      ...[...el.attributes].filter((a) => /^(title|aria-.*|value|data-value)$/.test(a.name)).map((a) => a.value),
    ])].join(" ");
    return figures.filter((figure) => values.includes(figure));
  }, figures);
  expect(leaks).toEqual([]);
}

export function hiddenForms(test: typeof Test, phone: boolean) {
  const mask = phone ? "••••" : "#.##";
  const open = async (page: Page, form: string) => {
    const id = (name: string) => page.getByTestId(name);
    const swap = form === "Swap";
    const prefix = swap ? "dex-sell" : "pay";
    const field = id(prefix + "-amount");
    const max = id(prefix + "-max");
    const scenario = form === "contact" ? "dashpay-registered" : "fiat";
    if (phone) await openPhone(page, scenario, "light", "", test.info().project.name.startsWith("android") ? "android" : "ios");
    else await page.goto(fixtureUrl(scenario, "light"));
    await id("hero-amount").waitFor();
    await dashWalletHolds(page, coin);
    await toggle(page);
    await expect(id("hero-amount")).toContainText(mask);
    if (form === "contact") {
      if (phone) {
        await id("tab-contacts").tap();
        await id("contacts-group-contacts").getByTestId("contact-row").first().tap();
        await id("contact-pay").tap();
      } else {
        await id("sidebar-pay").click();
        await id("pay-contacts").click();
        await id("pay-frequent-chip").first().click();
      }
    } else {
      if (phone) await id("tab-money").tap();
      await id(phone ? swap ? "money-swap" : "money-send" : swap ? "sidebar-swap" : "sidebar-pay").click();
      if (swap) await id("dex-start-sell").click();
      else await id("pay-address").fill(form === "Send" ? DASH : BTC);
    }
    await field.waitFor();
    if (form === "external") await id("pay-continue-dex").waitFor();

    const pasteSelection = async () => {
      await field.selectText();
      await field.press("Control+c");
      const copied = await field.inputValue();
      return async () => {
        await field.press("End");
        if (!phone) return field.press("Control+v");
        await field.evaluate((el, text) => {
          const clipboardData = new DataTransfer();
          clipboardData.setData("text/plain", text);
          el.dispatchEvent(new ClipboardEvent("paste", { bubbles: true, cancelable: true, clipboardData }));
        }, copied);
      };
    };
    const pick = async (name: string) => {
      if (phone) {
        await id("compact-title").tap();
        await settle(page);
        await id("pay-from-fold").tap();
      }
      await id("pay-from-" + name).click();
      if (phone) await expect(id("pay-from-fold-sheet")).toHaveCount(0);
    };
    const fillMax = async () => {
      await field.click();
      if (phone) await id("amount-keypad").waitFor();
      await max.click();
      await expect(field).toHaveValue(mask);
    };
    return { id, field, pick, fillMax, prefix, pasteSelection };
  };

  for (const form of ["Send", "external", "Swap"]) {
    const send = form === "Send";
    const expected = send ? coin : coin - 19_200;
    const dash = (expected / 1e8).toString();
    const hidden = [dash, dash.slice(2), "2.34"];

    test(`discreet Max in ${form} survives units, balance updates and From until a real key replaces it`, async ({ page }) => {
      test.slow();
      const { id, field, pick, fillMax, prefix, pasteSelection } = await open(page, form);
      if (!send) {
        await page.evaluate(() => (window as unknown as { __TAURI_INTERNALS__: { invoke(c: string, a: unknown): Promise<unknown> } }).__TAURI_INTERNALS__.invoke("set_rates_settings", {
          settings: { enabled: true, currency: "EUR", disclosed: true },
        }));
      }
      await pick("core");
      await fillMax();
      if (form === "Swap") await expect(id("dex-sell-dry-quote")).toContainText(mask);
      if (send) await id("pay-fee-line").waitFor();
      await privatePage(page, hidden);
      await toggle(page);
      await expect(field).toHaveValue(dash);
      const fiat = id(send || (form === "external" && phone) ? "pay-amount-toggle" : prefix + "-unit-fiat");
      if (!send) await expect(fiat).toContainText("EUR");
      await fiat.click();
      await expect(field).toHaveValue(/^\d+\.\d+$/);
      const converted = await field.inputValue();
      expect(converted).not.toBe(dash);
      await toggle(page);
      if (!send) {
        const reads = () => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "rates_status").length);
        const before = await reads();
        await page.evaluate(() => {
          const f = window.__dwFixture!;
          f.world.rates.cached = f.world.rates.cached.map((r) => ({ ...r, rateAt: r.rateAt - 3600 }));
          f.world.rates.serves = null;
          f.emit({ kind: "rates" });
        });
        await expect.poll(reads).toBeGreaterThan(before);
        await expect(id(form === "Swap" ? "dex-sell-next-dest" : "pay-continue-dex")).toBeEnabled();
      }
      await expect(field).toHaveValue(mask);
      await expect(id(prefix + "-amount-other")).toHaveText(mask);
      await privatePage(page, [...hidden, converted]);
      if (!send) {
        await toggle(page);
        await expect(field).toHaveValue(converted);
        await expect(id(prefix + "-amount-other")).toContainText("2.34 DASH");
        await toggle(page);
      }
      await (send || (form === "external" && phone) ? fiat : id(prefix + "-unit-dash")).click();
      if (!send) {
        const receive = form === "external" && phone;
        const asset = id(receive ? "pay-external-receive" : prefix + "-unit-asset");
        if (form === "Swap") await id("dex-sell-dry-quote").waitFor();
        await asset.click();
        await expect(field).toHaveValue(mask);
        await toggle(page);
        await expect(field).toHaveValue(/^0\.\d+$/);
        const btc = await field.inputValue();
        await toggle(page);
        await expect(field).toHaveValue(mask);
        await privatePage(page, [...hidden, btc]);
        await (receive ? asset : id(prefix + "-unit-dash")).click();
      }
      await dashWalletHolds(page, 300_000_000);
      await toggle(page);
      await expect(field).toHaveValue(dash);
      await expect(id(form === "external" ? "pay-from" : send ? "pay-available" : "dex-sell-external-available")).toContainText("3.00");
      await toggle(page);
      await expect(field).toHaveValue(mask);
      if (send) {
        if (phone) {
          await id("pay-options-fold").tap();
          await id("pay-options-fold-sheet").getByTestId("pay-options-subtract-fee").uncheck();
          await page.goBack();
        } else await id("pay-subtract-fee").uncheck();
        await expect(field).toHaveValue(mask);
      }
      await pick("shielded");
      await expect(field).toHaveValue(mask);
      await privatePage(page, hidden);
      await pick("core");
      await field.press("End");
      await field.press("7");
      const pasteDigit = await pasteSelection();
      await fillMax();
      await pasteDigit();
      await expect(field).toHaveValue("7");
      await fillMax();
      const pasteMask = await pasteSelection();
      await pasteMask();
      await expect(field).toHaveValue("");
      for (const key of phone ? ["delete", "5"] : ["Delete", "Backspace", "5"]) {
        await fillMax();
        if (phone) await id("amount-key-" + key).tap();
        else {
          await field.press("End");
          await field.press(key);
        }
        await expect(field).toHaveValue(key === "5" ? "5" : "");
        await privatePage(page, [...hidden, "3.00", "2.999808"]);
      }
    });

    test(`discreet Max in ${form} pays the real amount`, async ({ page }) => {
      const { id, pick, fillMax } = await open(page, form);
      await pick("core");
      await fillMax();
      if (send) await id("pay-continue").click();
      else {
        if (form === "Swap") {
          await id("dex-sell-next-dest").click();
          await id("dex-sell-address").fill(BTC);
          await id("dex-sell-next-review").click();
        } else await id("pay-continue-dex").click();
        await expect(id("dex-sell-summary-line")).toContainText(dash);
        await id("dex-sell-confirm").click();
      }
      await expect(id("pay-confirm-total")).toContainText("2.34567891");
      if (phone) await confirmSend(page);
      else {
        const secret = id("pay-confirm-passphrase");
        if (await secret.isVisible()) await secret.fill("demo");
        await id("pay-confirm-send").click();
      }
      await expect.poll(() => page.evaluate(() => window.__dwFixture!.calls)).toContain(send ? "draft_broadcast" : "dex_sell_broadcast");
      await expect.poll(() => page.evaluate((send) => {
        const paid = window.__dwFixture!.world.wallets[0].rows[0];
        return -paid.amount - (send ? 0 : paid.fee ?? 0);
      }, send)).toBe(expected);
    });
  }

  test("discreet Max stays private when a contact is paid from another balance", async ({ page }) => {
    const { field, pick, fillMax } = await open(page, "contact");
    await pick("core");
    await fillMax();
    await pick("platform");
    await expect(field).toHaveValue(mask);
    await privatePage(page, ["2.34", "34567891", "0.40"]);
    await toggle(page);
    await expect(field).toHaveValue("2.34567891");
  });

  test("discreet Max keeps the sum of selected coins private", async ({ page }) => {
    const { id, pick } = await open(page, "Send");
    await pick("core");
    if (phone) await id("pay-options-fold").tap();
    await id("pay-more-options-toggle").click();
    if (phone) {
      await id("coin-choice-row").tap();
      await id("coin-choice-selected").tap();
    } else await id("coin-choice-selected").check();
    await id("coins-select-all").click();
    await id("coins-done").click();
    const chosen = id(phone ? "coin-choose" : "coin-chosen");
    await expect(chosen).toContainText("1 coin · " + mask);
    await toggle(page);
    await expect(chosen).toContainText("1 coin · 2.34 DASH");
    await toggle(page);
    if (phone) {
      for (const sheet of [id("pay-more-options"), id("pay-options-fold-sheet")]) {
        await sheet.getByRole("button", { name: "Close", exact: true }).tap();
        await expect(sheet).toHaveCount(0);
      }
    }
    await id("pay-max").click();
    await expect(id("pay-amount")).toHaveValue(mask);
    await privatePage(page, ["2.34", "34567891"]);
  });

  test("discreet Max of both balances and of Shielded alone", async ({ page }) => {
    const { field, id, fillMax, pick } = await open(page, "Send");
    for (const choice of ["auto", "shielded"]) {
      if (choice === "shielded") await pick("shielded");
      await fillMax();
      await id("pay-fee-line").waitFor();
      if (!phone) await expect(id("pay-total")).toContainText(mask);
      await toggle(page);
      await expect(field).toHaveValue(choice === "auto" ? /^3\.5/ : /^1\.24/);
      const real = await field.inputValue();
      await toggle(page);
      await expect(field).toHaveValue(mask);
      await privatePage(page, [real, "1.25", "2.34"]);
      if (phone) await id("amount-key-delete").tap();
      else await field.press("Backspace");
      await expect(field).toHaveValue("");
    }
  });

  test("discreet form for rewards keeps the network minimum and hides the available amount", async ({ page }) => {
    const id = (name: string) => page.getByTestId(name);
    if (phone) {
      await openPhone(page, "mn-evonodes-keys", "light", "", test.info().project.name.startsWith("android") ? "android" : "ios");
      await fromMore(page, "masternodes");
    } else {
      await page.goto(fixtureUrl("mn-evonodes-keys", "light"));
      await id("sidebar-masternodes").click();
    }
    await id(`mn-row-${CLUB}`).click();
    await id("mn-withdraw-open").click();
    const field = id("mn-withdraw-amount");
    await field.press("8");
    await id("mn-withdraw-next").click();
    const alert = id("mn-withdraw").getByText(/^Enter between/);
    const words = "Enter between 0.00001 tDASH and 0.42 tDASH.";
    await expect(alert).toHaveText(words);
    await toggle(page);
    await expect(alert).toHaveText(words.replace("0.42 tDASH", mask));
    await id("mn-withdraw-max").click();
    await expect(field).toHaveValue(mask);
    await privatePage(page, ["0.42"]);
    await toggle(page);
    await expect(alert).toHaveText(words);
    await expect(field).toHaveValue("0.42");
  });

  for (const source of ["Platform", "Shielded"]) {
    test(`discreet form keeps the typed cost and fee from ${source}`, async ({ page }) => {
      const id = (name: string) => page.getByTestId(name);
      if (phone) {
        await openPhone(page, "funded", "light", "", test.info().project.name.startsWith("android") ? "android" : "ios");
        await id("tab-money").tap();
        await id("money-send").tap();
      } else {
        await page.goto(fixtureUrl("funded", "light"));
        await id("sidebar-pay").click();
      }
      const platform = source === "Platform";
      await id("pay-address").fill(platform ? "tdash1kq7r3m9x2v5c8n4z6w0e2t4y6u8p0s2a4d6f8h" : "tdash1zq0k8yv6m2e3x9n4c5w7a8s0d2f4g6h8j0k2l4m6n8p0q2r4s6t8u0v2w4x6y8z0a2c4e6g8j0m2");
      if (!platform) {
        if (phone) {
          await id("compact-title").tap();
          await settle(page);
          await id("pay-from-fold").tap();
        }
        await id("pay-from-shielded").click();
      }
      const field = id("pay-amount");
      await field.pressSequentially("500");
      const problem = id("pay-problem");
      await expect(problem).toContainText(/needed with the fee/);
      const words = platform
        ? "Not enough on Platform: 500.000065 tDASH needed with the fee, 0.40 tDASH available."
        : "Not enough in Shielded: 500.00162851 tDASH needed with the fee, 1.25 tDASH available.";
      await expect(problem).toHaveText(words);
      const held = platform ? "0.40" : "1.25";
      await toggle(page);
      await expect(problem).toHaveText(words.replace(held + " tDASH", mask));
      await expect(field).toHaveValue("500");
      await privatePage(page, [held]);
      await field.selectText();
      await field.pressSequentially("0.1");
      await expect(id("pay-fee-line")).toContainText(/0\.0/);
      await privatePage(page, [held]);
    });
  }
}
