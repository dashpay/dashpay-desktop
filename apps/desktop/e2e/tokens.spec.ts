import { expect, test, type Page } from "@playwright/test";
import { IDENTITY } from "../src/fixture/dashpay";
import { TOKEN, TOKEN_READ_BUDGET_MS } from "../src/fixture/tokens";
import { seriousAxeViolations } from "./axe";
import { authorize, fixtureUrl, FUNCTIONAL_THEMES, trackPageErrors, type Theme } from "./helpers";

// My Profile's Tokens card on the fixture: the wallet's list with each token's balance placed by its
// decimals, a token's sheet with its transfers (or the note that the token keeps none), adding a
// token by its ID with the refusals in plain words, and removing a token the user added.

async function openProfile(page: Page, scenario: string, theme: Theme = "light") {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl(scenario, theme));
  await page.getByTestId("toolbar").waitFor();
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "profile" }));
  await page.getByTestId("profile-tokens").waitFor();
  return errors;
}

const row = (page: Page, token: string) => page.locator(`[data-testid=tokens-row][data-token="${token}"]`);

for (const theme of FUNCTIONAL_THEMES) {
  test(`tokens ${theme}: balances by decimals, a token's transfers, 0 serious axe issues`, async ({ page }) => {
    const errors = await openProfile(page, "dashpay-tokens", theme);
    await expect(page.getByTestId("tokens-row")).toHaveCount(3);
    await expect(row(page, TOKEN.gem).getByTestId("tokens-row-balance")).toHaveText("12,500");
    await expect(row(page, TOKEN.ticket).getByTestId("tokens-row-balance")).toHaveText("0");
    await expect(row(page, TOKEN.loyalty).getByTestId("tokens-row-balance")).toHaveText("42.5");
    await expect(row(page, TOKEN.loyalty)).not.toContainText("Added");
    expect(await seriousAxeViolations(page)).toEqual([]);

    await row(page, TOKEN.gem).click();
    const sheet = page.getByTestId("token-sheet");
    await expect(sheet.getByTestId("tokens-transfer")).toHaveCount(3);
    await expect(sheet.getByTestId("tokens-transfer").first()).toHaveAttribute("data-direction", "sent");
    await expect(sheet.getByTestId("tokens-transfer").first()).toContainText("−250");
    await expect(sheet.getByTestId("tokens-transfer").first()).toContainText("Note: Lunch");
    await expect(sheet.getByTestId("token-id")).toHaveCount(0);
    await expect(sheet.getByTestId("token-remove")).toHaveCount(0);
    expect(await seriousAxeViolations(page)).toEqual([]);
    await sheet.getByTestId("token-details").click();
    const details = page.getByTestId("token-details-sheet");
    await expect(details.getByTestId("token-listed")).toContainText("Default token");
    await expect(details.getByTestId("token-decimals")).toHaveText(/8/);
    expect(await seriousAxeViolations(page)).toEqual([]);
    await page.getByTestId("token-details-sheet-header").locator(".sheet-close").click();
    await sheet.getByTestId("token-close").click();

    await row(page, TOKEN.ticket).click();
    await expect(page.getByTestId("token-history")).toHaveAttribute("data-state", "notKept");
    await expect(page.getByTestId("token-history")).toContainText("doesn't keep a history");
    expect(errors).toEqual([]);
  });
}

