import { expect, test, type Page } from "@playwright/test";
import { authorize, fixtureUrl, openTransfer, transferSourceNotOffered, sendFromDash } from "./helpers";
import { PAYEE } from "./wallet";

// DEC-1058 fix round 1 (Sol's review): the cases the first batch's tests did not reach. Each test
// here failed on d74b2dab.

/** The toast region's text right now: no retry. */
const toastText = (page: Page) => page.locator(".toast-host").evaluate((e) => e.textContent ?? "");

const pay = (page: Page, duffs: number) => page.evaluate(`window.__dwFixture.receivePayment(${duffs})`) as Promise<string>;

async function open(page: Page, scenario = "funded") {
  await page.goto(fixtureUrl(scenario, "light"));
  await page.getByTestId("hero").waitFor();
}

test.describe("payment toast privacy", () => {
  test("a toast already on screen is masked when Discreet turns on", async ({ page }) => {
    // The page's clock is ours: a toast lives 3 s, and under load the steps below can take longer
    // than that of real time. Once it is on screen, time stops until the test lets it run.
    const start = new Date("2026-10-06T12:00:00.000Z");
    await page.clock.install({ time: start });
    await open(page);
    await page.clock.pauseAt(new Date(start.getTime() + 60_000));
    await pay(page, 999_819);
    await expect(page.locator(".toast")).toHaveText("Received 0.0099 tDASH");
    await page.getByTestId("toolbar-discreet").click();
    await expect(page.locator(".toast")).toHaveText("Received a payment");
    expect(await toastText(page)).not.toContain("0.00999819");
    // And back: the toast is the same one, not a new announcement.
    await page.getByTestId("toolbar-discreet").click();
    await expect(page.locator(".toast")).toHaveText("Received 0.0099 tDASH");
    // It goes when its time is up, and not before.
    await page.clock.runFor(4000);
    await expect(page.locator(".toast")).toHaveCount(0);
  });

  test("a toast on screen is dismissed when the wallet locks", async ({ page }) => {
    await open(page);
    await pay(page, 999_819);
    await expect(page.locator(".toast")).toHaveText("Received 0.0099 tDASH");
    await page.getByTestId("toolbar-lock").click();
    await expect(page.getByTestId("lock-screen")).toBeVisible();
    // Read now, not retried: a retrying assertion would pass once the toast timed out by itself.
    expect(await toastText(page)).toBe("");
    // A payment that arrives while locked is not announced either.
    await pay(page, 150_000_000);
    await page.waitForTimeout(400);
    expect(await toastText(page)).toBe("");
    await authorizeUnlock(page);
  });

  test("a payment that arrives in Discreet mode is masked from the start", async ({ page }) => {
    await open(page);
    await page.getByTestId("toolbar-discreet").click();
    await pay(page, 999_819);
    await expect(page.locator(".toast")).toHaveText("Received a payment");
  });
});

/** An engine `sync` event that says `behind` blocks short of the tip (0: caught up). */
const syncEvent = (page: Page, behind: number, caughtUp = behind === 0) =>
  page.evaluate(`(() => {
    const f = window.__dwFixture;
    const s = f.world.sync;
    const tip = s.tipHeight;
    f.world.sync = { ...s, caughtUp: ${caughtUp}, activePhase: ${caughtUp} ? null : "filters", phases: s.phases.map((p) => ({ ...p, currentHeight: tip - ${behind}, targetHeight: tip, done: ${behind} === 0 })) };
    f.emit({ kind: "sync", network: f.world.launch.network.dirName, status: f.world.sync });
  })()`);

test.describe("sync hold", () => {
  test("Synced does not outlive 60 s with no further engine signal", async ({ page }) => {
    await page.clock.install();
    await open(page);
    const bar = page.getByTestId("status-bar");
    await expect(bar).toContainText("Synced");
    // One block behind: held at Synced.
    await syncEvent(page, 1);
    await page.clock.runFor(2000);
    await expect(bar).toContainText("Synced");
    // Nothing else happens for 61 s: the hold expires on its own.
    await page.clock.runFor(61_000);
    await expect(bar).toContainText("Syncing");
    await expect(bar).not.toContainText("Synced");
  });
});

