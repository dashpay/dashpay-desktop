import { expect, type Locator, type Page } from "@playwright/test";
import type { MoveStage } from "../src/api/generated/types";
import { armed, authorize, openTransfer, transferSourceNotOffered, type TransferRoute } from "./helpers";

// Transfer's states (POLISH 25) on the fixture backend: each route × idle, unavailable, insufficient,
// Max, confirm, in progress, done, failed and its pending lock or answer, and the sheet's own rows.
// transfer.spec.ts runs each with its checks; a state ends where its screenshot is taken.

/** Nothing that chooses Transfer's first route answers, not even whether Shielded is there. */
export const UNREAD_BALANCES = "&hold=shielded_status&hold=shielded_sync_info&hold=platform_addresses";

/** Opens Transfer before its balances are read and keeps it on the loading line: the 2 s after which it opens without
 * them never end. */
export async function openLoading(page: Page) {
  await page.evaluate(() => {
    const set = window.setTimeout.bind(window);
    window.setTimeout = ((run: TimerHandler, ms?: number, ...rest: unknown[]) => set(run, ms === 2_000 ? 2 ** 30 : ms, ...rest)) as typeof window.setTimeout;
  });
  await page.getByTestId("shortcut-transfer").click();
  await expect(page.getByTestId("transfer-loading")).toBeVisible();
}

export interface TransferState {
  /** `<route>-<state>`: the screenshot's name without the theme. */
  id: string;
  scenario: string;
  /** More URL options (`&hold=…`, `&fail=…`). */
  extra?: string;
  go: (page: Page) => Promise<void>;
}

const SYNCING = "Shielded is still syncing. Try again when it finishes.";
/** Dash wallet → Platform reads its quote only on Continue (and Max): its fee line while typing. */
export const FEE_ON_NEXT_STEP = "Fee shown on the next step";
const FEE = /^Fee (?:about|up to) .* · You receive about /;

/** The fixture's calls of `command` so far. */
export const callsOf = (page: Page, command: string) => page.evaluate((c) => window.__dwFixture!.calls.filter((x) => x === c).length, command);

/** The purpose of the last grant issued. */
export const lastGrant = (page: Page) => page.evaluate(() => window.__dwFixture!.world.grants.at(-1)?.grant.purpose ?? null);

/** Holds the next call of `command`; `release(page)` lets it answer. */
export async function hold(page: Page, command: string, atMoveStage?: MoveStage) {
  await page.evaluate(({ c, stage }) => void ((window as unknown as { __release: () => void }).__release = window.__dwFixture!.hold(c as never, stage)), { c: command, stage: atMoveStage });
}
export const release = (page: Page) => page.evaluate(() => (window as unknown as { __release: () => void }).__release());

const view = (page: Page, route: string, v: "form" | "steps") => expect(page.getByTestId("transfer-body")).toHaveAttribute("data-view", v).then(() => expect(page.getByTestId("transfer-body")).toHaveAttribute("data-route", route));

/** The route's form with `amount` typed and its fee read. */
async function typed(page: Page, route: Exclude<TransferRoute, "coreToMixing">, amount: string) {
  await openTransfer(page, route);
  await page.getByTestId("transfer-amount").fill(amount);
  await expect(page.getByTestId("transfer-fee")).not.toHaveText(/^$|Working out the fee/);
}

/** Through Continue to the route's own confirmation. */
async function confirm(page: Page, route: Exclude<TransferRoute, "coreToMixing">, amount: string) {
  if (route === "platformToCore") await openTransfer(page, route);
  else await typed(page, route, amount);
  await page.getByTestId("transfer-continue").click();
  await view(page, route, "steps");
}

const GO = { coreToShielded: "shielded-go", shieldedToCore: "shielded-go", shieldedToPlatform: "shielded-go", coreToPlatform: "platform-fund-go", platformToCore: "platform-move-go", platformToShielded: "platform-shield-go" } as const;
const AMOUNT = { coreToShielded: "0.001", shieldedToCore: "0.5", shieldedToPlatform: "0.5", coreToPlatform: "0.5", platformToCore: "", platformToShielded: "0.1" } as const;

/** The fixture's Platform receive address, where Shielded → Platform pays. */
export const PLATFORM_RECEIVE = "tdash1k9w4v7d2n8x3c5m0q6z8r2t4y6u8p0s2a4d6f8h0";

export async function run(page: Page, route: Exclude<TransferRoute, "coreToMixing">) {
  await confirm(page, route, AMOUNT[route]);
  await authorize(page, page.getByTestId(GO[route]));
}

/** The fee alone: with Max or a whole balance, discreet mode shows nothing else in clear. */
export const FEE_IN_CLEAR = /Fee (?:about|up to) [^·\n]+/g;

/** Every text, field value and label in Transfer's sheet that shows an amount in clear, but for what `allowed` covers. */
export async function amountsInClear(page: Page, allowed?: RegExp): Promise<string[]> {
  const sheet = page.getByTestId("transfer-sheet");
  const seen = [await sheet.innerText()];
  seen.push(...(await sheet.locator("input").evaluateAll((els) => els.map((e) => (e as HTMLInputElement).value))));
  seen.push(...(await sheet.locator("[aria-label]").evaluateAll((els) => els.map((e) => e.getAttribute("aria-label") ?? ""))));
  return seen.map((v) => (allowed ? v.replace(allowed, "") : v)).filter((v) => /\d+[.,]\d+|\d+ ?t?DASH/.test(v));
}

/** A route that can't run reads no quote: Platform → Dash wallet's, while it waits. */
async function noMoveQuote(page: Page) {
  await page.waitForTimeout(500);
  expect(await callsOf(page, "platform_move_to_core_quote")).toBe(0);
}

/** Max: the field filled, the fee line read for that amount (`fee`), from `calls` quotes: from Shielded,
 * the whole balance then the most it leaves room for; from the Dash wallet, one quote of the whole
 * account (`{kind: "all"}`). */
async function maxFills(page: Page, quote: string, value: RegExp, fee: RegExp | string = FEE, calls = 2) {
  const before = await callsOf(page, quote);
  await page.getByTestId("transfer-max").click();
  await expect(page.getByTestId("transfer-amount")).toHaveValue(value);
  await expect(page.getByTestId("transfer-fee")).toHaveText(fee);
  await expect(page.getByTestId("transfer-continue")).toBeEnabled();
  expect((await callsOf(page, quote)) - before).toBe(calls);
}

/** A shown amount in duffs, from its digits alone. */
export const shownDuffs = (shown: string) => Math.round(Number(shown.replace(/[^\d.]/g, "")) * 1e8);

/** A review as shown adds up: its one headline (what arrives) and its fees line make the Total, to the duff,
 * and nothing follows its rows. With more than one fee the breakdown opens from the keyboard and adds up to
 * the fees line. */
