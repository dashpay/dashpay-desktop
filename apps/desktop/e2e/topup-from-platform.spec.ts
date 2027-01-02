import { expect, test, type Page } from "@playwright/test";
import { FIXTURE_PASSPHRASE } from "../src/fixture/scenarios";
import { seriousAxeViolations } from "./axe";
import { authorize, fixtureUrl, fontsReady, openTransfer, FUNCTIONAL_THEMES, trackPageErrors, type Theme } from "./helpers";

/** Back on the form of a move of everything whose figures changed before it was signed. */
const MOVE_CHANGED = "Your balance or the fee changed. Nothing was sent. Check the new figures, then continue.";

// C-routes D-C3 (C3-8): the top-up sheet's "Pay with" on the fixture backend. Dash wallet is
// chosen every time; Platform pays from the wallet's Platform addresses with Max, its confirm
// copy and outcomes, a held top-up offering "Move to Dash wallet"; Shielded is listed and not
// offered yet. `DW_SHOTS_DIR` also writes each state's screenshot for the pull request.

// Each walk runs two or three axe scans, which take WebKit most of the default budget.
test.describe.configure({ timeout: 60_000 });

const sheet = (page: Page) => page.getByTestId("topup-body");
const shots = process.env.DW_SHOTS_DIR;

test("a Core top-up shows the InstantSend funds that can fund it", async ({ page }) => {
  await openTopUp(page, "light");
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    const wallet = f.world.wallets[0];
    wallet.coins = wallet.coins.slice(0, 2).map((coin, i) => ({
      ...coin,
      amount: i === 0 ? 45_678_912 : 12_345_678,
      blockHeight: null,
      chainLocked: false,
      confirmations: 0,
      instantLocked: i === 0,
      isChange: i === 1,
      spendable: true,
    }));
    const balances = { ...wallet.summary.balances!, confirmed: 58_024_590 };
    wallet.summary = { ...wallet.summary, balances };
    f.emit({ kind: "balances", network: "testnet", walletId: wallet.summary.walletId, balances });
  });
  await expect(page.getByTestId("topup-source-core")).toContainText("0.4567");
});

async function openTopUp(page: Page, theme: Theme, nextTopUp?: "held" | "pending" | "failed", sendsActive = true) {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl("dashpay-registered", theme));
  await page.getByTestId("toolbar").waitFor();
  if (nextTopUp) await page.evaluate((n) => void (window.__dwFixture!.world.pending.platform!.nextTopUp = n), nextTopUp);
  if (!sendsActive)
    await page.evaluate(() => {
      const f = window.__dwFixture!;
      (f.world.pending.platform! as { sendsActive?: boolean }).sendsActive = false;
      f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "platformAddresses" } } as never);
    });
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "profile" }));
  await expect(page.getByTestId("page-profile")).toBeVisible();
  await page.getByTestId("profile-top-up").click();
  await expect(sheet(page)).toHaveAttribute("data-step", "amount");
  return errors;
}

async function shot(page: Page, theme: Theme, state: string) {
  if (!shots) return;
  await fontsReady(page);
  await page.getByTestId("topup-sheet").screenshot({ path: `${shots}/${process.env.DW_SHOTS_TAG ?? "after"}-${theme}-${state}.png` });
}

async function moveShot(page: Page, theme: Theme, state: string) {
  if (!shots) return;
  await fontsReady(page);
  await page.getByTestId("transfer-sheet").screenshot({ path: `${shots}/${process.env.DW_SHOTS_TAG ?? "after"}-${theme}-${state}.png` });
}

/** A top-up from Platform held, its outcome open with Move to Dash wallet. */
async function heldTopUp(page: Page, theme: Theme) {
  const errors = await openTopUp(page, theme, "held");
  await page.getByTestId("topup-source-platform").click();
  await page.getByTestId("topup-next").click();
  await authorize(page, page.getByTestId("topup-pay"));
  await expect(page.getByTestId("topup-move-to-core")).toBeVisible();
  return errors;
}

/** Home's transfer at Platform → Dash wallet's confirmation, its quote read. */
async function moveConfirm(page: Page) {
  await expect(page.getByTestId("transfer-sheet")).toBeVisible();
  await page.getByTestId("transfer-continue").click();
  await expect(page.getByTestId("platform-move-quote")).toBeVisible();
}