test.describe("catch-up is not news", () => {
  /** An incoming row of the fixture's history, not yet announced. */
  const unseen = (page: Page) =>
    page.evaluate(`(() => { const w = window.__dwFixture.world.wallets[0]; const r = w.rows.find((x) => x.txType === "recvWithAddress" && x.amount > 0); return r.txid; })()`) as Promise<string>;
  // A catch-up batch is a block's: its payment is confirmed (an unconfirmed one is not announced until it locks).
  const catchUp = (page: Page, txid: string) =>
    page.evaluate(`(() => { const f = window.__dwFixture; const w = f.world.wallets[0]; w.rows = w.rows.map((r) => r.txid === ${JSON.stringify(txid)} ? { ...r, status: { ...r.status, kind: "confirmed", confirmations: 1 } } : r); f.emit({ kind: "newTransactions", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, txids: [${JSON.stringify(txid)}], live: [false], count: 1, catchUp: true }); })()`);
  const noticeCalls = (page: Page) => page.evaluate(`window.__dwFixture.calls.filter((c) => c === "tx_notices").length`) as Promise<number>;

  test("a far-behind sync event, its read still pending, and a catch-up batch announce nothing", async ({ page }) => {
    await open(page);
    const txid = await unseen(page);
    // The sync read the event triggers is held: the display cache still says synced.
    await page.evaluate(`window.__dwFixture.hold("sync_status")`);
    await syncEvent(page, 5000);
    await catchUp(page, txid);
    await page.waitForTimeout(500);
    expect(await noticeCalls(page)).toBe(0);
    await expect(page.locator(".toast")).toHaveCount(0);
    await expect(page.getByTestId("toolbar-bell-badge")).toHaveCount(0);
  });

  test("a payment of a block the engine took over a minute on is still announced, though the bar stopped holding", async ({ page }) => {
    await page.clock.install();
    await open(page);
    const txid = await unseen(page);
    const bar = page.getByTestId("status-bar");
    await syncEvent(page, 1);
    await page.clock.runFor(61_000);
    // The display no longer holds Synced for this block...
    await expect(bar).toContainText("Syncing");
    await catchUp(page, txid);
    await page.clock.runFor(500);
    // ...but the payment found in it is still news.
    expect(await noticeCalls(page)).toBe(1);
    await expect(page.locator(".toast")).toHaveText("Received 0.20 tDASH");
  });

  test("a payment found while far behind is history, however long since the last caught-up reading", async ({ page }) => {
    await page.clock.install();
    await open(page);
    const txid = await unseen(page);
    await syncEvent(page, 5000);
    await page.clock.runFor(61_000);
    await catchUp(page, txid);
    await page.clock.runFor(500);
    expect(await noticeCalls(page)).toBe(0);
  });

  test("a catch-up batch while caught up is a new block: announced", async ({ page }) => {
    await open(page);
    const txid = await unseen(page);
    await catchUp(page, txid);
    await expect(page.locator(".toast")).toHaveText("Received 0.20 tDASH");
    expect(await noticeCalls(page)).toBe(1);
  });
});

test.describe("round 3: the first read at startup", () => {
  const readsOfSync = (page: Page) => page.evaluate(`window.__dwFixture.calls.filter((c) => c === "sync_status").length`) as Promise<number>;

  test("an event that supersedes the first read does not leave Not syncing: a fresh read follows", async ({ page }) => {
    // The first sync_status call is held; its reply (running) is as of the call.
    await page.goto(fixtureUrl("funded", "light", "&hold=sync_status"));
    await page.getByTestId("status-bar").waitFor();
    // A queued event carries a snapshot that is already behind the engine's live state.
    await page.evaluate(`(() => { const f = window.__dwFixture; f.emit({ kind: "sync", network: f.world.launch.network.dirName, status: { ...f.world.sync, running: false, caughtUp: false } }); })()`);
    await page.evaluate(`window.__dwFixture.release("sync_status")`);
    // The engine is running: one more read, begun after the event, says so.
    await expect(page.getByTestId("status-bar")).toContainText("Synced");
    expect(await readsOfSync(page)).toBe(2);
  });
});