test("tokens: a token Platform has no record of stays removable, a failed read offers a retry", async ({ page }) => {
  await openProfile(page, "dashpay-tokens-unreadable");
  await expect(row(page, TOKEN.gone)).toContainText("Unknown token");
  await expect(row(page, TOKEN.gone).getByTestId("tokens-row-balance")).toHaveText("Can't read");
  await row(page, TOKEN.gone).click();
  // Platform has no record of it: said as unreadable, with removal as the way out.
  await expect(page.getByTestId("token-unreadable")).toHaveAttribute("data-reason", "notFound");
  await expect(page.getByTestId("token-unreadable")).toContainText("If you added it by mistake, remove it.");
  await expect(page.getByTestId("token-history")).toHaveCount(0);
  await page.getByTestId("token-remove").click();
  await expect(row(page, TOKEN.gone)).toHaveCount(0);
  await expect(page.getByTestId("tokens-row")).toHaveCount(3);

  await openProfile(page, "dashpay-tokens-unverified");
  await expect(row(page, TOKEN.forged).getByTestId("tokens-row-balance")).toHaveText("Can't read");
  await row(page, TOKEN.forged).click();
  await expect(page.getByTestId("token-unreadable")).toHaveText("Couldn't verify this token's balance. Try again later.");
  await expect(page.getByTestId("token-remove")).toBeVisible();
  await page.getByTestId("token-close").click();

  await openProfile(page, "dashpay-tokens-error");
  await expect(page.getByTestId("profile-tokens")).toHaveAttribute("data-state", "error");
  await expect(page.getByTestId("tokens-retry")).toBeVisible();
  await expect(page.getByTestId("tokens-add")).toBeDisabled();
});

test("tokens: add a token by its ID with the refusals in plain words, then remove it", async ({ page }) => {
  const errors = await openProfile(page, "dashpay-registered");
  await expect(page.getByTestId("tokens-empty")).toContainText("No tokens");

  await page.getByTestId("tokens-add").click();
  const input = page.getByTestId("token-add-input");
  const problem = page.getByTestId("token-add-problem");
  await input.fill("not a token");
  await expect(problem).toHaveText("This isn't a token ID.");
  await expect(page.getByTestId("token-add-submit")).toBeDisabled();

  await input.fill("Unknown1111111111111111111111111111111111111");
  await page.getByTestId("token-add-submit").click();
  await expect(problem).toHaveText("Dash Platform has no token with this ID.");

  await input.fill(TOKEN.loyalty);
  await page.getByTestId("token-add-submit").click();
  await expect(page.getByTestId("token-add-sheet")).toHaveCount(0);
  await expect(row(page, TOKEN.loyalty)).toContainText("Loyalty point");
  await expect(row(page, TOKEN.loyalty).getByTestId("tokens-row-balance")).toHaveText("0");

  await page.getByTestId("tokens-add").click();
  await page.getByTestId("token-add-input").fill(TOKEN.loyalty);
  await expect(page.getByTestId("token-add-problem")).toHaveText("This token is already on the list.");
  await page.getByTestId("token-add-cancel").click();

  await row(page, TOKEN.loyalty).click();
  await page.getByTestId("token-details").click();
  await expect(page.getByTestId("token-listed")).toContainText("Added by you");
  await page.getByTestId("token-details-sheet-header").locator(".sheet-close").click();
  await page.getByTestId("token-remove").click();
  await expect(page.getByTestId("token-sheet")).toHaveCount(0);
  await expect(page.locator(".toast-host")).toContainText("removed");
  await expect(page.getByTestId("tokens-empty")).toBeVisible();
  expect(errors).toEqual([]);
});

test("a removal that ends late leaves the sheet of the token opened meanwhile", async ({ page }) => {
  await openProfile(page, "dashpay-tokens-unreadable");
  const release = await page.evaluateHandle(() => window.__dwFixture!.hold("token_remove"));
  await row(page, TOKEN.gone).click();
  await page.getByTestId("token-remove").click();
  await page.getByTestId("token-close").click();
  await expect(page.getByTestId("token-sheet")).toHaveCount(0);
  await row(page, TOKEN.ticket).click();
  await expect(page.getByTestId("token-sheet")).toBeVisible();
  await release.evaluate((r) => r());
  await expect(row(page, TOKEN.gone)).toHaveCount(0);
  await expect(page.locator(".toast-host")).toContainText("removed");
  await expect(page.getByTestId("token-sheet")).toBeVisible();
});

