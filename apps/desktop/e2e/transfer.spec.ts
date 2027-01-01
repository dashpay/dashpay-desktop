import { expect, test, type Page } from "@playwright/test";
import { seriousAxeViolations } from "./axe";
import { CORE_TO_PLATFORM_STAGES, PLATFORM_TO_CORE_STAGES, RESUME_PLATFORM_FUND_STAGES } from "../src/transfer/progress";
import { armed, authorize, finishFromBalance, fixtureUrl, fontsReady, openTransfer, pressAsItShows, trackPageErrors } from "./helpers";
import { amountsInClear, breakdownInPlace, callsOf, FEE_IN_CLEAR, FEE_ON_NEXT_STEP, hold, lastGrant, moveProgressAt, openLoading, reconciles, release, TRANSFER_STATES, UNREAD_BALANCES } from "./transfer";

/** A Shielded address of the fixture's network, for Pay from Shielded. */
const SHIELDED_TO = "tdash1zq0k8yv6m2e3x9n4c5w7a8s0d2f4g6h8j0k2l4m6n8p0q2r4s6t8u0v2w4x6y8z0a2c4e6g8j0m2";

// Transfer (POLISH 25): one sheet over the four routes' own flows. Each state of transfer.ts with
// no serious axe violation and no page error; each route's grant as its own sheet asked for it.

async function open(page: Page, scenario: string, extra = "") {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl(scenario, "light", extra));
  await page.getByTestId("hero").waitFor();
  return errors;
}

test.describe("Transfer states", () => {
  for (const s of TRANSFER_STATES) {
    test(s.id, async ({ page }) => {
      const errors = await open(page, s.scenario, s.extra);
      await s.go(page);
      expect(await seriousAxeViolations(page)).toEqual([]);
      expect(errors).toEqual([]);
    });
  }
});

test("both menus list each balance with its amount", async ({ page }) => {
  await open(page, "funded");
  await openTransfer(page, "coreToShielded");
  const picker = page.getByTestId("transfer-picker");

  await page.getByTestId("transfer-to").click();
  await expect(picker).toBeVisible();
  for (const pool of ["shielded", "platform"]) {
    await expect(picker.getByTestId(`transfer-picker-${pool}`).locator(".transfer-end-balance")).toContainText(/\d.*tDASH/);
  }
  // #2266: a move to Platform never reads as an identity top-up: its option is its name and balance only.
  const platformOption = picker.getByTestId("transfer-picker-platform");
  await expect(platformOption).not.toContainText(/top up|identity/i);
  await expect(platformOption).toHaveText(/^\s*Platform\s*[\d.,]+\s*tDASH\s*$/);

  await page.getByTestId("transfer-from").click();
  for (const pool of ["core", "shielded", "platform"]) {
    await expect(picker.getByTestId(`transfer-picker-${pool}`).locator(".transfer-end-balance")).toContainText(/\d.*tDASH/);
  }
});

test("From keeps the line the Dash wallet's caption takes, so Shielded moves nothing (Platform's route has fields of its own)", async ({ page }) => {
  await open(page, "funded");
  await page.getByTestId("shortcut-transfer").click();
  await page.getByTestId("transfer-body").waitFor();
  await fontsReady(page);
  const ids = ["transfer-amount", "transfer-max", "transfer-continue"];
  const boxes = () => Promise.all(ids.map((id) => page.getByTestId(id).boundingBox()));
  await expect(page.getByTestId("transfer-from-gap")).toBeVisible();
  const before = await boxes();
  for (const pool of ["shielded", "core"]) {
    await page.getByTestId("transfer-from").click();
    await page.getByTestId(`transfer-picker-${pool}`).click();
    await expect(page.getByTestId("transfer-from")).toHaveAttribute("data-pool", pool);
    expect(await boxes(), pool).toEqual(before);
  }
});

test("Transfer dropdowns leave the sheet and form in place", async ({ page }) => {
  await open(page, "funded");
  await openTransfer(page, "coreToShielded");
  await fontsReady(page);
  const picker = page.getByTestId("transfer-picker");
  const boxes = () => Promise.all(["sheet", "from", "to", "amount", "continue"].map((id) => page.getByTestId(`transfer-${id}`).boundingBox()));
  const initial = await boxes();
  for (const end of ["to", "from"]) {
    const trigger = page.getByTestId(`transfer-${end}`);
    await trigger.click();
    await expect(picker).toBeVisible();
    expect(await boxes()).toEqual(initial);
    const menu = (await picker.boundingBox())!;
    expect(menu.y).toBeGreaterThanOrEqual(initial[1]!.y + initial[1]!.height);
    expect(menu.y + menu.height).toBeLessThanOrEqual(initial[0]!.y + initial[0]!.height);
    await page.keyboard.press("Escape");
    await expect(picker).toBeHidden();
    await expect(trigger).toBeFocused();
    expect(await boxes()).toEqual(initial);
  }
  await page.getByTestId("transfer-to").click();
  await page.getByTestId("transfer-sheet-header").click();
  await expect(picker).toBeHidden();
  const from = page.getByTestId("transfer-from");
  await from.press("Enter");
  await page.keyboard.press("Tab");
  await expect(picker.getByRole("button").first()).toBeFocused();
  await page.getByTestId("transfer-amount").focus();
  await expect(picker).toBeHidden();
});

test("To shows its own balance, then what arrives, then its balance again, without moving the form; never a refused amount", async ({ page }) => {
  await open(page, "funded");
  await openTransfer(page, "coreToShielded");
  await fontsReady(page);
  const to = page.getByTestId("transfer-to");
  const amount = page.getByTestId("transfer-amount");
  const received = to.locator(".transfer-end-balance");
  const boxes = () => Promise.all([received, to, amount, page.getByTestId("transfer-continue")].map((el) => el.boundingBox()));

  const balance = /^1\.25\d* tDASH$/;
  await expect(received).toHaveText(balance);
  await expect(to).toHaveAccessibleName(/^To Shielded 1\.25\d* tDASH$/);
  const initial = await boxes();
  expect(initial[0]?.height).toBeGreaterThan(0);

  await amount.fill("0.001");
  await expect(page.getByTestId("transfer-fee")).toContainText("Fee about");
  await expect(received).toHaveText(/^\+0\.0009 tDASH$/);
  expect(await boxes()).toEqual(initial);

  await amount.clear();
  await expect(received).toHaveText(balance);
  expect(await boxes()).toEqual(initial);

  // More than the Dash wallet holds: To does not promise it.
  await amount.fill("9000");
  await expect(page.getByTestId("transfer-continue")).toBeDisabled();
  await expect(received).toHaveText(balance);
});

test("the To picker excludes From, including after a source change", async ({ page }) => {
  await open(page, "funded");
  await openTransfer(page, "coreToShielded");
  const to = page.getByTestId("transfer-to");
  const picker = page.getByTestId("transfer-picker");

  await to.click();
  await expect(picker.getByTestId("transfer-picker-core")).toHaveCount(0);
  await expect(picker.getByTestId("transfer-picker-shielded")).toHaveAttribute("aria-pressed", "true");

  await page.getByTestId("transfer-from").click();
  await picker.getByTestId("transfer-picker-shielded").click();
  await expect(page.getByTestId("transfer-from")).toHaveAttribute("data-pool", "shielded");
  await expect(to).toHaveAttribute("data-pool", "core");
  await to.click();
  await expect(picker.getByTestId("transfer-picker-shielded")).toHaveCount(0);
  await expect(picker.getByTestId("transfer-picker-core")).toHaveAttribute("aria-pressed", "true");
});