export async function reconciles(review: Locator) {
  await expect(review.locator(".review-summary-amount")).toHaveCount(1);
  const received = shownDuffs(await review.locator(".review-summary-amount").innerText());
  const fees = shownDuffs(await review.locator(".review-summary-fees > dd").innerText());
  const total = shownDuffs(await review.locator(":is(.review-summary-total, .review-summary-sum) dd").innerText());
  expect(total - fees, "Total less the fees is what arrives").toBe(received);
  await expect(review.locator(".review-summary-note")).toHaveCount(0);
  await expect(review.locator(":scope > p")).toHaveCount(0);
  await expect(review.locator("dt").filter({ hasText: /^(Amount|You receive)/ })).toHaveCount(0);
  const toggle = review.locator(".review-fee-toggle");
  if ((await toggle.count()) === 0) return;
  const parts = review.locator(".review-fee-part");
  await expect(toggle).toHaveAttribute("aria-expanded", "false");
  await expect(parts.first()).toBeHidden();
  await toggle.focus();
  await toggle.press("Enter");
  await expect(toggle).toHaveAttribute("aria-expanded", "true");
  await expect(parts.first()).toBeVisible();
  const shown = (await parts.locator("dd").allInnerTexts()).map(shownDuffs);
  expect(shown.length).toBeGreaterThan(1);
  expect(shown.reduce((a, f) => a + f, 0), "the breakdown adds up to the fees").toBe(fees);
  await toggle.press(" ");
  await expect(toggle).toHaveAttribute("aria-expanded", "false");
}

/** Opening the fees line's breakdown moves nothing: the toggle and `action` keep their boxes while it shows.
 * The breakdown is named for the fees line; a press inside keeps it open, and Escape closes it alone (the
 * dialog stays) and gives focus back to the toggle. A press outside closes it too. */
export async function breakdownInPlace(page: Page, prefix: string, action: Locator) {
  const toggle = page.getByTestId(`${prefix}-fees-toggle`);
  const parts = page.getByTestId(`${prefix}-fees-parts`);
  const boxes = async () => [await toggle.boundingBox(), await action.boundingBox()];
  await expect(parts).toBeHidden();
  await expect(action).toBeVisible();
  const before = await boxes();
  expect(before[0]).not.toBeNull();
  expect(before[1]).not.toBeNull();

  await toggle.click();
  await expect(toggle).toHaveAttribute("aria-expanded", "true");
  await expect(parts).toBeVisible();
  expect(await boxes(), "the toggle and the action stay where they were").toEqual(before);
  await expect(parts).toHaveAccessibleName(/^Fees/);
  await expect(parts).toHaveRole("group");
  await page.keyboard.press("Escape");
  await expect(parts).toBeHidden();
  await expect(toggle).toBeFocused();
  await expect(action).toBeVisible();

  await toggle.click();
  await expect(parts).toBeVisible();

  await parts.click();
  await expect(parts).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(parts).toBeHidden();
  await expect(toggle).toHaveAttribute("aria-expanded", "false");
  await expect(toggle).toBeFocused();
  await expect(action).toBeVisible();
  expect(await boxes(), "closing it moves nothing either").toEqual(before);

  await toggle.press("Enter");
  await expect(parts).toBeVisible();
  await toggle.press("Escape");
  await expect(parts).toBeHidden();
  await expect(toggle).toBeFocused();
  await expect(action).toBeVisible();

  await toggle.click();
  await expect(parts).toBeVisible();
  await page.locator(".sheet-title").last().click();
  await expect(parts).toBeHidden();
  await expect(action).toBeVisible();
}

/** Max refused because the account has more than 50 coins. */
const MAX_TOO_MANY = /^Max needs at most 50 coins; this wallet has \d+\. Enter an amount instead\.$/;

/** A Dash wallet Max's confirmation: the fees on one line, up to the network fee's limit, and the Total
 * they come out of. */
const MAX_REVIEW = {
  coreToShielded: { testId: "shielded-quote", caption: "You’ll receive about", secondFee: "Platform pool fee" },
  coreToPlatform: { testId: "platform-fund-confirm", caption: "You’ll receive at least", secondFee: "Platform fee, up to" },
} as const;

/** A Dash wallet Max through Continue: the confirmation names everything it moves and its fee, and
 * each amount it leaves behind (`notes`), none at 0. */
async function maxConfirm(page: Page, route: "coreToShielded" | "coreToPlatform", notes: RegExp[]) {
  await openTransfer(page, route);
  await page.getByTestId("transfer-max").click();
  await expect(page.getByTestId("transfer-continue")).toBeEnabled();
  await page.getByTestId("transfer-continue").click();
  await view(page, route, "steps");
  const review = MAX_REVIEW[route];
  const quote = page.getByTestId(review.testId);
  await expect(quote.locator(".review-summary-caption")).toHaveText(review.caption);
  // The Max's grant is exactly its debit: its Total is exact.
  await expect(quote.locator("dt")).toHaveText(["From", "To", "Fees, up to", "Network fee, up to", review.secondFee, "Total"]);
  await reconciles(quote);
  await expect(page.getByTestId("core-max-note")).toHaveText(notes);
  await expect(page.getByTestId(GO[route])).toBeEnabled();
}

const ARRIVING = /^.+ still arriving stays in your Dash wallet\. Move it once it confirms\.$/;

/** Max from the Dash wallet below the route's smallest amount (`min`): it names what Max can move (the
 * one coin of 0.00005000 less the lock's fee bound of 0.00001148), with or without a mixed coin beside
 * it, and nothing it leaves out. No line of what stays shows beside it. */
async function maxBelowMinimum(page: Page, route: "coreToShielded" | "coreToPlatform", min: string) {
  await openTransfer(page, route);
  await maxRefused(page, `Max can move only 0.00003852 tDASH, which is less than the smallest amount, ${min} tDASH.`);
  await expect(page.getByTestId("transfer-sheet").getByText(/stays in your Dash wallet|Enter an amount instead/)).toHaveCount(0);
  expect(await callsOf(page, route === "coreToShielded" ? "shield_quote" : "platform_fund_quote")).toBe(1);
}

/** Max from the Dash wallet with nothing to move (`text`): its coins still arriving, every coin one Max
 * leaves out, or, with neither, nothing to move at all. The refusal never says 0.00000000 or the
 * smallest amount, and no line of what stays shows beside it. */
async function maxZero(page: Page, route: "coreToShielded" | "coreToPlatform", text: string) {
  await openTransfer(page, route);
  await maxRefused(page, text);
  await expect(page.getByTestId("transfer-fee")).not.toContainText(/0\.00000000|Too small/);
  await expect(page.getByTestId("transfer-sheet").getByText(/stays in your Dash wallet|Enter an amount instead/)).toHaveCount(0);
  expect(await callsOf(page, route === "coreToShielded" ? "shield_quote" : "platform_fund_quote")).toBe(1);
}

