// The fixture's answers for the commands dw-app does not have yet (pending.ts), through
// IpcBackend as the screens call them: the adapter's "absent" and "present" paths.

import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { absentAsUnavailable } from "../api/pending";
import { requestRestore } from "../api/generated/commands";
import { IpcBackend } from "../api/tauri";
import { OpenFailureActions } from "../screens/StoreRefusal";
import { installFixture, type FixtureHandle } from "./index";
import { landSend, PLATFORM_PAYEE } from "./pending";
import { FIXTURE_PASSPHRASE, FIXTURE_WALLET_ID as W } from "./scenarios";
import { quotedAmount } from "../platform/quotedAmount";
import { drainFee, LOCK_INPUT_FEE } from "./wallet";

let fixture: FixtureHandle;
let backend: IpcBackend;
beforeEach(() => {
  vi.stubGlobal("window", globalThis);
  const stored = new Map<string, string>();
  vi.stubGlobal("location", { reload: vi.fn() });
  vi.stubGlobal("sessionStorage", { getItem: (k: string) => stored.get(k) ?? null, setItem: (k: string, v: string) => stored.set(k, v), removeItem: (k: string) => stored.delete(k) });
  fixture = installFixture({ scenario: "funded" });
  backend = new IpcBackend("fixture");
});
afterEach(() => {
  clearMocks();
  vi.unstubAllGlobals();
});