// Sending from Send → Send tokens: a Shielded send quotes its fee in Dash before Confirm and stays
// pending; an identity send shows its maximum fee in Dash and is done once Platform proves it.
for (const theme of FUNCTIONAL_THEMES) {
  test(`tokens ${theme}: send from Shielded and from the identity, fees in Dash, 0 serious axe issues`, async ({ page }) => {
    const errors = trackPageErrors(page);
    await page.goto(fixtureUrl("dashpay-tokens", theme));
    await page.getByTestId("toolbar").waitFor();
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "pay" }));
    await page.getByTestId("pay-tokens").click();
    await row(page, TOKEN.gem).getByTestId("tokens-shielded-balance").waitFor();
    await expect(row(page, TOKEN.gem).getByTestId("tokens-shielded-balance")).toHaveText("765.25");
    await row(page, TOKEN.gem).click();
    await page.getByTestId("token-send").click();

    const sheet = page.getByTestId("token-send-sheet");
    const problem = page.getByTestId("token-send-problem");
    const box = await sheet.boundingBox();
    await page.getByTestId("token-send-recipient").fill("tdash1" + "q9".repeat(36));
    await page.getByTestId("token-send-amount").fill("9999");
    await expect(problem).toHaveText("The amount is greater than your available balance.");
    expect((await sheet.boundingBox())?.height).toBe(box?.height);
    await expect(page.getByTestId("token-send-review")).toBeDisabled();
    await page.getByTestId("token-send-amount").fill("100");
    await expect(problem).toHaveText("");
    await page.getByTestId("token-send-review").click();
    await expect(page.getByTestId("token-send-fee")).toContainText("0.0002 tDASH");
    await expect(sheet).not.toContainText(/credit/i);
    expect(await seriousAxeViolations(page)).toEqual([]);
    await authorize(page, page.getByTestId("token-send-confirm"));
    await expect(page.getByTestId("token-send-success")).toHaveAttribute("data-state", "pending");
    await expect(page.getByTestId("token-send-success")).toContainText("awaiting confirmation");
    await sheet.getByRole("button", { name: "Done" }).click();
    await expect(page.getByTestId("token-reserved")).toContainText("100");

    await page.getByTestId("token-send").click();
    await sheet.getByRole("radio", { name: "Identity" }).check();
    await page.getByTestId("token-send-recipient").fill(IDENTITY.bob);
    await page.getByTestId("token-send-amount").fill("25");
    await sheet.getByLabel("Public note (optional)").fill("Dinner");
    await page.getByTestId("token-send-review").click();
    await expect(page.getByTestId("token-send-fee")).toContainText("0.003 tDASH");
    await expect(sheet).not.toContainText(/credit/i);
    await authorize(page, page.getByTestId("token-send-confirm"));
    await expect(page.getByTestId("token-send-success")).toHaveAttribute("data-state", "done");
    expect(errors).toEqual([]);
  });
}

// A Shielded send whose result the engine can't tell may still go through: the sheet ends as pending
// with Done alone, and never offers Confirm again.
for (const theme of FUNCTIONAL_THEMES) {
  test(`tokens ${theme}: a Shielded send of unknown result ends pending with Done only`, async ({ page }) => {
    const errors = trackPageErrors(page);
    await page.goto(fixtureUrl("dashpay-tokens-send-unknown", theme));
    await page.getByTestId("toolbar").waitFor();
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "pay" }));
    await page.getByTestId("pay-tokens").click();
    await row(page, TOKEN.gem).getByTestId("tokens-shielded-balance").waitFor();
    await row(page, TOKEN.gem).click();
    await page.getByTestId("token-send").click();
    const sheet = page.getByTestId("token-send-sheet");
    await page.getByTestId("token-send-recipient").fill("tdash1" + "q9".repeat(36));
    await page.getByTestId("token-send-amount").fill("100");
    await page.getByTestId("token-send-review").click();
    await expect(page.getByTestId("token-send-fee")).toContainText("0.0002 tDASH");
    await authorize(page, page.getByTestId("token-send-confirm"));
    await expect(page.getByTestId("token-send-success")).toHaveAttribute("data-state", "pending");
    await expect(page.getByTestId("token-send-success")).toContainText("Don't send it again");
    await expect(sheet.getByTestId("token-send-confirm")).toHaveCount(0);
    await expect(sheet.locator(".sheet-actions button")).toHaveText(["Done"]);
    expect(await seriousAxeViolations(page)).toEqual([]);
    await sheet.getByRole("button", { name: "Done" }).click();
    await expect(page.getByTestId("token-reserved")).toContainText("100");

    await page.getByTestId("token-send").click();
    await page.getByTestId("token-send-recipient").fill("tdash1" + "q9".repeat(36));
    await page.getByTestId("token-send-amount").fill("50");
    await page.getByTestId("token-send-review").click();
    await expect(page.getByTestId("token-send-error")).toHaveText("An earlier Shielded payment may still go through. Wait for it to settle before sending again.");
    await expect(page.getByTestId("token-send-confirm")).toBeDisabled();
    expect(errors).toEqual([]);
  });
}