test.describe("round 2: stale sync replies", () => {
  const emitCurrent = (page: Page) => page.evaluate(`(() => { const f = window.__dwFixture; f.emit({ kind: "sync", network: f.world.launch.network.dirName, status: f.world.sync }); })()`);
  const readsOfSync = (page: Page) => page.evaluate(`window.__dwFixture.calls.filter((c) => c === "sync_status").length`) as Promise<number>;

  test("an older caught-up reply released after a stall does not restore Synced, or catch-up news", async ({ page }) => {
    await page.clock.install();
    await open(page);
    const bar = page.getByTestId("status-bar");
    await expect(bar).toContainText("Synced");
    const txid = (await page.evaluate(
      `(() => { const w = window.__dwFixture.world.wallets[0]; return w.rows.find((x) => x.txType === "recvWithAddress" && x.amount > 0).txid; })()`,
    )) as string;
    const release = await page.evaluateHandle(`window.__dwFixture.hold("sync_status")`);
    // A read starts while the engine says caught up, and its reply is held (IPC is slow).
    const before = await readsOfSync(page);
    await emitCurrent(page);
    await expect.poll(() => readsOfSync(page)).toBeGreaterThan(before);
    // Then the engine says one block behind, and 45 s later says it again (a stall reading).
    await syncEvent(page, 1);
    await page.clock.runFor(45_000);
    await syncEvent(page, 1);
    // The old reply arrives.
    await release.evaluate((f) => (f as unknown as () => void)());
    await page.clock.runFor(120_000);
    await expect(bar).toContainText("Syncing");
    await expect(bar).not.toContainText("Synced");
    // The old reply did not restore a caught-up reading: once the notification allowance (10 minutes
    // since the last one) has passed, a catch-up batch is history, not news.
    await page.clock.runFor(10 * 60_000);
    await page.evaluate(`(() => { const f = window.__dwFixture; f.emit({ kind: "newTransactions", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, txids: [${JSON.stringify(txid)}], live: [false], count: 1, catchUp: true }); })()`);
    await page.clock.runFor(500);
    expect(await page.evaluate(`window.__dwFixture.calls.filter((c) => c === "tx_notices").length`)).toBe(0);
    expect(await toastText(page)).toBe("");
  });
});

test.describe("round 2: catch-up near the tip", () => {
  test("a wallet that starts one block behind does not announce history", async ({ page }) => {
    await open(page, "sync-one-behind");
    await expect(page.getByTestId("status-bar")).toContainText("Syncing");
    const txid = (await page.evaluate(
      `(() => { const w = window.__dwFixture.world.wallets[0]; return w.rows.find((x) => x.txType === "recvWithAddress" && x.amount > 0).txid; })()`,
    )) as string;
    await page.evaluate(`(() => { const f = window.__dwFixture; f.emit({ kind: "newTransactions", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, txids: [${JSON.stringify(txid)}], live: [false], count: 1, catchUp: true }); })()`);
    await page.waitForTimeout(500);
    expect(await page.evaluate(`window.__dwFixture.calls.filter((c) => c === "tx_notices").length`)).toBe(0);
    expect(await toastText(page)).toBe("");
    await expect(page.getByTestId("toolbar-bell-badge")).toHaveCount(0);
  });
});