describe("fixture pending commands", () => {
  it("switches the window's network, keeping each network's world", async () => {
    expect(await backend.networkChoice()).toMatchObject({ chosen: "testnet", saved: true, active: { kind: "testnet" }, forcedByFlag: false });
    const moved = await backend.switchNetwork("mainnet");
    expect(moved.opened?.network.kind).toBe("mainnet");
    expect(moved.choice).toMatchObject({ chosen: "mainnet", active: { kind: "mainnet" } });
    expect(fixture.world.wallets).toEqual([]);
    expect(fixture.calls).toContain("switch_network");
    const back = await backend.switchNetwork("testnet");
    expect(back.opened?.network.kind).toBe("testnet");
    expect(fixture.world.wallets.map((w) => w.summary.walletId)).toContain(W);
    // The testnet world it went back to was closed: locked, no grants.
    expect(fixture.world.lock.state).toBe("locked");
    expect(fixture.world.grants).toEqual([]);
  });

  it("refuses a busy switch and a refused close, and fails after the close as dw-app does", async () => {
    fixture.world.networkSwitch = { busy: { flows: ["registration"], mixing: true, broadcast: false } };
    await expect(backend.switchNetwork("mainnet")).rejects.toMatchObject({ code: "app.network_busy", data: { kind: "networkBusy", mixing: true } });
    fixture.world.networkSwitch = { closeRefused: "wallet" };
    await expect(backend.switchNetwork("mainnet")).rejects.toMatchObject({ code: "wallet" });
    expect(fixture.world.launch.network.kind).toBe("testnet");
    fixture.world.networkSwitch = { fail: { rolledBack: false } };
    await expect(backend.switchNetwork("mainnet")).rejects.toMatchObject({ code: "app.network_switch_failed", data: { rolledBack: false } });
    expect(fixture.world.launch.network.kind).toBe("testnet");
    await expect(backend.openNetwork()).rejects.toMatchObject({ code: "storage_in_use", data: { kind: "storageInUse", retryable: false } });
    await expect(backend.openNetwork()).rejects.toMatchObject({ code: "storage_in_use" });
    expect(await backend.restartApp()).toBeNull();
    expect(location.reload).toHaveBeenCalledOnce();
    expect((await backend.openNetwork()).network.kind).toBe("testnet");
  });

  it("keeps the foreign files with keep_current_files, and the open after it opens them, restored", async () => {
    clearMocks();
    fixture = installFixture({ scenario: "funded", openRestore: "foreign:otherLineage" });
    await expect(backend.openNetwork()).rejects.toMatchObject({ code: "storage_restore", data: { state: "foreign", cause: "otherLineage" } });
    const actions = new OpenFailureActions(backend);
    let reopened: Promise<unknown> | null = null;
    await actions.keep(() => (reopened = backend.openNetwork()));
    expect(actions.problem).toBeNull();
    expect(await reopened).toMatchObject({ network: { kind: "testnet", restored: true } });
    expect(fixture.world.restoreCalls).toEqual(["keepCurrentFiles"]);
  });

  it("asks for the restore and restarts; the next start opens the earlier data, restored", async () => {
    clearMocks();
    fixture = installFixture({ scenario: "funded", openRefused: "refusedRestore", restoreAvailable: true });
    await expect(backend.openNetwork()).rejects.toMatchObject({ code: "storage_refused" });
    expect(await backend.restoreAvailable()).toBe(true);
    await new OpenFailureActions(backend).restore();
    expect(fixture.world.restoreCalls).toEqual(["restoreAvailable", "requestRestore"]);
    expect(fixture.world.appExits).toEqual(["restart"]);
    expect(location.reload).toHaveBeenCalledOnce();
    clearMocks();
    installFixture({ scenario: "funded" });
    expect(await backend.openNetwork()).toMatchObject({ network: { restored: true } });
    expect(await backend.activeNetwork()).toMatchObject({ restored: true });
  });

  it("only accepts a restore after the same network's qualifying refusal", async () => {
    clearMocks();
    fixture = installFixture({ scenario: "funded", openRefused: "refusedRestore", restoreAvailable: true });
    await expect(backend.requestRestore()).rejects.toMatchObject({ code: "invalid_argument" });
    expect(fixture.world.restoreRequested).toBeUndefined();
    await expect(backend.openNetwork()).rejects.toMatchObject({ code: "storage_refused" });
    await expect(requestRestore("mainnet")).rejects.toMatchObject({ code: "invalid_argument" });
    expect(fixture.world.restoreRequested).toBeUndefined();
    fixture.world.openRefusal = undefined;
    await backend.openNetwork();
    await expect(backend.requestRestore()).rejects.toMatchObject({ code: "invalid_argument" });
    expect(fixture.world.restoreRequested).toBeUndefined();
  });

  it("reads restore_available as absent, and the restore commands as unavailable, in a dw-app without them", async () => {
    clearMocks();
    mockIPC((cmd) => {
      throw `Command ${cmd} not found`;
    });
    expect(await backend.restoreAvailable()).toBeNull();
    for (const call of [backend.requestRestore, backend.keepCurrentFiles, backend.cancelRestore]) await expect(call()).rejects.toThrow(/^This is not available in this build\.$/);
  });

  it("quits and restarts through quit_app and restart_app, whose success is null", async () => {
    expect(await backend.quitApp()).toBeNull();
    expect(await backend.restartApp()).toBeNull();
    expect(fixture.world.appExits).toEqual(["quit", "restart"]);
    await expect(absentAsUnavailable(Promise.reject("Command quit_app not found"))).rejects.toThrow(/^This is not available in this build\.$/);
    await expect(absentAsUnavailable(Promise.reject(new Error("disk full")))).rejects.toThrow("disk full");
  });

  it("only saves the choice in a window pinned to a network", async () => {
    fixture.world.launch.network = { kind: "regtest", dirName: "regtest", unitName: "DASH" };
    const saved = await backend.switchNetwork("mainnet");
    expect(saved.opened).toBeNull();
    expect(saved.choice).toMatchObject({ chosen: "mainnet", active: { kind: "regtest" }, forcedByFlag: true });
  });

  it("answers null for the choice, and refuses to switch, while the command is absent", async () => {
    fixture.world.pending.networkChoice = null;
    expect(await backend.networkChoice()).toBeNull();
    await expect(backend.switchNetwork("mainnet")).rejects.toThrow("not available");
  });

  it("reads the shielded and Platform balances, null while their commands are absent", async () => {
    expect(await backend.shieldedStatus(W)).toMatchObject({ active: true, ready: true, balance: "125000000000" });
    const platform = await backend.platformAddresses(W);
    expect(platform).toMatchObject({ credits: "40000000000", duffs: 40_000_000, syncing: false });
    expect(platform?.addresses.map((a) => a.credits)).toEqual(["30000000000", "10000000000"]);
    fixture.world.pending.shielded = null;
    fixture.world.pending.platform = null;
    expect(await backend.shieldedStatus(W)).toBeNull();
    expect(await backend.shieldedHistory(W, 0, 10)).toBeNull();
    expect(await backend.platformAddresses(W)).toBeNull();
    expect(await backend.platformActivity(W)).toBeNull();
  });

  it("reports a first scan as running, a stopped failed pass as not, and a running retry as running", async () => {
    const s = fixture.world.pending.shielded!;
    s.ready = false;
    expect(await backend.shieldedSyncInfo(W)).toMatchObject({ established: false, syncing: true });
    s.lastPassFailed = true;
    expect(await backend.shieldedSyncInfo(W)).toMatchObject({ established: false, syncing: false, lastPassFailed: true });
    s.scanning = true;
    expect(await backend.shieldedSyncInfo(W)).toMatchObject({ established: false, syncing: true, lastPassFailed: true });
  });

  it("quotes a move to Core and refuses a grant that is too small", async () => {
    const quote = await backend.platformMoveToCoreQuote(W, { kind: "all" });
    expect(quote).toMatchObject({ credits: "40000000000", feeCredits: "2000000", expectedDuffs: 39_998_000, grant: { maxCredits: "40000000000" } });
    expect(quote.to).toMatch(/^y/);
    await expect(backend.platformMoveToCore(W, quotedAmount({ kind: "all" }, quote.withdrawalCredits, quote.grant), quote.to, quote.exitOf, "no-such-grant")).rejects.toMatchObject({ code: "platform.grant_invalid" });
  });

  it("shows the Platform receive address and reads the addresses on request", async () => {
    expect(await backend.platformReceiveAddress(W)).toEqual(fixture.world.pending.platform!.receive);
    expect(await backend.platformAddressesSync(W)).toMatchObject({ credits: "40000000000" });
    expect(fixture.calls).toContain("platform_addresses_sync");
  });

  it("quotes a send with its fee source and what it keeps, Max with the fee from the amount, and refuses what the engine refuses", async () => {
    // The largest address (30,000,000,000) gives 1,000,000,000 and pays the fee; the grant covers the transfer's
    // fee bound for one input (71,500,000), not the 29,000,000,000 it keeps.
    expect(await backend.platformSendQuote(W, PLATFORM_PAYEE, { kind: "credits", credits: "1000000000" }, null)).toMatchObject({
      credits: "1071500000",
      amountCredits: "1000000000",
      feeCredits: "6500000",
      feeSourceCredits: "71500000",
      feeSource: fixture.world.pending.platform!.addresses.reduce((a, b) => (BigInt(b.credits) > BigInt(a.credits) ? b : a)).address,
      feeFromAmount: false,
      to: PLATFORM_PAYEE,
      grant: { maxDuffs: 0, maxCredits: "1071500000" },
      retryOf: null,
    });
    // More than the largest address holds: the fee source is the next address that keeps enough, and the grant
    // covers the fee bound for two inputs (103,000,000).
    expect(await backend.platformSendQuote(W, PLATFORM_PAYEE, { kind: "credits", credits: "32000000000" }, null)).toMatchObject({ credits: "32103000000", feeSourceCredits: "103000000" });
    expect(await backend.platformSendQuote(W, PLATFORM_PAYEE, { kind: "all" }, null)).toMatchObject({ credits: "40000000000", amountCredits: "40000000000", feeSourceCredits: null, feeSource: null, feeFromAmount: true, retryOf: null });
    const reason = (to: string) => backend.platformSendQuote(W, to, { kind: "all" }, null).catch((e: { code: string; data: { reason: string } }) => `${e.code} ${e.data.reason}`);
    expect(await reason("yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf")).toBe("credits.recipient_invalid core");
    expect(await reason("tdash1zq0k8yv6m2e3x9n4c5w7a8s0d2f4g6h8j0k2l4m6n8p0q2r4s6t8u0v2w4x6y8z0a2c4e6g8j0m2")).toBe("credits.recipient_invalid shielded");
    expect(await reason("dash1kq7r3m9x2v5c8n4z6w0e2t4y6u8p0s2a4d6f8h")).toBe("credits.recipient_invalid network");
    expect(await reason(fixture.world.pending.platform!.receive.address)).toBe("credits.recipient_invalid own");
    expect(await reason("tdash1bad!")).toBe("credits.recipient_invalid malformed");
    await expect(backend.platformSendQuote(W, PLATFORM_PAYEE, { kind: "credits", credits: "1000" }, null)).rejects.toMatchObject({ code: "credits.send_out_of_range", data: { kind: "creditMinimum", min: "500000" } });
    await expect(backend.platformSendQuote(W, PLATFORM_PAYEE, { kind: "credits", credits: "39999000000" }, null)).rejects.toMatchObject({ code: "platform.insufficient_credits" });
  });

  const credits = (n: string) => ({ kind: "credits" as const, credits: n });
  const passphrase = { kind: "passphrase" as const, passphrase: FIXTURE_PASSPHRASE };
  const grantFor = (operation: string) => backend.authorizePlatformSend(W, operation, passphrase);
  const opGrant = (maxCredits: string) => backend.authorize({ kind: "platformOp", maxDuffs: 0, maxCredits }, W, passphrase);
  const pay = async (amount: { kind: "all" } | { kind: "credits"; credits: string }, to = PLATFORM_PAYEE) => {
    const quote = await backend.platformSendQuote(W, to, amount, null);
    const grant = await grantFor(quote.operation);
    return { quote, outcome: await backend.platformSend(W, quote.operation, grant.id, null, null, []) };
  };
  const platform = () => fixture.world.pending.platform!;

  it("reports the full reserve on a done four-input move and keeps the unused fee on Platform", async () => {
    const p = platform();
    const source = p.addresses[0];
    p.addresses = Array.from({ length: 4 }, (_, i) => ({
      ...source,
      address: `${source.address.slice(0, -1)}${i}`,
      credits: "10000000000",
    }));
    const amount = { kind: "all" } as const;
    const quote = await backend.platformMoveToCoreQuote(W, amount);
    expect(quote).toMatchObject({ withdrawalCredits: "39990000000", feeCredits: "2000000" });
    const grant = await opGrant(quote.grant.maxCredits);
    const moved = await backend.platformMoveToCore(W, quotedAmount(amount, quote.withdrawalCredits, quote.grant), quote.to, quote.exitOf, grant.id);
    const done = { state: "done", credits: "40000000000", feeCredits: "2000000", expectedDuffs: quote.expectedDuffs };
    expect(moved).toMatchObject(done);
    expect((await backend.platformActivity(W))?.find((row) => row.id === moved.id)).toMatchObject(done);
    expect(p.addresses.map((a) => a.credits)).toEqual(["8000000"]);
  });

  it("refuses a four-input move whose payout can't cover its own Core fee", async () => {
    const p = platform();
    const source = p.addresses[0];
    p.addresses = Array.from({ length: 4 }, (_, i) => ({ ...source, address: `${source.address.slice(0, -1)}${i}`, credits: "2500250" }));
    await expect(backend.platformMoveToCoreQuote(W, { kind: "all" })).rejects.toMatchObject({ code: "platform.insufficient_credits" });
    p.addresses = Array.from({ length: 4 }, (_, i) => ({ ...source, address: `${source.address.slice(0, -1)}${i}`, credits: "2550000" }));
    expect((await backend.platformMoveToCoreQuote(W, { kind: "all" })).expectedDuffs).toBeGreaterThan(0);
  });

  it("quotes every send with its own single-use operation", async () => {
    const a = await backend.platformSendQuote(W, PLATFORM_PAYEE, credits("1000000000"), null);
    const b = await backend.platformSendQuote(W, PLATFORM_PAYEE, credits("1000000000"), null);
    expect(a.operation).toMatch(/^op-/);
    expect(b.operation).not.toBe(a.operation);
    const grant = await grantFor(a.operation);
    expect(grant.purpose).toEqual({ kind: "platformOp", maxDuffs: 0, maxCredits: a.credits });
    await expect(grantFor("op-nope")).rejects.toMatchObject({ code: "invalid_argument" });
    await expect(backend.platformSend(W, "op-nope", grant.id, null, null, [])).rejects.toMatchObject({ code: "invalid_argument" });
    expect(await backend.platformSend(W, a.operation, grant.id, null, null, [])).toMatchObject({ state: "done" });
    // Used: quote again.
    await expect(grantFor(a.operation)).rejects.toMatchObject({ code: "invalid_argument" });
    await expect(backend.platformSend(W, a.operation, grant.id, null, null, [])).rejects.toMatchObject({ code: "invalid_argument" });
  });

  it("pays a send only under the grant issued for its operation: a lease id, a plain grant or another's is refused unused", async () => {
    const qa = await backend.platformSendQuote(W, PLATFORM_PAYEE, credits("1000000000"), null);
    const qb = await backend.platformSendQuote(W, PLATFORM_PAYEE, credits("1000000000"), null);
    const plain = await backend.authorize({ kind: "platformOp", maxDuffs: 0, maxCredits: "40000000000" }, W, passphrase);
    const ga = await grantFor(qa.operation);
    for (const grant of ["lease-1", plain.id, ga.id])
      await expect(backend.platformSend(W, qb.operation, grant, null, null, [])).rejects.toMatchObject({ code: "platform.grant_invalid" });
    // Neither the grant nor the operation was used.
    expect(await backend.platformSend(W, qa.operation, ga.id, null, null, [])).toMatchObject({ state: "done" });
    expect(await backend.platformSend(W, qb.operation, (await grantFor(qb.operation)).id, null, null, [])).toMatchObject({ state: "done" });
  });

  it("revokes the grant a second authorize replaces: it pays nothing, not even a move, and the new one pays the send", async () => {
    const q = await backend.platformSendQuote(W, PLATFORM_PAYEE, credits("2000000000"), null);
    const g1 = await grantFor(q.operation);
    const g2 = await grantFor(q.operation);
    const move = await backend.platformMoveToCoreQuote(W, credits("1000000000"));
    expect(BigInt(move.credits) <= BigInt(q.credits)).toBe(true);
    await expect(backend.platformMoveToCore(W, credits("1000000000"), move.to, move.exitOf, g1.id)).rejects.toMatchObject({ code: "platform.grant_invalid" });
    await expect(backend.platformSend(W, q.operation, g1.id, null, null, [])).rejects.toMatchObject({ code: "platform.grant_invalid" });
    expect(await backend.platformSend(W, q.operation, g2.id, null, null, [])).toMatchObject({ state: "done" });
  });

  it("refuses a send whose fee source changed since its quote, its grant unused, and the new quote names the new source and pays", async () => {
    const q = await backend.platformSendQuote(W, PLATFORM_PAYEE, credits("1000000000"), null);
    const other = platform().addresses.find((a) => a.address !== q.feeSource)!;
    other.credits = "50000000000";
    const g = await grantFor(q.operation);
    await expect(backend.platformSend(W, q.operation, g.id, null, null, [])).rejects.toMatchObject({ code: "credits.quote_changed" });
    expect(fixture.world.grants.find((x) => x.grant.id === g.id)?.used).toBe(false);
    expect(platform().activity.filter((a) => a.kind === "send")).toHaveLength(0);
    const again = await backend.platformSendQuote(W, PLATFORM_PAYEE, credits("1000000000"), null);
    expect(again.feeSource).toBe(other.address);
    expect(await backend.platformSend(W, again.operation, (await grantFor(again.operation)).id, null, null, [])).toMatchObject({ state: "done" });
  });

  it("records a send in the activity and holds the next one while it is pending", async () => {
    platform().nextSend = "pending";
    const { outcome } = await pay(credits("1000000000"));
    expect(outcome).toMatchObject({ state: "pending", mayLand: true, credits: "1000000000", amountCredits: "1000000000", to: PLATFORM_PAYEE, feeCredits: null, estimated: false });
    expect((await backend.platformActivity(W))?.[0]).toMatchObject({ kind: "send", state: "pending", mayLand: true, to: PLATFORM_PAYEE });
    // The quote refuses before any passphrase: the held send is not retried by this one.
    await expect(backend.platformSendQuote(W, PLATFORM_PAYEE, { kind: "all" }, null)).rejects.toMatchObject({ code: "credits.move_pending", data: { kind: "artifact", artifact: outcome.id } });
    // Not even the same payment while Platform has not answered it.
    await expect(backend.platformSendQuote(W, PLATFORM_PAYEE, credits("1000000000"), null)).rejects.toMatchObject({ code: "credits.move_pending" });
  });

  it("holds a send that failed by height and may land, and quotes only its exact retry (retryOf)", async () => {
    platform().nextSend = "failed";
    const { outcome } = await pay(credits("1000000000"));
    expect(outcome).toMatchObject({ state: "failed", mayLand: true });
    const other = "tdash1sq7r3m9x2v5c8n4z6w0e2t4y6u8p0s2a4d6f8h";
    for (const attempt of [backend.platformSendQuote(W, other, credits("1000000000"), null), backend.platformSendQuote(W, PLATFORM_PAYEE, credits("2000000000"), null), backend.platformSendQuote(W, PLATFORM_PAYEE, { kind: "all" }, null)])
      await expect(attempt).rejects.toMatchObject({ code: "credits.move_pending", data: { kind: "artifact", artifact: outcome.id } });
    expect(await backend.platformSendQuote(W, PLATFORM_PAYEE, credits("1000000000"), null)).toMatchObject({ retryOf: outcome.id, credits: "1071500000", amountCredits: "1000000000" });
  });

  it("refuses a new send whose hold appeared after its quote", async () => {
    const quote = await backend.platformSendQuote(W, PLATFORM_PAYEE, credits("1000000000"), null);
    platform().activity = [{ id: "pm-9", kind: "moveToCore", state: "pending", credits: "1", address: null, to: "y", expectedDuffs: null, feeCredits: null, at: 1, mayLand: true, estimated: false }, ...platform().activity];
    await expect(backend.platformSend(W, quote.operation, (await grantFor(quote.operation)).id, null, null, [])).rejects.toMatchObject({ code: "credits.move_pending", data: { artifact: "pm-9" } });
  });

  it("an exact retry supersedes the held send (replaced) and sends once", async () => {
    platform().nextSend = "failed";
    platform().thenSend = "done";
    const first = await pay(credits("1000000000"));
    const { quote, outcome } = await pay(credits("1000000000"));
    expect(quote.retryOf).toBe(first.outcome.id);
    expect(outcome).toMatchObject({ state: "done", mayLand: false, credits: "1006500000", feeCredits: "6500000" });
    const activity = (await backend.platformActivity(W))!;
    expect(activity.find((a) => a.id === first.outcome.id)).toMatchObject({ state: "replaced", mayLand: false });
    expect(activity.filter((a) => a.kind === "send" && a.state === "done")).toHaveLength(1);
    expect((await backend.platformAddresses(W))?.credits).toBe("38993500000");
    // Nothing holds any more.
    expect(await backend.platformSendQuote(W, PLATFORM_PAYEE, credits("1000000000"), null)).toMatchObject({ retryOf: null });
  });

  // A retry that has not landed supersedes nothing; when the original lands late
  // the retry is the one replaced, and the payment is debited once.
  for (const retried of ["failed", "pending"] as const)
    it(`a ${retried} retry leaves the original live; the original landing late replaces the retry`, async () => {
      platform().nextSend = "failed";
      platform().thenSend = retried;
      const first = await pay(credits("1000000000"));
      const { quote, outcome } = await pay(credits("1000000000"));
      expect([quote.retryOf, outcome.state, outcome.mayLand]).toEqual([first.outcome.id, retried, true]);
      const rows = async () => (await backend.platformActivity(W))!.filter((a) => a.kind === "send");
      expect((await rows()).find((a) => a.id === first.outcome.id)).toMatchObject({ state: "failed", mayLand: true });
      const before = BigInt((await backend.platformAddresses(W))!.credits);
      landSend(platform(), first.outcome.id);
      expect((await rows()).map((a) => [a.id, a.state, a.mayLand])).toEqual([
        [outcome.id, "replaced", false],
        [first.outcome.id, "done", false],
      ]);
      expect(before - BigInt((await backend.platformAddresses(W))!.credits)).toBe(1_006_500_000n);
      // Nothing holds any more.
      expect(await backend.platformSendQuote(W, PLATFORM_PAYEE, credits("1000000000"), null)).toMatchObject({ retryOf: null });
    });

  it("a Max retry replays the stored terms, not the balance now", async () => {
    platform().nextSend = "failed";
    const first = await pay({ kind: "all" });
    expect(first.outcome).toMatchObject({ state: "failed", feeFromAmount: true, amountCredits: "40000000000" });
    platform().addresses = [...platform().addresses, { address: "tdash1extra", credits: "5000000000" }];
    const retry = await backend.platformSendQuote(W, PLATFORM_PAYEE, { kind: "all" }, null);
    expect(retry).toMatchObject({ retryOf: first.outcome.id, amountCredits: "40000000000", credits: "40000000000", feeSourceCredits: null, feeSource: null, feeFromAmount: true });
  });

  it("a retry of a send that landed meanwhile returns that send's outcome and debits nothing", async () => {
    platform().nextSend = "failed";
    const first = await pay(credits("1000000000"));
    const retry = await backend.platformSendQuote(W, PLATFORM_PAYEE, credits("1000000000"), null);
    const grant = await grantFor(retry.operation);
    landSend(platform(), first.outcome.id);
    const before = (await backend.platformAddresses(W))!.credits;
    const got = await backend.platformSend(W, retry.operation, grant.id, null, null, []);
    expect(got).toMatchObject({ id: first.outcome.id, state: "done", mayLand: false });
    expect((await backend.platformAddresses(W))!.credits).toBe(before);
    expect((await backend.platformActivity(W))!.filter((a) => a.kind === "send")).toHaveLength(1);
  });

  it("a quote naming retryOf is that send's retry whatever it became: a landed one is answered, nothing debited", async () => {
    platform().nextSend = "failed";
    const first = await pay(credits("1000000000"));
    landSend(platform(), first.outcome.id);
    const retry = await backend.platformSendQuote(W, PLATFORM_PAYEE, credits("1000000000"), first.outcome.id);
    expect(retry).toMatchObject({ retryOf: first.outcome.id });
    const before = (await backend.platformAddresses(W))!.credits;
    expect(await backend.platformSend(W, retry.operation, (await grantFor(retry.operation)).id, null, null, [])).toMatchObject({ id: first.outcome.id, state: "done", mayLand: false });
    expect((await backend.platformAddresses(W))!.credits).toBe(before);
    expect((await backend.platformActivity(W))!.filter((a) => a.kind === "send")).toHaveLength(1);
    // Without the name, the same payment is a new one.
    expect(await backend.platformSendQuote(W, PLATFORM_PAYEE, credits("1000000000"), null)).toMatchObject({ retryOf: null });
  });

  it("a named retry of a replaced send answers the retry that landed in its place", async () => {
    platform().nextSend = "failed";
    platform().thenSend = "done";
    const first = await pay(credits("1000000000"));
    const second = await pay(credits("1000000000"));
    const before = (await backend.platformAddresses(W))!.credits;
    const named = await backend.platformSendQuote(W, PLATFORM_PAYEE, credits("1000000000"), first.outcome.id);
    expect(await backend.platformSend(W, named.operation, (await grantFor(named.operation)).id, null, null, [])).toMatchObject({ id: second.outcome.id, state: "done" });
    expect((await backend.platformAddresses(W))!.credits).toBe(before);
  });

  it("a named retry of a send that failed for good returns it failed with mayLand false, signing nothing", async () => {
    platform().nextSend = "failed";
    const first = await pay(credits("1000000000"));
    platform().activity = platform().activity.map((a) => (a.id === first.outcome.id ? { ...a, mayLand: false } : a));
    const named = await backend.platformSendQuote(W, PLATFORM_PAYEE, credits("1000000000"), first.outcome.id);
    expect(await backend.platformSend(W, named.operation, (await grantFor(named.operation)).id, null, null, [])).toMatchObject({ id: first.outcome.id, state: "failed", mayLand: false });
    expect((await backend.platformActivity(W))!.filter((a) => a.kind === "send")).toHaveLength(1);
  });

  it("a named retry with another recipient or amount, or of an unknown send, is invalid_argument", async () => {
    platform().nextSend = "failed";
    const first = await pay(credits("1000000000"));
    const id = first.outcome.id;
    await expect(backend.platformSendQuote(W, PLATFORM_PAYEE, credits("2000000000"), id)).rejects.toMatchObject({ code: "invalid_argument" });
    await expect(backend.platformSendQuote(W, PLATFORM_PAYEE, { kind: "all" }, id)).rejects.toMatchObject({ code: "invalid_argument" });
    await expect(backend.platformSendQuote(W, "tdash1sq7r3m9x2v5c8n4z6w0e2t4y6u8p0s2a4d6f8h", credits("1000000000"), id)).rejects.toMatchObject({ code: "invalid_argument" });
    await expect(backend.platformSendQuote(W, PLATFORM_PAYEE, credits("1000000000"), "ps-nope")).rejects.toMatchObject({ code: "invalid_argument" });
  });

  it("an unsettled send's row is its amount, no band; a done one is the amount and the fee", async () => {
    platform().nextSend = "failed";
    const held = await pay(credits("1000000000"));
    expect((await backend.platformActivity(W))![0]).toMatchObject({ id: held.outcome.id, credits: "1000000000", feeCredits: null });
    landSend(platform(), held.outcome.id);
    expect((await backend.platformActivity(W))![0]).toMatchObject({ credits: "1006500000", feeCredits: "6500000", state: "done" });
  });

  it("lets a move follow a held move (the engine signs it at the same inputs) and replaces it", async () => {
    fixture = installFixture({ scenario: "platform-move-failed-may-land" });
    backend = new IpcBackend("fixture");
    const quote = await backend.platformMoveToCoreQuote(W, { kind: "all" });
    expect(await backend.platformMoveToCore(W, quotedAmount({ kind: "all" }, quote.withdrawalCredits, quote.grant), quote.to, quote.exitOf, (await opGrant(quote.grant.maxCredits)).id)).toMatchObject({ state: "done" });
    const activity = (await backend.platformActivity(W))!;
    expect(activity.find((a) => a.id === "pm-held")).toMatchObject({ state: "replaced", mayLand: false });
    expect(activity.some((a) => a.kind === "moveToCore" && a.mayLand)).toBe(false);
  });

  it("refuses a move beside a move Platform has not answered", async () => {
    platform().nextMove = "pending";
    const quote = await backend.platformMoveToCoreQuote(W, { kind: "all" });
    const first = await backend.platformMoveToCore(W, quotedAmount({ kind: "all" }, quote.withdrawalCredits, quote.grant), quote.to, quote.exitOf, (await opGrant(quote.grant.maxCredits)).id);
    expect(first.state).toBe("pending");
    await expect(backend.platformMoveToCore(W, quotedAmount({ kind: "all" }, quote.withdrawalCredits, quote.grant), quote.to, quote.exitOf, (await opGrant(quote.grant.maxCredits)).id)).rejects.toMatchObject({ code: "credits.move_pending", data: { artifact: first.id } });
  });

  it("a done send that hid its fee counts the estimate", async () => {
    platform().estimateSends = true;
    const { outcome } = await pay(credits("1000000000"));
    expect(outcome).toMatchObject({ state: "done", estimated: true, feeCredits: null, credits: "1006500000" });
    expect((await backend.platformActivity(W))?.[0]).toMatchObject({ estimated: true, mayLand: false });
  });

  it("holds a plain move beside a send that may still land; the move quoted beside it is its exit, at its inputs", async () => {
    const plain = await backend.platformMoveToCoreQuote(W, { kind: "all" });
    platform().nextSend = "failed";
    const { outcome } = await pay(credits("1000000000"));
    const held = { code: "credits.move_pending", data: { artifact: outcome.id } };
    await expect(backend.platformMoveToCore(W, quotedAmount({ kind: "all" }, plain.withdrawalCredits, plain.grant), plain.to, null, (await opGrant(plain.grant.maxCredits)).id)).rejects.toMatchObject(held);
    const exit = await backend.platformMoveToCoreQuote(W, { kind: "all" });
    expect(exit.exitOf).toBe(outcome.id);
    // Only the send's input, the largest address: the rest stays.
    expect(exit.credits).toBe("30000000000");
  });

  it("the exit of a held send that goes through fails the send: its recipient isn't paid, neither is replaced", async () => {
    platform().nextSend = "failed";
    const { outcome } = await pay(credits("1000000000"));
    const exit = await backend.platformMoveToCoreQuote(W, { kind: "all" });
    const moved = await backend.platformMoveToCore(W, { kind: "credits", credits: exit.withdrawalCredits }, exit.to, exit.exitOf, (await opGrant(exit.grant.maxCredits)).id);
    expect(moved.state).toBe("done");
    const rows = (await backend.platformActivity(W)) ?? [];
    expect(rows.find((a) => a.id === outcome.id)).toMatchObject({ state: "failed", mayLand: false });
    expect(rows.some((a) => a.state === "replaced")).toBe(false);
    expect(platform().addresses.map((a) => a.credits)).toEqual(["10000000000"]);
  });

  it("the exit of a held send that loses: the send went through and paid its recipient, the move failed", async () => {
    platform().nextSend = "failed";
    const { outcome } = await pay(credits("1000000000"));
    const exit = await backend.platformMoveToCoreQuote(W, { kind: "all" });
    platform().nextMove = "lost";
    const moved = await backend.platformMoveToCore(W, { kind: "credits", credits: exit.withdrawalCredits }, exit.to, exit.exitOf, (await opGrant(exit.grant.maxCredits)).id);
    expect(moved.state).toBe("failed");
    expect((await backend.platformActivity(W))?.find((a) => a.id === outcome.id)).toMatchObject({ state: "done", mayLand: false });
  });

  it("cancels a held move to its own address: the move fails, the amount less the fee arrives, and the row names what it cancels", async () => {
    fixture = installFixture({ scenario: "platform-move-failed-may-land" });
    backend = new IpcBackend("fixture");
    const q = await backend.platformCancelQuote(W, "pm-held");
    expect(q).toMatchObject({ of: "pm-held", credits: "40000000000", feeCredits: "6500000" });
    expect(platform().addresses.map((a) => a.address)).not.toContain(q.to);
    await expect(backend.platformCancel(W, "pm-held", PLATFORM_PAYEE, (await opGrant(q.grant.maxCredits)).id)).rejects.toMatchObject({ code: "invalid_argument" });
    const out = await backend.platformCancel(W, "pm-held", q.to, (await opGrant(q.grant.maxCredits)).id);
    expect(out).toMatchObject({ state: "done", to: q.to });
    const rows = (await backend.platformActivity(W)) ?? [];
    expect(rows.find((a) => a.id === out.id)).toMatchObject({ kind: "send", cancels: "pm-held", state: "done" });
    expect(rows.find((a) => a.id === "pm-held")).toMatchObject({ state: "failed", mayLand: false });
    expect(platform().addresses).toEqual([{ address: q.to, credits: "39993500000" }]);
  });

  it("the move beside a held cancel is its exit: one of the three goes through, and none is replaced", async () => {
    for (const next of ["done", "lost", "lostToCancel"] as const) {
      fixture = installFixture({ scenario: "platform-cancel-failed-may-land" });
      backend = new IpcBackend("fixture");
      const q = await backend.platformMoveToCoreQuote(W, { kind: "all" });
      expect(q.exitOf).toBe("pc-held");
      // A move that names nothing waits for the cancel.
      await expect(backend.platformMoveToCore(W, quotedAmount({ kind: "all" }, q.withdrawalCredits, q.grant), q.to, null, (await opGrant(q.grant.maxCredits)).id)).rejects.toMatchObject({ code: "credits.move_pending", data: { artifact: "pc-held" } });
      platform().nextMove = next;
      const moved = await backend.platformMoveToCore(W, { kind: "credits", credits: q.withdrawalCredits }, q.to, q.exitOf, (await opGrant(q.grant.maxCredits)).id);
      expect(moved.state).toBe(next === "done" ? "done" : "failed");
      const rows = (await backend.platformActivity(W)) ?? [];
      const winner = { done: moved.id, lost: "pm-held", lostToCancel: "pc-held" }[next];
      for (const id of [moved.id, "pm-held", "pc-held"]) expect(rows.find((a) => a.id === id), `${next} ${id}`).toMatchObject({ state: id === winner ? "done" : "failed", mayLand: false });
      expect(rows.some((a) => a.state === "replaced")).toBe(false);
    }
  });

  it("re-sends a held cancel on its own terms; refused, its exit still goes through", async () => {
    fixture = installFixture({ scenario: "platform-cancel-failed-may-land" });
    backend = new IpcBackend("fixture");
    const cancel = platform().activity.find((a) => a.id === "pc-held")!;
    const q = await backend.platformCancelQuote(W, "pm-held");
    expect(q).toMatchObject({ of: "pm-held", to: cancel.to, credits: cancel.credits });
    platform().cancelPreCheck = "rulesUnsupported";
    await expect(backend.platformCancel(W, "pm-held", q.to, (await opGrant(q.grant.maxCredits)).id)).rejects.toMatchObject({ code: "credits.rules_unsupported" });
    const exit = await backend.platformMoveToCoreQuote(W, { kind: "all" });
    expect(exit.exitOf).toBe("pc-held");
    expect(await backend.platformMoveToCore(W, { kind: "credits", credits: exit.withdrawalCredits }, exit.to, exit.exitOf, (await opGrant(exit.grant.maxCredits)).id)).toMatchObject({ state: "done" });
  });

  it("where Platform pays no old address: no new send to one, no cancel, no receive address, and the exit still goes", async () => {
    fixture = installFixture({ scenario: "platform-old-addresses" });
    backend = new IpcBackend("fixture");
    expect(await backend.platformAddresses(W)).toMatchObject({ oldRecipientsRefused: true, sendsActive: true });
    await expect(backend.platformSendQuote(W, PLATFORM_PAYEE, { kind: "credits", credits: "1000000000" }, null)).rejects.toMatchObject({ code: "credits.recipient_invalid", data: { reason: "old_address" } });
    await expect(backend.platformReceiveAddress(W)).rejects.toMatchObject({ code: "platform.feature_off" });
    fixture = installFixture({ scenario: "platform-move-failed-may-land" });
    backend = new IpcBackend("fixture");
    platform().oldAddressesEnded = true;
    await expect(backend.platformCancelQuote(W, "pm-held")).rejects.toMatchObject({ code: "credits.preflight_refused" });
    const exit = await backend.platformMoveToCoreQuote(W, { kind: "all" });
    expect(exit.exitOf).toBe("pm-held");
    expect(await backend.platformMoveToCore(W, { kind: "credits", credits: exit.withdrawalCredits }, exit.to, exit.exitOf, (await opGrant(exit.grant.maxCredits)).id)).toMatchObject({ state: "done" });
  });

  it("a held move or payment too small to cancel: no cancel, and the move quoted beside it is its exit", async () => {
    for (const [scenario, id] of [["platform-move-too-small-may-land", "pm-small"], ["platform-payout-too-small-may-land", "cp-small"]] as const) {
      fixture = installFixture({ scenario });
      backend = new IpcBackend("fixture");
      await expect(backend.platformCancelQuote(W, id)).rejects.toMatchObject({ code: "credits.send_out_of_range" });
      const q = await backend.platformMoveToCoreQuote(W, { kind: "all" });
      expect(q.exitOf).toBe(id);
      expect(await backend.platformMoveToCore(W, { kind: "credits", credits: q.withdrawalCredits }, q.to, q.exitOf, (await opGrant(q.grant.maxCredits)).id)).toMatchObject({ state: "done" });
    }
    // One with a cancel is quoted unnamed, as before.
    fixture = installFixture({ scenario: "platform-move-failed-may-land" });
    backend = new IpcBackend("fixture");
    expect((await backend.platformMoveToCoreQuote(W, { kind: "all" })).exitOf).toBeNull();
  });

  it("the exit of a held item too small to cancel settles it: the move done, the item failed; lost, the item done and debited", async () => {
    for (const [scenario, id] of [["platform-move-too-small-may-land", "pm-small"], ["platform-payout-too-small-may-land", "cp-small"]] as const) {
      for (const next of ["done", "lost"] as const) {
        fixture = installFixture({ scenario });
        backend = new IpcBackend("fixture");
        const before = platform().addresses.reduce((n, a) => n + BigInt(a.credits), 0n);
        const q = await backend.platformMoveToCoreQuote(W, { kind: "all" });
        expect(q.exitOf).toBe(id);
        platform().nextMove = next;
        const moved = await backend.platformMoveToCore(W, { kind: "credits", credits: q.withdrawalCredits }, q.to, q.exitOf, (await opGrant(q.grant.maxCredits)).id);
        const rows = (await backend.platformActivity(W)) ?? [];
        const item = rows.find((a) => a.id === id)!;
        expect(moved.state, `${scenario} ${next}`).toBe(next === "done" ? "done" : "failed");
        expect(item, `${scenario} ${next}`).toMatchObject({ state: next === "done" ? "failed" : "done", mayLand: false });
        expect(rows.some((a) => a.state === "replaced")).toBe(false);
        const after = platform().addresses.reduce((n, a) => n + BigInt(a.credits), 0n);
        if (next === "lost") expect(after, scenario).toBe(before - BigInt(item.credits));
      }
    }
    // The payment no longer holds the next one.
    fixture = installFixture({ scenario: "platform-payout-too-small-may-land" });
    backend = new IpcBackend("fixture");
    const q = await backend.platformMoveToCoreQuote(W, { kind: "all" });
    await backend.platformMoveToCore(W, { kind: "credits", credits: q.withdrawalCredits }, q.to, q.exitOf, (await opGrant(q.grant.maxCredits)).id);
    expect((await backend.platformActivity(W))?.some((a) => a.mayLand)).toBe(false);
  });

  it("a held cancel's re-send that settles settles the earlier cancel too; one still pending leaves it held", async () => {
    for (const [scenario, of, replaced] of [["platform-cancel-failed-may-land", "pm-held", "replaced"], ["platform-payout-cancel-failed-may-land", "cp-held", "failed"]] as const) {
      for (const next of ["done", "lost", "pending"] as const) {
        fixture = installFixture({ scenario });
        backend = new IpcBackend("fixture");
        const q = await backend.platformCancelQuote(W, of);
        platform().nextMove = next;
        const out = await backend.platformCancel(W, of, q.to, (await opGrant(q.grant.maxCredits)).id);
        const rows = (await backend.platformActivity(W)) ?? [];
        const earlier = rows.find((a) => a.id === "pc-held");
        if (next === "pending") expect(earlier).toMatchObject({ state: "failed", mayLand: true });
        else expect(earlier, `${scenario} ${next}`).toMatchObject({ state: next === "done" ? replaced : "failed", mayLand: false });
        expect(rows.find((a) => a.id === out.id)?.cancels).toBe(of);
      }
    }
  });

  it("the move beside a held cancel and its identical re-send is their exit: it runs beside both and settles both", async () => {
    for (const next of ["done", "lost", "lostToCancel"] as const) {
      fixture = installFixture({ scenario: "platform-cancel-failed-may-land" });
      backend = new IpcBackend("fixture");
      const first = platform().activity.find((a) => a.id === "pc-held")!;
      platform().activity = [{ ...first, id: "pc-again", at: first.at + 60 }, ...platform().activity];
      const q = await backend.platformMoveToCoreQuote(W, { kind: "all" });
      expect(q.exitOf).toBe("pc-held");
      platform().nextMove = next;
      const moved = await backend.platformMoveToCore(W, { kind: "credits", credits: q.withdrawalCredits }, q.to, q.exitOf, (await opGrant(q.grant.maxCredits)).id);
      const rows = (await backend.platformActivity(W)) ?? [];
      const won = { done: moved.id, lost: "pm-held", lostToCancel: "pc-again" }[next];
      for (const id of [moved.id, "pm-held", "pc-again"]) expect(rows.find((a) => a.id === id), `${next} ${id}`).toMatchObject({ state: id === won ? "done" : "failed", mayLand: false });
      expect(rows.find((a) => a.id === "pc-held"), next).toMatchObject({ state: next === "lostToCancel" ? "replaced" : "failed", mayLand: false });
    }
    // A held cancel of other terms still holds the move, at its quote.
    fixture = installFixture({ scenario: "platform-cancel-failed-may-land" });
    backend = new IpcBackend("fixture");
    const first = platform().activity.find((a) => a.id === "pc-held")!;
    platform().activity = [{ ...first, id: "pc-other", credits: "1000000000", at: first.at + 60 }, ...platform().activity];
    await expect(backend.platformMoveToCoreQuote(W, { kind: "all" })).rejects.toMatchObject({ code: "credits.move_pending", data: { artifact: "pc-other" } });
  });

  it("refuses a cancel beside a held send, and of a move that no longer holds", async () => {
    fixture = installFixture({ scenario: "platform-move-failed-may-land" });
    backend = new IpcBackend("fixture");
    platform().activity = [{ ...platform().activity.find((a) => a.id === "pm-held")!, id: "ps-x", kind: "send", to: PLATFORM_PAYEE }, ...platform().activity];
    await expect(backend.platformCancelQuote(W, "pm-held")).rejects.toMatchObject({ code: "credits.move_pending", data: { artifact: "ps-x" } });
    await expect(backend.platformCancelQuote(W, "pa-1")).rejects.toMatchObject({ code: "credits.quote_changed" });
  });

  it("seeds a send that may land for the scenario: its row carries mayLand and its exact retry is quoted", async () => {
    fixture = installFixture({ scenario: "platform-send-failed-may-land" });
    backend = new IpcBackend("fixture");
    expect((await backend.platformActivity(W))?.[0]).toMatchObject({ id: "ps-held", kind: "send", state: "failed", mayLand: true });
    expect(await backend.platformSendQuote(W, PLATFORM_PAYEE, credits("1000000000"), null)).toMatchObject({ retryOf: "ps-held" });
  });

  it("exports the history as dash-qt's CSV: one quoted line per record, the header first", async () => {
    const all = await backend.historyPage(W, { sort: "newestFirst", cursor: null, limit: 500, categories: [], text: null });
    const csv = await backend.exportHistoryCsv(W, { categories: [], text: null }, "newestFirst", "dash", [], 0);
    const lines = csv.split("\n");
    expect(lines.at(-1)).toBe("");
    expect(lines[0]).toBe('"Confirmed","Date","Type","Label","Address","Amount (DASH)","ID"');
    expect(lines.length - 2).toBe(all.totalMatching);
    expect(lines[1]).toContain(`"${all.rows[0].txid}"`);
    const received = await backend.exportHistoryCsv(W, { categories: ["received"], text: null }, "newestFirst", "duffs", [], 0);
    expect(received.split("\n").length - 2).toBeLessThan(all.rows.length);
    expect(received).toContain("Amount (duffs)");
  });
});