test("tokens: the add sheet closes while it checks, and with no answer ends at the bound with one line at the same height", async ({ page }) => {
  await page.clock.install();
  const errors = await openProfile(page, "dashpay-tokens-slow");
  const sheet = page.getByTestId("token-add-sheet");
  const submit = page.getByTestId("token-add-submit");
  const height = async () => (await sheet.boundingBox())!.height;

  await page.getByTestId("tokens-add").click();
  await page.getByTestId("token-add-input").fill(TOKEN.unnamed);
  await submit.click();
  await expect(submit).toHaveText("Checking…");
  await page.getByTestId("token-add-cancel").click();
  await expect(sheet).toHaveCount(0);
  await page.getByTestId("tokens-add").click();
  await page.getByTestId("token-add-input").fill(TOKEN.unnamed);
  await submit.click();
  await expect(submit).toHaveText("Checking…");
  await page.getByTestId("token-add-sheet-header").locator(".sheet-close").click();
  await expect(sheet).toHaveCount(0);
  await page.clock.runFor(10_500);
  await expect(page.getByTestId("toast")).toHaveCount(0);
  await expect(row(page, TOKEN.unnamed)).toHaveCount(0);

  await openProfile(page, "dashpay-tokens-no-answer");
  await page.getByTestId("tokens-add").click();
  await page.getByTestId("token-add-input").fill(TOKEN.unnamed);
  const idle = await height();
  await submit.click();
  await expect(submit).toHaveText("Checking…");
  await expect(page.getByTestId("token-add-cancel")).toBeEnabled();
  expect(await height()).toBe(idle);
  await page.clock.runFor(TOKEN_READ_BUDGET_MS);
  await expect(page.getByTestId("token-add-problem")).toHaveText("That took too long. Try again.");
  await expect(submit).toBeEnabled();
  expect(await height()).toBe(idle);
  expect(errors).toEqual([]);
});