for (const route of ["coreToShielded", "coreToPlatform"] as const) {
  test(`${route} counts InstantSend and explains unavailable Core funds`, async ({ page }) => {
    await open(page, "funded");
    const setCoin = (kind: "instant" | "change" | "mixed" | "held") =>
      page.evaluate((kind) => {
        const f = window.__dwFixture!;
        const w = f.world.wallets[0];
        const coin = w.coins[0];
        w.coins = [{
          ...coin,
          amount: 50_000_000,
          blockHeight: null,
          chainLocked: false,
          confirmations: 0,
          instantLocked: kind !== "change",
          isChange: kind === "change",
          coinjoinDenominated: kind === "mixed",
          coinjoinRounds: kind === "mixed" ? 4 : null,
          reserved: kind === "mixed" || kind === "held",
          spendable: kind === "instant" || kind === "change",
        }];
        f.emit({ kind: "historyChanged", network: "testnet", walletId: w.summary.walletId, txids: [] });
      }, kind);

    await setCoin("instant");
    await openTransfer(page, route);
    const from = page.getByTestId("transfer-from");
    const hint = page.getByTestId("transfer-fee");
    await expect(from).toContainText("0.50");
    await page.getByTestId("transfer-max").click();
    await expect(page.getByTestId("transfer-continue")).toBeEnabled();
    await page.getByTestId("transfer-amount").clear();

    await setCoin("change");
    await expect(from).toContainText("0.00");
    await expect(hint).toHaveText("Your Dash is still confirming. You can move it in a moment.");

    await setCoin("mixed");
    await expect(hint).toHaveText("Your CoinJoin funds are kept apart from this transfer.");

    await setCoin("held");
    await expect(hint).toHaveText("0.50 tDASH stays in your Dash wallet because it's locked or held.");
  });
}

for (const theme of ["light", "dark"] as const) {
  test(`a broadcast move shows Sent and still blocks a repeat in ${theme}`, async ({ page }) => {
    await page.goto(fixtureUrl("funded", theme));
    await page.getByTestId("hero").waitFor();
    await page.evaluate(() => { window.__dwFixture!.world.pending.platform!.nextMove = "broadcast"; });
    await openTransfer(page, "platformToCore");
    await page.getByTestId("transfer-continue").click();
    await authorize(page, page.getByTestId("platform-move-go"));

    await expect(page.getByTestId("transfer-sheet")).toHaveCount(0);
    await expect(page.locator(".toast")).toHaveText("Sent");
    await page.getByTestId("sidebar-activity").click();
    const row = page.locator('[data-txid^="platform:moveToCore:"]').first();
    await expect(row.locator(".tx-row-title")).toHaveText("Sent");
    await expect(row).toContainText("Pending");

    await page.getByTestId("sidebar-home").click();
    await openTransfer(page, "platformToCore");
    await expect(page.getByTestId("transfer-unavailable")).toHaveText("This transfer is already in progress.");
    await expect(page.getByTestId("transfer-continue")).toBeDisabled();
    expect(await callsOf(page, "platform_move_to_core")).toBe(1);
  });
}

