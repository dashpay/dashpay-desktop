// DP1-08 fixture states shared by dashpay.spec.ts and visual.spec.ts.

import { expect, type Page } from "@playwright/test";
import { authorize } from "./helpers";

/** Each Home card state (docs/design/DP1-08-status-card.md S2–S17, DP1-10-my-profile.md S19–S20),
 * its scenario, title and chip. */
export const CARDS: Record<string, { scenario: string; extra?: string; title: string; chip: string | null }> = {
  error: { scenario: "dashpay-no-identity", extra: "&fail=dashpay_status:none", title: "Could not read DashPay's state", chip: null },
  looking: { scenario: "dashpay-starting", title: "Looking for your DashPay account…", chip: null },
  notStarted: { scenario: "dashpay-not-started", title: "DashPay has not started", chip: null },
  unlockToLook: { scenario: "dashpay-identity-unsettled", title: "Unlock to find your DashPay account", chip: null },
  waitsForNetwork: { scenario: "platform-waits-for-network", title: "Looking for your DashPay account…", chip: null },
  lookFailed: { scenario: "dashpay-look-failed", title: "Couldn't find your DashPay account", chip: null },
  // No chip: Home's card and the sidebar are the ways in.
  join: { scenario: "dashpay-no-identity", title: "Get a DashPay username", chip: null },
  joinWaiting: { scenario: "dashpay-waiting-for-sync", title: "Get a DashPay username", chip: null },
  watchOnly: { scenario: "dashpay-watch-only", title: "DashPay needs this wallet's keys", chip: null },
  registering: { scenario: "dashpay-registering-unread", title: "Creating your username", chip: "Registering…" },
  creating: { scenario: "dashpay-registering", title: "Creating – @alice", chip: "@alice · Registering" },
  creatingUnlock: { scenario: "dashpay-registering-unlock", title: "Creating – @alice", chip: "@alice · Registering" },
  creatingPaused: { scenario: "dashpay-registering-paused", title: "Creating – @alice", chip: "@alice · Registering" },
  creatingHeld: { scenario: "dashpay-registering-held", title: "Creating – @alice", chip: "@alice · Registering" },
  creatingRepair: { scenario: "tools-stuck-funding", title: "Creating – @alice", chip: "@alice · Registering" },
  voting: { scenario: "dashpay-contest-pending", title: "Voting – @alice", chip: "@alice · Pending" },
  votingNoEnd: { scenario: "dashpay-contest-pending-no-end", title: "Voting – @alice", chip: "@alice · Pending" },
  noUsername: { scenario: "dashpay-no-username", title: "Your identity is ready", chip: "No username" },
  // DP1-10 S19, S20.
  lowCredits: { scenario: "dashpay-credits-low", title: "Your DashPay balance is low", chip: "@alice" },
  emptyCredits: { scenario: "dashpay-low-credits", title: "Your DashPay balance is fully depleted", chip: "@alice" },
};

/** Each identity chip (DASHPAY §4, DP1-08 S9–S18) and a scenario that shows it. */
export const CHIPS: Record<string, string> = {
  registering: "dashpay-registering-unread",
  registeringLabel: "dashpay-registering",
  contest: "dashpay-contest-pending",
  identity: "dashpay-registered",
  noUsername: "dashpay-no-username",
  updating: "dashpay-names-updating",
  namesUnknown: "dashpay-names-unknown",
};

/** The text a chip settles on once the identities are read; until then it says "Updating…". */
export const CHIP_TEXT: Record<string, string> = {
  registeringLabel: "@alice",
  identity: "@alice",
  noUsername: "No username",
  namesUnknown: "Username not loaded",
};