test("tokens: editing the ID while it checks leaves that add, and leaving the sheet then adds nothing", async ({ page }) => {
  await page.clock.install();
  const errors = await openProfile(page, "dashpay-registered");
  await page.evaluate(() => (window.__dwFixture!.world.tokens!.checkMs = 10_000));
  const sheet = page.getByTestId("token-add-sheet");
  const input = page.getByTestId("token-add-input");
  const submit = page.getByTestId("token-add-submit");
  await page.getByTestId("tokens-add").click();
  await input.fill(TOKEN.loyalty);
  await submit.click();
  await expect(submit).toHaveText("Checking…");
  // A new ID while the first checks: that add is left, the sheet's layout and the field stay.
  await input.fill(TOKEN.unnamed);
  await expect(submit).toHaveText("Add token");
  await expect(input).toBeFocused();
  await submit.click();
  await expect(submit).toHaveText("Checking…");
  await page.getByTestId("token-add-cancel").click();
  await expect(sheet).toHaveCount(0);
  // Platform answers both checks: neither token is added, and nothing says one was.
  await page.clock.runFor(10_500);
  await expect(page.getByTestId("toast")).toHaveCount(0);
  expect(await page.evaluate(() => Object.values(window.__dwFixture!.world.tokens!.added).flat())).toEqual([]);
  await expect(row(page, TOKEN.loyalty)).toHaveCount(0);
  await expect(row(page, TOKEN.unnamed)).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("tokens: an add that answers after its sheet was left neither says so nor closes the sheet opened since", async ({ page }) => {
  await page.clock.install();
  const errors = await openProfile(page, "dashpay-registered");
  await page.evaluate(() => (window.__dwFixture!.world.tokens!.checkMs = 10_000));
  // The leave lands after the add's last check: the engine answers that add as a success.
  await page.evaluate(() => {
    const ipc = (window as unknown as { __TAURI_INTERNALS__: { invoke: (c: string, a?: unknown, o?: unknown) => Promise<unknown> } }).__TAURI_INTERNALS__;
    const invoke = ipc.invoke.bind(ipc);
    ipc.invoke = (c, a, o) => (c === "token_add_cancel" ? Promise.resolve(null) : invoke(c, a, o));
  });
  const sheet = page.getByTestId("token-add-sheet");
  const submit = page.getByTestId("token-add-submit");
  await page.getByTestId("tokens-add").click();
  await page.getByTestId("token-add-input").fill(TOKEN.loyalty);
  await submit.click();
  await expect(submit).toHaveText("Checking…");
  await page.getByTestId("token-add-cancel").click();
  await expect(sheet).toHaveCount(0);
  await page.getByTestId("tokens-add").click();
  await page.getByTestId("token-add-input").fill(TOKEN.unnamed);
  await page.clock.runFor(10_500);
  await expect(row(page, TOKEN.loyalty)).toHaveCount(1);
  await expect(page.getByTestId("toast")).toHaveCount(0);
  await expect(sheet).toBeVisible();
  await expect(page.getByTestId("token-add-input")).toHaveValue(TOKEN.unnamed);
  expect(errors).toEqual([]);
});

test("tokens: send outcome is shown even if the token row disappears or turns unreadable while in flight", async ({ page }) => {
  for (const mode of ["gone", "unreadable"] as const) {
    await page.clock.install();
    const errors = await openProfile(page, "dashpay-tokens");
    await page.evaluate((m) => {
      const w = window as unknown as {
        __TAURI_INTERNALS__: { invoke: (c: string, a?: unknown, o?: unknown) => Promise<unknown> };
        __releaseSend?: () => void;
        __dropRow?: boolean;
        __droppedReads?: number;
      };
      const orig = w.__TAURI_INTERNALS__.invoke.bind(w.__TAURI_INTERNALS__);
      w.__dropRow = false;
      w.__droppedReads = 0;
      w.__TAURI_INTERNALS__.invoke = (c, a, o) => {
        if (c === "token_transfer") {
          return new Promise((resolve, reject) => {
            w.__releaseSend = () => orig(c, a, o).then(resolve, reject);
          });
        }
        if (c === "token_balances" && w.__dropRow) {
          w.__droppedReads = (w.__droppedReads ?? 0) + 1;
          return orig(c, a, o).then((list) => {
            const rows = list as { tokenId: string; token: unknown; unreadable: string | null }[];
            return m === "gone" ? [] : rows.map((r) => ({ ...r, token: null, unreadable: "unverified" }));
          });
        }
        return orig(c, a, o);
      };
    }, mode);

    await row(page, TOKEN.gem).click();
    await page.getByTestId("token-send").click();
    await page.locator('input[name="token-send-source"]').nth(1).check();
    await page.getByTestId("token-send-recipient").fill(IDENTITY.bob);
    await page.getByTestId("token-send-amount").fill("1");
    await page.getByTestId("token-send-review").click();
    await expect(page.getByTestId("token-send-amount-review")).toContainText("1");
    await expect(page.getByTestId("token-send-fee")).toBeVisible();
    await authorize(page, page.getByTestId("token-send-confirm"));
    await expect(page.getByTestId("token-send-confirm")).toHaveText("Sending…");

    // Background balance refresh drops or invalidates the token row while the send is in flight.
    await page.evaluate(() => {
      (window as unknown as { __dropRow?: boolean }).__dropRow = true;
    });
    await page.clock.runFor(65_000);
    await expect.poll(() => page.evaluate(() => (window as unknown as { __droppedReads?: number }).__droppedReads ?? 0)).toBeGreaterThan(0);
    await expect(page.getByTestId("token-send-sheet")).toBeVisible();

    // Release the send and confirm the outcome is shown.
    await page.evaluate(() => (window as unknown as { __releaseSend?: () => void }).__releaseSend?.());
    await expect(page.getByTestId("token-send-success")).toBeVisible();
    await page.getByRole("button", { name: "Done" }).click();
    await expect(page.getByTestId("token-send-sheet")).toHaveCount(0);
    expect(errors).toEqual([]);
  }
});

test("tokens: a send refused after the token row disappears or turns unreadable keeps the refusal but offers no new Confirm", async ({ page }) => {
  for (const mode of ["gone", "unreadable"] as const) {
    await page.clock.install();
    const errors = await openProfile(page, "dashpay-tokens");
    await page.evaluate((m) => {
      const w = window as unknown as {
        __TAURI_INTERNALS__: { invoke: (c: string, a?: unknown, o?: unknown) => Promise<unknown> };
        __refuseSend?: () => void;
        __transfers?: number;
        __dropRow?: boolean;
        __droppedReads?: number;
      };
      const orig = w.__TAURI_INTERNALS__.invoke.bind(w.__TAURI_INTERNALS__);
      w.__transfers = 0;
      w.__dropRow = false;
      w.__droppedReads = 0;
      w.__TAURI_INTERNALS__.invoke = (c, a, o) => {
        if (c === "token_transfer") {
          w.__transfers = (w.__transfers ?? 0) + 1;
          return new Promise((_, reject) => {
            w.__refuseSend = () => reject({ code: "platform.insufficient_credits", message: "refused" });
          });
        }
        if (c === "token_balances" && w.__dropRow) {
          w.__droppedReads = (w.__droppedReads ?? 0) + 1;
          return orig(c, a, o).then((list) => {
            const rows = list as { tokenId: string; token: unknown; unreadable: string | null }[];
            return m === "gone" ? [] : rows.map((r) => ({ ...r, token: null, unreadable: "unverified" }));
          });
        }
        return orig(c, a, o);
      };
    }, mode);
    const transfers = () => page.evaluate(() => (window as unknown as { __transfers?: number }).__transfers ?? 0);

    await row(page, TOKEN.gem).click();
    await page.getByTestId("token-send").click();
    await page.locator('input[name="token-send-source"]').nth(1).check();
    await page.getByTestId("token-send-recipient").fill(IDENTITY.bob);
    await page.getByTestId("token-send-amount").fill("1");
    await page.getByTestId("token-send-review").click();
    const confirm = page.getByTestId("token-send-confirm");
    await authorize(page, confirm);
    await expect(confirm).toHaveText("Sending…");

    await page.evaluate(() => {
      (window as unknown as { __dropRow?: boolean }).__dropRow = true;
    });
    await page.clock.runFor(65_000);
    await expect.poll(() => page.evaluate(() => (window as unknown as { __droppedReads?: number }).__droppedReads ?? 0)).toBeGreaterThan(0);

    await page.evaluate(() => (window as unknown as { __refuseSend?: () => void }).__refuseSend?.());
    await expect(page.getByTestId("token-send-error")).not.toBeEmpty();
    await expect(confirm).toBeDisabled();
    expect(await transfers()).toBe(1);

    await page.getByRole("button", { name: "Back" }).click();
    await expect(page.getByTestId("token-send-sheet")).toHaveCount(0);
    expect(await transfers()).toBe(1);
    expect(errors).toEqual([]);
  }
});