test.describe("Live transfer steps", () => {
  for (const [route, command, prefix, stages, failure] of [
    ["coreToPlatform", "platform_fund", "platform-fund", CORE_TO_PLATFORM_STAGES, "transfer-fund-not-applied"],
    ["platformToCore", "platform_move_to_core", "platform-move", PLATFORM_TO_CORE_STAGES, "transfer-move-refused"],
  ] as const) {
    for (const [index, stage] of stages.entries()) {
      test(`${route} reports ${stage}`, async ({ page }) => {
        await open(page, "funded");
        await hold(page, command, stage);
        await openTransfer(page, route);
        if (route === "coreToPlatform") await page.getByTestId("transfer-amount").fill("0.5");
        await page.getByTestId("transfer-continue").click();
        await authorize(page, page.getByTestId(`${prefix}-go`));

        const list = page.getByTestId(`${prefix}-progress`);
        await expect(list.locator('[aria-current="step"]')).toHaveAttribute("data-stage", stage);
        await expect(list.locator('[data-state="done"]')).toHaveCount(index);
        await expect(list.locator('[data-state="upcoming"]')).toHaveCount(stages.length - index - 1);
        await release(page);
        await expect(page.getByTestId(`${prefix}-outcome-title`)).toBeVisible();
        await expect(list.locator('[data-state="done"]')).toHaveCount(stages.length);
      });
    }

    test(`${route} shows the failure on the Platform submission step`, async ({ page }) => {
      await open(page, failure);
      await openTransfer(page, route);
      if (route === "coreToPlatform") await page.getByTestId("transfer-amount").fill("0.5");
      await page.getByTestId("transfer-continue").click();
      await authorize(page, page.getByTestId(`${prefix}-go`));

      const list = page.getByTestId(`${prefix}-progress`);
      const failed = list.locator('[data-state="failed"]');
      await expect(failed).toHaveAttribute("data-stage", "platformSubmission");
      await expect(failed.getByRole("alert")).toBeVisible();
      await expect(list.locator('[data-state="done"]')).toHaveCount(2);
      await expect(list.locator('[data-state="upcoming"]')).toHaveCount(1);
    });
  }

  for (const stage of RESUME_PLATFORM_FUND_STAGES) {
    test(`Finish reports ${stage} on the existing lock`, async ({ page }) => {
      await open(page, "home-pending-fund-ask");
      await hold(page, "resume_platform_fund", stage);
      await authorize(page, () => finishFromBalance(page, "platform"));
      const list = page.getByTestId("platform-fund-progress");
      await expect(list.locator('[aria-current="step"]')).toHaveAttribute("data-stage", stage);
      await expect(list.locator('[data-stage="coreAssetLock"]')).toHaveCount(0);
      await release(page);
      await expect(page.getByTestId("platform-fund-outcome-title")).toHaveText(/^Topped Up$/);
      await page.getByTestId("platform-fund-details-toggle").click();
      await expect(list.locator('[data-state="done"]')).toHaveCount(RESUME_PLATFORM_FUND_STAGES.length);
      expect(await callsOf(page, "resume_platform_fund")).toBe(1);
      expect(await callsOf(page, "platform_fund")).toBe(0);
    });
  }

  for (const route of ["coreToShielded", "shieldedToCore", "shieldedToPlatform"] as const) {
    test(`${route} keeps its checklist through confirmation`, async ({ page }) => {
      await open(page, "funded");
      await moveProgressAt(page, route, "platformSubmission");
      const list = page.getByRole("list", { name: "Transfer steps" });
      await expect(list.locator('[data-state="done"]')).toHaveCount(route === "coreToShielded" ? 3 : 2);
      await expect(list.locator('[data-stage="refreshShielded"]')).toHaveCount(0);
      await release(page);
      await expect(page.getByTestId("shielded-outcome-title")).toBeVisible();
      await page.getByTestId("shielded-details-toggle").click();
      await expect(list.locator('[data-state="done"]')).toHaveCount(route === "coreToShielded" ? 4 : 3);
    });
  }

  test("a refusal attaches its error to the step that failed", async ({ page }) => {
    const state = TRANSFER_STATES.find((state) => state.id === "shieldedToCore-failed")!;
    await open(page, state.scenario);
    await state.go(page);
    const failed = page.getByTestId("shielded-progress").locator('[data-state="failed"]');
    await expect(failed).toHaveAttribute("data-stage", "platformSubmission");
    await expect(failed.getByRole("alert")).toHaveText("The Shielded payment was refused.");
  });

  test("a Core lock with unknown broadcast keeps that step waiting", async ({ page }) => {
    await open(page, "funded");
    await page.evaluate(() => window.__dwFixture!.fail("shield_from_core", "artifact"));
    await openTransfer(page, "coreToShielded");
    await page.getByTestId("transfer-amount").fill("0.001");
    await page.getByTestId("transfer-continue").click();
    await authorize(page, page.getByTestId("shielded-go"));
    const list = page.getByTestId("shielded-progress");
    await expect(list.locator('[data-stage="coreAssetLock"]')).toHaveAttribute("data-state", "waiting");
    await expect(list.locator('[data-stage="shieldedProof"]')).toHaveAttribute("data-state", "upcoming");
  });

  test("the successful command reply waits for settlement before showing the result", async ({ page }) => {
    await open(page, "funded");
    await page.evaluate(() => {
      (window as unknown as { __settleMove: () => void }).__settleMove = window.__dwFixture!.holdMoveSettlement();
    });
    await moveProgressAt(page, "coreToShielded", "platformSubmission");
    await expect(page.getByTestId("shielded-outcome-text")).toHaveCount(0);
    // Let the command answer but keep the settled event held.
    await release(page);
    await page.evaluate(() => window.__dwFixture!.emit({ kind: "eventsOverflowed" }));
    await expect(page.getByTestId("shielded-body")).toHaveAttribute("data-step", "checkActivity");
    await expect(page.getByTestId("shielded-outcome-text")).toHaveCount(0);
    await page.evaluate(() => (window as unknown as { __settleMove: () => void }).__settleMove());
    await expect(page.getByTestId("shielded-outcome-title")).toHaveText(/^Shielded$/);
    // The engine's balance lacks the new note until the background refresh finds it: no "New balance" yet.
    await expect(page.getByTestId("shielded-body")).toContainText("Your Shielded balance is refreshing.");
    await expect(page.getByTestId("shielded-body")).not.toContainText("New balance");
  });

  test("an add's outcome left open past the refresh shows no New balance", async ({ page }) => {
    await open(page, "funded");
    await moveProgressAt(page, "coreToShielded", "platformSubmission");
    await release(page);
    await expect(page.getByTestId("shielded-outcome-title")).toHaveText(/^Shielded$/);
    await expect(page.getByTestId("shielded-body")).toContainText("Your Shielded balance is refreshing.");
    // The fixture's refresh runs 8 s; the estimate ends with it. The engine read its balance before
    // the pass found the new note, so it is never shown as new.
    await expect(page.getByTestId("shielded-body")).not.toContainText("Your Shielded balance is refreshing.", { timeout: 20_000 });
    await expect(page.getByTestId("shielded-outcome-title")).toHaveText(/^Shielded$/);
    await expect(page.getByTestId("shielded-body")).not.toContainText("New balance");
  });

  for (const route of ["shieldedToCore", "coreToShielded"] as const) {
    test(`${route} ends on Platform's confirmation while Home says Shielded is syncing`, async ({ page }) => {
      await open(page, "funded");
      await moveProgressAt(page, route, "platformSubmission");
      await release(page);
      await expect(page.getByTestId("shielded-outcome-title")).toBeVisible();
      await expect(page.getByTestId("shielded-progress").locator('[data-stage="refreshShielded"]')).toHaveCount(0);
      await expect(page.getByTestId("shielded-progress").locator('[data-state="done"]')).toHaveCount(route === "coreToShielded" ? 4 : 3);
      await page.getByTestId("shielded-done").click();
      await expect(page.getByTestId("transfer-sheet")).toHaveCount(0);
      const shielded = page.getByTestId("breakdown-shielded");
      const amount = shielded.locator(".breakdown-amount");
      await expect(shielded).toContainText("Syncing, balance may change");
      // While the refresh runs the engine's balance lacks the move's note (the fixture reads 0 or
      // the balance before an add); Home shows the estimate, which the refreshed figure then equals.
      const during = await amount.textContent();
      const unseen = await page.evaluate(() => {
        const s = window.__dwFixture!.world.pending.shielded!;
        return (s.refreshUntil ?? 0) > Date.now() ? s.unseenCredits : null;
      });
      expect(unseen).not.toBeNull();
      expect(BigInt(unseen!)).toBeGreaterThan(0n);
      // The background refresh ends (the fixture's runs 8 s): the hint goes with the next read.
      await expect(shielded).not.toContainText("Syncing", { timeout: 20_000 });
      const after = await amount.textContent();
      if (route === "shieldedToCore") {
        // 1.25 less the 0.5 moved and its 0.00275191 fee, in the short form.
        expect(during).toBe("0.7472 tDASH");
        expect(after).toBe("0.7472 tDASH");
      } else {
        expect(after).toBe(during);
      }
      await expect(page.getByTestId("shielded-unseen")).toHaveCount(0);
    });
  }
});

/** Through the route's confirmation to its passphrase sheet; the grant asked for, once answered. */
async function grantOf(page: Page, go: string) {
  await page.getByTestId("transfer-continue").click();
  await page.getByTestId(go).click();
  await expect(page.getByTestId("grant-sheet")).toBeVisible();
  await expect(page.getByTestId("grant-sheet")).toContainText("Enter your passphrase to authorize this payment.");
  await authorize(page, "pending");
  return lastGrant(page);
}