describe("fixture Add from Dash wallet", () => {
  const passphrase = { kind: "passphrase" as const, passphrase: FIXTURE_PASSPHRASE };
  const duffsGrant = (maxDuffs: number) => backend.authorize({ kind: "platformOp", maxDuffs, maxCredits: "0" }, W, passphrase);
  const platform = () => fixture.world.pending.platform!;
  const add = async (duffs: number) => {
    const q = await backend.platformFundQuote(W, { kind: "duffs", duffs: duffs });
    const grant = await duffsGrant(q.grant.maxDuffs);
    return { q, outcome: await backend.platformFund(W, { kind: "duffs", duffs: duffs }, grant.id) };
  };

  it("adds to Platform from free coins when another coin is locked", async () => {
    const locked = fixture.world.wallets[0].coins.find((coin) => coin.spendable)!;
    locked.userLocked = true;
    const { q, outcome } = await add(50_000_000);
    expect(q.totalDuffs).toBe(50_041_200);
    expect(outcome.state.kind).toBe("applied");
    expect(locked.userLocked).toBe(true);
  });

  it("quotes the lock fee, Platform's fee and what arrives, to the wallet's receive address", async () => {
    const q = await backend.platformFundQuote(W, { kind: "duffs", duffs: 50_000_000 });
    expect(q).toEqual({ duffs: 50_000_000, feeDuffs: 41_200, totalDuffs: 50_041_200, feeCredits: "56000000", credits: "49944000000", to: platform().receive.address, grant: { maxDuffs: 50_041_200, maxCredits: "0" }, max: null });
  });

  it("quotes a Core Max (`all`) as core_max.rs does: every final main coin, the fee out of it, and runs only under exactly its grant", async () => {
    const all = { kind: "all" } as const;
    for (const [quote, run] of [
      [() => backend.platformFundQuote(W, all), (grant: string, coinSet: string) => backend.platformFund(W, { kind: "quotedAll", coinSet }, grant)],
      [() => backend.shieldQuote(W, all), (grant: string, coinSet: string) => backend.shieldFromCore(W, { kind: "quotedAll", coinSet }, grant)],
    ] as const) {
      const q = await quote();
      const coinSet = q.max!.coinSet;
      expect(coinSet).toBeTruthy();
      expect(q.duffs + q.feeDuffs).toBe(q.totalDuffs);
      expect(q.grant.maxDuffs).toBe(q.totalDuffs);
      const exact = (await duffsGrant(q.totalDuffs)).id;
      const coin = fixture.world.wallets[0].coins.find((c) => c.spendable)!;
      const vout = coin.outpoint.vout;
      coin.outpoint.vout += 100;
      await expect(run(exact, coinSet)).rejects.toMatchObject({ code: expect.stringMatching(/\.coins_changed$/) });
      coin.outpoint.vout = vout;
      await expect(run((await duffsGrant(q.totalDuffs + 1)).id, coinSet)).rejects.toMatchObject({ code: expect.stringMatching(/\.coins_changed$/) });
      await expect(run(exact, coinSet)).resolves.toBeDefined();
    }
  });

  it("quotes a mixed Core Max (`allWithMixed`) with the CoinJoin coins a mixed move takes as their own leg, quote only", async () => {
    const w = fixture.world.wallets[0];
    const c = w.coins.find((x) => x.spendable && x.confirmations > 0)!;
    const mixed = (vout: number, amount: number, extra: Partial<typeof c> = {}) => ({ ...c, outpoint: { txid: "e".repeat(64), vout }, amount, coinjoinDenominated: true, coinjoinRounds: 4, ...extra });
    w.coins = [...w.coins, mixed(9, 40_000_000), mixed(10, 7_000_000, { userLocked: true }), mixed(11, 3_000_000, { confirmations: 0, instantLocked: true })];
    const core = await backend.platformFundQuote(W, { kind: "all" });
    const both = await backend.platformFundQuote(W, { kind: "allWithMixed" });
    expect(core.max!.mixedDuffs).toBe(0);
    expect(both.max!.mixedDuffs).toBe(40_000_000);
    expect(both.max!.inputs).toBe(core.max!.inputs + 1);
    expect(both.totalDuffs).toBe(core.totalDuffs + 40_000_000);
    // The payment that brings the mixed coin to the Dash wallet, and one more coin in the lock.
    expect(both.feeDuffs).toBe(core.feeDuffs + 19_200 + LOCK_INPUT_FEE);
    expect(both.max!.leftDuffs).toBe(core.max!.leftDuffs - 40_000_000);
    const grant = await duffsGrant(both.totalDuffs);
    await expect(backend.platformFund(W, { kind: "allWithMixed" }, grant.id)).rejects.toMatchObject({ code: "credits.coins_changed" });
  });

  it("counts the output a mixed move to the Dash wallet returns against Max's input cap", async () => {
    const w = fixture.world.wallets[0];
    const isCore = (u: (typeof w.coins)[number]) => u.coinjoinRounds === null && !u.coinjoinDenominated;
    const c = w.coins.find((x) => isCore(x) && x.spendable && x.confirmations > 0)!;
    const core = w.coins.filter((u) => isCore(u) && (u.confirmations > 0 || u.instantLocked)).length;
    const more = Array.from({ length: 50 - core }, (_, i) => ({ ...c, outpoint: { txid: "f".repeat(64), vout: i }, amount: 1_000_000 }));
    w.coins = [...w.coins, ...more, { ...c, outpoint: { txid: "e".repeat(64), vout: 9 }, amount: 40_000_000, coinjoinDenominated: true, coinjoinRounds: 4 }];
    expect((await backend.platformFundQuote(W, { kind: "all" })).max!.inputs).toBe(50);
    await expect(backend.platformFundQuote(W, { kind: "allWithMixed" })).rejects.toMatchObject({ code: "credits.too_many_inputs", data: { kind: "number", value: 51 } });
  });

  it("refuses an amount below the minimum, more than the Core balance, and a new add while one is waiting", async () => {
    await expect(backend.platformFundQuote(W, { kind: "duffs", duffs: 56_000 })).rejects.toMatchObject({ code: "credits.below_minimum", data: { kind: "limit", duffs: 56_001 } });
    await expect(backend.platformFundQuote(W, { kind: "duffs", duffs: 9_000_000_000_000 })).rejects.toMatchObject({ code: "credits.funding_insufficient", data: { kind: "duffs" } });
    platform().nextFund = "proofWaiting";
    const { outcome } = await add(50_000_000);
    expect(outcome.state).toEqual({ kind: "proofWaiting" });
    await expect(backend.platformFundQuote(W, { kind: "duffs", duffs: 50_000_000 })).rejects.toMatchObject({ code: "credits.fund_pending", data: { kind: "txid", txid: outcome.txid } });
  });

  it("applies an add: the receive address gains the credits and Activity has a done fromCore row", async () => {
    const before = BigInt((await backend.platformAddresses(W))!.credits);
    const { q, outcome } = await add(50_000_000);
    expect(outcome.state).toEqual({ kind: "applied", credits: q.credits });
    expect(BigInt((await backend.platformAddresses(W))!.credits)).toBe(before + BigInt(q.credits));
    expect((await backend.platformActivity(W))![0]).toMatchObject({ id: `fund-${outcome.txid}`, kind: "fromCore", state: "done", credits: q.credits, address: q.to, to: null });
    expect(await backend.pendingPlatformFunds(W)).toEqual([]);
  });

  it("refuses a grant that is too small, a lease id, and a grant it already used, unused", async () => {
    const q = await backend.platformFundQuote(W, { kind: "duffs", duffs: 50_000_000 });
    const small = await duffsGrant(q.totalDuffs - 1);
    await expect(backend.platformFund(W, { kind: "duffs", duffs: 50_000_000 }, small.id)).rejects.toMatchObject({ code: "platform.grant_exceeded" });
    await expect(backend.platformFund(W, { kind: "duffs", duffs: 50_000_000 }, "lease-1")).rejects.toMatchObject({ code: "platform.grant_invalid" });
    expect(platform().funds).toEqual([]);
    expect(platform().activity.some((a) => a.kind === "fromCore")).toBe(false);
  });

  it("leaves a waiting lock pending until Finish applies it with one duff of grant", async () => {
    platform().nextFund = "proofWaiting";
    const before = BigInt((await backend.platformAddresses(W))!.credits);
    const { q, outcome } = await add(50_000_000);
    expect(await backend.pendingPlatformFunds(W)).toEqual([{ txid: outcome.txid, duffs: 50_000_000, proved: false, consumptionUnknown: false, state: "confirming" }]);
    expect((await backend.platformActivity(W))![0]).toMatchObject({ kind: "fromCore", state: "pending", credits: q.credits });
    expect(BigInt((await backend.platformAddresses(W))!.credits)).toBe(before);
    await expect(backend.resumePlatformFund(W, outcome.txid, (await duffsGrant(0)).id)).rejects.toMatchObject({ code: "platform.grant_invalid" });
    await expect(backend.resumePlatformFund(W, "nope", (await duffsGrant(1)).id)).rejects.toMatchObject({ code: "invalid_argument" });
    expect(await backend.resumePlatformFund(W, outcome.txid, (await duffsGrant(1)).id)).toEqual({ txid: outcome.txid, state: { kind: "applied", credits: q.credits } });
    expect(await backend.pendingPlatformFunds(W)).toEqual([]);
    expect((await backend.platformActivity(W))![0]).toMatchObject({ kind: "fromCore", state: "done" });
    expect(BigInt((await backend.platformAddresses(W))!.credits)).toBe(before + BigInt(q.credits));
  });

  it("a lock that may already be applied is Checking and blocks no new add", async () => {
    platform().nextFund = "checking";
    const { outcome } = await add(50_000_000);
    expect(outcome.state).toEqual({ kind: "consumptionUnknown" });
    expect(await backend.pendingPlatformFunds(W)).toMatchObject([{ proved: true, consumptionUnknown: true, state: "checking" }]);
    await expect(backend.platformFundQuote(W, { kind: "duffs", duffs: 50_000_000 })).resolves.toMatchObject({ duffs: 50_000_000 });
  });

  it("a lock Platform refused stays pending with the error", async () => {
    platform().nextFund = "notApplied";
    const { outcome } = await add(50_000_000);
    expect(outcome.state).toMatchObject({ kind: "notApplied" });
    expect(await backend.pendingPlatformFunds(W)).toMatchObject([{ state: "ready" }]);
  });

  it("a lock that is too small or unsupported blocks no new add and can't be finished; a ready one still blocks", async () => {
    for (const state of ["tooSmall", "unsupported"] as const) {
      platform().funds = [{ txid: "ab".repeat(32), duffs: 5_000, proved: true, consumptionUnknown: false, state }];
      await expect(backend.platformFundQuote(W, { kind: "duffs", duffs: 50_000_000 })).resolves.toMatchObject({ duffs: 50_000_000 });
      await expect(backend.resumePlatformFund(W, "ab".repeat(32), (await duffsGrant(1)).id)).rejects.toMatchObject({ code: "invalid_argument" });
      expect(platform().funds).toHaveLength(1);
    }
    platform().funds = [{ txid: "ab".repeat(32), duffs: 5_000, proved: true, consumptionUnknown: false, state: "ready" }];
    await expect(backend.platformFundQuote(W, { kind: "duffs", duffs: 50_000_000 })).rejects.toMatchObject({ code: "credits.fund_pending" });
  });

  it("answers null for the unfinished locks, and rejects the calls, while the Platform commands are absent", async () => {
    fixture.world.pending.platform = null;
    expect(await backend.pendingPlatformFunds(W)).toBeNull();
    await expect(backend.platformFundQuote(W, { kind: "duffs", duffs: 50_000_000 })).rejects.toThrow("not available");
  });
});