test.describe("read marking", () => {
  test("the popover marks read only the rows it shows", async ({ page }) => {
    await open(page, "dashpay-registered");
    for (let i = 1; i <= 6; i++) await pay(page, i * 1_000_000);
    // The identity's three unread events and six payments.
    await expect(page.getByTestId("toolbar-bell-badge")).toHaveText("9");
    await page.getByTestId("toolbar-bell").click();
    await expect(page.getByTestId("bell-payment")).toHaveCount(5);
    // The sixth was not shown: it is still unread (the events were shown).
    await expect(page.getByTestId("toolbar-bell-badge")).toHaveText("1");
    await page.getByTestId("bell-see-all").click();
    await expect(page.getByTestId("bell-payment")).toHaveCount(6);
    await expect(page.getByTestId("toolbar-bell-badge")).toHaveCount(0);
  });

  test("a payment that arrives while locked is not shown, nor marked read, until the unlock", async ({ page }) => {
    await open(page);
    await page.getByTestId("toolbar-bell").click();
    await expect(page.getByTestId("notifications-payments")).toBeAttached();
    await page.getByTestId("toolbar-lock").click();
    await expect(page.getByTestId("lock-screen")).toBeVisible();
    await pay(page, 150_000_000);
    await page.waitForTimeout(500);
    // The lock screen stands in place of the page and the toolbar: no row, no badge, no toast.
    await expect(page.getByTestId("notifications-payments")).toHaveCount(0);
    await expect(page.getByTestId("toolbar-bell-badge")).toHaveCount(0);
    await expect(page.locator(".toast")).toHaveCount(0);
    await authorizeUnlock(page, "notifications-payments");
    // Unlocked, the page shows it: now read.
    await expect(page.getByTestId("bell-payment")).toHaveCount(1);
    await expect(page.getByTestId("toolbar-bell-badge")).toHaveCount(0);
  });

  test("a payment that arrives behind a transaction's details stays unread until they close", async ({ page }) => {
    await open(page);
    await pay(page, 150_000_000);
    await page.getByTestId("toolbar-bell").click();
    await expect(page.getByTestId("bell-payment")).toHaveCount(1);
    await expect(page.getByTestId("toolbar-bell-badge")).toHaveCount(0);
    await page.getByTestId("bell-payment").locator(".bell-row-open").click();
    await expect(page.locator(".sheet")).toBeVisible();
    await pay(page, 250_000_000);
    await page.waitForTimeout(500);
    // The badge is in the inert toolbar: read now, not retried.
    expect(await page.getByTestId("toolbar-bell-badge").evaluate((e) => e.textContent)).toBe("1");
    await page.keyboard.press("Escape");
    await expect(page.locator(".sheet")).toHaveCount(0);
    await expect(page.getByTestId("toolbar-bell-badge")).toHaveCount(0);
  });
});

test.describe("Receive waits for the notice lookup", () => {
  test("a tx_notices answer slower than the grace still shows Received before the next address", async ({ page }) => {
    await open(page);
    await page.getByTestId("sidebar-receive").click();
    const address = page.getByTestId("receive-address");
    const first = (await address.textContent())!;
    const release = await page.evaluateHandle(`window.__dwFixture.hold("tx_notices")`);
    await pay(page, 999_819);
    // Well past the 1.5 s grace: the lookup is outstanding, so the address has not moved.
    await page.waitForTimeout(2500);
    await expect(address).toHaveText(first);
    await release.evaluate((f) => (f as unknown as () => void)());
    await expect(page.getByTestId("receive-received")).toHaveText("✓ Received 0.0099 tDASH");
    await expect(address).toHaveText(first);
    await expect(address).not.toHaveText(first, { timeout: 8000 });
  });
});

test.describe("Pay's confirm sheet warns about fees", () => {
  async function review(page: Page, amount: string, subtract = false) {
    await open(page);
    await page.getByTestId("sidebar-pay").click();
    await page.getByTestId("pay-address").fill(PAYEE);
    await sendFromDash(page);
    await page.getByTestId("pay-amount").fill(amount);
    if (subtract) await page.getByTestId("pay-subtract-fee").check();
    await expect(page.getByTestId("pay-continue")).toBeEnabled();
    await page.getByTestId("pay-continue").click();
    await expect(page.getByTestId("pay-confirm")).toBeVisible();
  }

  test("a Send in progress has one status line and no footer actions", async ({ page }) => {
    await review(page, "0.5");
    await page.evaluate(`window.__dwFixture.hold("draft_prepare")`);
    await page.getByTestId("pay-confirm-passphrase").fill("demo");
    await page.getByTestId("pay-confirm-send").click();
    await expect(page.getByTestId("pay-confirm").getByRole("status").filter({ hasText: "Sending…" })).toBeVisible();
    await expect(page.getByTestId("pay-confirm-send")).toBeHidden();
    await expect(page.getByTestId("pay-confirm-cancel")).toBeHidden();
  });

  test("22% of a small payment says so", async ({ page }) => {
    await review(page, "0.001");
    await expect(page.getByTestId("pay-confirm-fee")).toContainText("0.000226");
    await expect(page.getByTestId("pay-confirm-fee-warning")).toHaveText("Fees are 22% of this amount.");
  });

  test("a payment well above ten times the fee has no warning", async ({ page }) => {
    await review(page, "0.5");
    await expect(page.getByTestId("pay-confirm-fee")).toBeVisible();
    await expect(page.getByTestId("pay-confirm-fee-warning")).toHaveCount(0);
  });

  test("with the fee subtracted it counts against what the payee receives", async ({ page }) => {
    await review(page, "0.001", true);
    // The payee gets 100,000 - 22,600 duffs: the fee is 29% of that.
    await expect(page.getByTestId("pay-confirm-amount")).toContainText("0.000774");
    await expect(page.getByTestId("pay-confirm-fee-warning")).toHaveText("Fees are 29% of this amount.");
  });
});