test.describe("Transfer grants", () => {
  test("Dash wallet → Shielded: a platformOp grant of the lock and its fee bound", async ({ page }) => {
    await open(page, "funded");
    await openTransfer(page, "coreToShielded");
    await page.getByTestId("transfer-amount").fill("0.001");
    expect(await grantOf(page, "shielded-go")).toEqual({ kind: "platformOp", maxDuffs: 101_000, maxCredits: "0" });
    await expect(page.getByTestId("shielded-outcome-title")).toHaveText(/^Shielded$/);
  });

  test("Dash wallet → Platform: a platformOp grant of the lock and its fee bound", async ({ page }) => {
    await open(page, "funded");
    await openTransfer(page, "coreToPlatform");
    await page.getByTestId("transfer-amount").fill("0.5");
    expect(await grantOf(page, "platform-fund-go")).toEqual({ kind: "platformOp", maxDuffs: 50_001_000, maxCredits: "0" });
    await expect(page.getByTestId("platform-fund-outcome-title")).toHaveText(/^Topped Up$/);
  });

  // Max from the Dash wallet: one quote of the whole account, and a grant of everything the lock spends
  // (the fee out of it), so nothing comes back as change.
  for (const [route, go, quote, done] of [
    ["coreToShielded", "shielded-go", "shield_quote", "shielded-outcome-title"],
    ["coreToPlatform", "platform-fund-go", "platform_fund_quote", "platform-fund-outcome-title"],
  ] as const)
    test(`Dash wallet → ${route === "coreToShielded" ? "Shielded" : "Platform"} Max: a platformOp grant of every coin it locks`, async ({ page }) => {
      await open(page, "funded");
      await openTransfer(page, route);
      await page.getByTestId("transfer-max").click();
      await expect(page.getByTestId("transfer-continue")).toBeEnabled();
      expect(await callsOf(page, quote)).toBe(1);
      expect(await grantOf(page, go)).toEqual({ kind: "platformOp", maxDuffs: 3_019_698_287, maxCredits: "0" });
      await expect(page.getByTestId(done)).toHaveText(route === "coreToShielded" ? /^Shielded$/ : /^Topped Up$/);
    });

  for (const [route, go] of [
    ["coreToShielded", "shielded-go"],
    ["coreToPlatform", "platform-fund-go"],
  ] as const) {
    test(`${route} Max refuses a replacement coin of the same value after Confirm`, async ({ page }) => {
      await open(page, "funded");
      await openTransfer(page, route);
      await page.getByTestId("transfer-max").click();
      await page.getByTestId("transfer-continue").click();
      await page.getByTestId(go).click();
      await expect(page.getByTestId("grant-sheet")).toBeVisible();
      await page.evaluate(() => {
        const w = window.__dwFixture!.world.wallets[0];
        const coin = w.coins.find((c) => c.confirmations > 0 && !c.coinjoinDenominated)!;
        coin.outpoint = { ...coin.outpoint, vout: coin.outpoint.vout + 100 };
      });
      await authorize(page, "pending");
      // Back on the form, for an approval of its own.
      await expect(page.getByTestId("transfer-changed")).toHaveText("Your balance or the fee changed. Nothing was sent. Check the amount, then continue.");
      await expect(page.getByTestId(go)).toHaveCount(0);
    });
  }

  for (const [route, go, amount, maxDuffs] of [
    ["coreToShielded", "shielded-go", "0.001", 101_000],
    ["coreToPlatform", "platform-fund-go", "0.5", 50_001_000],
  ] as const)
    test(`Dash wallet → ${route === "coreToShielded" ? "Shielded" : "Platform"}: an amount edited after Max is an amount, its fee on top`, async ({ page }) => {
      await open(page, "funded");
      await openTransfer(page, route);
      await page.getByTestId("transfer-max").click();
      await expect(page.getByTestId("transfer-continue")).toBeEnabled();
      await page.getByTestId("transfer-amount").fill(amount);
      expect(await grantOf(page, go)).toEqual({ kind: "platformOp", maxDuffs, maxCredits: "0" });
    });

  test("Shielded → Dash wallet: a platformOp grant of the credits and the fee", async ({ page }) => {
    await open(page, "funded");
    await openTransfer(page, "shieldedToCore");
    await page.getByTestId("transfer-amount").fill("0.5");
    // v13 two-action base 162,851,200 + withdrawal document 112,340,000 = 275,191,200 credits.
    expect(await grantOf(page, "shielded-go")).toEqual({ kind: "platformOp", maxDuffs: 0, maxCredits: "50275191200" });
    await expect(page.getByTestId("shielded-outcome-title")).toHaveText("On its way");
  });

  test("Shielded → Platform: a platformOp grant of the credits and the fee, paid to the receive address", async ({ page }) => {
    await open(page, "funded");
    await openTransfer(page, "shieldedToPlatform");
    await page.getByTestId("transfer-amount").fill("0.5");
    // v13 two-action base 162,851,200 + address surcharge 6,082,800 = 168,934,000 credits.
    expect(await grantOf(page, "shielded-go")).toEqual({ kind: "platformOp", maxDuffs: 0, maxCredits: "50168934000" });
    await expect(page.getByTestId("shielded-outcome-title")).toHaveText("Unshielded");
    await expect(page.getByTestId("shielded-outcome-text")).toHaveText("0.50 tDASH was added to your Platform balance.");
    expect(await callsOf(page, "unshield_to_platform")).toBe(1);
    expect(await callsOf(page, "unshield_to_core")).toBe(0);
    // Platform's balance follows: Home's breakdown shows the 0.5 the move added.
    await page.getByTestId("shielded-done").click();
    await expect(page.getByTestId("breakdown-platform")).toContainText("0.90");
  });

  test("Platform → Dash wallet: a platformOp grant of the whole balance", async ({ page }) => {
    await open(page, "funded");
    await openTransfer(page, "platformToCore");
    expect(await grantOf(page, "platform-move-go")).toEqual({ kind: "platformOp", maxDuffs: 0, maxCredits: "40000000000" });
    await expect(page.getByTestId("platform-move-outcome-title")).toHaveText("On its way");
  });

  test("the Shielded sheet's Finish opens Transfer at its route, with the one-duff grant", async ({ page }) => {
    await open(page, "home-pending-shield-ask");
    await finishFromBalance(page, "shielded");
    await expect(page.getByTestId("transfer-body")).toHaveAttribute("data-route", "coreToShielded");
    await expect(page.getByTestId("transfer-body")).toHaveAttribute("data-view", "steps");
    await authorize(page, "pending");
    expect(await lastGrant(page)).toEqual({ kind: "platformOp", maxDuffs: 1, maxCredits: "0" });
    await expect(page.getByTestId("shielded-outcome-title")).toHaveText(/^Shielded$/);
    await page.getByTestId("shielded-done").click();
    await expect(page.getByTestId("transfer-sheet")).toHaveCount(0);
  });
});