/** The held top-up lands: it is done and has taken its inputs. */
const topUpLands = (page: Page) =>
  page.evaluate(() => {
    const p = window.__dwFixture!.world.pending.platform!;
    const held = p.activity.find((a) => a.kind === "toIdentity" && a.mayLand)!;
    const inputs = p.heldInputs?.[held.id] ?? [];
    p.activity = p.activity.map((a) => (a.id === held.id ? { ...a, state: "done" as const, mayLand: false } : a));
    p.addresses = p.addresses.filter((a) => !inputs.includes(a.address));
  });

for (const theme of FUNCTIONAL_THEMES) {
  test(`Pay with: Platform is not offered on a network without address funds transitions yet (${theme})`, async ({ page }) => {
    const errors = await openTopUp(page, theme, undefined, false);
    await expect(page.getByTestId("topup-source-platform")).toContainText("Not available on this network yet.");
    await expect(page.getByTestId("topup-source-platform").locator("input")).toBeDisabled();
    await expect(page.getByTestId("topup-source-core").locator("input")).toBeChecked();
    await shot(page, theme, "pay-with-platform-not-on-network");
    expect(await seriousAxeViolations(page)).toEqual([]);
    expect(errors).toEqual([]);
  });

  test(`Pay with: Dash wallet by default, Platform with Max, Shielded offered on testnet (${theme})`, async ({ page }) => {
    const errors = await openTopUp(page, theme);
    await expect(page.getByTestId("topup-source-core").locator("input")).toBeChecked();
    await expect(page.getByTestId("topup-source-shielded").locator("input")).not.toBeDisabled();
    await expect(page.getByTestId("topup-source-shielded")).toContainText("Shielded");
    await expect(page.getByTestId("topup-max")).toHaveCount(0);
    await shot(page, theme, "pay-with-dash-wallet");
    expect(await seriousAxeViolations(page)).toEqual([]);

    await page.getByTestId("topup-source-platform").click();
    await page.getByTestId("topup-max").click();
    await shot(page, theme, "pay-with-platform-max");
    await page.getByTestId("topup-preset-5000000").click();
    await page.getByTestId("topup-next").click();
    await expect(page.getByTestId("topup-quote")).toContainText("Platform fee, up to");
    await expect(page.getByTestId("topup-quote")).toContainText("Total, up to");
    await expect(page.getByTestId("topup-platform-message")).toContainText("Top up @alice with 0.05");
    await shot(page, theme, "platform-confirm");
    expect(await seriousAxeViolations(page)).toEqual([]);

    await authorize(page, page.getByTestId("topup-pay"));
    await expect(sheet(page)).toHaveAttribute("data-outcome", "done");
    await expect(page.getByTestId("topup-outcome-title")).toHaveText("Funds added");
    await shot(page, theme, "platform-done");
    await page.getByTestId("topup-done").click();

    // Reopened: Dash wallet again.
    await page.getByTestId("profile-top-up").click();
    await expect(page.getByTestId("topup-source-core").locator("input")).toBeChecked();
    expect(errors).toEqual([]);
  });

  test(`a held top-up from Platform offers Move to Dash wallet and holds the source (${theme})`, async ({ page }) => {
    const errors = await openTopUp(page, theme, "held");
    await page.getByTestId("topup-source-platform").click();
    await page.getByTestId("topup-next").click();
    await expect(page.getByTestId("topup-quote")).toBeVisible();
    await authorize(page, page.getByTestId("topup-pay"));
    await expect(page.getByTestId("topup-outcome-title")).toHaveText("The funds were not added yet");
    await expect(page.getByTestId("topup-outcome-text")).toContainText("move this Dash to your Dash wallet");
    await expect(page.getByTestId("topup-move-to-core")).toBeVisible();
    await shot(page, theme, "platform-held");
    expect(await seriousAxeViolations(page)).toEqual([]);

    // Move to Dash wallet: Home's transfer, at the move to the Dash wallet.
    await page.getByTestId("topup-move-to-core").click();
    await expect(page.getByTestId("page-home")).toBeVisible();
    await expect(page.getByTestId("transfer-sheet")).toBeVisible();
    await page.keyboard.press("Escape");

    // Until it settles the Platform source says why it can't pay.
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "profile" }));
    await page.getByTestId("profile-top-up").click();
    await expect(page.getByTestId("topup-source-platform")).toContainText("This top-up may still go through");
    await expect(page.getByTestId("topup-source-platform").locator("input")).toBeDisabled();
    await expect(page.getByTestId("topup-source-move-to-core")).toBeVisible();
    await shot(page, theme, "pay-with-platform-held");
    expect(await seriousAxeViolations(page)).toEqual([]);
    await page.getByTestId("topup-source-move-to-core").click();
    await expect(page.getByTestId("transfer-sheet")).toBeVisible();
    expect(errors).toEqual([]);
  });

  test(`a top-up whose fee input changed since Confirm adds nothing and offers Back (${theme})`, async ({ page }) => {
    const errors = await openTopUp(page, theme);
    await page.getByTestId("topup-source-platform").click();
    await page.getByTestId("topup-preset-5000000").click();
    await page.getByTestId("topup-next").click();
    await expect(page.getByTestId("topup-quote")).toBeVisible();
    // An address before the quote's input 0 is funded since: the plan's fee input moves.
    await page.evaluate(() => {
      const p = window.__dwFixture!.world.pending.platform!;
      p.addresses = [...p.addresses, { address: "tdash1" + "0".repeat(56), credits: "20000000000" }];
    });
    await authorize(page, page.getByTestId("topup-pay"));
    await expect(page.getByTestId("topup-refusal")).toHaveText("What you can pay from Platform changed. Review it again.");
    await shot(page, theme, "platform-fee-input-changed");
    expect(await seriousAxeViolations(page)).toEqual([]);
    await page.getByTestId("topup-refused-back").click();
    await expect(sheet(page)).toHaveAttribute("data-step", "amount");
    await page.getByTestId("topup-next").click();
    await authorize(page, page.getByTestId("topup-pay"));
    await expect(page.getByTestId("topup-outcome-title")).toHaveText("Funds added");
    expect(errors).toEqual([]);
  });

  test(`Max from Platform pays the amount Confirm showed (${theme})`, async ({ page }) => {
    const errors = await openTopUp(page, theme);
    await page.getByTestId("topup-source-platform").click();
    await page.getByTestId("topup-max").click();
    await page.getByTestId("topup-next").click();
    await expect(page.getByTestId("topup-quote")).toBeVisible();
    await authorize(page, page.getByTestId("topup-pay"));
    await expect(sheet(page)).toHaveAttribute("data-outcome", "done");
    await expect(page.getByTestId("topup-outcome-title")).toHaveText("Funds added");
    expect(errors).toEqual([]);
  });

  test(`in discreet mode Max from Platform shows what it approves on Confirm (${theme})`, async ({ page }) => {
    const errors = await openTopUp(page, theme);
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "toggleDiscreet" }));
    await page.getByTestId("topup-source-platform").click();
    await page.getByTestId("topup-max").click();
    await page.getByTestId("topup-next").click();
    await expect(page.getByTestId("topup-quote")).toBeVisible();
    await shot(page, theme, "platform-confirm-max-discreet");
    const amountRow = page.getByTestId("topup-quote").locator(".detail-row").first().locator(".detail-value");
    await expect(amountRow).toHaveText(/^\d[\d.]* tDASH$/);
    const amount = (await amountRow.innerText()).trim();
    await expect(page.getByTestId("topup-quote")).toHaveAttribute("data-step-summary", `Top Up ${amount}`);
    await expect(page.getByTestId("topup-platform-message")).toContainText(`with ${amount} from Platform?`);
    await expect(sheet(page)).not.toContainText("#.##");
    expect(errors).toEqual([]);
  });

  test(`a failed top-up from Platform says nothing left, and History shows the top-up row (${theme})`, async ({ page }) => {
    const errors = await openTopUp(page, theme, "failed");
    await page.getByTestId("topup-source-platform").click();
    await page.getByTestId("topup-next").click();
    await authorize(page, page.getByTestId("topup-pay"));
    await expect(page.getByTestId("topup-outcome-text")).toHaveText("Nothing left your Platform addresses.");
    await expect(page.getByTestId("topup-move-to-core")).toHaveCount(0);
    await shot(page, theme, "platform-failed");
    await page.getByTestId("topup-done").click();
    await page.getByTestId("profile-top-up").click();
    await page.getByTestId("topup-source-platform").click();
    await page.getByTestId("topup-next").click();
    await authorize(page, page.getByTestId("topup-pay"));
    await expect(sheet(page)).toHaveAttribute("data-outcome", "done");
    await page.getByTestId("topup-done").click();
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "activity" }));
    const row = page.locator('[data-txid^="platform:toIdentity:"]', { hasText: "Top Up" }).first();
    await expect(row).toBeVisible();
    if (shots) {
      await fontsReady(page);
      await row.screenshot({ path: `${shots}/${process.env.DW_SHOTS_TAG ?? "after"}-${theme}-history-top-up-row.png` });
    }
    expect(errors).toEqual([]);
  });

  test(`a pending top-up from Platform says it may still go through (${theme})`, async ({ page }) => {
    const errors = await openTopUp(page, theme, "pending");
    await page.getByTestId("topup-source-platform").click();
    await page.getByTestId("topup-next").click();
    await authorize(page, page.getByTestId("topup-pay"));
    await expect(page.getByTestId("topup-outcome-title")).toHaveText("Top-up sent");
    await expect(page.getByTestId("topup-move-to-core")).toHaveCount(0);
    await shot(page, theme, "platform-pending");
    expect(errors).toEqual([]);
  });

  test(`the exit of a held top-up that landed since its quote is refused, from the top-up sheet (${theme})`, async ({ page }) => {
    const errors = await heldTopUp(page, theme);
    await page.getByTestId("topup-move-to-core").click();
    await moveConfirm(page);
    await topUpLands(page);
    await authorize(page, page.getByTestId("platform-move-go"));
    await expect(page.getByTestId("transfer-changed")).toHaveText(MOVE_CHANGED);
    expect(await page.evaluate(() => window.__dwFixture!.world.pending.platform!.activity.some((a) => a.kind === "moveToCore"))).toBe(false);
    await moveShot(page, theme, "exit-quote-changed");
    expect(await seriousAxeViolations(page)).toEqual([]);
    // Continue: a new quote, no longer the exit of anything, for an approval of its own.
    await moveConfirm(page);
    await expect(page.getByTestId("platform-move-go")).toBeEnabled();
    expect(errors).toEqual([]);
  });

  test(`the exit of a held top-up that landed since its quote is refused, from Home (${theme})`, async ({ page }) => {
    const errors = await heldTopUp(page, theme);
    await page.getByTestId("topup-done").click();
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "home" }));
    await openTransfer(page, "platformToCore");
    await moveConfirm(page);
    await topUpLands(page);
    await authorize(page, page.getByTestId("platform-move-go"));
    await expect(page.getByTestId("transfer-changed")).toHaveText(MOVE_CHANGED);
    expect(errors).toEqual([]);
  });

  test(`an exit's outcome shows the amount its Confirm showed, which it moved (${theme})`, async ({ page }) => {
    const errors = await heldTopUp(page, theme);
    await page.getByTestId("topup-move-to-core").click();
    await moveConfirm(page);
    const quoted = await page.getByTestId("platform-move-quote-duffs").innerText();
    await authorize(page, page.getByTestId("platform-move-go"));
    await expect(page.getByTestId("platform-move-outcome-title")).toHaveText("On its way");
    await expect(page.getByTestId("platform-move-outcome-text")).toContainText("will arrive in your Dash wallet");
    expect(await page.getByTestId("platform-move-outcome-text").innerText()).toContain(quoted);
    expect(errors).toEqual([]);
  });

  test(`an exit whose inputs no longer carry its amount moves nothing (${theme})`, async ({ page }) => {
    const errors = await heldTopUp(page, theme);
    await page.getByTestId("topup-move-to-core").click();
    await moveConfirm(page);
    // The held input holds less at submit than the quote read.
    await page.evaluate(() => {
      const p = window.__dwFixture!.world.pending.platform!;
      const held = p.activity.find((a) => a.kind === "toIdentity" && a.mayLand)!;
      const inputs = p.heldInputs?.[held.id] ?? [];
      p.addresses = p.addresses.map((a) => (inputs.includes(a.address) ? { ...a, credits: String(BigInt(a.credits) / 2n) } : a));
    });
    await authorize(page, page.getByTestId("platform-move-go"));
    await expect(page.getByTestId("transfer-changed")).toHaveText(MOVE_CHANGED);
    expect(errors).toEqual([]);
  });

  test(`a pending exit changes to failed in Activity once it can no longer land (${theme})`, async ({ page }) => {
    const errors = await heldTopUp(page, theme);
    await page.evaluate(() => void (window.__dwFixture!.world.pending.platform!.nextMove = "pending"));
    await page.getByTestId("topup-move-to-core").click();
    await moveConfirm(page);
    await authorize(page, page.getByTestId("platform-move-go"));
    await expect(page.locator(".toast")).toHaveText("Sending…");
    await expect(page.getByTestId("transfer-sheet")).toHaveCount(0);
    await page.getByTestId("sidebar-activity").click();
    const row = page.locator('[data-txid^="platform:moveToCore:"]').first();
    await expect(row).toContainText("Sending…");
    // Activity proves the top-up executed in the exit's place.
    await page.evaluate(() => {
      const f = window.__dwFixture!;
      const p = f.world.pending.platform!;
      p.activity = p.activity.map((a) =>
        a.kind === "moveToCore" && a.state === "pending" ? { ...a, state: "failed" as const, mayLand: false } : a.kind === "toIdentity" && a.mayLand ? { ...a, state: "done" as const, mayLand: false } : a,
      );
      f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "platformAddresses" } } as never);
    });
    await expect(row).toContainText("Not accepted");
    await expect(row).not.toContainText("Sending…");
    expect(errors).toEqual([]);
  });

  test(`the exit of a held top-up that executed in its place finds its credits used (${theme})`, async ({ page }) => {
    const errors = await heldTopUp(page, theme);
    await page.evaluate(() => void (window.__dwFixture!.world.pending.platform!.nextMove = "lost"));
    await page.getByTestId("topup-move-to-core").click();
    await moveConfirm(page);
    await authorize(page, page.getByTestId("platform-move-go"));
    await expect(page.getByTestId("platform-move-outcome-title")).toHaveText("The move did not go through");
    await expect(page.getByTestId("platform-move-outcome-text")).toHaveText("Another payment or move from Platform went first, maybe from another device with the same recovery phrase. Anything still on Platform can be moved again.");
    const failed = page.getByTestId("platform-move-progress").locator('[data-state="failed"]');
    await expect(failed).toHaveAttribute("data-stage", "confirmPlatformWithdrawal");
    await expect(failed.getByRole("alert")).toBeVisible();
    await moveShot(page, theme, "exit-lost");
    expect(await seriousAxeViolations(page)).toEqual([]);
    expect(errors).toEqual([]);
  });
}