export async function mixedWait(page: Page, state: "mixing" | "plan failed" | "unconfirmed") {
  await page.evaluate((state) => {
    const f = window.__dwFixture!;
    if (state === "plan failed") f.fail("mixed_coins_sweep_plan", "none");
    if (state !== "mixing") return;
    const walletId = f.world.wallets[0].summary.walletId;
    f.world.coinjoin.settings.enabled = true;
    f.world.coinjoin.mixers[walletId] = {
      state: "mixing", stopReason: null, status: { kind: "idle" }, sessions: [], queueSize: 0,
      progress: { overallPercent: 50, denominatedPercent: 100, partiallyMixedPercent: 50, mixedPercent: 50, averageRounds: 2 },
    };
    f.emit({ kind: "coinJoin", network: f.world.launch.network.dirName, walletId });
  }, state);
  await setDash(page, 10_000_100, state === "unconfirmed" ? "confirming" : "spendable", "mixed");
  const part = state === "unconfirmed" ? "pending" : "in CoinJoin";
  await expect(page.getByTestId("join-shortfall")).toHaveText(`Only unmixed Dash can pay for a username. Your Dash can’t be used for this yet: 0.10 tDASH ${part}.`);
  await expect(page.getByTestId("join-create")).toBeDisabled();
  expect(await page.evaluate(() => window.__dwFixture!.calls.includes("mixed_coins_sweep_plan"))).toBe(state === "plan failed");
}

export async function mixedJoin(page: Page, phone: boolean) {
  const line = page.getByTestId("join-shortfall");
  await expect(line).toContainText("Add about 0.031");
  expect(await page.getByTestId("join-readiness").innerText()).not.toMatch(/mix|coinjoin/i);
  const reason = "Only unmixed Dash can pay for a username.";
  await setDash(page, 1_000_010, "spendable", "mixed");
  await expect(line).toHaveText(reason + " Add about 0.031 tDASH that isn't mixed.");
  await expect(page.getByTestId("join-receive")).toBeEnabled();
  await setDash(page, 10_000_100, "locked", "mixed");
  await expect(line).toContainText(reason + " Your Dash can’t be used for this yet:");
  await expect(page.getByTestId("join-create")).toBeDisabled();
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "toggleDiscreet" }));
  await expect(line).toContainText("locked.");
  await expect(line).not.toContainText(/[0-9]/);
  await setDash(page, 10_000_100, "spendable", "mixed");
  await expect(line).toHaveText(reason + " Move mixed Dash back to your Dash wallet first.");
  const move = page.getByTestId("join-move");
  await expect(move).toBeEnabled();
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "toggleDiscreet" }));
  await expect(line).toHaveText(reason + " Move mixed Dash back to your Dash wallet first.");
  await move.click();
  await expect(page.getByTestId("transfer-from")).toHaveAttribute("data-pool", "mixed");
  await expect(page.getByTestId("transfer-to")).toHaveAttribute("data-pool", "core");
  await page.getByTestId("transfer-continue").click();
  await expect(page.getByTestId("move-mixed-body")).toHaveAttribute("data-destination", "wallet");
  await authorize(page, page.getByTestId("move-mixed-confirm"));
  await expect(page.getByTestId("move-mixed-body")).toHaveAttribute("data-outcome", "done");
  await page.getByTestId("move-mixed-close").click();
  if (phone) await page.getByTestId("tab-contacts").tap();
  else await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "joinDashPay" }));
  await expect(line).toHaveText("Your Dash is arriving. You can create a username once it confirms.");
  await expect(page.getByTestId("join-create")).toBeDisabled();
  const output = await page.evaluate(() => {
    const f = window.__dwFixture!;
    const wallet = f.world.wallets[0];
    const [coin] = wallet.coins;
    coin.confirmations = 1;
    const b = wallet.summary.balances!;
    wallet.summary = { ...wallet.summary, balances: { ...b, confirmed: coin.amount, unconfirmed: 0 } };
    f.emit({ kind: "balances", network: f.world.launch.network.dirName, walletId: wallet.summary.walletId, balances: wallet.summary.balances });
    return [wallet.coins.length, coin.amount, coin.coinjoinDenominated, coin.coinjoinRounds, coin.coinjoinAccount];
  });
  expect(output).toEqual([1, 10_000_100 - 19_200, false, null, false]);
  await expect(page.getByTestId("join-create")).toBeEnabled();
  await page.getByTestId("join-create").click();
  if (!phone) await page.getByTestId("privacy-without").click();
  await expect(page.getByTestId("registration-name-field")).toBeVisible();
}

/** On "Make your username private": the Dash wallet, then the name step. With Shielded able to pay
 * that is the Dash wallet row and Continue; while it cannot, "Continue without privacy". */