test.describe("disabled reasons are visible and described", () => {
  /** The visible text a disabled control is described by. */
  async function reasonOf(page: Page, testId: string) {
    const button = page.getByTestId(testId);
    await expect(button).toBeDisabled();
    const id = await button.getAttribute("aria-describedby");
    expect(id, `${testId} is described`).toBeTruthy();
    const text = page.locator(`[id="${id}"]`);
    await expect(text).toBeVisible();
    return (await text.textContent())!.trim();
  }

  test("Shielded's actions are described by the syncing text, and a proved lock waits for it", async ({ page }) => {
    const syncing = "Shielded is still syncing. Try again when it finishes.";
    await page.goto(fixtureUrl("shielded-syncing-pending", "light"));
    await page.getByTestId("hero-amount").waitFor();
    // A proved lock waits for the sync by itself: pending, with no Finish to describe.
    await page.getByTestId("breakdown-shielded").click();
    await expect(page.getByTestId("pending-row")).toHaveAttribute("data-state", "pending");
    await expect(page.getByTestId("pending-finish")).toHaveCount(0);
    await page.getByTestId("balance-info-sheet").locator(".sheet-close").click();
    for (const route of ["coreToShielded", "shieldedToCore"] as const) {
      await openTransfer(page, route);
      for (const id of ["transfer-max", "transfer-continue"]) expect(await reasonOf(page, id)).toContain(syncing);
      await page.getByTestId("transfer-cancel").click();
    }
    await page.getByTestId("sidebar-receive").click();
    await page.getByTestId("shielded-receive-open").click();
    // Receive is not one of them: the address shows while the first scan runs.
    await expect(page.getByTestId("shielded-receive-progress")).toHaveText("Syncing Shielded…");
    await expect(page.getByTestId("shielded-receive-address")).toBeVisible();
    // Pay from Shielded waits in Pay's own footer.
    await page.getByTestId("sidebar-pay").click();
    await page.getByTestId("pay-address").fill("tdash1zq0k8yv6m2e3x9n4c5w7a8s0d2f4g6h8j0k2l4m6n8p0q2r4s6t8u0v2w4x6y8z0a2c4e6g8j0m2");
    await page.getByTestId("pay-amount").fill("0.2");
    await expect.poll(() => reasonOf(page, "pay-continue")).toContain(syncing);
  });

  test("Send and Move from Shielded say why they wait with nothing in Shielded", async ({ page }) => {
    await page.goto(fixtureUrl("shielded-empty", "light"));
    await page.getByTestId("hero-amount").waitFor();
    await transferSourceNotOffered(page, "shielded");
    await page.getByTestId("transfer-cancel").click();
    await openTransfer(page, "coreToShielded");
    await expect(page.getByTestId("transfer-unavailable")).toHaveCount(0);
    await expect(page.getByTestId("transfer-amount")).toBeEnabled();
    await page.getByTestId("transfer-cancel").click();
    // Pay's From lists Shielded with why it can't pay.
    await page.getByTestId("sidebar-pay").click();
    await expect(page.getByTestId("pay-from-shielded").getByRole("radio")).toBeEnabled();
    await expect(page.getByTestId("pay-from-shielded-reason")).toHaveText("No balance to send from.");
  });

  test("Transfer's Continue says what is missing, and its review waits while Shielded syncs", async ({ page }) => {
    await open(page);
    await openTransfer(page, "coreToShielded");
    expect(await reasonOf(page, "transfer-continue")).toBe("Enter an amount first.");
    await page.getByTestId("transfer-amount").fill("1");
    await expect(page.getByTestId("transfer-continue")).toBeEnabled();
    const ready = (on: boolean) =>
      page.evaluate(`(() => { const f = window.__dwFixture; f.world.pending.shielded.ready = ${on}; f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "startup" } }); f.emit({ kind: "eventsOverflowed" }); })()`);
    // Readiness lost with the form open: the form stays and says so, and nothing can be approved until it is back.
    await ready(false);
    await expect(page.getByTestId("transfer-fee")).toHaveText("Shielded is still syncing. Try again when it finishes.");
    await page.getByTestId("transfer-continue").click();
    await expect(page.getByTestId("shielded-body")).toHaveAttribute("data-step", "confirm");
    await expect(page.getByTestId("shielded-go")).toBeDisabled();
    await expect(page.getByTestId("shielded-body")).toContainText("Shielded is still syncing.");
    await ready(true);
    await expect(page.getByTestId("shielded-go")).toBeEnabled();
  });

  test("inactive Shielded has no Home card or action reason lines", async ({ page }) => {
    await page.goto(fixtureUrl("shielded-inactive", "light"));
    await page.getByTestId("hero-amount").waitFor();
    await expect(page.getByTestId("breakdown-shielded")).toHaveCount(0);
    await expect(page.getByTestId("shielded-card")).toHaveCount(0);
    await expect(page.getByTestId("shielded-card-transfer")).toHaveCount(0);
    await expect(page.getByTestId("shielded-card-why")).toHaveCount(0);
    await page.getByTestId("sidebar-pay").click();
    await page.getByTestId("pay-address").waitFor();
    await expect(page.getByTestId("pay-from-shielded").getByRole("radio")).toBeEnabled();
    await expect(page.getByTestId("pay-shielded-memo")).toHaveCount(0);
  });

  test("Pay keeps the fee line while it re-estimates, and does not ask for what is entered", async ({ page }) => {
    await open(page);
    await page.getByTestId("sidebar-pay").click();
    await page.getByTestId("pay-address").fill(PAYEE);
    await page.evaluate(`window.__dwFixture.hold("draft_estimate")`);
    await sendFromDash(page);
    await page.getByTestId("pay-amount").fill("0.5");
    await expect(page.getByTestId("pay-continue")).toBeDisabled();
    await expect(page.getByTestId("pay-incomplete")).toHaveText("Checking the payment…");
  });

  test("Activity with no transactions hides the export hint and the zero footer", async ({ page }) => {
    await page.goto(fixtureUrl("empty-activity", "light"));
    await page.getByTestId("toolbar").waitFor();
    await page.getByTestId("sidebar-activity").click();
    await expect(page.getByTestId("tx-empty")).toBeVisible();
    await expect(page.getByTestId("tx-export-why")).toHaveCount(0);
    await expect(page.getByTestId("tx-footer")).toHaveCount(0);
    await expect(page.getByTestId("tx-export-csv")).toBeDisabled();
    await expect(page.getByTestId("page-header").locator(".dash-button-why")).toHaveCount(0);
  });

  test("Pay's Review says why, beside the control", async ({ page }) => {
    await page.goto(fixtureUrl("empty", "light"));
    await page.getByTestId("toolbar").waitFor();
    await page.getByTestId("sidebar-pay").click();
    expect(await reasonOf(page, "pay-continue")).toBe("Enter an address and an amount first.");
  });
});