for (const theme of FUNCTIONAL_THEMES) {
  test(`from Shielded with no Platform balance: both steps go through, a second try pays from Platform (${theme})`, async ({ page }) => {
    const errors = await openTopUp(page, theme);
    await emptyPlatform(page);
    await page.getByTestId("topup-source-shielded").click();
    await page.getByTestId("topup-other").click();
    await page.getByTestId("topup-other-field").fill("0.005");
    await expect(page.getByTestId("topup-amount-problem")).toContainText("0.01");
    await expect(page.getByTestId("topup-next")).toBeDisabled();
    await shot(page, theme, "shielded-minimum");
    await page.getByTestId("topup-other-field").fill("0.01");
    await page.getByTestId("topup-next").click();
    await expect(page.getByTestId("topup-shielded-message")).toContainText("Move 0.01");
    await shot(page, theme, "shielded-confirm");
    await authorize(page, page.getByTestId("topup-pay"));
    await expect(page.getByTestId("topup-platform-message")).toBeVisible();
    await expect(sheet(page)).toHaveAttribute("data-phase", "platformTopUp");
    await shot(page, theme, "shielded-step-2");
    await page.getByTestId("topup-back").click();
    await expect(page.getByTestId("topup-source-platform").locator("input")).toBeChecked();
    await page.getByTestId("topup-next").click();
    await authorize(page, page.getByTestId("topup-pay"));
    await expect(page.getByTestId("topup-outcome-title")).toHaveText("Funds added");
    expect(await seriousAxeViolations(page)).toEqual([]);
    expect(errors).toEqual([]);
  });
}