export async function payFromDashWallet(page: Page) {
  const step = page.getByTestId("registration-pay-with");
  await expect(step).toHaveAttribute("data-kind", /^(sources|tip)$/);
  if ((await step.getAttribute("data-kind")) === "tip") await page.getByTestId("privacy-without").click();
  else {
    await page.getByTestId("pay-with-core").getByRole("radio").check();
    await page.getByTestId("registration-next").click();
  }
  await page.getByTestId("registration-name-field").waitFor();
}

/** On "Make your username private": `source` behind Advanced when it is Platform, then Continue. */
export async function payFrom(page: Page, source: "shielded" | "platform") {
  await expect(page.getByTestId("registration-pay-with")).toHaveAttribute("data-kind", /^(sources|tip)$/);
  if (source === "platform") await page.getByTestId("privacy-advanced").click();
  await page.getByTestId(`pay-with-${source}`).getByRole("radio").check();
  await page.getByTestId("registration-next").click();
  await page.getByTestId("registration-name-field").waitFor();
}

/** Changes the fixture's Shielded world by `world`, then lets every screen read it again. */
export async function setShielded(page: Page, world: Record<string, unknown>) {
  await page.evaluate((w) => {
    const f = window.__dwFixture!;
    f.world.pending.shielded = { ...f.world.pending.shielded!, ...w };
    f.emit({ kind: "eventsOverflowed" } as never);
  }, world);
}

/** The main wallet's Dash as `count` coins of 60,000 duffs, each spendable. */
export async function splitDash(page: Page, count: number) {
  await setDash(page, count * 60_000);
  await page.evaluate((count) => {
    const f = window.__dwFixture!;
    const w = f.world.wallets[0];
    w.coins = Array.from({ length: count }, (_, vout) => ({ ...w.coins[0], outpoint: { ...w.coins[0].outpoint, vout }, amount: 60_000 }));
    f.emit({ kind: "balances", walletId: w.summary.walletId, network: f.world.launch.network.dirName, balances: w.summary.balances! });
  }, count);
}

/** The Dash wallet holds `duffs` alone: spendable, still confirming as a payment that arrives, or locked. */
export async function setDash(page: Page, duffs: number, how: "spendable" | "confirming" | "locked" = "spendable", source: "plain" | "restored" | "mixed" = "plain") {
  await page.evaluate(({ duffs, how, source }) => {
    const confirming = how === "confirming";
    const mixed = source !== "plain";
    const spendable = how === "spendable";
    const f = window.__dwFixture!;
    const w = f.world.wallets[0];
    const zero = Object.fromEntries(Object.entries(w.summary.balances!).map(([k, v]) => [k, typeof v === "number" ? 0 : v])) as unknown as NonNullable<typeof w.summary.balances>;
    w.summary = { ...w.summary, balances: { ...zero, [confirming ? "unconfirmed" : "confirmed"]: duffs, total: duffs } };
    w.coins = duffs === 0 ? [] : [{
      outpoint: { txid: "7a".repeat(32), vout: 0 },
      address: "yXbH3JxbVWgEzq6aZDyEbNQx5PtUfZvvXZ",
      amount: duffs,
      confirmations: mixed && !confirming ? 6 : 0,
      blockHeight: null,
      timestamp: null,
      instantLocked: !mixed && !confirming,
      chainLocked: false,
      userLocked: how === "locked",
      reserved: false,
      label: null,
      isChange: false,
      isCoinbase: false,
      coinjoinDenominated: mixed,
      coinjoinRounds: mixed ? f.world.coinjoin.settings.rounds : null,
      coinjoinAccount: source === "mixed",
      spendable,
      assetLockSpendable: !mixed && spendable,
      excluded: null,
      pendingUnproven: false,
      dustLocked: false, masternodeHeld: false, receivedUnconfirmed: confirming,
    }];
    f.world.coinjoin.restoredOutpoints = source === "restored" ? [`${w.coins[0].outpoint.txid}:0`] : [];
    f.emit({ kind: "balances", network: f.world.launch.network.dirName, walletId: w.summary.walletId, balances: w.summary.balances });
  }, { duffs, how, source });
}

/** The wallet starts syncing again, or has synced. */
export async function setSyncing(page: Page, on: boolean) {
  await page.evaluate((syncing) => {
    const f = window.__dwFixture!;
    const s = f.world.sync;
    f.world.sync = { ...s, caughtUp: !syncing, activePhase: syncing ? "masternodes" : null, phases: s.phases.map((p) => (p.phase === "masternodes" ? { ...p, done: !syncing } : p)) };
    f.world.dashpay.status = { kind: "noIdentity", reason: syncing ? "waitingForSync" : null };
    f.emit({ kind: "sync", network: f.world.launch.network.dirName, status: f.world.sync });
  }, on);
}