test.describe("Transfer quotes", () => {
  test("typing reads one quote, for the amount it settles on", async ({ page }) => {
    await open(page, "funded");
    await openTransfer(page, "coreToShielded");
    await page.getByTestId("transfer-amount").pressSequentially("0.0015", { delay: 40 });
    await expect(page.getByTestId("transfer-fee")).toHaveText(/^Fee about /);
    expect(await callsOf(page, "shield_quote")).toBe(1);
  });

  test("Dash wallet → Platform: 0 platform_fund_quote calls while typing, 1 per Max click, 1 on Continue", async ({ page }) => {
    await open(page, "funded");
    await openTransfer(page, "coreToPlatform");
    const amount = page.getByTestId("transfer-amount");
    await amount.pressSequentially("0.55", { delay: 40 });
    await expect(page.getByTestId("transfer-fee")).toHaveText(FEE_ON_NEXT_STEP);
    // Well past the other routes' debounce: still nothing read.
    await page.waitForTimeout(1_500);
    expect(await callsOf(page, "platform_fund_quote")).toBe(0);
    // Max: one quote of the whole account.
    await page.getByTestId("transfer-max").click();
    await expect(amount).not.toHaveValue("0.55");
    await expect(amount).toHaveValue(/^\d+\.\d+$/);
    await page.waitForTimeout(1_500);
    expect(await callsOf(page, "platform_fund_quote")).toBe(1);
    await page.getByTestId("transfer-max").click();
    await expect(page.getByTestId("transfer-continue")).toBeEnabled();
    await page.waitForTimeout(1_500);
    expect(await callsOf(page, "platform_fund_quote")).toBe(2);
    await page.getByTestId("transfer-continue").click();
    await expect(page.getByTestId("platform-fund-confirm")).toContainText(/You’ll receive (about|at least)/);
    expect(await callsOf(page, "platform_fund_quote")).toBe(3);
  });

  test("Dash wallet → Platform: a refused Max leaves the amount typed", async ({ page }) => {
    await open(page, "transfer-many-coins");
    await openTransfer(page, "coreToPlatform");
    const amount = page.getByTestId("transfer-amount");
    await amount.fill("0.3");
    await page.getByTestId("transfer-max").click();
    await expect(page.getByTestId("transfer-fee")).toHaveText(/^Max needs at most 50 coins; this wallet has 60\. Enter an amount instead\.$/);
    await expect(amount).toHaveValue("0.3");
    expect(await callsOf(page, "platform_fund_quote")).toBe(1);
  });

  test("discreet mode keeps typed amounts and fees readable, but masks Max until review", async ({ page }) => {
    await open(page, "funded");
    await page.getByTestId("toolbar-discreet").click();

    await openTransfer(page, "coreToShielded");
    await page.getByTestId("transfer-amount").fill("0.01");
    await expect(page.getByTestId("transfer-amount")).toHaveValue("0.01");
    await expect(page.getByTestId("transfer-fee")).not.toContainText("#");
    await expect(page.getByTestId("transfer-to")).toContainText("+0.00");
    await page.getByTestId("transfer-amount").clear();
    await page.getByTestId("transfer-max").click();
    await expect(page.getByTestId("transfer-amount")).toHaveValue(/^[#.,]+$/);
    await expect(page.getByTestId("transfer-fee")).toHaveText(/Fee about [^#]+ · You receive about #\.##/);
    await expect(page.getByTestId("transfer-to")).toContainText("+#.##");
    expect(await amountsInClear(page, FEE_IN_CLEAR)).toEqual([]);
    await page.getByTestId("transfer-continue").click();
    await expect(page.getByTestId("shielded-quote")).toContainText(/\d[.,]\d/);
    await expect(page.getByTestId("shielded-quote")).not.toContainText("#.##");
    await page.getByTestId("shielded-back").click();
    await page.getByTestId("transfer-cancel").click();
    await expect(page.getByTestId("transfer-sheet")).toHaveCount(0);

    for (const route of ["coreToPlatform", "shieldedToCore", "platformToShielded", "platformToCore"] as const) {
      await openTransfer(page, route);
      if (route === "platformToCore") await expect(page.getByTestId("transfer-fee")).toHaveText(/^Fee about /);
      else {
        await page.getByTestId("transfer-max").click();
        await expect(page.getByTestId("transfer-continue")).toBeEnabled();
        await expect(page.getByTestId("transfer-amount")).toHaveValue(/^[#.,]+$/);
      }
      expect(await amountsInClear(page, FEE_IN_CLEAR), route).toEqual([]);
      await page.getByTestId("transfer-cancel").click();
      await expect(page.getByTestId("transfer-sheet")).toHaveCount(0);
    }
  });

  test("the shortcut before the balances are read waits, then opens on the default route", async ({ page }) => {
    await open(page, "funded", UNREAD_BALANCES);
    await openLoading(page);
    await expect(page.getByTestId("transfer-loading")).toHaveText("Reading your balances…");
    await expect(page.getByTestId("transfer-unavailable")).toHaveCount(0);
    await expect(page.getByTestId("transfer-amount")).toHaveCount(0);
    await page.evaluate(() => {
      window.__dwFixture!.release("shielded_status");
      window.__dwFixture!.release("shielded_sync_info");
      window.__dwFixture!.release("platform_addresses");
    });
    await expect(page.getByTestId("transfer-body")).toHaveAttribute("data-route", "coreToShielded");
    await expect(page.getByTestId("transfer-loading")).toHaveCount(0);
    await expect(page.getByTestId("transfer-amount")).toBeEnabled();
    await expect(page.getByTestId("transfer-max")).toBeEnabled();
  });

  // Once the balances are read the sheet puts focus on the amount, unless the user has put it on the sheet's header (its
  // close button) meanwhile; the loading line's Cancel goes with the line, so focus moves on from there, as from the
  // sheet itself (a click on the loading line).
  for (const put of ["nothing", "Cancel", "the loading line", "Close"] as const)
    test(`the shortcut before the balances are read: with focus put on ${put}, the found route ${put === "Close" ? "leaves it there" : "focuses the amount"}`, async ({ page }) => {
      await open(page, "funded", UNREAD_BALANCES);
      await openLoading(page);
      const close = page.getByTestId("transfer-sheet").getByRole("button", { name: "Close" });
      if (put === "the loading line") {
        await page.getByTestId("transfer-loading").click();
        await expect(page.getByTestId("transfer-sheet")).toBeFocused();
      }
      // By keys, from where the sheet put focus: on to Cancel, and back to Close.
      if (put === "Cancel" || put === "Close") {
        const cancel = page.getByTestId("transfer-cancel");
        for (let i = 0; i < 4 && !(await cancel.evaluate((el) => el === document.activeElement)); i++) await page.keyboard.press("Tab");
        await expect(cancel).toBeFocused();
        if (put === "Close") {
          for (let i = 0; i < 4 && !(await close.evaluate((el) => el === document.activeElement)); i++) await page.keyboard.press("Shift+Tab");
          await expect(close).toBeFocused();
        }
      }
      await page.evaluate(() => {
        window.__dwFixture!.release("shielded_status");
        window.__dwFixture!.release("shielded_sync_info");
        window.__dwFixture!.release("platform_addresses");
      });
      await expect(page.getByTestId("transfer-amount")).toBeEnabled();
      if (put === "Close") await expect(close).toBeFocused();
      else await expect(page.getByTestId("transfer-amount")).toBeFocused();
    });

  test("keyboard: every pick returns focus to the amount, also of a route that waits for the sync", async ({ page }) => {
    const focused = () => page.evaluate(() => document.activeElement?.getAttribute("data-testid") ?? document.activeElement?.tagName ?? null);
    const pick = async (end: "from" | "to", pool: string) => {
      const button = page.getByTestId(`transfer-${end}`);
      await button.focus();
      await page.keyboard.press("Enter");
      const list = page.getByTestId("transfer-picker");
      await expect(button).toHaveAttribute("aria-controls", (await list.getAttribute("id"))!);
      await page.getByTestId(`transfer-picker-${pool}`).focus();
      await page.keyboard.press("Enter");
      await expect(list).toHaveCount(0);
    };
    await open(page, "funded");
    await openTransfer(page, "coreToShielded");
    // The same pool again: nothing changes, focus still lands.
    await pick("from", "core");
    await expect.poll(focused).toBe("transfer-amount");
    await pick("to", "platform");
    await expect(page.getByTestId("transfer-body")).toHaveAttribute("data-route", "coreToPlatform");
    await expect.poll(focused).toBe("transfer-amount");
    // Shielded → Platform runs: focus on its amount.
    await pick("from", "shielded");
    await pick("to", "platform");
    await expect(page.getByTestId("transfer-body")).toHaveAttribute("data-route", "shieldedToPlatform");
    await expect.poll(focused).toBe("transfer-amount");
    // Platform → Shielded is a direct route: its amount form has Continue.
    await pick("from", "platform");
    await pick("to", "shielded");
    await expect(page.getByTestId("transfer-body")).toHaveAttribute("data-route", "platformToShielded");
    await expect(page.getByTestId("transfer-continue")).toBeVisible();
    await page.keyboard.press("Escape");
    // A route that can't run yet (Shielded syncing) takes its amount; Continue waits.
    await open(page, "shielded-syncing");
    await page.getByTestId("shortcut-transfer").click();
    await pick("to", "shielded");
    await expect(page.getByTestId("transfer-continue")).toBeDisabled();
    await expect.poll(focused).toBe("transfer-amount");
  });

  // MG: Add and Transfer name the cause when the vault's lock or a watch-only wallet holds the account.
  for (const [scenario, line] of [
    ["shielded-locked", "Unlock the wallet to sync Shielded, then try again."],
    ["shielded-mixing-only", "Unlock the wallet fully to sync Shielded, then try again."],
    ["shielded-watch-only", "Shielded isn't available in a watch-only wallet."],
  ])
    test(`Add and Transfer out of Shielded name the cause in ${scenario}`, async ({ page }) => {
      await open(page, scenario);
      for (const route of ["coreToShielded", "shieldedToCore"] as const) {
        await openTransfer(page, route);
        await expect(page.getByTestId("transfer-unavailable")).toHaveText(line);
        await page.keyboard.press("Escape");
        await expect(page.getByTestId("transfer-sheet")).toHaveCount(0);
      }
    });

  test("Home offers Transfer from its shortcut without duplicate pool cards", async ({ page }) => {
    await open(page, "funded");
    await expect(page.getByTestId("breakdown-shielded")).toContainText("1.25");
    await expect(page.getByTestId("breakdown-platform")).toContainText("0.40");
    for (const card of ["shielded-card", "platform-card"]) await expect(page.getByTestId(card)).toHaveCount(0);
    await openTransfer(page, "shieldedToCore");
    await expect(page.getByTestId("transfer-body")).toHaveAttribute("data-route", "shieldedToCore");
  });

  test("an amount typed on a route that then waits for the sync stays, and is quoted again once it can be", async ({ page }) => {
    const ready = (on: boolean) =>
      page.evaluate(
        `(() => { const f = window.__dwFixture; f.world.pending.shielded.ready = ${on}; f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "startup" } }); f.emit({ kind: "eventsOverflowed" }); })()`,
      );
    await open(page, "funded");
    await openTransfer(page, "coreToShielded");
    await page.getByTestId("transfer-amount").fill("0.001");
    await expect(page.getByTestId("transfer-fee")).toHaveText(/^Fee about /);
    expect(await callsOf(page, "shield_quote")).toBe(1);
    await ready(false);
    // The balance read before stays, marked; what it costs is not known until the sync is done.
    await expect(page.getByTestId("transfer-to")).toContainText("1.25 tDASH");
    await expect(page.getByTestId("transfer-to")).toContainText("Still updating");
    await expect(page.getByTestId("transfer-fee")).toHaveText("Shielded is still syncing. Try again when it finishes.");
    await ready(true);
    await expect(page.getByTestId("transfer-fee")).toHaveText(/^Fee about /);
    await expect(page.getByTestId("transfer-amount")).toHaveValue("0.001");
    await expect(page.getByTestId("transfer-continue")).toBeEnabled();
  });

  test("closing a Platform withdrawal lets it run once and reopening shows its progress", async ({ page }) => {
    await open(page, "funded");
    await hold(page, "platform_move_to_core");
    await openTransfer(page, "platformToCore");
    await page.getByTestId("transfer-continue").click();
    await authorize(page, page.getByTestId("platform-move-go"));
    const dialog = page.getByTestId("transfer-sheet");
    const close = dialog.getByRole("button", { name: "Close" });
    await expect(dialog.getByTestId("platform-move-progress")).toHaveCount(1);
    await expect(dialog.getByRole("button")).toHaveCount(2);
    await close.click();
    await expect(dialog).toHaveCount(0);

    await page.getByTestId("shortcut-transfer").click();
    await expect(dialog.getByTestId("transfer-body")).toHaveAttribute("data-route", "platformToCore");
    await expect(dialog.getByTestId("transfer-continue")).toHaveCount(0);
    await dialog.getByTestId("platform-move-details-toggle").click();
    await expect(dialog.getByTestId("platform-move-progress")).toBeVisible();
    expect(await callsOf(page, "platform_move_to_core")).toBe(1);
    await release(page);
    await expect(dialog.getByTestId("platform-move-outcome-title")).toHaveText("On its way");
    await expect(dialog.locator(".transfer-outcome-actions").getByRole("button")).toHaveText(["Done"]);
    expect(await callsOf(page, "platform_move_to_core")).toBe(1);
  });

  test("Max never skips the confirmation", async ({ page }) => {
    await open(page, "funded");
    await openTransfer(page, "shieldedToCore");
    await page.getByTestId("transfer-max").click();
    await expect(page.getByTestId("transfer-amount")).toHaveValue(/^1\.24724808$/);
    const grants = await page.evaluate(() => window.__dwFixture!.world.grants.length);
    await page.getByTestId("transfer-continue").click();
    await expect(page.getByTestId("shielded-quote")).toBeVisible();
    await expect(page.getByTestId("shielded-go")).toBeEnabled();
    expect(await page.evaluate(() => window.__dwFixture!.world.grants.length)).toBe(grants);
    expect(await callsOf(page, "unshield_to_core")).toBe(0);
  });

  test("an unseen result's Show on Home opens Transfer at that route's result", async ({ page }) => {
    await open(page, "funded");
    await hold(page, "platform_move_to_core");
    await openTransfer(page, "platformToCore");
    await page.getByTestId("transfer-continue").click();
    await authorize(page, page.getByTestId("platform-move-go"));
    // Closed while it runs: its result waits on the card.
    await page.keyboard.press("Escape");
    await expect(page.getByTestId("transfer-sheet")).toHaveCount(0);
    await release(page);
    await expect(page.getByTestId("platform-move-unseen")).toBeVisible();
    await page.getByTestId("platform-move-unseen-action").click();
    await expect(page.getByTestId("transfer-body")).toHaveAttribute("data-route", "platformToCore");
    await expect(page.getByTestId("platform-move-outcome-title")).toHaveText("On its way");
  });

  test("an unseen Shielded → Platform result holds the sheet's Finish and Pay from Shielded until it is seen", async ({ page }) => {
    await open(page, "home-pending-shield-ask");
    await hold(page, "unshield_to_platform");
    await openTransfer(page, "shieldedToPlatform");
    await page.getByTestId("transfer-amount").fill("0.5");
    await page.getByTestId("transfer-continue").click();
    await authorize(page, page.getByTestId("shielded-go"));
    await page.keyboard.press("Escape");
    await expect(page.getByTestId("transfer-sheet")).toHaveCount(0);
    await release(page);
    await expect(page.getByTestId("shielded-unseen")).toBeVisible();
    await page.getByTestId("breakdown-shielded").click();
    await armed(page.getByTestId("pending-finish"));
    await expect(page.getByTestId("pending-finish")).toBeDisabled();
    await expect(page.getByTestId("balance-info-sheet").locator(".dash-button-why")).toHaveText("Your Shielded move has an update.");
    await page.keyboard.press("Escape");
    await page.getByTestId("sidebar-pay").click();
    await page.getByTestId("pay-address").fill(SHIELDED_TO);
    await page.getByTestId("pay-amount").fill("0.1");
    await expect(page.getByTestId("pay-continue")).toBeDisabled();
    await expect(page.getByTestId("pay-problem")).toHaveText("Your last Shielded move has an update. Open it before you send from Shielded again.");
    await page.getByTestId("sidebar-home").click();
    await page.getByTestId("shielded-unseen-action").click();
    await expect(page.getByTestId("transfer-body")).toHaveAttribute("data-route", "shieldedToPlatform");
    await expect(page.getByTestId("shielded-outcome-title")).toHaveText("Unshielded");
    await page.getByTestId("shielded-done").click();
    // Seen: Finish and Pay from Shielded are offered again, and nothing ran in between.
    await page.getByTestId("breakdown-shielded").click();
    await expect(page.getByTestId("pending-finish")).toBeEnabled();
    await page.keyboard.press("Escape");
    expect(await callsOf(page, "resume_shield")).toBe(0);
    await page.getByTestId("sidebar-pay").click();
    await page.getByTestId("pay-address").fill(SHIELDED_TO);
    await page.getByTestId("pay-amount").fill("0.1");
    // The move's change is spendable once the background refresh has found it (the fixture's runs 8 s).
    await expect(page.getByTestId("pay-continue")).toBeEnabled({ timeout: 20_000 });
  });
});


test("Transfer lists CoinJoin as a separate source and reviews its move to Core", async ({ page }) => {
  await open(page, "coinjoin-move");
  await openTransfer(page, "shieldedToCore");
  await page.getByTestId("transfer-from").click();
  await expect(page.getByTestId("transfer-picker-core")).toContainText("30.19 tDASH");
  await expect(page.getByTestId("transfer-picker-mixed")).toContainText("0.20 tDASH");
  await expect(page.getByTestId("transfer-picker-mixed-moves")).toHaveText("Takes all 0.30 tDASH in CoinJoin, coins still mixing included. The fee comes out of it.");
  await page.getByTestId("transfer-picker-mixed").click();
  await expect(page.getByTestId("transfer-from")).toHaveAttribute("data-pool", "mixed");
  await page.getByTestId("transfer-continue").click();
  await expect(page.getByTestId("move-mixed-body")).toHaveAttribute("data-step", "confirm");
});

test("Transfer does not offer Mixing while CoinJoin is disabled", async ({ page }) => {
  await open(page, "funded");
  await page.getByTestId("shortcut-transfer").click();
  await page.getByTestId("transfer-body").waitFor();
  await page.getByTestId("transfer-to").click();
  await expect(page.getByTestId("transfer-picker-mixing")).toHaveCount(0);
  await expect(page.getByTestId("transfer-picker-shielded").or(page.getByTestId("transfer-picker-platform")).first()).toBeVisible();
  expect(await callsOf(page, "start_mixing")).toBe(0);
});

async function turnCoinJoinOff(page: Page) {
  await page.evaluate(async () => {
    const f = window.__dwFixture!;
    const w = window as unknown as { __TAURI_INTERNALS__: { invoke: (command: string, args: unknown) => Promise<unknown> } };
    await w.__TAURI_INTERNALS__.invoke("set_coinjoin_settings", { settings: { ...f.world.coinjoin.settings, enabled: false } });
    f.emit({ kind: "eventsOverflowed" });
  });
}

test("turning CoinJoin off while Transfer is on Mixing moves to Shielded", async ({ page }) => {
  await open(page, "coinjoin-enabled");
  await openTransfer(page, "coreToMixing");
  await expect(page.getByTestId("mix-amount-amount")).toBeVisible();
  await turnCoinJoinOff(page);
  await expect(page.getByTestId("transfer-body")).toHaveAttribute("data-route", "coreToShielded");
  await expect(page.getByTestId("transfer-sheet")).toBeVisible();
});

test("turning CoinJoin off after Transfer closes leaves Home up", async ({ page }) => {
  const errors = await open(page, "coinjoin-enabled");
  await openTransfer(page, "coreToMixing");
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("transfer-sheet")).toHaveCount(0);
  await turnCoinJoinOff(page);
  await expect(page.getByTestId("hero")).toBeVisible();
  await expect(page.getByTestId("transfer-sheet")).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("Transfer mixes an amount: Dash wallet to Mixing sets the default target to the amount and starts mixing", async ({ page }) => {
  const errors = await open(page, "coinjoin-enabled");
  expect(await page.evaluate(() => window.__dwFixture!.world.coinjoin.settings.targetAmountDash)).toBe(1000);
  await openTransfer(page, "coreToMixing");
  await expect(page.getByTestId("transfer-to")).toHaveAttribute("data-pool", "mixing");
  await page.getByTestId("transfer-from").click();
  await expect(page.getByTestId("transfer-picker-mixing")).toHaveCount(0);
  await page.getByTestId("transfer-from").click();
  await page.getByTestId("mix-amount-amount").fill("2");
  await expect(page.getByTestId("mix-amount-line")).toContainText("Mixes until 2.00 tDASH is fully mixed.");
  await page.getByTestId("mix-amount-start").click();
  // The wallet's first start explains CoinJoin first.
  await page.getByTestId("coinjoin-explainer-start").click();
  await expect(page.getByTestId("transfer-sheet")).toHaveCount(0);
  expect(await page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "start_mixing"))).toEqual(["start_mixing"]);
  expect(await page.evaluate(() => window.__dwFixture!.world.coinjoin.settings.targetAmountDash)).toBe(2);
  await expect(page.getByTestId("breakdown-mixing")).toBeVisible();
  // The next Transfer opens on a fresh form.
  await openTransfer(page, "coreToMixing");
  await expect(page.getByTestId("mix-amount-amount")).toHaveValue("");
  expect(errors).toEqual([]);
});

test("finishing a mixing start does not close a newly opened Shielded transfer", async ({ page }) => {
  await open(page, "coinjoin-enabled");
  await openTransfer(page, "coreToMixing");
  await page.getByTestId("mix-amount-amount").fill("2");
  const start = await page.evaluateHandle(() => window.__dwFixture!.hold("start_mixing"));
  await page.getByTestId("mix-amount-start").click();
  await page.getByTestId("coinjoin-explainer-start").click();
  await expect.poll(() => callsOf(page, "start_mixing")).toBe(1);
  const sheet = page.getByTestId("transfer-sheet");
  await sheet.getByRole("button", { name: "Close", exact: true }).click();
  await expect(sheet).toHaveCount(0);
  await expect(page.getByTestId("breakdown-mixing")).toBeVisible();

  const reads = await callsOf(page, "coinjoin_status");
  const refresh = await page.evaluateHandle(() => window.__dwFixture!.hold("coinjoin_status"));
  await start.evaluate((resume) => resume());
  await expect.poll(() => callsOf(page, "coinjoin_status")).toBeGreaterThan(reads);
  await openTransfer(page, "coreToShielded");
  const amount = page.getByTestId("transfer-amount");
  await amount.fill("0.5");
  await refresh.evaluate(async (resume) => {
    resume();
    await new Promise<void>((paint) => requestAnimationFrame(() => requestAnimationFrame(() => paint())));
  });
  await expect(amount).toHaveValue("0.5");
  expect(await callsOf(page, "start_mixing")).toBe(1);
});

test("Platform withdrawal keeps the reserve out of the network fee", async ({ page }) => {
  await open(page, "platform-move-reserve");
  await openTransfer(page, "platformToCore");
  // The form's line counts the reserve as the confirmation does, so it adds up to the 0.4 moved.
  await expect(page.getByTestId("transfer-fee")).toHaveText("Fee about 0.0001 tDASH · You receive about 0.3998 tDASH");
  await page.getByTestId("transfer-continue").click();

  const review = page.getByTestId("platform-move-quote");
  await expect(review.getByTestId("platform-move-quote-core-fee")).toHaveText("0.0000019 tDASH");
  await expect(review.getByTestId("platform-move-quote-fee")).toHaveText("0.0001 tDASH");
  await expect(review.getByTestId("platform-move-quote-duffs")).toHaveText("0.3998981 tDASH");
  await expect(review.getByTestId("platform-move-quote-total")).toHaveText("0.40 tDASH");
  await expect(review.locator("dt")).toHaveText(["From", "To", "Fees, about", "Platform fee, up to", "Network fee, about", "Total, up to"]);
  await expect(review.getByTestId("platform-move-quote-fees-total")).toHaveText("0.0001019 tDASH");
  await reconciles(review);
});

// The route's verb (the owner: "Shield, Unshield, Top Up", never "internal transfer"): the title and
// the confirm once the route is fixed, the words History names the move with.
const VERB = { coreToShielded: "Shield", coreToPlatform: "Top Up", shieldedToCore: "Unshield", shieldedToPlatform: "Unshield", platformToShielded: "Shield", platformToCore: "Withdraw" } as const;

for (const [route, quote, go, labels] of [
  ["coreToShielded", "shielded-quote", "shielded-go", ["From", "To", "Fees, up to", "Network fee, up to", "Platform pool fee", "Total, up to"]],
  ["coreToPlatform", "platform-fund-confirm", "platform-fund-go", ["From", "To", "Fees, up to", "Network fee, up to", "Platform fee, up to", "Total, up to"]],
  ["shieldedToCore", "shielded-quote", "shielded-go", ["From", "To", "Fees, about", "Platform fee", "Network fee, about", "Total"]],
  ["shieldedToPlatform", "shielded-quote", "shielded-go", ["From", "To", "Platform fee", "Total"]],
  ["platformToShielded", "platform-shield-quote", "platform-shield-go", ["From", "To", "Platform fee, up to", "Total, up to"]],
  ["platformToCore", "platform-move-quote", "platform-move-go", ["From", "To", "Fees, about", "Platform fee, about", "Network fee, about", "Total, up to"]],
] as const) {
  for (const max of route === "platformToCore" ? [false] : [false, true]) {
    test(`${route}${max ? " Max" : ""} confirm: one headline, one fees line, and Total less the fees is what arrives`, async ({ page }) => {
      await open(page, "funded");
      await openTransfer(page, route);
      if (max) await page.getByTestId("transfer-max").click();
      else if (route !== "platformToCore") await page.getByTestId("transfer-amount").fill(route === "platformToShielded" ? "0.1" : "0.5");
      await expect(page.getByTestId("transfer-continue")).toBeEnabled();
      await expect(page.locator("#transfer-sheet-title")).toHaveText("Transfer");
      await page.getByTestId("transfer-continue").click();
      await expect(page.getByTestId(go)).toBeEnabled();
      await expect(page.locator("#transfer-sheet-title")).toHaveText(VERB[route]);
      await expect(page.getByTestId(go)).toHaveText(VERB[route]);

      const review = page.getByTestId(quote);
      // A Core Max's grant is exactly its debit: its Total is exact, no limit.
      const shown = max && (route === "coreToShielded" || route === "coreToPlatform") ? labels.map((l) => (l === "Total, up to" ? "Total" : l)) : [...labels];
      await expect(review.locator("dt")).toHaveText(shown);
      await reconciles(review);
    });
  }
}

for (const [route, quote, go, prefix, done] of [
  ["coreToShielded", "shielded-quote", "shielded-go", "shielded", "shielded-done"],
  ["coreToPlatform", "platform-fund-confirm", "platform-fund-go", "platform-fund", "platform-fund-done"],
  ["platformToShielded", "platform-shield-quote", "platform-shield-go", "platform-shield", "platform-shield-done"],
] as const) {
  test(`${route} done: one headline, the fees the confirm showed under Details, and Done alone`, async ({ page }) => {
    await open(page, "funded");
    await openTransfer(page, route);
    await page.getByTestId("transfer-amount").fill(route === "platformToShielded" ? "0.1" : "0.5");
    await page.getByTestId("transfer-continue").click();
    await expect(page.getByTestId(go)).toBeEnabled();
    const confirmed = await page.getByTestId(quote).locator(".review-summary-fees dd bdi").first().textContent();
    await authorize(page, page.getByTestId(go));
    await expect(page.getByTestId(`${prefix}-outcome-title`)).toBeVisible();
    await expect(page.locator(".transfer-outcome-title")).toHaveCount(1);
    // The result is its mark, its words and Done: the fees are under Details, as the confirm showed them.
    const line = page.getByTestId(`${prefix}-outcome-fee-line`);
    await expect(line).toBeHidden();
    await page.getByTestId(`${prefix}-details-toggle`).click();
    await expect(line).toBeVisible();
    expect(await line.locator("dd").last().textContent()).toBe(confirmed);
    const actions = page.locator(".transfer-outcome-actions button");
    await expect(actions).toHaveCount(1);
    await expect(actions).toHaveText("Done");
    await expect(page.getByTestId(done)).toBeVisible();
    await expect(page.getByRole("button", { name: /another/i })).toHaveCount(0);
  });
}

for (const [route, quote, go, prefix, done] of [
  ["coreToShielded", "shielded-quote", "shielded-go", "shielded", "shielded-done"],
  ["coreToPlatform", "platform-fund-confirm", "platform-fund-go", "platform-fund", "platform-fund-done"],
] as const) {
  test(`${route}: the fee breakdown and the done Details open over the rows, and the dialogs keep still`, async ({ page }) => {
    await open(page, "funded");
    await openTransfer(page, route);
    await page.getByTestId("transfer-amount").fill("0.5");
    await page.getByTestId("transfer-continue").click();
    await expect(page.getByTestId(go)).toBeEnabled();
    await breakdownInPlace(page, quote, page.getByTestId(go));
    await expect(page.getByTestId(quote)).toBeVisible();

    await authorize(page, page.getByTestId(go));
    await expect(page.getByTestId(`${prefix}-outcome-title`)).toBeVisible();
    await expect(page.getByTestId(done)).toBeVisible();
    // The done dialog's fees are under Details, which opens over the rows above it.
    const toggle = page.getByTestId(`${prefix}-details-toggle`);
    const boxes = async () => [await toggle.boundingBox(), await page.getByTestId(done).boundingBox()];
    const before = await boxes();
    await toggle.click();
    await expect(page.getByTestId(`${prefix}-outcome-fee-line`)).toBeVisible();
    expect(await boxes()).toEqual(before);
    await expect(page.getByTestId(`${prefix}-outcome-title`)).toBeVisible();
  });
}

test("the reported Dash wallet → Shielded Max confirm has no Amount beside its Total, and its figures add up", async ({ page }) => {
  // rc.29 showed Amount 0.77052135 beside Total 0.77053179 while saying the fees came out of the amount.
  await open(page, "funded");
  await openTransfer(page, "coreToShielded");
  await page.getByTestId("transfer-max").click();
  await page.getByTestId("transfer-continue").click();
  const review = page.getByTestId("shielded-quote");
  await expect(page.getByTestId("shielded-go")).toBeEnabled();
  await expect(review.locator("dt").filter({ hasText: /^Amount$/ })).toHaveCount(0);
  await expect(page.getByTestId("core-max-confirm").locator("p").filter({ hasText: /fee/i })).toHaveCount(0);
  await reconciles(review);
});

test("a second click that lands as the review comes up does not confirm it (QT-059)", async ({ page }) => {
  await open(page, "funded");
  await openTransfer(page, "coreToShielded");
  await page.getByTestId("transfer-amount").fill("0.01");
  const after = await pressAsItShows(page, "shielded-go", () => page.getByTestId("transfer-continue").click(), (go) => go.click({ force: true }));
  expect(after).toBeLessThan(600);
  const go = page.getByTestId("shielded-go");
  await armed(go);
  await expect(page.getByTestId("grant-sheet")).toHaveCount(0);
  await expect(page.getByTestId("shielded-body")).toHaveAttribute("data-step", "confirm");
  await go.click();
  await expect(page.getByTestId("transfer-sheet").getByTestId("grant-sheet")).toBeVisible();
});