describe("fixture Platform address funds on mainnet", () => {
  const passphrase = { kind: "passphrase" as const, passphrase: FIXTURE_PASSPHRASE };
  const opGrant = (maxCredits: string) => backend.authorize({ kind: "platformOp", maxDuffs: 0, maxCredits }, W, passphrase);
  const off = { code: "platform.feature_off", data: { kind: "feature", feature: "platform_address_sends" } };
  /** `sendsOff`: a build that keeps the addresses' funds paths off on mainnet. */
  const onMainnet = (scenario: Parameters<typeof installFixture>[0]["scenario"], sendsOff = false) => {
    fixture = installFixture({ scenario, addressSendsOff: sendsOff });
    fixture.world.launch.network = { kind: "mainnet", dirName: "mainnet", unitName: "DASH" };
    backend = new IpcBackend("fixture");
  };

  it("opens the receive address, a move, a send and Add from Dash wallet", async () => {
    onMainnet("funded");
    expect(await backend.platformAddresses(W)).toMatchObject({ sendsOff: null, sendsActive: true });
    expect((await backend.platformReceiveAddress(W)).address).toBe(fixture.world.pending.platform!.receive.address);
    expect(await backend.platformMoveToCoreQuote(W, { kind: "all" })).toMatchObject({ exitOf: null });
    expect(await backend.platformFundQuote(W, { kind: "duffs", duffs: 1_000_000 })).toMatchObject({ duffs: 1_000_000 });
    expect((await backend.platformFundQuote(W, { kind: "all" })).max).not.toBeNull();
  });

  it("keeps every new move, send, add and receive address off in a build with the flag off, and says so on the balance", async () => {
    onMainnet("funded", true);
    expect(await backend.platformAddresses(W)).toMatchObject({ sendsOff: "platform_address_sends", sendsActive: false });
    await expect(backend.platformMoveToCoreQuote(W, { kind: "all" })).rejects.toMatchObject(off);
    await expect(backend.platformSendQuote(W, PLATFORM_PAYEE, { kind: "credits", credits: "1000000000" }, null)).rejects.toMatchObject(off);
    await expect(backend.platformSend(W, "op-none", "grant-none", null, null, [])).rejects.toMatchObject(off);
    await expect(backend.platformReceiveAddress(W)).rejects.toMatchObject(off);
    await expect(backend.platformFundQuote(W, { kind: "duffs", duffs: 1_000_000 })).rejects.toMatchObject(off);
    expect(fixture.world.pending.platform!.activity.every((a) => a.kind !== "moveToCore" && a.kind !== "send")).toBe(true);
  });

  it("still exits a held move, and falls back once it settles", async () => {
    onMainnet("platform-move-failed-may-land", true);
    const quote = await backend.platformMoveToCoreQuote(W, { kind: "all" });
    expect(await backend.platformMoveToCore(W, quotedAmount({ kind: "all" }, quote.withdrawalCredits, quote.grant), quote.to, quote.exitOf, (await opGrant(quote.grant.maxCredits)).id)).toMatchObject({ state: "done" });
    await expect(backend.platformMoveToCoreQuote(W, { kind: "all" })).rejects.toMatchObject(off);
  });

  it("takes only a held send's exact retry past the flag", async () => {
    onMainnet("platform-send-failed-may-land", true);
    await expect(backend.platformSendQuote(W, PLATFORM_PAYEE, { kind: "credits", credits: "2000000000" }, "ps-held")).rejects.toMatchObject(off);
    await expect(backend.platformSendQuote(W, PLATFORM_PAYEE, { kind: "credits", credits: "1000000000" }, null)).rejects.toMatchObject(off);
    // The exact retry passes the flag; this fixture's payee is a testnet address, so the recipient check answers next.
    await expect(backend.platformSendQuote(W, PLATFORM_PAYEE, { kind: "credits", credits: "1000000000" }, "ps-held")).rejects.toMatchObject({ code: "credits.recipient_invalid" });
  });
});