/** Where the payment step's title and buttons are, and where its line starts. */
export const stepPlaces = (page: Page) =>
  page.evaluate(() =>
    ['[data-testid="registration-pay-with"] .registration-title', ".registration-actions", ".registration-actions > :first-child", ".registration-actions > :last-child", '[data-testid="registration-no-funds"]'].map((sel) => {
      const r = document.querySelector(sel)!.getBoundingClientRect();
      return sel.includes("no-funds") ? [sel, r.x, r.y, r.width] : [sel, r.x, r.y, r.width, r.height];
    }),
  );

/** Shielded funds that would pay, held by an earlier payment or not scanned yet. */
export const WAITING_SHIELDED = {
  held: { balance: "0", notes: undefined, held: [{ activityId: "h", transition: "1".repeat(64), credits: "30000000000" }], heldCredits: "30000000000" },
  scanning: { balance: "0", notes: undefined, ready: false, scanning: true },
};
export const WAITING_SAYS = { held: "held by an earlier payment", scanning: "still syncing" };

/** Moves `amount` (0.033) of the wallet's 0.035 Dash into Shielded, to end as `ends`, and stops while the move runs:
 * `finish` lets it end. With the coins spent, neither balance covers a username until it lands. */
export async function shieldForUsername(page: Page, ends: "applied" | "notApplied", press: (testId: string) => Promise<unknown>, amount = "0.033") {
  await setDash(page, 3_500_000);
  await page.evaluate((how) => {
    window.__dwFixture!.world.pending.shielded!.shield = how;
  }, ends);
  await press("shortcut-transfer");
  await page.getByTestId("transfer-body").waitFor();
  if ((await page.getByTestId("transfer-body").getAttribute("data-route")) !== "coreToShielded") {
    await press("transfer-to");
    await press("transfer-picker-shielded");
  }
  await page.getByTestId("transfer-amount").fill(amount);
  await expect(page.getByTestId("transfer-continue")).toBeEnabled();
  await press("transfer-continue");
  const release = await page.evaluateHandle(() => window.__dwFixture!.hold("shield_from_core"));
  await authorize(page, page.getByTestId("shielded-go"));
  await expect.poll(() => page.evaluate(() => window.__dwFixture!.calls.includes("shield_from_core"))).toBe(true);
  await setDash(page, 200_000);
  return { finish: () => release.evaluate((resume) => resume()) };
}

type Read = "shielded_status" | "registration_quote";
/** Runs `act`, and returns once the page asked for each of `reads` after it, was answered, and drew the answers. */
export async function andRead(page: Page, reads: readonly Read[], act: () => Promise<unknown>) {
  const held = await page.evaluateHandle((names) => {
    const f = window.__dwFixture!;
    const counts = () => names.map((name) => f.calls.filter((c) => c === name).length);
    const before = counts();
    const releases = names.map((name) => f.hold(name, undefined, true));
    return { asked: () => counts().every((n, i) => n > before[i]), release: () => releases.forEach((go) => go()) };
  }, reads);
  await act();
  await expect.poll(() => held.evaluate(({ asked }) => asked())).toBe(true);
  await held.evaluate(async ({ release }) => {
    release();
    for (let i = 0; i < 4; i++) await new Promise((r) => requestAnimationFrame(() => setTimeout(r)));
  });
}

const shieldedEvent = (page: Page) =>
  page.evaluate(() => {
    const f = window.__dwFixture!;
    f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } });
  });

/** A Shielded pass ended: what it found is read. */
export async function shieldedPassEnds(page: Page) {
  await page.evaluate(() => void (window.__dwFixture!.world.pending.shielded!.refreshUntil = undefined));
  await andRead(page, ["shielded_status", "registration_quote"], () => shieldedEvent(page));
}

/** Reads the Shielded status again, and no quote. */
export const shieldedStatusRead = (page: Page) =>
  andRead(page, ["shielded_status"], () =>
    page.evaluate(() => {
      const f = window.__dwFixture!;
      f.emit({ kind: "vaultLockState", network: f.world.launch.network.dirName, state: "unlocked" });
    }),
  );