/** Dash wallet → Platform with only a payment still arriving: an amount typed first is more than can
 * be spent, then Max's refusal says why it moved nothing, ahead of that, until the amount is edited.
 * Continue stays off throughout. */
async function maxAfterTyped(page: Page) {
  await openTransfer(page, "coreToPlatform");
  const amount = page.getByTestId("transfer-amount");
  const fee = page.getByTestId("transfer-fee");
  const pending = "0.002 tDASH is still confirming. Try again in a few minutes.";
  await amount.fill("0.001");
  await expect(fee).toHaveText(pending);
  await amount.fill("0.0010");
  await expect(fee).toHaveText(pending);
  await page.getByTestId("transfer-max").click();
  await expect(fee).toHaveText(MAX_ALL_ARRIVING);
  await expect(page.getByTestId("transfer-fee")).toHaveClass(/form-problem/);
  await expect(amount).toHaveValue("0.0010");
  await expect(page.getByTestId("transfer-continue")).toBeDisabled();
  await amount.fill("0.001");
  await expect(page.getByTestId("transfer-fee")).toHaveText(pending);
  await expect(page.getByTestId("transfer-continue")).toBeDisabled();
}

async function secondArrival(page: Page, route: "coreToShielded" | "coreToPlatform") {
  await maxZero(page, route, MAX_ARRIVING_TOO_SMALL);
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    const w = f.world.wallets[0];
    const first = w.coins[0];
    w.coins = [...w.coins, { ...first, amount: 195_000, outpoint: { ...first.outpoint, vout: first.outpoint.vout + 1 } }];
    f.emit({ kind: "balances", network: f.world.launch.network.dirName, walletId: w.summary.walletId, balances: w.summary.balances });
  });
  await expect(page.getByTestId("transfer-fee")).not.toHaveText(MAX_ARRIVING_TOO_SMALL);
  await page.getByTestId("transfer-max").click();
  await expect(page.getByTestId("transfer-fee")).toHaveText(MAX_ALL_ARRIVING);
}

const maxArrivingCantMove = (amount: string) => `Your Dash is still arriving (${amount} tDASH), and Max can't move it as it is.`;

const MAX_ALL_ARRIVING = "Your Dash is still arriving (0.002 tDASH). Max can move it once it's confirmed.";
const MAX_ARRIVING_TOO_SMALL = "Your Dash is still arriving (0.00005 tDASH), and it's less than the smallest amount you can move.";
const MAX_NOTHING = "Max has nothing to move: your CoinJoin funds are kept apart from this transfer.";

/** Max from the Dash wallet whose one coin came from a contact: it fills the amount and Continue runs,
 * and nothing says Max leaves the coin out. */
async function maxContact(page: Page, route: "coreToShielded" | "coreToPlatform") {
  await openTransfer(page, route);
  await expect(page.getByTestId("transfer-from")).toContainText("0.002");
  await page.getByTestId("transfer-max").click();
  await expect(page.getByTestId("transfer-amount")).not.toHaveValue("");
  await expect(page.getByTestId("transfer-continue")).toBeEnabled();
  await expect(page.getByTestId("transfer-sheet").getByText(/payments from contacts|nothing to move|stays in your Dash wallet/)).toHaveCount(0);
}
const MAX_EMPTY = "There's nothing in your Dash wallet to move.";
const UNLOCK = "You can unlock coins in Coin selection.";
const ARRIVING_LOCKED = `0.002 tDASH stays in your Dash wallet because it's locked or held. ${UNLOCK}`;
const NO_CORE_BALANCE = "Nothing in your Dash wallet to move yet.";
const HELD_ONLY = [
  ["locked", "transfer-max-locked-only", ARRIVING_LOCKED],
  ["reserved", "transfer-max-reserved-only", "0.002 tDASH stays in your Dash wallet because it's locked or held."],
  ["masternode", "transfer-max-masternode-only", "0.002 tDASH stays in your Dash wallet because it's locked or held."],
  ["locked-and-reserved", "transfer-max-locked-and-reserved-only", `0.005 tDASH stays in your Dash wallet because it's locked or held. ${UNLOCK}`],
] as const;

/** No coin a Max could take in the Dash wallet: Max is disabled and the line under the amount explains why. */
async function maxNone(page: Page, route: "coreToShielded" | "coreToPlatform", text = NO_CORE_BALANCE) {
  await openTransfer(page, route);
  await expect(page.getByTestId("transfer-max")).toBeDisabled();
  await expect(page.getByTestId("transfer-sheet").locator(".transfer-amount-row .dash-button-why")).toHaveCount(0);
  await expect(page.getByTestId("transfer-unavailable")).toHaveCount(0);
  await expect(page.getByTestId("transfer-amount")).toBeEnabled();
  await expect(page.getByTestId("transfer-fee")).toHaveClass(/field-hint/);
  await expect(page.getByTestId("transfer-fee")).toHaveText(text);
  expect(await callsOf(page, route === "coreToShielded" ? "shield_quote" : "platform_fund_quote")).toBe(0);
}

/** Max refused: the refusal shown, the field left as it was. */
async function maxRefused(page: Page, text: RegExp | string) {
  await page.getByTestId("transfer-max").click();
  await expect(page.getByTestId("transfer-fee")).toHaveText(text);
  // One live region for the fee line, the refusal in it; Continue's reason is that refusal, not the
  // generic hint.
  await expect(page.getByTestId("transfer-fee")).toHaveAttribute("role", "status");
  await expect(page.getByTestId("transfer-amount")).toHaveValue("");
  await expect(page.getByTestId("transfer-sheet").getByText("Enter an amount first.")).toHaveCount(0);
  await expect(page.getByTestId("transfer-continue")).toHaveAttribute("aria-describedby", (await page.getByTestId("transfer-fee").getAttribute("id"))!);
}

async function inProgress(page: Page, route: Exclude<TransferRoute, "coreToMixing">, command: string, progress: (p: Page) => Promise<void>) {
  await hold(page, command);
  await run(page, route);
  await progress(page);
}

const MOVE_COMMAND = { coreToShielded: "shield_from_core", shieldedToCore: "unshield_to_core", shieldedToPlatform: "unshield_to_platform" };

export async function moveProgressAt(page: Page, route: keyof typeof MOVE_COMMAND, stage: MoveStage) {
  await hold(page, MOVE_COMMAND[route], stage);
  await run(page, route);
  await expect(page.getByTestId("shielded-progress").locator('[aria-current="step"]')).toHaveAttribute("data-stage", stage);
  // The steps are behind Details while it runs.
  await page.getByTestId("shielded-details-toggle").click();
}