describe("fixture Shield Max with mixed coins included", () => {
  function coinjoinWallet() {
    clearMocks();
    const w = installFixture({ scenario: "coinjoin-move" }).world.wallets[0];
    return { w, b: new IpcBackend("fixture"), id: w.summary.walletId };
  }

  it("takes what the drain to Shielded takes, its own shield, so two pool fees", async () => {
    const { b, id } = coinjoinWallet();
    const core = await b.shieldQuote(id, { kind: "all" });
    const both = await b.shieldQuote(id, { kind: "allWithMixed" });
    expect(core.max!.mixedDuffs).toBe(0);
    expect(both.max!.mixedDuffs).toBeGreaterThan(0);
    expect(both.totalDuffs).toBe(core.totalDuffs + both.max!.mixedDuffs);
    expect(BigInt(both.poolFeeCredits)).toBe(2n * BigInt(core.poolFeeCredits));
  });

  it("is refused as the drain is: a held or an unconfirmed CoinJoin coin; with the switch off, not at all", async () => {
    for (const [change, code] of [[{ reserved: true }, "shielded.coins_locked"], [{ confirmations: 0 }, "shielded.coins_unconfirmed"]] as const) {
      const { w, b, id } = coinjoinWallet();
      Object.assign(w.coins.find((u) => u.coinjoinRounds !== null)!, change);
      await expect(b.shieldQuote(id, { kind: "allWithMixed" })).rejects.toMatchObject({ code });
      await expect(b.shieldQuote(id, { kind: "all" })).resolves.toBeTruthy();
    }
  });

  it("leaves a small CoinJoin coin that dust protection locked, as moving mixed coins alone does", async () => {
    const { w, b, id } = coinjoinWallet();
    const before = await b.shieldQuote(id, { kind: "allWithMixed" });
    const [small] = w.coins.filter((u) => u.coinjoinRounds !== null);
    w.coins.push({ ...small, amount: 1_000, outpoint: { ...small.outpoint, vout: 99 }, spendable: false, userLocked: true, dustLocked: true } as typeof small);
    expect(await b.shieldQuote(id, { kind: "allWithMixed" })).toEqual(before);
    expect((await b.shieldMixedQuote(id)).inputs).toBe(w.coins.filter((u) => u.coinjoinRounds !== null).length - 1);
  });

  it("says whether you locked the held CoinJoin coin or something unfinished holds it", async () => {
    for (const [change, reason] of [[{ userLocked: true }, "userLocked"], [{ reserved: true }, "reserved"]] as const) {
      const { w, b, id } = coinjoinWallet();
      Object.assign(w.coins.find((u) => u.coinjoinRounds !== null)!, change);
      await expect(b.shieldQuote(id, { kind: "allWithMixed" })).rejects.toMatchObject({ code: "shielded.coins_locked", data: { kind: "reason", reason } });
    }
  });
});