/** The wallet's Platform balance read as empty. */
const emptyPlatform = (page: Page) =>
  page.evaluate(() => {
    const f = window.__dwFixture!;
    f.world.pending.platform!.addresses = [];
    f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "platformAddresses" } } as never);
  });

/** The moves out of Shielded this wallet made for a top-up. */
const topUpMoves = (page: Page) => page.evaluate(() => window.__dwFixture!.world.pending.platform!.activity.filter((a) => a.kind === "fromShielded" && a.topUp).length);

/** The pending move out of Shielded settles: its row says so, and `done` credits its address. */
const settleMove = (page: Page, state: "done" | "failed") =>
  page.evaluate((state) => {
    const f = window.__dwFixture!;
    const p = f.world.pending.platform!;
    const move = p.activity.find((a) => a.kind === "fromShielded")!;
    p.activity = p.activity.map((a) => (a.id === move.id ? { ...a, state, mayLand: false } : a));
    if (state === "done") p.addresses = [{ address: move.address!, credits: move.credits }];
    f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "platformAddresses" } } as never);
  }, state);

async function moveFromShielded(page: Page) {
  await page.getByTestId("topup-source-shielded").click();
  await page.getByTestId("topup-next").click();
  await expect(page.getByTestId("topup-shielded-message")).toBeVisible();
  await authorize(page, page.getByTestId("topup-pay"));
}