function arrivingStates(route: "coreToShielded" | "coreToPlatform"): TransferState[] {
  return [
    ...(["locked", "locked-with-mixed"] as const).map((state) => ({
      id: `${route}-max-arriving-${state}`,
      scenario: `transfer-max-arriving-${state}`,
      go: async (page: Page) => {
        await openTransfer(page, route);
        await maxRefused(page, state === "locked" ? ARRIVING_LOCKED : `${MAX_NOTHING} Another 0.002 tDASH is locked or held. ${UNLOCK}`);
      },
    })),
    { id: `${route}-max-arriving-cap`, scenario: "transfer-max-arriving-cap", go: (page) => maxZero(page, route, maxArrivingCantMove("0.102")) },
    { id: `${route}-max-arriving-contact`, scenario: "transfer-max-arriving-contact", go: (page) => maxZero(page, route, MAX_ALL_ARRIVING) },
    { id: `${route}-max-second-arrival`, scenario: "transfer-max-incoming-small", go: (page) => secondArrival(page, route) },
  ];
}
export const TRANSFER_STATES: TransferState[] = [
  // Dash wallet → Shielded (the default route).
  {
    id: "coreToShielded-idle",
    scenario: "funded",
    go: async (page) => {
      await page.getByTestId("shortcut-transfer").click();
      await view(page, "coreToShielded", "form");
      await expect(page.getByTestId("transfer-from")).toHaveAttribute("data-pool", "core");
      await expect(page.getByTestId("transfer-to")).toHaveAttribute("data-pool", "shielded");
      await expect(page.getByTestId("transfer-amount")).toBeFocused();
      await expect(page.getByTestId("transfer-unavailable")).toHaveCount(0);
      await expect(page.getByTestId("transfer-fee")).toHaveText("");
      await expect(page.getByTestId("transfer-continue")).toBeDisabled();
    },
  },
  {
    id: "coreToShielded-unavailable",
    scenario: "shielded-syncing",
    go: async (page) => {
      await openTransfer(page, "coreToShielded");
      await expect(page.getByTestId("transfer-unavailable")).toHaveText(SYNCING);
      await expect(page.getByTestId("transfer-amount")).toBeDisabled();
      await expect(page.getByTestId("transfer-max")).toBeDisabled();
      await expect(page.getByTestId("transfer-continue")).toBeDisabled();
      expect(await callsOf(page, "shield_quote")).toBe(0);
    },
  },
  {
    id: "coreToShielded-insufficient",
    scenario: "funded",
    go: async (page) => {
      await typed(page, "coreToShielded", "1000");
      await expect(page.getByTestId("transfer-fee")).toHaveText(/^More than your Dash balance \(/);
      await expect(page.getByTestId("transfer-continue")).toBeDisabled();
    },
  },
  { id: "coreToShielded-max", scenario: "funded", go: async (page) => (await openTransfer(page, "coreToShielded"), await maxFills(page, "shield_quote", /^\d+\.\d+$/, FEE, 1)) },
  { id: "coreToShielded-max-confirm", scenario: "funded", go: (page) => maxConfirm(page, "coreToShielded", [ARRIVING]) },
  { id: "coreToShielded-max-confirm-left", scenario: "coinjoin-move", go: (page) => maxConfirm(page, "coreToShielded", [ARRIVING]) },
  {
    id: "coreToShielded-max-refused",
    scenario: "transfer-shield-pending",
    go: async (page) => {
      await openTransfer(page, "coreToShielded");
      await maxRefused(page, "An earlier move into Shielded is still pending.");
      expect(await callsOf(page, "shield_quote")).toBe(1);
    },
  },
  {
    id: "coreToShielded-max-coins",
    scenario: "transfer-many-coins",
    go: async (page) => {
      await openTransfer(page, "coreToShielded");
      await maxRefused(page, MAX_TOO_MANY);
      expect(await callsOf(page, "shield_quote")).toBe(1);
    },
  },
  { id: "coreToShielded-max-below-minimum", scenario: "transfer-max-dust", go: (page) => maxBelowMinimum(page, "coreToShielded", "0.00010001") },
  { id: "coreToShielded-max-below-minimum-left", scenario: "transfer-max-dust-left", go: (page) => maxBelowMinimum(page, "coreToShielded", "0.00010001") },
  { id: "coreToShielded-max-all-arriving", scenario: "transfer-max-arriving", go: (page) => maxZero(page, "coreToShielded", MAX_ALL_ARRIVING) },
  { id: "coreToShielded-max-arriving-too-small", scenario: "transfer-max-arriving-small", go: (page) => maxZero(page, "coreToShielded", MAX_ARRIVING_TOO_SMALL) },
  ...arrivingStates("coreToShielded"),
  { id: "coreToShielded-max-incoming", scenario: "transfer-max-incoming", go: (page) => maxZero(page, "coreToShielded", MAX_ALL_ARRIVING) },
  { id: "coreToShielded-max-mixed-only", scenario: "transfer-max-mixed-only", go: (page) => maxZero(page, "coreToShielded", MAX_NOTHING) },
  { id: "coreToShielded-max-contact", scenario: "transfer-max-contact", go: (page) => maxContact(page, "coreToShielded") },
  { id: "coreToShielded-max-empty", scenario: "transfer-max-tiny", go: (page) => maxZero(page, "coreToShielded", MAX_EMPTY) },
  { id: "coreToShielded-max-none", scenario: "transfer-max-none", go: (page) => maxNone(page, "coreToShielded") },
  ...HELD_ONLY.map(([held, scenario, text]) => ({ id: `coreToShielded-max-${held}-only`, scenario, go: (page: Page) => maxNone(page, "coreToShielded", text) })),
  {
    id: "coreToShielded-confirm",
    scenario: "funded",
    go: async (page) => {
      await confirm(page, "coreToShielded", "0.001");
      await expect(page.getByTestId("transfer-route")).toBeHidden();
      await expect(page.getByTestId("shielded-quote-rows")).toContainText(/From\s*Dash\s*To\s*Shielded/);
      await expect(page.getByTestId("shielded-quote-total")).toContainText("0.00101");
    },
  },
  { id: "coreToShielded-progress", scenario: "funded", go: (page) => moveProgressAt(page, "coreToShielded", "coreAssetLock") },
  {
    id: "coreToShielded-done",
    scenario: "funded",
    go: async (page) => {
      await run(page, "coreToShielded");
      await expect(page.getByTestId("shielded-outcome-title")).toHaveText(/^Shielded$/);
    },
  },
  {
    id: "coreToShielded-failed",
    scenario: "transfer-shielded-refused",
    go: async (page) => {
      await run(page, "coreToShielded");
      await expect(page.getByTestId("shielded-refusal")).toBeVisible();
    },
  },
  {
    id: "coreToShielded-will-be-sent",
    scenario: "transfer-shielded-will-be-sent",
    go: async (page) => {
      await run(page, "coreToShielded");
      await expect(page.getByTestId("shielded-refusal")).toHaveText(
        "An earlier transfer from your Dash wallet is still being sent. Wait a few minutes and try again. If it still stops here, restart DashPay Desktop.",
      );
      await expect(page.getByTestId("shielded-refused-back")).toHaveCount(0);
    },
  },
  {
    id: "coreToShielded-will-be-sent-step",
    scenario: "transfer-shielded-will-be-sent-step",
    go: async (page) => {
      await run(page, "coreToShielded");
      await expect(page.getByTestId("shielded-refusal")).toHaveText(
        "An earlier transfer from your Dash wallet is still being sent. Wait a few minutes and try again. If it still stops here, restart DashPay Desktop, then open Tools ▸ Repair.",
      );
      await expect(page.getByTestId("shielded-refused-back")).toHaveCount(0);
    },
  },
  {
    id: "coreToShielded-pending",
    scenario: "transfer-shield-waiting",
    go: async (page) => {
      await run(page, "coreToShielded");
      await expect(page.locator(".toast")).toHaveText("Sending…");
      await expect(page.getByTestId("transfer-sheet")).toHaveCount(0);
    },
  },

  // Dash wallet → Platform.
  {
    id: "coreToPlatform-idle",
    scenario: "funded",
    go: async (page) => {
      await openTransfer(page, "coreToPlatform");
      await expect(page.getByTestId("platform-fund-intro")).toBeVisible();
      await expect(page.getByTestId("transfer-unavailable")).toHaveCount(0);
    },
  },
  {
    // Dash wallet → Platform is only unavailable with no Platform addresses, where it is not listed
    // (none-absent, none-inactive). An earlier lock not applied yet holds the next add back instead.
    id: "coreToPlatform-earlier-lock",
    scenario: "paddr-fund-proof-waiting",
    go: async (page) => {
      // The route opens; its quote, read on Continue, says to finish the lock first.
      await typed(page, "coreToPlatform", "0.5");
      await expect(page.getByTestId("transfer-fee")).toHaveText(FEE_ON_NEXT_STEP);
      await page.getByTestId("transfer-continue").click();
      await expect(page.getByTestId("platform-fund-quote-error")).toHaveText("An earlier move to Platform is still pending.");
      await armed(page.getByTestId("platform-fund-go"));
      await expect(page.getByTestId("platform-fund-go")).toBeDisabled();
    },
  },
  {
    id: "coreToPlatform-insufficient",
    scenario: "funded",
    go: async (page) => {
      await typed(page, "coreToPlatform", "1000");
      await expect(page.getByTestId("transfer-fee")).toHaveText(/^More than your Dash balance \(\d+\.\d{2,4} tDASH\)$/);
      await expect(page.getByTestId("transfer-to").locator(".transfer-end-balance")).not.toContainText("+");
      await expect(page.getByTestId("transfer-continue")).toBeDisabled();
      expect(await callsOf(page, "platform_fund_quote")).toBe(0);
    },
  },
  { id: "coreToPlatform-max", scenario: "funded", go: async (page) => (await openTransfer(page, "coreToPlatform"), await maxFills(page, "platform_fund_quote", /^\d+\.\d+$/, FEE_ON_NEXT_STEP, 1)) },
  { id: "coreToPlatform-max-confirm", scenario: "funded", go: (page) => maxConfirm(page, "coreToPlatform", [ARRIVING]) },
  { id: "coreToPlatform-max-confirm-left", scenario: "coinjoin-move", go: (page) => maxConfirm(page, "coreToPlatform", [ARRIVING]) },
  {
    id: "coreToPlatform-max-refused",
    scenario: "paddr-fund-proof-waiting",
    go: async (page) => {
      await openTransfer(page, "coreToPlatform");
      await maxRefused(page, "An earlier move to Platform is still pending.");
      expect(await callsOf(page, "platform_fund_quote")).toBe(1);
    },
  },
  {
    id: "coreToPlatform-max-coins",
    scenario: "transfer-many-coins",
    go: async (page) => {
      await openTransfer(page, "coreToPlatform");
      await maxRefused(page, MAX_TOO_MANY);
      expect(await callsOf(page, "platform_fund_quote")).toBe(1);
    },
  },
  { id: "coreToPlatform-max-below-minimum", scenario: "transfer-max-dust", go: (page) => maxBelowMinimum(page, "coreToPlatform", "0.00056001") },
  { id: "coreToPlatform-max-below-minimum-left", scenario: "transfer-max-dust-left", go: (page) => maxBelowMinimum(page, "coreToPlatform", "0.00056001") },
  { id: "coreToPlatform-max-all-arriving", scenario: "transfer-max-arriving", go: (page) => maxZero(page, "coreToPlatform", MAX_ALL_ARRIVING) },
  { id: "coreToPlatform-max-arriving-too-small", scenario: "transfer-max-arriving-small", go: (page) => maxZero(page, "coreToPlatform", MAX_ARRIVING_TOO_SMALL) },
  ...arrivingStates("coreToPlatform"),
  { id: "coreToPlatform-max-incoming", scenario: "transfer-max-incoming", go: (page) => maxZero(page, "coreToPlatform", MAX_ALL_ARRIVING) },
  { id: "coreToPlatform-max-incoming-typed", scenario: "transfer-max-incoming", go: (page) => maxAfterTyped(page) },
  { id: "coreToPlatform-max-mixed-only", scenario: "transfer-max-mixed-only", go: (page) => maxZero(page, "coreToPlatform", MAX_NOTHING) },
  { id: "coreToPlatform-max-contact", scenario: "transfer-max-contact", go: (page) => maxContact(page, "coreToPlatform") },
  { id: "coreToPlatform-max-empty", scenario: "transfer-max-tiny", go: (page) => maxZero(page, "coreToPlatform", MAX_EMPTY) },
  { id: "coreToPlatform-max-none", scenario: "transfer-max-none", go: (page) => maxNone(page, "coreToPlatform") },
  ...HELD_ONLY.map(([held, scenario, text]) => ({ id: `coreToPlatform-max-${held}-only`, scenario, go: (page: Page) => maxNone(page, "coreToPlatform", text) })),
  {
    id: "coreToPlatform-confirm",
    scenario: "funded",
    go: async (page) => {
      await confirm(page, "coreToPlatform", "0.5");
      await expect(page.getByTestId("platform-fund-confirm")).toContainText(/You’ll receive (about|at least)/);
    },
  },
  { id: "coreToPlatform-progress", scenario: "funded", go: (page) => inProgress(page, "coreToPlatform", "platform_fund", (p) => expect(p.getByTestId("platform-fund-progress").locator('[aria-current="step"]')).toHaveAttribute("data-stage", "coreAssetLock")) },
  {
    id: "coreToPlatform-done",
    scenario: "funded",
    go: async (page) => {
      await run(page, "coreToPlatform");
      await expect(page.getByTestId("platform-fund-outcome-title")).toHaveText(/^Topped Up$/);
    },
  },
  {
    id: "coreToPlatform-failed",
    scenario: "transfer-fund-not-applied",
    go: async (page) => {
      await run(page, "coreToPlatform");
      await expect(page.getByTestId("platform-fund-outcome-title")).toHaveText("Not added yet");
    },
  },
  {
    id: "coreToPlatform-pending",
    scenario: "transfer-fund-waiting",
    go: async (page) => {
      await run(page, "coreToPlatform");
      await expect(page.locator(".toast")).toHaveText("Sending…");
      await expect(page.getByTestId("transfer-sheet")).toHaveCount(0);
    },
  },

  // Shielded → Dash wallet.
  {
    id: "shieldedToCore-idle",
    scenario: "funded",
    go: async (page) => {
      await openTransfer(page, "shieldedToCore");
      await expect(page.getByTestId("transfer-from")).toHaveAttribute("data-pool", "shielded");
      await expect(page.getByTestId("transfer-to")).toHaveAttribute("data-pool", "core");
    },
  },
  {
    id: "shieldedToCore-unavailable",
    scenario: "shielded-empty",
    go: async (page) => {
      await transferSourceNotOffered(page, "shielded");
      expect(await callsOf(page, "unshield_quote")).toBe(0);
    },
  },
  {
    id: "shieldedToCore-insufficient",
    scenario: "funded",
    go: async (page) => {
      await typed(page, "shieldedToCore", "5");
      await expect(page.getByTestId("transfer-fee")).toHaveText(/^More than your Shielded balance \(1\.25\d* tDASH\)$/);
      await expect(page.getByTestId("transfer-continue")).toBeDisabled();
    },
  },
  { id: "shieldedToCore-max", scenario: "funded", go: async (page) => (await openTransfer(page, "shieldedToCore"), await maxFills(page, "unshield_quote", /^1\.24724808$/)) },
  {
    id: "shieldedToCore-max-refused",
    scenario: "funded",
    extra: "&fail=unshield_quote:none",
    go: async (page) => {
      await openTransfer(page, "shieldedToCore");
      await maxRefused(page, /.+/);
      expect(await callsOf(page, "unshield_quote")).toBe(1);
    },
  },
  {
    id: "shieldedToCore-confirm",
    scenario: "funded",
    go: async (page) => {
      await confirm(page, "shieldedToCore", "0.5");
      await expect(page.getByTestId("shielded-quote-receive")).toContainText("0.5");
    },
  },
  { id: "shieldedToCore-progress", scenario: "funded", go: (page) => moveProgressAt(page, "shieldedToCore", "shieldedProof") },
  {
    id: "shieldedToCore-done",
    scenario: "funded",
    go: async (page) => {
      await run(page, "shieldedToCore");
      await expect(page.getByTestId("shielded-outcome-title")).toHaveText("On its way");
    },
  },
  {
    id: "shieldedToCore-failed",
    scenario: "transfer-shielded-refused",
    go: async (page) => {
      await run(page, "shieldedToCore");
      await expect(page.getByTestId("shielded-refusal")).toBeVisible();
      await expect(page.getByTestId("toast")).toHaveText("Transfer failed");
    },
  },
  {
    id: "shieldedToCore-pending",
    scenario: "funded",
    go: async (page) => {
      await page.evaluate(() => void (window.__dwFixture!.world.pending.shielded!.next = "unknown"));
      await run(page, "shieldedToCore");
      await expect(page.locator(".toast")).toHaveText("Sending… Don't send it again: Activity shows it until it's confirmed.");
      await expect(page.getByTestId("transfer-sheet")).toHaveCount(0);
    },
  },

  // Shielded → Platform: to the wallet's own Platform receive address.
  {
    id: "shieldedToPlatform-idle",
    scenario: "funded",
    go: async (page) => {
      await openTransfer(page, "shieldedToPlatform");
      await view(page, "shieldedToPlatform", "form");
      await expect(page.getByTestId("transfer-from")).toHaveAttribute("data-pool", "shielded");
      await expect(page.getByTestId("transfer-to")).toHaveAttribute("data-pool", "platform");
      await expect(page.getByTestId("transfer-body")).toContainText("Move Shielded funds to your Platform address.");
      await expect(page.getByTestId("transfer-unavailable")).toHaveCount(0);
      // Platform → Shielded is a direct route: swap works.
      await expect(page.getByTestId("transfer-swap")).toBeEnabled();
    },
  },
  {
    id: "shieldedToPlatform-unavailable",
    scenario: "shielded-empty",
    go: async (page) => {
      await transferSourceNotOffered(page, "shielded");
      expect(await callsOf(page, "unshield_to_platform_quote")).toBe(0);
    },
  },
  {
    id: "shieldedToPlatform-insufficient",
    scenario: "funded",
    go: async (page) => {
      await typed(page, "shieldedToPlatform", "5");
      await expect(page.getByTestId("transfer-fee")).toHaveText(/^More than your Shielded balance \(1\.25\d* tDASH\)$/);
      await expect(page.getByTestId("transfer-continue")).toBeDisabled();
    },
  },
  {
    id: "shieldedToPlatform-max",
    scenario: "funded",
    go: async (page) => {
      await openTransfer(page, "shieldedToPlatform");
      await maxFills(page, "unshield_to_platform_quote", /^1\.24831066$/);
      expect(await callsOf(page, "unshield_quote")).toBe(0);
    },
  },
  {
    id: "shieldedToPlatform-confirm",
    scenario: "funded",
    go: async (page) => {
      await confirm(page, "shieldedToPlatform", "0.5");
      await expect(page.getByTestId("shielded-quote-amount")).toContainText("0.5");
      // Credits, not duffs: nothing reaches a Core address.
      await expect(page.getByTestId("shielded-quote-receive")).toHaveCount(0);
      await expect(page.getByTestId("shielded-slow")).toBeVisible();
    },
  },
  { id: "shieldedToPlatform-progress", scenario: "funded", go: (page) => moveProgressAt(page, "shieldedToPlatform", "shieldedProof") },
  {
    id: "shieldedToPlatform-done",
    scenario: "funded",
    go: async (page) => {
      await run(page, "shieldedToPlatform");
      await expect(page.getByTestId("shielded-outcome-title")).toHaveText("Unshielded");
      await page.getByTestId("shielded-details-toggle").click();
      await expect(page.getByTestId("shielded-details")).toContainText("Moved to your Platform address");
    },
  },
  {
    id: "shieldedToPlatform-failed",
    scenario: "transfer-shielded-refused",
    go: async (page) => {
      await run(page, "shieldedToPlatform");
      await expect(page.getByTestId("shielded-refusal")).toBeVisible();
    },
  },
  {
    id: "shieldedToPlatform-may-be-out",
    scenario: "funded",
    go: async (page) => {
      await page.evaluate(() => window.__dwFixture!.fail("unshield_to_platform", "artifact"));
      await run(page, "shieldedToPlatform");
      await expect(page.getByTestId("shielded-progress").locator('[data-state="waiting"]')).toHaveAttribute("data-stage", "platformSubmission");
      await expect(page.getByTestId("shielded-refusal")).toHaveText("This move may still go through. Don't move these Shielded funds again until Activity shows it done or failed.");
      await expect(page.getByTestId("shielded-refused-back")).toHaveCount(0);
    },
  },
  {
    id: "shieldedToPlatform-pending",
    scenario: "funded",
    go: async (page) => {
      await page.evaluate(() => void (window.__dwFixture!.world.pending.shielded!.next = "unknown"));
      await run(page, "shieldedToPlatform");
      await expect(page.locator(".toast")).toHaveText("Sending… Don't send it again: Activity shows it until it's confirmed.");
      await expect(page.getByTestId("transfer-sheet")).toHaveCount(0);
    },
  },
  {
    id: "shieldedToPlatform-mainnet",
    scenario: "transfer-mainnet",
    go: async (page) => {
      // Runs on mainnet as on test networks.
      await run(page, "shieldedToPlatform");
      await expect(page.getByTestId("shielded-outcome-title")).toHaveText("Unshielded");
      expect(await callsOf(page, "unshield_to_platform")).toBe(1);
    },
  },

  // Platform → Dash wallet: its whole balance.
  {
    id: "platformToCore-idle",
    scenario: "funded",
    go: async (page) => {
      await openTransfer(page, "platformToCore");
      // No address shows here: Confirm names it.
      await expect(page.getByTestId("transfer-body")).toContainText("Your Platform balance moves to your Dash wallet.");
      await expect(page.getByTestId("transfer-body")).not.toContainText("address below");
      await expect(page.getByTestId("transfer-whole")).toHaveText("This moves the spendable balance on your Platform addresses.");
      await expect(page.getByTestId("transfer-amount")).toHaveAttribute("readonly", "");
      await expect(page.getByTestId("transfer-max")).toHaveAttribute("aria-pressed", "true");
      await expect(page.getByTestId("transfer-max")).toBeDisabled();
      await expect(page.getByTestId("transfer-fee")).toHaveText(/^Fee about .* · You receive about /);
      await expect(page.getByTestId("transfer-continue")).toBeEnabled();
    },
  },
  {
    id: "platformToCore-unavailable",
    scenario: "platform-empty",
    go: async (page) => {
      await transferSourceNotOffered(page, "platform");
      await noMoveQuote(page);
    },
  },
  {
    id: "platformToCore-insufficient",
    scenario: "platform-dust",
    go: async (page) => {
      await openTransfer(page, "platformToCore");
      await expect(page.getByTestId("transfer-unavailable")).toContainText("cannot be moved to your Dash wallet right now");
      await expect(page.getByTestId("transfer-continue")).toBeDisabled();
      await noMoveQuote(page);
    },
  },
  {
    id: "platformToCore-max",
    scenario: "funded",
    go: async (page) => {
      await openTransfer(page, "platformToCore");
      // Max is the whole balance, fixed on; the amount is the quote's.
      await expect(page.getByTestId("transfer-amount")).toHaveValue("0.40");
      await expect(page.getByTestId("transfer-max")).toHaveAttribute("aria-pressed", "true");
    },
  },
  {
    // Discreet mode: the whole balance the route moves and what arrives of it stay masked; the fee is readable.
    id: "platformToCore-discreet",
    scenario: "funded",
    go: async (page) => {
      await page.getByTestId("toolbar-discreet").click();
      await openTransfer(page, "platformToCore");
      await expect(page.getByTestId("transfer-fee")).toHaveText(/^Fee about [^#]+ · You receive about #/);
      await expect(page.getByTestId("transfer-amount")).toHaveValue(/^[#.,]+$/);
      expect(await amountsInClear(page, FEE_IN_CLEAR)).toEqual([]);
    },
  },
  {
    id: "platformToCore-confirm",
    scenario: "funded",
    go: async (page) => {
      await confirm(page, "platformToCore", "");
      await expect(page.getByTestId("platform-move-quote-duffs")).toContainText("0.39998");
      // One quote: the form's, kept for the confirmation.
      expect(await callsOf(page, "platform_move_to_core_quote")).toBe(1);
      await expect(page.getByTestId("platform-move-quote-to").getByRole("button", { name: "Copy address" })).toBeVisible();
    },
  },
  {
    id: "platformToCore-progress",
    scenario: "funded",
    go: (page) => inProgress(page, "platformToCore", "platform_move_to_core", (p) => expect(p.getByTestId("platform-move-progress").locator('[aria-current="step"]')).toHaveAttribute("data-stage", "buildPlatformWithdrawal")),
  },
  {
    id: "platformToCore-done",
    scenario: "funded",
    go: async (page) => {
      await run(page, "platformToCore");
      await expect(page.getByTestId("platform-move-outcome-title")).toHaveText("On its way");
    },
  },
  {
    id: "platformToCore-failed",
    scenario: "transfer-move-refused",
    go: async (page) => {
      await run(page, "platformToCore");
      await expect(page.getByTestId("platform-move-refusal")).toBeVisible();
    },
  },
  {
    id: "platformToCore-pending",
    scenario: "transfer-move-pending",
    go: async (page) => {
      await run(page, "platformToCore");
      await expect(page.locator(".toast")).toHaveText("Sending…");
      await expect(page.getByTestId("transfer-sheet")).toHaveCount(0);
    },
  },

  {
    id: "platformShielded-mainnet",
    scenario: "transfer-mainnet",
    go: async (page) => {
      await page.getByTestId("shortcut-transfer").click();
      await page.getByTestId("transfer-from").click();
      await page.getByTestId("transfer-picker-platform").click();
      await page.getByTestId("transfer-to").click();
      await page.getByTestId("transfer-picker-shielded").click();
      // Gated by Platform's protocol version only: the direct route, with no detour through the Dash wallet.
      await expect(page.getByTestId("transfer-body")).toHaveAttribute("data-route", "platformToShielded");
      await expect(page.getByTestId("transfer-body")).not.toContainText("isn't available");
      await expect(page.getByTestId("transfer-amount")).toBeVisible();
    },
  },

  // The sheet's own rows.
  // Platform → Shielded: one Shield transition from the Platform balance, no hop through the Dash wallet.
  {
    id: "platformToShielded-idle",
    scenario: "funded",
    go: async (page) => {
      await openTransfer(page, "platformToShielded");
      await view(page, "platformToShielded", "form");
      await expect(page.getByTestId("platform-shield-intro")).toContainText("into Shielded");
      await expect(page.getByTestId("transfer-body")).not.toContainText("Dash wallet");
      await expect(page.getByTestId("transfer-max")).toBeEnabled();
      const received = page.getByTestId("transfer-to").locator(".transfer-end-balance");
      // Shielded's own balance until an amount is typed.
      await expect(received).toHaveText(/^1\.25\d* tDASH$/);
      await page.getByTestId("transfer-amount").fill("0.1");
      await expect(page.getByTestId("transfer-fee")).toHaveText(/^Fee up to \S*<0\.0001\S* tDASH\S* · You receive about 0\.1/);
      await expect(received).toHaveText("+0.10 tDASH");
      await expect(page.getByTestId("transfer-continue")).toBeEnabled();
    },
  },
  {
    id: "platformToShielded-max",
    scenario: "funded",
    go: async (page) => {
      await openTransfer(page, "platformToShielded");
      await page.getByTestId("transfer-max").click();
      // The movable balance less the reserve input 0 keeps for the fee.
      await expect(page.getByTestId("transfer-amount")).toHaveValue("0.39996");
      await expect(page.getByTestId("transfer-fee")).toHaveText(FEE);
      expect(await callsOf(page, "platform_shield_quote")).toBe(1);
    },
  },
  {
    id: "platformToShielded-confirm",
    scenario: "funded",
    go: async (page) => {
      await openTransfer(page, "platformToShielded");
      await page.getByTestId("transfer-amount").fill("0.1");
      await expect(page.getByTestId("transfer-fee")).toHaveText(FEE);
      await page.getByTestId("transfer-continue").click();
      await view(page, "platformToShielded", "steps");
      // Taken less the fees is what arrives, exactly.
      await expect(page.getByTestId("platform-shield-quote-taken")).toHaveText("0.10006 tDASH");
      await expect(page.getByTestId("platform-shield-quote-fee")).toHaveText("0.00006 tDASH");
      await expect(page.getByTestId("platform-shield-quote-receive")).toHaveText("0.10 tDASH");
      await expect(page.getByTestId("platform-shield-go")).toBeEnabled();
    },
  },
  {
    id: "platformToShielded-done",
    scenario: "funded",
    go: async (page) => {
      await openTransfer(page, "platformToShielded");
      await page.getByTestId("transfer-amount").fill("0.1");
      await expect(page.getByTestId("transfer-fee")).toHaveText(FEE);
      await page.getByTestId("transfer-continue").click();
      await authorize(page, page.getByTestId("platform-shield-go"));
      await expect(page.getByTestId("platform-shield-outcome-title")).toHaveText("Shielded");
      await expect(page.getByTestId("platform-shield-outcome-text")).toHaveText("0.10 tDASH is in your Shielded balance after its next sync.");
      expect(await callsOf(page, "platform_shield")).toBe(1);
      expect(await callsOf(page, "platform_move_to_core")).toBe(0);
      expect(await callsOf(page, "shield_from_core")).toBe(0);
      expect(await lastGrant(page)).toEqual({ kind: "platformOp", maxDuffs: 0, maxCredits: "10006000000" });
    },
  },
  {
    id: "none-absent",
    scenario: "pools-absent",
    go: async (page) => {
      await page.getByTestId("shortcut-transfer").click();
      await expect(page.getByTestId("transfer-unavailable")).toHaveText(/Shielded and Platform aren't available in this version/);
      await expect(page.getByTestId("transfer-from")).toHaveCount(0);
    },
  },
  {
    id: "none-inactive",
    scenario: "transfer-none",
    go: async (page) => {
      await page.getByTestId("shortcut-transfer").click();
      await expect(page.getByTestId("transfer-unavailable")).toHaveText(/Shielded and Platform aren't available on this network yet/);
    },
  },
  {
    id: "running-line",
    scenario: "funded",
    go: async (page) => {
      await inProgress(page, "coreToShielded", "shield_from_core", (p) => expect(p.getByTestId("shielded-progress")).toHaveCount(1));
      await page.keyboard.press("Escape");
      await expect(page.getByTestId("transfer-sheet")).toHaveCount(0);
      await page.getByTestId("shortcut-transfer").click();
      const dialog = page.getByTestId("transfer-sheet");
      await expect(dialog.getByTestId("transfer-body")).toHaveAttribute("data-route", "coreToShielded");
      // Running: Close, and the steps behind Details; nothing that starts it again.
      await expect(dialog.getByRole("button")).toHaveCount(2);
      await expect(dialog.getByRole("button", { name: "Close" })).toBeVisible();
      await expect(dialog.getByTestId("shielded-details-toggle")).toBeVisible();
      expect(await callsOf(page, "shield_from_core")).toBe(1);
      await release(page);
      await expect(dialog.getByTestId("shielded-outcome-title")).toHaveText("Shielded");
      await expect(dialog.getByRole("button", { name: "Done" })).toBeVisible();
      expect(await callsOf(page, "shield_from_core")).toBe(1);
    },
  },
  {
    // The shortcut before Shielded and the Platform addresses are read: a loading line, no route yet.
    id: "loading",
    scenario: "funded",
    extra: UNREAD_BALANCES,
    go: async (page) => {
      await openLoading(page);
      await expect(page.getByTestId("transfer-loading")).toHaveText("Reading your balances…");
      await expect(page.getByTestId("transfer-unavailable")).toHaveCount(0);
    },
  },
  {
    id: "home-without-shielded-card",
    scenario: "funded",
    go: async (page) => {
      await expect(page.getByTestId("breakdown-shielded")).toContainText("1.25");
      await expect(page.getByTestId("shielded-card")).toHaveCount(0);
    },
  },
  {
    id: "home-without-platform-card",
    scenario: "funded",
    go: async (page) => {
      await expect(page.getByTestId("breakdown-platform")).toContainText("0.40");
      await expect(page.getByTestId("platform-card-transfer")).toHaveCount(0);
      await expect(page.getByTestId("platform-card")).toHaveCount(0);
    },
  },
  {
    id: "receive-shielded",
    scenario: "funded",
    go: async (page) => {
      await page.getByTestId("sidebar-receive").click();
      const open = page.getByTestId("shielded-receive-open");
      await expect(open).toHaveAttribute("aria-pressed", "false");
      await open.click();
      await expect(open).toHaveAttribute("aria-pressed", "true");
      await expect(page.getByTestId("shielded-receive-address")).toContainText("tdash1zq0k8y");
    },
  },
  {
    id: "pay-shielded",
    scenario: "funded",
    go: async (page) => {
      // Shielded is one of Pay's From sources: no link to a separate window.
      await page.getByTestId("sidebar-pay").click();
      await page.getByTestId("pay-from-shielded").getByRole("radio").check();
      await expect(page.getByTestId("pay-from-shielded").getByRole("radio")).toBeChecked();
      await expect(page.getByTestId("pay-max")).toBeVisible();
      await expect(page.getByTestId("shielded-send")).toHaveCount(0);
    },
  },
];