/** The wallet finishes a lock of `duffs` by itself. The scan finds its note while its pass still runs, which
 * then ends with no event: the poll of the sync reads that. */
export async function lockFinishesAndIsFound(page: Page, duffs: number) {
  const calls = (name: string) => page.evaluate((n) => window.__dwFixture!.calls.filter((c) => c === n).length, name);
  const finish = await page.evaluateHandle(() => window.__dwFixture!.hold("resume_shield"));
  await page.evaluate((duffs) => {
    const { world } = window.__dwFixture!;
    const s = world.pending.shielded!;
    // No payment asks for the passphrase: the wallet may finish it.
    world.paymentAuth = false;
    s.shield = "applied";
    s.pendingShields = [{ txid: "c".repeat(64), duffs, proved: true, consumptionUnknown: false }];
  }, duffs);
  await shieldedEvent(page);
  await expect.poll(() => calls("resume_shield")).toBe(1);
  await andRead(page, ["shielded_status"], async () => {
    await page.evaluate((duffs) => {
      const s = window.__dwFixture!.world.pending.shielded!;
      s.refreshUntil = Date.now() + 3_600_000;
      s.unseenCredits = String(duffs * 1000 - 10_000_000);
    }, duffs);
    await finish.evaluate((go) => go());
  });
  await page.evaluate(() => void (window.__dwFixture!.world.pending.shielded!.unseenCredits = "0"));
  await andRead(page, ["shielded_status", "registration_quote"], () => shieldedEvent(page));
  await page.evaluate(() => void (window.__dwFixture!.world.pending.shielded!.refreshUntil = undefined));
  const before = await calls("shielded_sync_info");
  await expect.poll(() => calls("shielded_sync_info"), { timeout: 10_000 }).toBeGreaterThan(before);
  await page.evaluate(async () => {
    for (let i = 0; i < 4; i++) await new Promise((r) => requestAnimationFrame(() => setTimeout(r)));
  });
}

/** A move into Shielded that the wallet can't finish by itself: a payment asks for the passphrase. It has the wallet's
 * Dash, so nothing else pays for a username. */
export async function shieldAsksForFinish(page: Page) {
  await page.evaluate(() => {
    const { world } = window.__dwFixture!;
    world.lock = { ...world.lock, encrypted: true, state: "unlocked" };
    world.paymentAuth = true;
    const s = world.pending.shielded!;
    s.shield = "applied";
    s.pendingShields = [{ txid: "c".repeat(64), duffs: 5_000_000, proved: true, consumptionUnknown: false }];
  });
  await shieldedEvent(page);
}

/** The pass after a move into Shielded failed: what landed is not found there yet, and no pass runs. */
export const passFailed = (page: Page) =>
  page.evaluate(() => void Object.assign(window.__dwFixture!.world.pending.shielded!, { refreshUntil: undefined, lastPassFailed: true, balance: "0", notes: undefined }));

/** What Platform names as the end of a vote whose winner it could not settle, in seconds (i64::MAX ms). */
export const LEFT_OPEN = 9_223_372_036_854_775;

/** The wallet's own open vote is one Platform left open for good. */
export async function voteLeftOpen(page: Page) {
  await page.evaluate((endsAt) => {
    const f = window.__dwFixture!;
    const d = f.world.dashpay;
    if (d.status.kind !== "contestPending") throw new Error("no open vote");
    d.status = { ...d.status, endsAt };
    f.emit({ kind: "eventsOverflowed" } as never);
  }, LEFT_OPEN);
}

/** Runs `check` while every registration quote is asked again, as each pass over the Platform addresses
 * asks them, and none has answered. */
export async function whileQuotesAreRead(page: Page, check: () => Promise<void>) {
  const read = await page.evaluateHandle(() => {
    const f = window.__dwFixture!;
    const release = f.hold("registration_quote", undefined, true);
    const from = f.calls.length;
    f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "platformAddresses" } });
    return { release, from };
  });
  await expect.poll(() => read.evaluate(({ from }) => window.__dwFixture!.calls.slice(from).filter((c) => c === "registration_quote").length)).toBeGreaterThanOrEqual(3);
  await page.waitForTimeout(300);
  await check();
  await read.evaluate(({ release }) => release());
}