for (const theme of FUNCTIONAL_THEMES) {
  test(`a restart between the steps of a top-up from Shielded opens it at the second step (${theme})`, async ({ page }) => {
    await openTopUp(page, theme);
    await emptyPlatform(page);
    await moveFromShielded(page);
    await expect(page.getByTestId("topup-platform-message")).toBeVisible();
    await page.evaluate(() => window.__dwFixture!.relaunch());
    await page.getByTestId("lock-field").fill(FIXTURE_PASSPHRASE);
    await page.keyboard.press("Enter");
    await expect(page.getByTestId("lock-screen")).toHaveCount(0);
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "profile" }));
    await page.getByTestId("profile-top-up").click();
    await expect(page.getByTestId("topup-platform-message")).toContainText("Top up @alice with 0.05");
    await expect(sheet(page)).toHaveAttribute("data-phase", "platformTopUp");
    await shot(page, theme, "resumed");
    await authorize(page, page.getByTestId("topup-pay"));
    await expect(page.getByTestId("topup-outcome-title")).toHaveText("Funds added");
    expect(await topUpMoves(page)).toBe(1);
    // Done with: the next one starts at the amount.
    await page.getByTestId("topup-done").click();
    await page.getByTestId("profile-top-up").click();
    await expect(sheet(page)).toHaveAttribute("data-step", "amount");
  });

  test(`a move from Shielded that can never land is refused, and Shielded is offered again (${theme})`, async ({ page }) => {
    await openTopUp(page, theme);
    await emptyPlatform(page);
    await page.evaluate(() => void (window.__dwFixture!.world.pending.shielded!.next = "unknown"));
    await moveFromShielded(page);
    await expect(page.getByTestId("topup-moving")).toBeVisible();
    await settleMove(page, "failed");
    await expect(page.getByTestId("topup-refusal")).toBeVisible();
    await page.getByTestId("topup-close").click();
    await page.getByTestId("profile-top-up").click();
    await expect(sheet(page)).toHaveAttribute("data-step", "amount");
    await expect(page.getByTestId("topup-source-shielded").locator("input")).toBeEnabled();
  });

  test(`a move from Shielded still on its way is said, and Back offers no second one (${theme})`, async ({ page }) => {
    const errors = await openTopUp(page, theme);
    await emptyPlatform(page);
    await page.evaluate(() => void (window.__dwFixture!.world.pending.shielded!.next = "unknown"));
    await moveFromShielded(page);
    await expect(page.getByTestId("topup-moving")).toContainText("Moving to Platform");
    await expect(page.getByTestId("topup-quote-error")).toHaveCount(0);
    await expect(page.getByTestId("topup-pay")).toBeDisabled();
    expect(await seriousAxeViolations(page)).toEqual([]);
    await shot(page, theme, "moving");
    await page.getByTestId("topup-back").click();
    await expect(page.getByTestId("topup-source-shielded")).toContainText("Moving funds from Shielded.");
    await expect(page.getByTestId("topup-source-shielded").locator("input")).toBeDisabled();
    await expect(page.getByTestId("topup-next")).toBeDisabled();
    await shot(page, theme, "moving-back");
    await page.getByTestId("topup-cancel").click();
    // It arrives: the sheet opened again goes on with it.
    await settleMove(page, "done");
    await page.getByTestId("profile-top-up").click();
    await expect(page.getByTestId("topup-platform-message")).toContainText("Top up @alice with 0.05");
    await authorize(page, page.getByTestId("topup-pay"));
    await expect(page.getByTestId("topup-outcome-title")).toHaveText("Funds added");
    expect(await topUpMoves(page)).toBe(1);
    // The next one is a move of its own.
    await page.evaluate(() => void (window.__dwFixture!.world.pending.shielded!.next = "done"));
    await page.getByTestId("topup-done").click();
    await page.getByTestId("profile-top-up").click();
    await expect(sheet(page)).toHaveAttribute("data-step", "amount");
    await moveFromShielded(page);
    await expect(page.getByTestId("topup-platform-message")).toBeVisible();
    expect(await topUpMoves(page)).toBe(2);
    expect(errors).toEqual([]);
  });
}