it("adds a typed amount to Shielded from free coins when another coin is locked", async () => {
  const locked = fixture.world.wallets[0].coins.find((coin) => coin.spendable)!;
  locked.userLocked = true;
  const quote = await backend.shieldQuote(W, { kind: "duffs", duffs: 1_000_000 });
  const grant = await backend.authorize({ kind: "platformOp", maxDuffs: quote.totalDuffs, maxCredits: "0" }, W, { kind: "passphrase", passphrase: FIXTURE_PASSPHRASE });
  await backend.shieldFromCore(W, { kind: "duffs", duffs: 1_000_000 }, grant.id);
  expect(locked.userLocked).toBe(true);
});

it("refuses a typed amount to Shielded beside an unfinished masternode coin, but says first that there is not enough", async () => {
  const w = fixture.world.wallets[0];
  const coin = w.coins.find((c) => c.spendable && c.coinjoinRounds === null)!;
  const quote = (duffs: number) => backend.shieldQuote(W, { kind: "duffs", duffs });
  const collateral = { ...coin, amount: 100_000_000_000, outpoint: { ...coin.outpoint, vout: 88 }, reserved: true, spendable: false };
  w.coins = [coin, collateral];
  await expect(quote(1_000_000)).rejects.toMatchObject({ code: "shielded.coins_locked" });
  await expect(quote(99_000_000_000)).rejects.toMatchObject({ code: "shielded.funding_insufficient", data: { held: 100_000_000_000, heldReason: "reserved" } });
  collateral.userLocked = true;
  await expect(quote(1_000_000)).resolves.toBeTruthy();
  Object.assign(collateral, { operationHold: true });
  await expect(quote(1_000_000)).rejects.toMatchObject({ code: "shielded.coins_locked" });
  Object.assign(collateral, { operationHold: false });
  collateral.userLocked = false;
  await expect(backend.platformFundQuote(W, { kind: "duffs", duffs: 1_000_000 })).rejects.toMatchObject({ code: "credits.coins_locked" });
});