/** Records the Join page's first button on every frame, whether it takes a press, its label and place, until
 * the returned call stops it and gives what it saw. */
export async function recordFirstButton(page: Page) {
  await page.evaluate(() => {
    const seen: string[] = [];
    let frame = 0;
    (window as unknown as { __button: () => string[] }).__button = () => (cancelAnimationFrame(frame), look(), cancelAnimationFrame(frame), seen);
    const look = () => {
      const b = document.querySelector<HTMLButtonElement>(".join-actions > .dash-button");
      if (b && !b.disabled) {
        const r = b.getBoundingClientRect();
        const now = `${b.innerText.trim()} @${Math.round(r.x)},${Math.round(r.y)} ${Math.round(r.width)}x${Math.round(r.height)}`;
        if (seen.at(-1) !== now) seen.push(now);
      }
      frame = requestAnimationFrame(look);
    };
    look();
  });
  return () => page.evaluate(() => (window as unknown as { __button: () => string[] }).__button());
}

/** One Platform address holds `credits`, and every screen reads it again. */
export async function setPlatform(page: Page, credits: string) {
  await page.evaluate((c) => {
    const f = window.__dwFixture!;
    const p = f.world.pending.platform!;
    p.addresses = p.addresses.map((a, i) => ({ ...a, credits: i === 0 ? c : "0" }));
    f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "platformAddresses" } });
  }, credits);
}

/** What an identity alone takes from Platform, not a username (fixture/registration.ts). */
export const IDENTITY_ONLY_CREDITS = "1000000000";

/** From the Join page: the privacy step with the Shielded world changed by `world`, showing the
 * tip card `kind` (C-funding F16). */
export async function privacyTip(page: Page, world: Record<string, unknown>, kind: string) {
  await setShielded(page, world);
  await page.getByTestId("join-create").click();
  await expect(page.getByTestId("privacy-tip")).toHaveAttribute("data-kind", kind);
  await page.mouse.move(0, 0);
}

/** From the Join page: a registration paid from the Platform balance whose run fails, up to its
 * failed screen: its create fails in a block (C-funding F10), or its plan changed (F22). */
export async function platformRunFails(page: Page, label: string, outcome: "paidFailure" | "replanRefused") {
  await page.evaluate((o) => (window.__dwFixture!.world.dashpay.platformCreates = [o]), outcome);
  await runFails(page, label, "platform");
}

/** A run paid from the Shielded balance whose create comes to `outcome` (C-funding F12). */
export async function shieldedRunFails(page: Page, label: string, outcome: "consumed" | "elsewhere" | "notFound") {
  await page.evaluate((o) => (window.__dwFixture!.world.dashpay.shieldedCreates = [o]), outcome);
  await runFails(page, label, "shielded", outcome === "elsewhere" ? "found" : "failed");
}

async function runFails(page: Page, label: string, source: "shielded" | "platform", kind = "failed") {
  await page.getByTestId("join-create").click();
  await payFrom(page, source);
  await page.getByTestId("registration-name-field").fill(label);
  await expect(page.getByTestId("registration-next")).toBeEnabled();
  await page.getByTestId("registration-next").click();
  await page.getByTestId("registration-fee").waitFor();
  await authorize(page, page.getByTestId("registration-pay"));
  await page.evaluate(() => {
    const d = window.__dwFixture!.world.dashpay.registrations.at(-1)!.draft;
    while (window.__dwFixture!.advanceRegistration(d));
  });
  await expect(page.getByTestId("registration-screen")).toHaveAttribute("data-kind", kind);
  // No step under the pointer.
  await page.mouse.move(0, 0);
}

/** The phrase has an identity this wallet does not know: the next start finds it. */
export const foundElsewhere = (page: Page) =>
  page.evaluate(() => {
    window.__dwFixture!.world.dashpay.elsewhere = {
      identity: "4EfA9Jrvv3nnCFdSf7fad59851iiTRZ6Wcu6YVJ4iSeF",
      index: 0,
      names: ["alice-phone"],
      mainName: "alice-phone",
      namesUpdating: false,
      namesCheck: null,
      isMain: true,
      balance: "450000000",
      balanceAsOf: Date.now(),
      balanceStale: false,
      hasDashpayKeys: true,
      profile: null,
      unverified: false,
      creditLevel: "ok",
    };
  });