test("the PSBT's copy button answers like every other copy button", async ({ page }) => {
  await page.addInitScript(() => {
    Object.defineProperty(navigator, "clipboard", { value: { writeText: async (t: string) => void ((window as unknown as { __copied: string }).__copied = t) } });
  });
  await open(page);
  await page.evaluate(`document.activeElement?.blur(); window.__dwFixture.shellCommand({ kind: "tools", tab: "psbt" })`);
  await expect(page.getByTestId("tools-tabs-psbt")).toHaveAttribute("aria-selected", "true");
  await page.getByTestId("psbt-paste").fill(Buffer.from("psbt\xffunsigned", "latin1").toString("base64"));
  await page.getByTestId("psbt-load-text").click();
  const button = page.getByTestId("psbt-copy");
  await expect(button).toHaveText("Copy");
  await button.click();
  await expect(button).toHaveText("✓ Copied");
  await expect(page.locator(".toast")).toHaveText("Copied");
  await expect(page.getByTestId("psbt-message")).toHaveText("PSBT copied to clipboard.");
  await expect(button).toHaveText("Copy", { timeout: 8000 });
});

async function authorizeUnlock(page: Page, back = "hero") {
  await page.getByTestId("lock-field").fill("demo");
  await page.keyboard.press("Enter");
  await page.getByTestId(back).waitFor();
}

void authorize;