it("counts a mixing coin restored to the ordinary account as held", async () => {
  const w = fixture.world.wallets[0];
  const coin = w.coins.find((c) => c.spendable && c.coinjoinRounds === null)!;
  w.coins = [{ ...coin, amount: 5_000_000 }, { ...coin, amount: 10_000_100, outpoint: { ...coin.outpoint, vout: 87 }, coinjoinDenominated: true, coinjoinRounds: 0 }];
  const refused = () => backend.shieldQuote(W, { kind: "duffs", duffs: 9_000_000 }).catch((e) => e.data);
  expect((await refused()).held).toBe(0);
  fixture.world.coinjoin.restoredOutpoints = [`${coin.outpoint.txid}:87`];
  expect(await refused()).toMatchObject({ available: 5_000_000, held: 10_000_100, heldReason: "denomination" });
});

it("keeps a small coin the user locked too when dust attack protection is turned off", async () => {
  const w = fixture.world.wallets[0];
  const coin = w.coins.find((c) => c.spendable && !c.userLocked)!;
  const small = (vout: number, userLocked: boolean) => ({ ...coin, amount: 900, outpoint: { ...coin.outpoint, vout }, userLocked, smallReceived: true });
  w.coins = [small(1, true), small(2, false)];
  const locks = () => w.coins.map((c) => [c.userLocked, Boolean(c.dustLocked)]);
  await backend.setDustProtection(1_000);
  expect(locks()).toEqual([[true, true], [true, true]]);
  await backend.setDustProtection(null);
  expect(locks()).toEqual([[true, false], [false, false]]);
});

describe("fixture Core Max beside a locked or held coin", () => {
  const quotes = (scenario: NonNullable<Parameters<typeof installFixture>[0]>["scenario"]) => {
    clearMocks();
    installFixture({ scenario });
    const b = new IpcBackend("fixture");
    return [b.shieldQuote(W, { kind: "all" }), b.platformFundQuote(W, { kind: "all" })];
  };

  it("leaves it and says how much, but for a small coin that dust protection locked", async () => {
    for (const [scenario, heldDuffs, heldReason] of [
      ["transfer-max-held-user", 10_000_100, "userLocked"],
      ["transfer-max-held-reserved", 10_000_100, "reserved"],
      ["transfer-max-held-masternode", 10_000_100, "masternode"],
      ["transfer-max-held-dust", 0, undefined],
    ] as const)
      for (const quote of quotes(scenario)) {
        const q = await quote;
        expect(q.totalDuffs, scenario).toBe(200_000);
        expect(q.max, scenario).toMatchObject({ inputs: 1, heldDuffs });
        expect(q.max!.heldReason, scenario).toBe(heldReason);
      }
  });

  it("lists a coin that dust protection locked with its mark", async () => {
    clearMocks();
    installFixture({ scenario: "transfer-max-held-dust" });
    const coins = await new IpcBackend("fixture").utxos(W, { includeLocked: true, fullyMixedOnly: false, minConfirmations: null });
    expect(coins.map((c) => [c.userLocked, c.dustLocked])).toEqual([[false, false], [true, true]]);
  });

  it("leaves a masternode's own 1,000 or 4,000, and is refused for one that is only held, without a reason", async () => {
    for (const amount of [100_000_000_000, 400_000_000_000]) {
      for (const [scenario, stays] of [["transfer-max-held-masternode", true], ["transfer-max-held-user", true], ["transfer-max-held-reserved", false]] as const) {
        clearMocks();
        installFixture({ scenario }).world.wallets[0].coins[1].amount = amount;
        const quote = new IpcBackend("fixture").platformFundQuote(W, { kind: "all" });
        if (stays) expect((await quote).max, `${scenario} ${amount}`).toMatchObject({ inputs: 1, heldDuffs: amount });
        else await expect(quote, scenario).rejects.toMatchObject({ code: "credits.coins_locked", data: null });
      }
    }
  });

  it("is refused for a mixed coin in the Dash wallet and for an unavailable one", async () => {
    for (const reason of ["denomination", "unavailable"] as const)
      for (const quote of quotes(`transfer-max-held-${reason}`)) await expect(quote).rejects.toMatchObject({ data: { kind: "reason", reason } });
  });
});

describe("fixture Core Max of coins still arriving", () => {
  /** A Core Max to `route` of one arriving coin of `amount`: the refusal's data. */
  async function maxOfArriving(route: "shield" | "fund", amount: number) {
    clearMocks();
    installFixture({ scenario: "transfer-max-arriving" }).world.wallets[0].coins[0].amount = amount;
    const b = new IpcBackend("fixture");
    const quote = route === "shield" ? b.shieldQuote(W, { kind: "all" }) : b.platformFundQuote(W, { kind: "all" });
    return quote.then(
      () => null,
      (e: { data?: unknown }) => e.data,
    );
  }

  it("says Max can move them once they've confirmed only from the route's smallest amount plus the lock fee", async () => {
    const fee = drainFee(1);
    for (const [route, floor] of [["shield", 10_001], ["fund", 56_001]] as const) {
      for (const [amount, arrivingClears] of [[floor + fee, true], [floor + fee - 1, false]] as const) {
        expect(await maxOfArriving(route, amount), `${route} ${amount}`).toEqual({ kind: "maxMinimum", min: floor, duffs: 0, leftDuffs: 0, arrivingDuffs: amount, arrivingClears, arrivingBlock: null, heldDuffs: 0, otherArrivingDuffs: 0 });
      }
    }
  });
});

it("checkPayee answers nothing, as a payment that may go does, and refuses one that may not", async () => {
  clearMocks();
  fixture = installFixture({ scenario: "dashpay-registered" });
  const payee = { identity: "4EfA9Jrvv3nnCFdSf7fad59851iiTRZ6Wcu6YVJ4iSeF", shielded: null, dash: null };
  const wallet = fixture.world.wallets[0].summary.walletId;
  expect(await backend.checkPayee(wallet, payee, [])).toBeNull();
  const pool = fixture.world.pending.shielded!;
  pool.pendingShields = [{ txid: "ab", duffs: 5, proved: true, consumptionUnknown: true, recipient: "elsewhere", recipientUser: { identity: payee.identity, username: null, displayName: null, avatarUrl: null } }];
  await expect(backend.checkPayee(wallet, payee, [])).rejects.toMatchObject({ code: "shielded.earlier_open" });
  expect(await backend.checkPayee(wallet, payee, ["ab"])).toBeNull();
});
