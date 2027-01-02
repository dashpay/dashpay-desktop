import { forgetScanned, readScanned } from "./walletScanned";
import { platformShieldFor, resetPlatformShields } from "../platform/shield";
import { unsentKeeper, unsentOf } from "../screens/pay/unsent";
import { QueryClient, QueryObserver } from "@tanstack/react-query";
import { clearMocks } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { InfiniteData } from "@tanstack/react-query";
import { bridgeEvents, invalidationsFor, ofOtherNetwork, RECONCILE_COALESCE_MS, RECONCILE_MAX_WAIT_MS, toAnnounce } from "./events";
import type { Backend } from "./backend";
import type { AppEvent } from "./generated/commands";
import type { HeldTransaction, HistoryRows, LockOutcome, LockStatus, SyncStatus, TxNoticeRow } from "./generated/types";
import { LOOKUP_TIMEOUT_MS, onReceived, receivedNow, resetReceived } from "../payments/received";
import { installFixture } from "../fixture";
import { FIXTURE_WALLET_ID } from "../fixture/scenarios";
import { profileKeys } from "../dashpay/profileQueries";
import { dashpayKeys } from "../dashpay/queries";
import { mnKeys } from "../masternodes/queries";
import { CONFIRM_DEADLINE_MS, CONFIRM_RETRY_MAX_MS, ENCRYPT_ANSWER_MS, guardWhileLocked, LOCK_ANSWER_MS, lockAsked, lockGeneration, lockUnconfirmed, resetWalletGate, seedLockStatus, walletGateClosed } from "./lockGate";
import { keys } from "./queries";
import { isCreatedWallet, noteCreatedWallet } from "../app/createdWallet";
import { IpcBackend } from "./tauri";
import { resetExportStaging, subscribeStuck } from "../app/exportStaging";

const LOCK: LockStatus = { state: "locked", encrypted: true, quickUnlockEnrolled: false, failedAttempts: 0, retryAfterSecs: null, walletsWithSecrets: [] };
const NOTICE: TxNoticeRow = { txid: "", recordIndex: 0, amount: 5000, timestamp: null, txType: "recvWithAddress", address: null, label: null, coinjoinInternal: false };

const REPORT: LockOutcome = {
  status: { state: "locked", encrypted: true, quickUnlockEnrolled: false, failedAttempts: 0, retryAfterSecs: null, walletsWithSecrets: [] },
  flows: [],
  flowsOmitted: 0,
  walletsWithSecretsOmitted: 0,
};

/** Every bridge a test opens is closed after it: each follows the one window-wide lock gate. */
const bridges: (() => void)[] = [];
const bridged = async (...args: Parameters<typeof bridgeEvents>) => {
  const stop = await bridgeEvents(...args);
  bridges.push(stop);
  return stop;
};

beforeEach(() => {
  vi.stubGlobal("window", globalThis);
  resetWalletGate();
});
afterEach(() => {
  bridges.splice(0).forEach((stop) => stop());
  clearMocks();
  vi.unstubAllGlobals();
  resetWalletGate();
});

describe("event bridge", () => {
  it("maps each signal to the queries it touches", () => {
    expect(invalidationsFor({ kind: "historyChanged", network: "testnet", walletId: "w", txids: [] })).toEqual([
      ["history", "w"],
      ["txDetail", "w"],
      ["droppedNotices", "w"],
      ["receive", "w"],
      ["coins", "w"],
      ["dashpay", "contacts", "w"],
      ["dex", "w", "orders"],
      ["giftCardPayments", "w"],
      ["masternodes", "payouts", "w"],
      ["masternodes", "sharedSessions", "w"],
      ["masternodes", "sharedSession", "w"],
      ["masternodes", "sharedUnreadable", "w"],
      ["masternodes", "list", "w"],
      ["masternodes", "detail", "w"],
      ["dashpay", "sendRoutes", "w"],
      ["abandonedPayments", "w"],
      ["payoutUnlocks", "w"],
      ["shieldLocks", "w"],
    ]);
    expect(invalidationsFor({ kind: "walletRemoved", network: "testnet", walletId: "w" })).toEqual([keys.wallets, keys.dashpayStatus("w"), keys.restoreStatus]);
    expect(invalidationsFor({ kind: "balances", network: "testnet", walletId: "w", balances: null })).toEqual([
      keys.balance("w"),
      keys.wallets,
      keys.coinsAll("w"),
      dashpayKeys.quote("w"),
      keys.coinjoinStatus("w"),
      mnKeys.list("w"),
      keys.droppedNotices("w"),
      keys.txDetailAll("w"),
    ]);
    // A lock drops the wallet's queries rather than reading them again; an unlock reads them.
    expect(invalidationsFor({ kind: "vaultLockState", network: "testnet", state: "locked" })).toEqual([keys.lockStatus, keys.lockReconcile]);
    expect(invalidationsFor({ kind: "vaultLockState", network: "testnet", state: "unlocked" })).toEqual([keys.lockStatus, keys.wallets, keys.lockReconcile, dashpayKeys.registrationsAll, mnKeys.listAll, mnKeys.detailAll, keys.shieldedAll, keys.sendRoutesAll, keys.giftCardPaymentsAll]);
    expect(invalidationsFor({ kind: "leaseChanged", network: "testnet", lease: {} as never })).toEqual([keys.lockReconcile]);
    // DP1-09 D14: a registration lease's change re-reads the rows, whose `waiting` moved.
    const registration = { flow: "registration" } as never;
    expect(invalidationsFor({ kind: "leaseChanged", network: "testnet", lease: registration })).toEqual([keys.lockReconcile, dashpayKeys.registrationsAll]);
    // A top-up's call that ended leaves its step to Repair, whoever waited for it.
    const topUp = { flow: "topUp" } as never;
    expect(invalidationsFor({ kind: "leaseChanged", network: "testnet", lease: topUp })).toEqual([keys.lockReconcile, profileKeys.stuckTopUpsAll]);
    // A settled funding step re-reads the stuck top-up list (DP1-10 D3).
    expect(invalidationsFor({ kind: "dispatchResolved", network: "testnet", settled: {} as never })).toEqual([keys.lockReconcile, profileKeys.stuckTopUpsAll]);
    expect(invalidationsFor({ kind: "sessionOpened", network: "testnet" })).toBe("all");
    // Every governance read, whichever changed (BL-232); every engine-local masternode read (MG-10 §3.5).
    expect(invalidationsFor({ kind: "governance", network: "testnet" })).toEqual([keys.governanceAll]);
    // Issue 340: a failed automatic backup rereads Settings ▸ Backups; other notices read nothing.
    expect(invalidationsFor({ kind: "notice", network: "testnet", code: "backupFailed", detail: "" })).toEqual([keys.backupsAll]);
    expect(invalidationsFor({ kind: "notice", network: "testnet", code: "spvError", detail: "" })).toEqual([]);
    // A written automatic backup rereads them too, so an open tab drops a failure row it cleared.
    expect(invalidationsFor({ kind: "backups", network: "testnet" })).toEqual([keys.backupsAll]);
    expect(invalidationsFor({ kind: "masternodes", network: "testnet" })).toEqual([["masternodes"]]);
    expect(invalidationsFor({ kind: "eventsOverflowed" })).toBe("all");
    expect(invalidationsFor({ kind: "lockProgress", network: "testnet", progress: { kind: "draining", inFlight: 1, deadlineInMs: 500 } })).toEqual([]);
    expect(invalidationsFor({ kind: "appConnectProgress", network: "testnet", walletId: "w", request: "5e".repeat(20), step: "confirm", status: "active" })).toEqual([]);
    expect(invalidationsFor({ kind: "platform", network: "testnet", walletId: "w", change: { domain: "names" } })).toEqual([keys.dashpayAll, keys.wallets, keys.historyAll("w"), keys.txDetailAll("w"), keys.receiveAll("w")]);
    // The lock's "Username @name" title follows the registration (PRODUCT #2).
    expect(invalidationsFor({ kind: "platform", network: "testnet", walletId: "w", change: { domain: "registration", draft: "d" } })).toEqual([
      keys.dashpayAll,
      keys.historyAll("w"),
      keys.txDetailAll("w"),
    ]);
    expect(invalidationsFor({ kind: "platform", network: "testnet", walletId: "w", change: { domain: "identities" } })).toEqual([
      keys.dashpayAll,
      keys.wallets,
      keys.historyAll("w"),
      keys.txDetailAll("w"),
      keys.receiveAll("w"),
    ]);
    for (const change of [{ domain: "contacts", identity: "i" }, { domain: "payments", identity: "i" }] as const)
      expect(invalidationsFor({ kind: "platform", network: "testnet", walletId: "w", change })).toEqual([keys.dashpayAll, keys.historyAll("w"), keys.txDetailAll("w")]);
    expect(invalidationsFor({ kind: "platform", network: "testnet", walletId: "w", change: { domain: "events", identity: "i" } })).toEqual([keys.dashpayAll]);
    // The bring-up's outcome, and sync, move the DashPay status (BL-153 D8, D9).
    expect(invalidationsFor({ kind: "platform", network: "testnet", walletId: "w", change: { domain: "startup" } })).toEqual([keys.dashpayAll]);
    expect(invalidationsFor({ kind: "spvStateChanged", network: "testnet", running: true })).toEqual([keys.sync, keys.scanHeightAll, keys.dashpayStatusAll, dashpayKeys.syncInfoAll, keys.unfinishedTransfersAll, keys.protocolCompatibility, mnKeys.listState]);
    expect(invalidationsFor({ kind: "sync", network: "testnet", status: {} as never })).toEqual([keys.sync, keys.scanHeightAll, keys.dashpayStatusAll, dashpayKeys.syncInfoAll, keys.unfinishedTransfersAll, mnKeys.listState, keys.restored, keys.restoreStatus]);
    // U-06: the engine's CoinJoin signal, and a balance change (D7), re-read the wallet's mixing status.
    expect(invalidationsFor({ kind: "coinJoin", network: "testnet", walletId: "w" })).toEqual([keys.coinjoinStatus("w"), keys.coinsAll("w"), keys.coinjoinOthersMixing]);
    const report = REPORT;
    expect(invalidationsFor({ kind: "lockProgress", network: "testnet", progress: { kind: "done", report } })).toEqual([keys.lockStatus, keys.lockReconcile]);
  });

  it("shows a lock's report with its done, and coalesces reconciliations", async () => {
    vi.useFakeTimers();
    try {
      const client = new QueryClient();
      const previous = { ...REPORT, flowsOmitted: 1 };
      client.setQueryData(keys.lastLockReport, previous);
      client.setQueryData([...keys.lockReconcile, previous], { settled: false });
      let emit: (e: AppEvent) => void = () => undefined;
      const fake = { onEvent: async (l: (e: AppEvent) => void) => ((emit = l), () => undefined) } as unknown as Backend;
      await bridged(fake, client, "testnet");
      emit({ kind: "lockProgress", network: "testnet", progress: { kind: "draining", inFlight: 1, deadlineInMs: 500 } });
      expect(client.getQueryData(keys.lockDrain)).toMatchObject({ inFlight: 1 });
      emit({ kind: "lockProgress", network: "testnet", progress: { kind: "done", report: REPORT } });
      expect(client.getQueryData(keys.lastLockReport)).toEqual(REPORT);
      expect(client.getQueryData(keys.lockDrain)).toBeNull();

      const reconcile = () => client.getQueryState([...keys.lockReconcile, previous])?.isInvalidated;
      for (let i = 0; i < 16; i++) emit({ kind: "leaseChanged", network: "testnet", lease: {} as never });
      expect(reconcile()).toBe(false);
      await vi.advanceTimersByTimeAsync(RECONCILE_COALESCE_MS);
      expect(reconcile()).toBe(true);
    } finally {
      vi.useRealTimers();
    }
  });

  it("tells a move from Platform to Shielded how far it is, so Cancel goes once its check is over", async () => {
    let emit: (e: AppEvent) => void = () => undefined;
    const fake = { onEvent: async (l: (e: AppEvent) => void) => ((emit = l), () => undefined) } as unknown as Backend;
    await bridged(fake, new QueryClient(), "testnet");
    const flow = platformShieldFor({ cancelMoveCheck: async () => false } as never, "w");
    vi.spyOn(flow.grants, "withGrant").mockImplementation((_p, _w, run) => run({ id: "g" } as never) as never);
    const sent = vi.fn(() => new Promise<never>(() => undefined));
    Object.assign(flow, { api: { platformShield: sent }, step: "confirm", amount: { kind: "all" }, quote: { credits: "1", grant: { maxDuffs: 0, maxCredits: "2" } } });
    void flow.confirm();
    await vi.waitFor(() => expect(sent).toHaveBeenCalled());
    const progressId = (sent.mock.calls[0] as unknown[])[3] as number;
    const check = (canCancel: boolean) => emit({ kind: "moveProgress", network: "testnet", walletId: "w", progressId, stage: "checkTransfer", status: { kind: "running" }, canCancel });
    check(true);
    expect(flow.canCancel).toBe(true);
    const told = vi.fn();
    flow.subscribe(told);
    // Overtaken by a later stage: no step to show any more, but Cancel goes.
    emit({ kind: "moveProgress", network: "testnet", walletId: "w", progressId, stage: "platformSubmission", status: { kind: "running" }, canCancel: true });
    told.mockClear();
    check(false);
    expect(flow.canCancel).toBe(false);
    expect(told).toHaveBeenCalled();
    resetPlatformShields();
  });

  it("refreshes Quick Receive and the lock report from payload-free signals", async () => {
    vi.useFakeTimers();
    try {
      resetWalletGate(true);
      const client = new QueryClient();
      const address = keys.receiveAddress("w");
      const requests = keys.receiveRequests("w");
      const report = [...keys.lockReconcile, REPORT];
      client.setQueryData(address, {});
      client.setQueryData(requests, {});
      client.setQueryData(report, { settled: false });
      let emit: (e: AppEvent) => void = () => undefined;
      const fake = { onEvent: async (l: typeof emit) => ((emit = l), () => undefined) } as unknown as Backend;
      await bridged(fake, client, "testnet");

      emit({ kind: "receiveAddressChanged", network: "mainnet" });
      expect(client.getQueryState(address)?.isInvalidated).toBe(false);
      emit({ kind: "receiveAddressChanged", network: "testnet" });
      expect(client.getQueryState(address)?.isInvalidated).toBe(true);
      expect(client.getQueryState(requests)?.isInvalidated).toBe(false);

      emit({ kind: "lockReconcileChanged", network: "testnet" });
      expect(client.getQueryState(report)?.isInvalidated).toBe(false);
      await vi.advanceTimersByTimeAsync(RECONCILE_COALESCE_MS);
      expect(client.getQueryState(report)?.isInvalidated).toBe(true);
    } finally {
      vi.useRealTimers();
    }
  });

  it("reads export notice details only after the wallet gate opens", async () => {
    resetWalletGate(true);
    const client = new QueryClient();
    const detail = "/tmp/.dash-wallet-export.tmp-1-0000000000000001";
    const recentNotices = vi.fn(async () => [{ seq: 1, network: "testnet", code: "exportStagingNotDeleted", detail }]);
    let emit: (e: AppEvent) => void = () => undefined;
    const fake = { onEvent: async (l: typeof emit) => ((emit = l), () => undefined), recentNotices } as unknown as Backend;
    const shown = vi.fn();
    const stop = subscribeStuck(shown);
    try {
      await bridged(fake, client, "testnet");
      emit({ kind: "notice", network: "testnet", code: "exportStagingNotDeleted", detail: "" });
      expect(recentNotices).not.toHaveBeenCalled();
      expect(shown).not.toHaveBeenCalled();
      seedLockStatus(client, { ...LOCK, state: "unlocked" }, lockGeneration());
      await vi.waitFor(() => expect(shown).toHaveBeenCalledWith([detail]));
    } finally {
      stop();
      resetExportStaging();
    }
  });

  // A `lastLockReport` reply the app sent before it kept the new report, arriving after `done`.
  it("a slow lastLockReport reply cannot replace the report done brought", async () => {
    const fixture = installFixture({ scenario: "lock-report-resolved" });
    const backend = new IpcBackend("fixture");
    const client = new QueryClient();
    await bridged(backend, client, "testnet");
    const previous = await backend.lock();
    await vi.waitFor(() => expect(client.getQueryData(keys.lastLockReport)).toEqual(previous));

    const release = fixture.hold("last_lock_report");
    const slow = client.fetchQuery({ queryKey: keys.lastLockReport, queryFn: () => backend.lastLockReport(), staleTime: 0 }).catch(() => null);
    await vi.waitFor(() => expect(fixture.calls.at(-1)).toBe("last_lock_report"));
    const newer: LockOutcome = { ...previous, flowsOmitted: 7 };
    fixture.world.lastLockReport = newer;
    fixture.emit({ kind: "lockProgress", network: "testnet", progress: { kind: "done", report: newer } });
    await vi.waitFor(() => expect(client.getQueryData(keys.lastLockReport)).toEqual(newer));

    release();
    await slow;
    await new Promise((r) => setTimeout(r, 0));
    expect(client.getQueryData(keys.lastLockReport)).toEqual(newer);
  });

  it("a top-up that ends while the list of stuck ones is first read has it read anew", async () => {
    const client = new QueryClient();
    let emit: (e: AppEvent) => void = () => undefined;
    const fake = { onEvent: async (l: (e: AppEvent) => void) => ((emit = l), () => undefined) } as unknown as Backend;
    await bridged(fake, client, "testnet");
    const answers: ((v: string) => void)[] = [];
    const queryKey = profileKeys.stuckTopUps("w");
    const observer = new QueryObserver(client, { queryKey, queryFn: () => new Promise<string>((r) => answers.push(r)), retry: false });
    bridges.push(observer.subscribe(() => undefined));
    await vi.waitFor(() => expect(answers).toHaveLength(1));
    emit({ kind: "leaseChanged", network: "testnet", lease: { flow: "topUp" } as never });
    await vi.waitFor(() => expect(answers).toHaveLength(2));
    answers[0]("still running");
    answers[1]("ended");
    await vi.waitFor(() => expect(client.getQueryData(queryKey)).toBe("ended"));
  });

  it("a steady stream of events still reconciles, and unsubscribing drops a pending one", async () => {
    vi.useFakeTimers();
    try {
      const client = new QueryClient();
      const key = [...keys.lockReconcile, REPORT];
      client.setQueryData(key, { settled: false });
      let emit: (e: AppEvent) => void = () => undefined;
      const fake = { onEvent: async (l: (e: AppEvent) => void) => ((emit = l), () => undefined) } as unknown as Backend;
      const unsubscribe = await bridged(fake, client, "testnet");
      const lease = () => emit({ kind: "leaseChanged", network: "testnet", lease: {} as never });
      for (let t = 0; t < RECONCILE_MAX_WAIT_MS; t += RECONCILE_COALESCE_MS / 2) {
        lease();
        await vi.advanceTimersByTimeAsync(RECONCILE_COALESCE_MS / 2);
      }
      expect(client.getQueryState(key)?.isInvalidated).toBe(true);

      client.setQueryData(key, { settled: false });
      lease();
      unsubscribe();
      await vi.advanceTimersByTimeAsync(RECONCILE_MAX_WAIT_MS);
      expect(client.getQueryState(key)?.isInvalidated).toBe(false);
    } finally {
      vi.useRealTimers();
    }
  });

  it("invalidates the lock status when the fixture vault locks, and drops the wallet's reads", async () => {
    installFixture({ scenario: "funded" });
    const backend = new IpcBackend("fixture");
    const client = new QueryClient();
    client.setQueryData(keys.lockStatus, await backend.lockStatus());
    client.setQueryData(keys.balance(FIXTURE_WALLET_ID), await backend.balance(FIXTURE_WALLET_ID));
    await bridged(backend, client, "testnet");
    await backend.lock();
    expect(client.getQueryState(keys.lockStatus)?.isInvalidated).toBe(true);
    expect(walletGateClosed()).toBe(true);
    expect(client.getQueryState(keys.balance(FIXTURE_WALLET_ID))).toBeUndefined();
  });

  it("a balances event during the first masternode read re-reads it once that read ends", async () => {
    const client = new QueryClient();
    let calls = 0;
    let finishFirst: (v: string) => void = () => undefined;
    const observer = new QueryObserver(client, {
      queryKey: mnKeys.list("w"),
      queryFn: () => {
        calls += 1;
        return calls === 1 ? new Promise<string>((r) => (finishFirst = r)) : Promise.resolve("collateral");
      },
    });
    const stop = observer.subscribe(() => undefined);
    let emit: (e: AppEvent) => void = () => undefined;
    const fake = { onEvent: async (l: (e: AppEvent) => void) => ((emit = l), () => undefined) } as unknown as Backend;
    await bridged(fake, client, "testnet");
    emit({ kind: "balances", network: "testnet", walletId: "w", balances: null });
    finishFirst("empty");
    await vi.waitFor(() => expect(client.getQueryData(mnKeys.list("w"))).toBe("collateral"));
    expect(calls).toBe(2);
    stop();
  });

  it("a masternode change rechecks only active withdrawal quotes waiting for Platform", async () => {
    const client = new QueryClient();
    let emit: (event: AppEvent) => void = () => undefined;
    const fake = { onEvent: async (listen: typeof emit) => ((emit = listen), () => undefined) } as unknown as Backend;
    await bridged(fake, client, "testnet");
    const read = vi.fn(async () => ({}));
    const observe = (queryKey: readonly string[], initialData: object) =>
      new QueryObserver(client, { queryKey, initialData, queryFn: read, staleTime: Infinity }).subscribe(() => undefined);
    const waiting = { ownerDestination: { kind: "checking", reason: "platform_behind" } };
    client.setQueryData(mnKeys.quote("w", "closed"), waiting);
    const stops = [
      observe(mnKeys.quote("w", "behind"), waiting),
      observe(mnKeys.quote("w", "unverified"), { payoutDestination: { kind: "checking", reason: "unverified" } }),
      observe(mnKeys.quote("w", "newer"), { ownerDestination: { kind: "checking", reason: "unknown_protocol" } }),
      observe(mnKeys.quote("w", "ready"), { ownerDestination: { kind: "fixed", address: "fixed" } }),
      observe(mnKeys.quote("w", "held"), { ownerDestination: { kind: "checking", reason: "owner_payout_p2sh" } }),
      observe(mnKeys.credits("behind"), { credits: "0" }),
    ];
    emit({ kind: "masternodes", network: "testnet" });
    await vi.waitFor(() => {
      expect(client.getQueryData(mnKeys.quote("w", "behind"))).toEqual({});
      expect(client.getQueryData(mnKeys.quote("w", "unverified"))).toEqual({});
      expect(client.getQueryData(mnKeys.quote("w", "newer"))).toEqual({});
    });
    expect(read).toHaveBeenCalledTimes(3);
    stops.forEach((stop) => stop());
  });

  it("a history change while the first payout-unlock read is out reads again, not keeps that read's answer", async () => {
    const client = new QueryClient();
    const key = keys.payoutUnlocks(FIXTURE_WALLET_ID);
    const answers: ((rows: HistoryRows) => void)[] = [];
    const observer = new QueryObserver(client, { queryKey: key, queryFn: () => new Promise<HistoryRows>((r) => answers.push(r)), staleTime: Infinity, retry: false });
    const stop = observer.subscribe(() => undefined);
    await vi.waitFor(() => expect(answers).toHaveLength(1));
    let emit: (e: AppEvent) => void = () => undefined;
    const fake = { onEvent: async (l: (e: AppEvent) => void) => ((emit = l), () => undefined) } as unknown as Backend;
    await bridged(fake, client, "testnet");
    emit({ kind: "historyChanged", network: "testnet", walletId: FIXTURE_WALLET_ID, txids: [] });
    answers[0]({ rows: [], nextCursor: "before", totalMatching: null });
    await vi.waitFor(() => expect(answers).toHaveLength(2));
    answers[1]({ rows: [], nextCursor: null, totalMatching: null });
    await vi.waitFor(() => expect(client.getQueryData<HistoryRows>(key)?.nextCursor).toBeNull());
    stop();
  });

  it.each([
    ["the first", undefined, true],
    ["a later", "older", true],
    ["a disabled", "older", false],
  ] as const)("a balances event while %s read of a payment's moves is out: that read's answer does not count", async (_, held, enabled) => {
    const client = new QueryClient();
    const queryKey = [...keys.paymentMoves("w"), "unsent"];
    const answers: ((v: string) => void)[] = [];
    const options = { queryKey, queryFn: () => new Promise<string>((r) => answers.push(r)), staleTime: Infinity, retry: false };
    if (held) client.setQueryData(queryKey, held);
    const observer = new QueryObserver(client, options);
    const stop = observer.subscribe(() => undefined);
    if (held) void observer.refetch();
    await vi.waitFor(() => expect(answers).toHaveLength(1));
    observer.setOptions({ ...options, enabled });
    let emit: (e: AppEvent) => void = () => undefined;
    const fake = { onEvent: async (l: (e: AppEvent) => void) => ((emit = l), () => undefined) } as unknown as Backend;
    await bridged(fake, client, "testnet");
    emit({ kind: "balances", network: "testnet", walletId: "w", balances: null });
    answers[0]("before");
    await new Promise((done) => setTimeout(done, 20));
    expect(client.getQueryData(queryKey)).toBe(held);
    if (!enabled) {
      expect(observer.getCurrentResult().fetchStatus).toBe("idle");
      expect(client.getQueryState(queryKey)?.isInvalidated).toBe(true);
      observer.setOptions(options);
    }
    await vi.waitFor(() => expect(answers).toHaveLength(2));
    answers[1]("after");
    await vi.waitFor(() => expect(client.getQueryData(queryKey)).toBe("after"));
    expect(answers).toHaveLength(2);
    stop();
  });

  it("cuts a loaded history list back to its first page before refetching", async () => {
    const client = new QueryClient();
    const key = keys.history(FIXTURE_WALLET_ID, { categories: [], text: null, sort: "newestFirst" }, 2);
    const page = { rows: [], nextCursor: "x", totalMatching: 4 };
    client.setQueryData<InfiniteData<HistoryRows, string | null>>(key, { pages: [page, page], pageParams: [null, "2"] });
    let emit: (e: AppEvent) => void = () => undefined;
    const fake = { onEvent: async (l: (e: AppEvent) => void) => ((emit = l), () => undefined) } as unknown as Backend;
    await bridged(fake, client, "testnet");
    emit({ kind: "historyChanged", network: "testnet", walletId: FIXTURE_WALLET_ID, txids: [] });
    expect(client.getQueryData<InfiniteData<HistoryRows, string | null>>(key)?.pages).toHaveLength(1);
    expect(client.getQueryState(key)?.isInvalidated).toBe(true);
  });

  it("a seed attached to a watch-only wallet re-reads its DashPay status (BL-153 D19)", async () => {
    const client = new QueryClient();
    client.setQueryData(keys.dashpayStatus("a"), { kind: "noIdentity", reason: "watchOnly" });
    client.setQueryData(keys.dashpayStatus("b"), { kind: "noIdentity", reason: "watchOnly" });
    let emit: (e: AppEvent) => void = () => undefined;
    const fake = { onEvent: async (l: (e: AppEvent) => void) => ((emit = l), () => undefined) } as unknown as Backend;
    await bridged(fake, client, "testnet");
    emit({ kind: "walletCreated", network: "testnet", walletId: "a" });
    expect(client.getQueryState(keys.dashpayStatus("a"))?.isInvalidated).toBe(true);
    expect(client.getQueryState(keys.dashpayStatus("b"))?.isInvalidated).toBe(false);
  });

  it("a Platform change re-reads the wallet's own published addresses only after a failed read", async () => {
    const client = new QueryClient();
    let emit: (e: AppEvent) => void = () => undefined;
    const fake = { onEvent: async (l: (e: AppEvent) => void) => ((emit = l), () => undefined) } as unknown as Backend;
    await bridged(fake, client, "testnet");
    const published = vi.fn(async () => ({ revision: "1" }));
    const shielded = vi.fn<() => Promise<string>>().mockRejectedValueOnce(new Error("not synced")).mockResolvedValue("address");
    const stops = [
      new QueryObserver(client, { queryKey: keys.ownTipAddresses("a", "i"), queryFn: published, staleTime: Infinity, retry: false }).subscribe(() => undefined),
      new QueryObserver<string>(client, { queryKey: keys.ownShieldedTipAddress("a", "i"), queryFn: shielded, staleTime: Infinity, retry: false }).subscribe(() => undefined),
    ];
    await vi.waitFor(() => expect(client.getQueryState(keys.ownShieldedTipAddress("a", "i"))?.status).toBe("error"));
    for (const domain of ["shielded", "platformAddresses", "identities"] as const) emit({ kind: "platform", network: "testnet", walletId: "a", change: { domain } });
    await vi.waitFor(() => expect(client.getQueryData(keys.ownShieldedTipAddress("a", "i"))).toBe("address"));
    emit({ kind: "platform", network: "testnet", walletId: "a", change: { domain: "shielded" } });
    expect(published).toHaveBeenCalledTimes(1);
    expect(shielded).toHaveBeenCalledTimes(2);
    // A failed re-read that still holds an older answer: the retry under way is not started over.
    shielded.mockRejectedValueOnce(new Error("offline"));
    await client.refetchQueries({ queryKey: keys.ownShieldedTipAddress("a", "i") });
    let answer: (address: string) => void = () => undefined;
    shielded.mockImplementationOnce(() => new Promise((r) => (answer = r)));
    for (let i = 0; i < 3; i++) emit({ kind: "platform", network: "testnet", walletId: "a", change: { domain: "shielded" } });
    answer("newer");
    await vi.waitFor(() => expect(client.getQueryData(keys.ownShieldedTipAddress("a", "i"))).toBe("newer"));
    expect(shielded).toHaveBeenCalledTimes(4);
    stops.forEach((stop) => stop());
  });

  it("a names or identities change rereads the wallet list, whose DPNS username names the wallet", async () => {
    for (const change of [{ domain: "names" }, { domain: "identities" }] as const) {
      const client = new QueryClient();
      client.setQueryData(keys.wallets, []);
      let emit: (e: AppEvent) => void = () => undefined;
      const fake = { onEvent: async (l: (e: AppEvent) => void) => ((emit = l), () => undefined) } as unknown as Backend;
      await bridged(fake, client, "testnet");
      emit({ kind: "platform", network: "testnet", walletId: "a", change });
      expect(client.getQueryState(keys.wallets)?.isInvalidated, change.domain).toBe(true);
    }
  });

  it("drops a wallet's scan height when that wallet comes, goes, or the network changes, without a sync event", async () => {
    const client = new QueryClient();
    client.setQueryData(keys.scanHeight("a"), 100);
    client.setQueryData(keys.scanHeight("b"), 80);
    let emit: (e: AppEvent) => void = () => undefined;
    const fake = { onEvent: async (l: (e: AppEvent) => void) => ((emit = l), () => undefined) } as unknown as Backend;
    await bridged(fake, client, "testnet");
    emit({ kind: "walletRemoved", network: "testnet", walletId: "a" });
    expect(client.getQueryData(keys.scanHeight("a"))).toBeUndefined();
    expect(client.getQueryData(keys.scanHeight("b"))).toBe(80);
    client.setQueryData(keys.scanHeight("a"), 100);
    emit({ kind: "walletCreated", network: "testnet", walletId: "a" });
    expect(client.getQueryData(keys.scanHeight("a"))).toBeUndefined();
    client.setQueryData(keys.scanHeight("b"), 80);
    emit({ kind: "walletLoadChanged", network: "testnet", walletId: "b", loaded: true });
    expect(client.getQueryData(keys.scanHeight("b"))).toBeUndefined();
    client.setQueryData(keys.scanHeight("a"), 50);
    emit({ kind: "sessionOpened", network: "testnet" });
    expect(client.getQueryData(keys.scanHeight("a"))).toBeUndefined();
    client.setQueryData(keys.scanHeight("a"), 50);
    emit({ kind: "sessionClosed", network: "testnet" });
    expect(client.getQueryData(keys.scanHeight("a"))).toBeUndefined();
    client.setQueryData(keys.scanHeight("a"), 50);
    emit({ kind: "eventsOverflowed" });
    expect(client.getQueryData(keys.scanHeight("a"))).toBeUndefined();
  });

  it("a removed wallet loses its created-here mark: one added again with its id is a restore (issue 2398)", async () => {
    const store = new Map<string, string>();
    vi.stubGlobal("localStorage", {
      getItem: (k: string) => store.get(k) ?? null,
      setItem: (k: string, v: string) => void store.set(k, v),
      removeItem: (k: string) => void store.delete(k),
    });
    noteCreatedWallet("a");
    noteCreatedWallet("b");
    let emit: (e: AppEvent) => void = () => undefined;
    const fake = { onEvent: async (l: (e: AppEvent) => void) => ((emit = l), () => undefined) } as unknown as Backend;
    await bridged(fake, new QueryClient(), "testnet");
    emit({ kind: "walletRemoved", network: "testnet", walletId: "a" });
    expect(isCreatedWallet("a")).toBe(false);
    expect(isCreatedWallet("b")).toBe(true);
  });

  it("a removed wallet's unsent payment goes with it, and every one with the network", async () => {
    for (const w of ["a", "b"]) unsentKeeper(w)({ kind: "failed", text: "Nothing was paid.", moved: true });
    let emit: (e: AppEvent) => void = () => undefined;
    const fake = { onEvent: async (l: (e: AppEvent) => void) => ((emit = l), () => undefined) } as unknown as Backend;
    await bridged(fake, new QueryClient(), "testnet");
    emit({ kind: "walletRemoved", network: "testnet", walletId: "a" });
    expect(unsentOf("a")).toBeNull();
    expect(unsentOf("b")).not.toBeNull();
    emit({ kind: "sessionClosed", network: "testnet" });
    expect(unsentOf("b")).toBeNull();
  });

  /** Whether `walletId` is known to be scanned, its scan at `height` and the network not caught up. */
  const known = (walletId: string, height: number, caughtUp = false) =>
    readScanned({ syncStatus: async () => ({ caughtUp, tipHeight: caughtUp ? height : height + 1 }) as SyncStatus, walletScanHeight: async () => height }, walletId);

  it("a removed wallet's finished scan goes with it", async () => {
    for (const w of ["a", "b"]) expect(await known(w, 100, true)).toBe(true);
    let emit: (e: AppEvent) => void = () => undefined;
    const fake = { onEvent: async (l: (e: AppEvent) => void) => ((emit = l), () => undefined) } as unknown as Backend;
    await bridged(fake, new QueryClient(), "testnet");
    emit({ kind: "walletRemoved", network: "testnet", walletId: "a" });
    expect([await known("a", 100), await known("b", 100)]).toEqual([false, true]);
    // A network that closes and opens again scans anew.
    emit({ kind: "sessionClosed", network: "testnet" });
    expect(await known("b", 100)).toBe(false);
    // Dropped events may have been a wallet that went and was restored.
    expect(await known("b", 100, true)).toBe(true);
    emit({ kind: "eventsOverflowed" } as AppEvent);
    expect(await known("b", 100)).toBe(false);
  });

  it("a wallet scanned to the tip is known to be before another one's scan holds the network back", async () => {
    forgetScanned();
    let emit: (e: AppEvent) => void = () => undefined;
    const heights: Record<string, number> = { a: 100, b: 5 };
    const walletScanHeight = vi.fn(async (id: string) => heights[id]);
    const fake = { onEvent: async (l: (e: AppEvent) => void) => ((emit = l), () => undefined), walletScanHeight } as unknown as Backend;
    const client = new QueryClient();
    client.setQueryData(keys.wallets, [{ walletId: "a" }, { walletId: "b" }]);
    await bridged(fake, client, "testnet");
    const status = { running: true, caughtUp: true, tipHeight: 100, phases: [], scan: null } as unknown as SyncStatus;
    emit({ kind: "sync", network: "testnet", status });
    await vi.waitFor(() => expect(walletScanHeight).toHaveBeenCalledTimes(2));
    await Promise.resolve();
    expect([await known("a", 100), await known("b", 5)]).toEqual([true, false]);
    // A rescan with no payment open is noticed: past the old height again, it is still not done.
    heights.a = 40;
    emit({ kind: "sync", network: "testnet", status: { ...status, caughtUp: false } });
    await vi.waitFor(() => expect(walletScanHeight).toHaveBeenCalledTimes(4));
    await Promise.resolve();
    expect(await known("a", 120)).toBe(false);
    forgetScanned();
  });

  it("a wallet that comes or goes drops its cached receive reads (DP3-03b D17)", async () => {
    const client = new QueryClient();
    for (const w of ["a", "b"]) {
      client.setQueryData(keys.usernameInRequests(w), true);
      client.setQueryData(keys.receiveUsername(w), "alice");
    }
    let emit: (e: AppEvent) => void = () => undefined;
    const fake = { onEvent: async (l: (e: AppEvent) => void) => ((emit = l), () => undefined) } as unknown as Backend;
    await bridged(fake, client, "testnet");
    emit({ kind: "walletCreated", network: "testnet", walletId: "a" });
    expect(client.getQueryData(keys.usernameInRequests("a"))).toBeUndefined();
    expect(client.getQueryData(keys.receiveUsername("a"))).toBeUndefined();
    expect(client.getQueryData(keys.usernameInRequests("b"))).toBe(true);
    emit({ kind: "walletRemoved", network: "testnet", walletId: "b" });
    expect(client.getQueryData(keys.receiveUsername("b"))).toBeUndefined();
  });

  it("sync re-reads only the DashPay statuses without an identity (BL-153 D9, DP1-09 D28)", async () => {
    const client = new QueryClient();
    client.setQueryData(keys.dashpayStatus("a"), { kind: "noIdentity", reason: "waitingForSync" });
    client.setQueryData(keys.dashpayStatus("b"), { kind: "ready", main: "x" });
    client.setQueryData(keys.dashpayStatus("c"), { kind: "startupIncomplete", startup: "notRun" });
    client.setQueryData(keys.identities("a"), []);
    let emit: (e: AppEvent) => void = () => undefined;
    const fake = { onEvent: async (l: (e: AppEvent) => void) => ((emit = l), () => undefined) } as unknown as Backend;
    await bridged(fake, client, "testnet");
    emit({ kind: "spvStateChanged", network: "testnet", running: true });
    expect(client.getQueryState(keys.dashpayStatus("a"))?.isInvalidated).toBe(true);
    expect(client.getQueryState(keys.dashpayStatus("b"))?.isInvalidated).toBe(false);
    expect(client.getQueryState(keys.dashpayStatus("c"))?.isInvalidated).toBe(true);
    expect(client.getQueryState(keys.identities("a"))?.isInvalidated).toBe(false);
  });

  it("sync re-reads restored only while it is set: the banner goes once the engine clears RESTORED", async () => {
    const client = new QueryClient();
    client.setQueryData(keys.restored, true);
    let emit: (e: AppEvent) => void = () => undefined;
    const fake = { onEvent: async (l: (e: AppEvent) => void) => ((emit = l), () => undefined), syncStatus: () => new Promise(() => undefined) } as unknown as Backend;
    await bridged(fake, client, "testnet");
    emit({ kind: "sync", network: "testnet", status: {} as never });
    expect(client.getQueryState(keys.restored)?.isInvalidated).toBe(true);
    client.setQueryData(keys.restored, false);
    emit({ kind: "sync", network: "testnet", status: {} as never });
    expect(client.getQueryState(keys.restored)?.isInvalidated).toBe(false);
  });

  it("sync re-reads what RESTORED waits for, with no timer of its own", async () => {
    const client = new QueryClient();
    client.setQueryData(keys.restoreStatus, { waiting: ["platformPass"], historyWallets: [], clearFailed: false });
    let emit: (e: AppEvent) => void = () => undefined;
    const fake = { onEvent: async (l: (e: AppEvent) => void) => ((emit = l), () => undefined), syncStatus: () => new Promise(() => undefined) } as unknown as Backend;
    await bridged(fake, client, "testnet");
    expect(client.getQueryState(keys.restoreStatus)?.isInvalidated).toBe(false);
    emit({ kind: "sync", network: "testnet", status: {} as never });
    expect(client.getQueryState(keys.restoreStatus)?.isInvalidated).toBe(true);
    client.setQueryData(keys.restoreStatus, null);
    emit({ kind: "sync", network: "testnet", status: {} as never });
    expect(client.getQueryState(keys.restoreStatus)?.isInvalidated).toBe(false);
  });

  it("reopening a wallet shows its Platform restore hold without a sync event", async () => {
    const client = new QueryClient();
    vi.stubGlobal("sessionStorage", { getItem: () => null });
    const fixture = installFixture({ scenario: "funded" });
    const backend = new IpcBackend("fixture");
    const wallet = FIXTURE_WALLET_ID;
    const hold = { waiting: ["platformPass"] as const, historyWallets: [], clearFailed: false, platformOnly: true, platformOff: false };
    fixture.world.restoreStatus = { ...hold, waiting: [...hold.waiting] };
    const observer = new QueryObserver(client, {
      queryKey: keys.restoreStatus,
      queryFn: () => fixture.world.settings.closed.includes(wallet) ? Promise.resolve(null) : backend.restoreStatus(),
    });
    await bridged(backend, client, "testnet");
    const stop = observer.subscribe(() => undefined);
    try {
      await vi.waitFor(() => expect(observer.getCurrentResult().data).toEqual(hold));
      await backend.unloadWallet(wallet);
      await vi.waitFor(() => expect(observer.getCurrentResult().data).toBeNull());
      await backend.loadWallet(wallet);
      await vi.waitFor(() => expect(observer.getCurrentResult().data).toEqual(hold));
    } finally {
      stop();
    }
  });

  it("sync reads what RESTORED waits for again after a first read that failed", async () => {
    const client = new QueryClient();
    let reads = 0;
    const observer = new QueryObserver(client, { queryKey: keys.restoreStatus, retry: false, queryFn: () => (++reads === 1 ? Promise.reject(new Error("offline")) : Promise.resolve(null)) });
    const stop = observer.subscribe(() => undefined);
    await vi.waitFor(() => expect(observer.getCurrentResult().isError).toBe(true));
    let emit: (e: AppEvent) => void = () => undefined;
    const fake = { onEvent: async (l: (e: AppEvent) => void) => ((emit = l), () => undefined), syncStatus: () => new Promise(() => undefined) } as unknown as Backend;
    await bridged(fake, client, "testnet");
    expect(reads).toBe(1);
    emit({ kind: "sync", network: "testnet", status: {} as never });
    await vi.waitFor(() => expect(reads).toBe(2));
    stop();
  });

  // Row 74: after a network switch the page is the new network's; what a command still running
  // on the session it left reports is dropped.
  it("knows the events of another network", () => {
    expect(ofOtherNetwork({ kind: "sessionClosed", network: "testnet" }, "mainnet")).toBe(true);
    expect(ofOtherNetwork({ kind: "sessionClosed", network: "mainnet" }, "mainnet")).toBe(false);
    expect(ofOtherNetwork({ kind: "notice", network: "testnet", code: "uncleanShutdown", detail: "" } as AppEvent, "mainnet")).toBe(true);
    expect(ofOtherNetwork({ kind: "notice", network: null, code: "uncleanShutdown", detail: "" } as AppEvent, "mainnet")).toBe(false);
    expect(ofOtherNetwork({ kind: "eventsOverflowed" } as AppEvent, "mainnet")).toBe(false);
    expect(ofOtherNetwork({ kind: "rates" } as AppEvent, "mainnet")).toBe(false);
  });

  it("drops the events of another network: no report, no invalidation, no announcement", async () => {
    const client = new QueryClient();
    const mine = { ...REPORT, flowsOmitted: 2 };
    client.setQueryData(keys.lastLockReport, mine);
    client.setQueryData(keys.balance("w"), null);
    client.setQueryData(keys.wallets, []);
    let emit: (e: AppEvent) => void = () => undefined;
    const calls: string[] = [];
    const fake = {
      onEvent: async (l: (e: AppEvent) => void) => ((emit = l), () => undefined),
      txNotices: async () => (calls.push("txNotices"), []),
    } as unknown as Backend;
    await bridged(fake, client, "mainnet");
    emit({ kind: "lockProgress", network: "testnet", progress: { kind: "done", report: REPORT } });
    emit({ kind: "lockProgress", network: "testnet", progress: { kind: "draining", inFlight: 1, deadlineInMs: 500 } });
    emit({ kind: "balances", network: "testnet", walletId: "w", balances: null });
    emit({ kind: "sessionClosed", network: "testnet" });
    emit({ kind: "newTransactions", network: "testnet", walletId: "w", txids: ["t"], live: [true], count: 1, catchUp: false });
    await new Promise((r) => setTimeout(r, 0));
    expect(client.getQueryData(keys.lastLockReport)).toEqual(mine);
    expect(client.getQueryData(keys.lockDrain)).toBeUndefined();
    expect(client.getQueryState(keys.balance("w"))?.isInvalidated).toBe(false);
    expect(client.getQueryState(keys.wallets)?.isInvalidated).toBe(false);
    expect(calls).toEqual([]);
    // The window's own network still goes through.
    emit({ kind: "balances", network: "mainnet", walletId: "w", balances: null });
    expect(client.getQueryState(keys.balance("w"))?.isInvalidated).toBe(true);
  });

  it("looks up a payment the renderer received in transit only after unlock, without a toast", async () => {
    resetReceived();
    const client = new QueryClient();
    const lock = (state: LockStatus["state"]) => seedLockStatus(client, { ...LOCK, state }, lockGeneration());
    lock("locked");
    let emit: (e: AppEvent) => void = () => undefined;
    const asked: string[][] = [];
    const fake = {
      onEvent: async (l: (e: AppEvent) => void) => ((emit = l), () => undefined),
      txNotices: async (_w: string, txids: string[]) => (asked.push(txids), txids.map((txid) => ({ ...NOTICE, txid }))),
    } as unknown as Backend;
    const toasts: unknown[] = [];
    const stopToasts = onReceived((b) => toasts.push(b));
    await bridged(fake, client, "testnet");
    emit({ kind: "newTransactions", network: "testnet", walletId: "w", txids: ["a"], catchUp: false } as AppEvent);
    emit({ kind: "newTransactions", network: "testnet", walletId: "w", txids: ["a", "b"], catchUp: false } as AppEvent);
    await new Promise((r) => setTimeout(r, 0));
    expect(asked).toEqual([]);
    lock("unlockedMixingOnly");
    await new Promise((r) => setTimeout(r, 0));
    expect(asked).toEqual([["b", "a"]]);
    lock("unlocked");
    await new Promise((r) => setTimeout(r, 0));
    expect(asked).toHaveLength(1);
    expect(toasts).toEqual([]);
    emit({ kind: "newTransactions", network: "testnet", walletId: "w", txids: ["c"], catchUp: false } as AppEvent);
    await new Promise((r) => setTimeout(r, 0));
    expect(asked).toEqual([["b", "a"], ["c"]]);
    expect(toasts).toHaveLength(1);
    stopToasts();
    resetReceived();
  });

  it("pulls native payments after unlock, skips removed wallets, and follows a readiness hint during a pull", async () => {
    resetReceived();
    const client = new QueryClient();
    seedLockStatus(client, LOCK, lockGeneration());
    let emit: (event: AppEvent) => void = () => undefined;
    let finish: (rows: HeldTransaction[]) => void = () => undefined;
    const takeHeldTransactions = vi.fn()
      .mockImplementationOnce(() => new Promise<HeldTransaction[]>((resolve) => { finish = resolve; }))
      .mockResolvedValueOnce([{ walletId: "w", txid: "next" }]);
    const txNotices = vi.fn(async (_wallet: string, txids: string[]) => txids.map((txid) => ({ ...NOTICE, txid })));
    const fake = {
      onEvent: async (listen: typeof emit) => ((emit = listen), () => undefined),
      takeHeldTransactions,
      txNotices,
    } as unknown as Backend;
    const toast = vi.fn();
    const stopToasts = onReceived(toast);
    try {
      await bridged(fake, client, "testnet");
      emit({ kind: "heldTransactionsReady", network: "testnet" });
      expect(takeHeldTransactions).not.toHaveBeenCalled();
      seedLockStatus(client, { ...LOCK, state: "unlocked" }, lockGeneration());
      expect(takeHeldTransactions).toHaveBeenCalledExactlyOnceWith("testnet");
      emit({ kind: "heldTransactionsReady", network: "mainnet" });
      emit({ kind: "heldTransactionsReady", network: "testnet" });
      expect(takeHeldTransactions).toHaveBeenCalledTimes(1);
      emit({ kind: "walletRemoved", network: "testnet", walletId: "removed" });
      finish([{ walletId: "w", txid: "first" }, { walletId: "removed", txid: "discard" }]);
      await vi.waitFor(() => expect(receivedNow().map((payment) => payment.txid)).toEqual(["next", "first"]));
      expect(takeHeldTransactions).toHaveBeenCalledTimes(2);
      expect(txNotices.mock.calls).toEqual([["w", ["first"]], ["w", ["next"]]]);
      expect(toast).not.toHaveBeenCalled();
    } finally {
      stopToasts();
      resetReceived();
    }
  });

  it("refreshes the active wallet list on a wallet load signal during open", async () => {
    const client = new QueryClient();
    client.setQueryData(keys.wallets, []);
    let emit: (event: AppEvent) => void = () => undefined;
    const fake = { onEvent: async (listen: typeof emit) => ((emit = listen), () => undefined) } as unknown as Backend;
    await bridged(fake, client, "testnet");
    emit({ kind: "walletsChanged", network: "mainnet" });
    expect(client.getQueryState(keys.wallets)?.isInvalidated).toBe(false);
    emit({ kind: "walletsChanged", network: "testnet" });
    expect(client.getQueryState(keys.wallets)?.isInvalidated).toBe(true);
  });

  it("clears cached Shielded details immediately when only mixing stays unlocked", async () => {
    const client = new QueryClient();
    const key = keys.shieldedHistory("w");
    const sent = { id: "sent", kind: "sent", counterparty: "fixture recipient", contact: { username: "fixture-name" }, memo: "fixture memo", credits: "42" };
    const withdrawal = { id: "withdrawal", kind: "withdrawal", counterparty: "public output", contact: { username: "fixture-contact" }, memo: null, credits: "1000" };
    client.setQueryData(key, [sent, withdrawal]);
    let emit: (e: AppEvent) => void = () => undefined;
    const fake = {
      onEvent: async (l: (e: AppEvent) => void) => ((emit = l), () => undefined),
    } as unknown as Backend;
    await bridged(fake, client, "testnet");
    let finishRead: (rows: unknown) => void = () => undefined;
    const read = new Promise((resolve) => { finishRead = resolve; });
    const inFlight = client.fetchQuery({ queryKey: key, queryFn: () => read }).catch(() => undefined);
    emit({ kind: "vaultLockState", network: "testnet", state: "unlockedMixingOnly" });
    const generic = [{ ...sent, counterparty: null, contact: undefined, memo: null }, withdrawal];
    expect(client.getQueryData(key)).toEqual(generic);
    finishRead([sent, withdrawal]);
    await inFlight;
    expect(client.getQueryData(key)).toEqual(generic);
  });

  it("closes the gate on the lock event itself, before the status is read again, and drops the wallet's queries", async () => {
    resetReceived();
    const client = new QueryClient();
    seedLockStatus(client, { ...LOCK, state: "unlocked" }, lockGeneration());
    client.setQueryData(keys.balance("w"), "32.04698287");
    let emit: (e: AppEvent) => void = () => undefined;
    const asked: string[][] = [];
    const statusReads: unknown[] = [];
    const fake = {
      onEvent: async (l: (e: AppEvent) => void) => ((emit = l), () => undefined),
      lockStatus: () => new Promise((r) => statusReads.push(r)),
      txNotices: async (_w: string, txids: string[]) => (asked.push(txids), txids.map((txid) => ({ ...NOTICE, txid }))),
    } as unknown as Backend;
    await bridged(fake, client, "testnet");
    expect(walletGateClosed()).toBe(false);
    emit({ kind: "vaultLockState", network: "testnet", state: "locked" } as AppEvent);
    expect(walletGateClosed()).toBe(true);
    expect(client.getQueryData<LockStatus>(keys.lockStatus)?.state).toBe("locked");
    expect(client.getQueryCache().find({ queryKey: keys.balance("w") })).toBeUndefined();
    // A payment in the same interval waits for the unlock.
    emit({ kind: "newTransactions", network: "testnet", walletId: "w", txids: ["a"], catchUp: false } as AppEvent);
    await new Promise((r) => setTimeout(r, 0));
    expect(asked).toEqual([]);
    seedLockStatus(client, { ...LOCK, state: "unlocked" }, lockGeneration());
    await new Promise((r) => setTimeout(r, 0));
    expect(walletGateClosed()).toBe(false);
    expect(asked).toEqual([["a"]]);
    resetReceived();
  });

  it("ends a confirmation with the bridge", async () => {
    const client = new QueryClient();
    seedLockStatus(client, { ...LOCK, state: "unlocked" }, lockGeneration());
    let emit: (e: AppEvent) => void = () => undefined;
    let statusReads = 0;
    const fake = {
      onEvent: async (l: (e: AppEvent) => void) => ((emit = l), () => undefined),
      lockStatus: () => (statusReads++, new Promise(() => undefined)),
    } as unknown as Backend;
    const stop = await bridged(fake, client, "testnet");
    vi.useFakeTimers();
    try {
      emit({ kind: "eventsOverflowed", network: "testnet" } as AppEvent);
      expect(statusReads).toBe(1);
      expect(lockUnconfirmed()).toBe(true);
      stop();
      expect(lockUnconfirmed()).toBe(false);
      expect(vi.getTimerCount()).toBe(0);
    } finally {
      vi.useRealTimers();
    }
  });

  it("drops the payments held for a removed wallet and its governance reads, and all the payments on a network switch", async () => {
    resetReceived();
    const client = new QueryClient();
    seedLockStatus(client, LOCK, lockGeneration());
    let emit: (e: AppEvent) => void = () => undefined;
    const asked: [string, string[]][] = [];
    const fake = {
      onEvent: async (l: (e: AppEvent) => void) => ((emit = l), () => undefined),
      txNotices: async (w: string, txids: string[]) => (asked.push([w, txids]), txids.map((txid) => ({ ...NOTICE, txid }))),
    } as unknown as Backend;
    await bridged(fake, client, "testnet");
    const paid = (walletId: string, txid: string) => emit({ kind: "newTransactions", network: "testnet", walletId, txids: [txid], catchUp: false } as AppEvent);
    paid("w", "a");
    paid("v", "b");
    client.setQueryData([...keys.governanceAll, "mine", "v"], [{ name: "p" }]);
    client.setQueryData([...keys.governanceAll, "mine", "w"], [{ name: "q" }]);
    emit({ kind: "walletRemoved", network: "testnet", walletId: "v" } as AppEvent);
    expect(client.getQueryData([...keys.governanceAll, "mine", "v"])).toBeUndefined();
    expect(client.getQueryData([...keys.governanceAll, "mine", "w"])).toEqual([{ name: "q" }]);
    seedLockStatus(client, { ...LOCK, state: "unlocked" }, lockGeneration());
    await new Promise((r) => setTimeout(r, 0));
    expect(asked).toEqual([["w", ["a"]]]);
    seedLockStatus(client, LOCK, lockGeneration());
    paid("w", "c");
    emit({ kind: "sessionClosed", network: "testnet" } as AppEvent);
    seedLockStatus(client, { ...LOCK, state: "unlocked" }, lockGeneration());
    await new Promise((r) => setTimeout(r, 0));
    expect(asked).toHaveLength(1);
    resetReceived();
  });

  it("drops the bell's payments on a lock and reads them again after the unlock, a lookup that answers locked recording nothing", async () => {
    resetReceived();
    const client = new QueryClient();
    seedLockStatus(client, { ...LOCK, state: "unlocked" }, lockGeneration());
    let emit: (e: AppEvent) => void = () => undefined;
    const asked: string[][] = [];
    let slow: ((rows: TxNoticeRow[]) => void) | null = null;
    const fake = {
      onEvent: async (l: (e: AppEvent) => void) => ((emit = l), () => undefined),
      txNotices: (_w: string, txids: string[]) => {
        asked.push(txids);
        const rows = txids.map((txid) => ({ ...NOTICE, txid, address: "yPaid" }));
        return slow === null ? Promise.resolve(rows) : new Promise((r) => (slow = () => r(rows)));
      },
    } as unknown as Backend;
    const stop = await bridged(fake, client, "testnet");
    emit({ kind: "newTransactions", network: "testnet", walletId: "w", txids: ["a"], catchUp: false } as AppEvent);
    await new Promise((r) => setTimeout(r, 0));
    expect(receivedNow().map((p) => p.txid)).toEqual(["a"]);
    const lock = (state: LockStatus["state"]) => seedLockStatus(client, { ...LOCK, state }, lockGeneration());
    lock("locked");
    expect(receivedNow()).toEqual([]);
    // The unlock's lookup is slow, and the vault locks again before it answers.
    slow = () => undefined;
    lock("unlocked");
    await new Promise((r) => setTimeout(r, 0));
    expect(asked).toEqual([["a"], ["a"]]);
    lock("locked");
    (slow as unknown as () => void)();
    await new Promise((r) => setTimeout(r, 0));
    expect(receivedNow()).toEqual([]);
    slow = null;
    lock("unlocked");
    await new Promise((r) => setTimeout(r, 0));
    expect(receivedNow().map((p) => [p.txid, p.address])).toEqual([["a", "yPaid"]]);
    stop();
    resetReceived();
  });
});

// Issue #141: a payment learned live is announced while the wallet catches up; the scan's findings are not.
describe("announcing new transactions", () => {
  type NewTxs = Extract<AppEvent, { kind: "newTransactions" }>;
  const batch = (txids: string[], live: boolean[], catchUp: boolean): NewTxs => ({ kind: "newTransactions", network: "testnet", walletId: "w", txids, live, count: txids.length, catchUp });

  it("announces the live ones of a catch-up batch, and every one once caught up or near the tip", () => {
    const mixed = batch(["scanned", "mempool", "locked"], [false, true, true], true);
    expect(toAnnounce(mixed, false)).toEqual(["mempool", "locked"]);
    expect(toAnnounce(mixed, true)).toEqual(["scanned", "mempool", "locked"]);
    expect(toAnnounce({ ...mixed, catchUp: false }, false)).toEqual(["scanned", "mempool", "locked"]);
    expect(toAnnounce(batch(["scanned"], [false], true), false)).toEqual([]);
  });

  it("looks up only the live payments while catching up, and none of a restore's scanned history", async () => {
    const client = new QueryClient();
    let emit: (e: AppEvent) => void = () => undefined;
    const asked: string[][] = [];
    const fake = {
      onEvent: async (l: (e: AppEvent) => void) => ((emit = l), () => undefined),
      txNotices: async (_: string, txids: string[]) => (asked.push(txids), []),
    } as unknown as Backend;
    await bridged(fake, client, "testnet");
    const history = Array.from({ length: 256 }, (_, i) => `old${i}`);
    emit(batch(history, history.map(() => false), true));
    emit(batch(["old", "paid"], [false, true], true));
    await new Promise((r) => setTimeout(r, 0));
    expect(asked).toEqual([["paid"]]);
  });

  it("holds only the live payments of a catch-up batch that arrives while locked, and looks them up at the unlock", async () => {
    resetReceived();
    const client = new QueryClient();
    seedLockStatus(client, LOCK, lockGeneration());
    let emit: (e: AppEvent) => void = () => undefined;
    const asked: string[][] = [];
    const fake = {
      onEvent: async (l: (e: AppEvent) => void) => ((emit = l), () => undefined),
      txNotices: async (_: string, txids: string[]) => (asked.push(txids), txids.map((txid) => ({ ...NOTICE, txid }))),
    } as unknown as Backend;
    await bridged(fake, client, "testnet");
    expect(walletGateClosed()).toBe(true);
    emit(batch(["scanned", "paid"], [false, true], true));
    await new Promise((r) => setTimeout(r, 0));
    expect(asked).toEqual([]);
    seedLockStatus(client, { ...LOCK, state: "unlocked" }, lockGeneration());
    await new Promise((r) => setTimeout(r, 0));
    expect(asked).toEqual([["paid"]]);
    expect(receivedNow().map((p) => p.txid)).toEqual(["paid"]);
    resetReceived();
  });
});

// A payment that arrives around a lock is shown once: in the bell after the unlock, or at once when the wallet stayed open.
describe("a payment while the app locks", () => {
  const REFUSED = { code: "vault.locked", message: "", data: { kind: "lockGate" } };
  const soon = () => new Promise((r) => setTimeout(r, 5));

  /** The page over an engine whose vault locks when `engine.locked` is set, and whose lock call answers by hand. */
  const page = async () => {
    resetReceived();
    const client = new QueryClient();
    seedLockStatus(client, { ...LOCK, state: "unlocked" }, lockGeneration());
    const engine: { locked: boolean; emit: (e: AppEvent) => void; asked: string[]; notices: number; reads: number; status: () => Promise<LockStatus>; answer: () => void; fail: () => void; encrypt: () => Promise<LockStatus>; restart: () => Promise<null>; lookup: (txid: string) => Promise<void> } = {
      locked: false,
      emit: () => undefined,
      asked: [],
      notices: 0,
      reads: 0,
      status: async () => ({ ...LOCK, state: engine.locked ? "locked" : "unlocked" }),
      answer: () => undefined,
      fail: () => undefined,
      encrypt: () => new Promise(() => undefined),
      restart: async () => null,
      lookup: async () => undefined,
    };
    const backend = guardWhileLocked({
      onEvent: async (l: (e: AppEvent) => void) => ((engine.emit = l), () => undefined),
      lockStatus: () => (engine.reads++, engine.status()),
      lock: () => new Promise((settle, fail) => ((engine.answer = () => settle(REPORT)), (engine.fail = () => fail({ code: "internal", message: "", data: null })))),
      encryptVault: () => engine.encrypt(),
      restartToUpdate: () => engine.restart(),
      recentNotices: async () => (engine.notices++, []),
      txNotices: async (_w: string, txids: string[]) => {
        engine.asked.push(...txids);
        if (engine.locked) throw REFUSED;
        await engine.lookup(txids[0]);
        return txids.map((txid) => ({ ...NOTICE, txid }));
      },
    } as unknown as Backend);
    const toasts: string[] = [];
    const stopToasts = onReceived((batch) => toasts.push(...batch.map((p) => p.txid)));
    bridges.push(stopToasts);
    await bridged(backend, client, "testnet");
    let balanceReads = 0;
    const balance = new QueryObserver(client, { queryKey: keys.balance("w"), queryFn: async () => ++balanceReads, retry: false });
    bridges.push(balance.subscribe(() => undefined));
    await soon();
    const event = (e: object) => engine.emit({ network: "testnet", walletId: "w", ...e } as AppEvent);
    return {
      engine,
      backend,
      client,
      event,
      toasts,
      bell: () => receivedNow().map((p) => p.txid),
      balanceReads: () => balanceReads,
      lock: () => void backend.lock().catch(() => undefined),
      /** The lock fails, and the page knows. */
      fails: async () => {
        engine.fail();
        await vi.waitFor(() => expect(lockAsked()).toBe(false), { interval: 1 });
        await soon();
      },
      paid: (...txids: string[]) => event({ kind: "newTransactions", txids, catchUp: false }),
      moved: () => (event({ kind: "balances", balances: null }), event({ kind: "historyChanged", txids: [] })),
      locks: () => ((engine.locked = true), event({ kind: "vaultLockState", state: "locked" })),
      unlock: () => ((engine.locked = false), seedLockStatus(client, { ...LOCK, state: "unlocked" }, lockGeneration())),
    };
  };
  afterEach(() => {
    vi.useRealTimers();
    resetReceived();
  });

  it("is in the bell once after the unlock, whether it came before, during or right after a lock asked for here", async () => {
    const p = await page();
    p.paid("before");
    await soon();
    expect(p.toasts).toEqual(["before"]);
    const reads = p.balanceReads();
    p.lock();
    expect(lockAsked()).toBe(true);
    p.paid("asked");
    p.engine.locked = true;
    p.paid("during");
    p.moved();
    await soon();
    expect(p.engine.asked).toEqual(["before"]);
    expect(p.balanceReads()).toBe(reads);
    p.locks();
    expect(lockAsked()).toBe(false);
    p.paid("after");
    p.moved();
    p.engine.answer();
    await soon();
    expect(p.bell()).toEqual([]);
    expect(p.engine.asked).toEqual(["before"]);
    expect(p.client.getQueryData(keys.balance("w"))).toBeUndefined();
    p.unlock();
    await soon();
    expect(p.bell()).toEqual(["after", "during", "asked", "before"]);
    expect(p.toasts).toEqual(["before"]);
  });

  it("is in the bell once after the unlock, whether it came before, during or right after the app locked by itself", async () => {
    const p = await page();
    p.paid("before");
    await soon();
    p.engine.locked = true;
    p.paid("during");
    await soon();
    expect(p.engine.asked).toEqual(["before", "during"]);
    p.locks();
    p.paid("after");
    p.moved();
    await soon();
    expect(p.bell()).toEqual([]);
    expect(p.client.getQueryData(keys.balance("w"))).toBeUndefined();
    p.unlock();
    await soon();
    expect(p.bell()).toEqual(["after", "during", "before"]);
    expect(p.toasts).toEqual(["before"]);
  });

  it("is in the bell after the unlock when the lock came while it was looked up", async () => {
    const p = await page();
    p.paid("a");
    p.locks();
    await soon();
    expect(p.bell()).toEqual([]);
    p.unlock();
    await soon();
    expect(p.bell()).toEqual(["a"]);
    expect(p.toasts).toEqual([]);
  });

  it("is announced once when the lock fails, and what changed meanwhile is read again", async () => {
    const p = await page();
    p.paid("before");
    await soon();
    const reads = p.balanceReads();
    p.lock();
    p.paid("a");
    p.paid("a", "b");
    p.moved();
    await soon();
    expect(p.bell()).toEqual(["before"]);
    await p.fails();
    expect(lockAsked()).toBe(false);
    expect(p.bell()).toEqual(["b", "a", "before"]);
    expect([...p.toasts].sort()).toEqual(["a", "b", "before"]);
    expect(p.balanceReads()).toBe(reads + 1);
    expect(p.engine.reads).toBe(0);
  });

  it("a lock that fails reads the notices again, and a first read still out does not count", async () => {
    const p = await page();
    const answers: ((v: string) => void)[] = [];
    const observer = new QueryObserver(p.client, { queryKey: keys.payoutUnlocks("w"), queryFn: () => new Promise<string>((r) => answers.push(r)), retry: false });
    bridges.push(observer.subscribe(() => undefined));
    await soon();
    const notices = p.engine.notices;
    p.lock();
    p.moved();
    await p.fails();
    expect(p.engine.notices).toBe(notices + 1);
    expect(answers).toHaveLength(2);
    answers[0]("before");
    answers[1]("after");
    await soon();
    expect(p.client.getQueryData(keys.payoutUnlocks("w"))).toBe("after");
  });

  it("a lock that fails reads the list of stuck top-ups anew when one ended during its first read", async () => {
    const p = await page();
    const answers: ((v: string) => void)[] = [];
    const queryKey = profileKeys.stuckTopUps("w");
    const observer = new QueryObserver(p.client, { queryKey, queryFn: () => new Promise<string>((r) => answers.push(r)), retry: false });
    bridges.push(observer.subscribe(() => undefined));
    await soon();
    expect(answers).toHaveLength(1);
    p.lock();
    p.event({ kind: "leaseChanged", lease: { flow: "topUp" } });
    await p.fails();
    answers[0]("still running");
    await soon();
    expect(answers).toHaveLength(2);
    answers[1]("ended");
    await soon();
    expect(p.client.getQueryData(queryKey)).toBe("ended");
  });

  it("the receiving address is read again when a payment comes in while the app locks, and stays for the lock screen", async () => {
    const p = await page();
    let address = "paid";
    const observer = new QueryObserver(p.client, { queryKey: keys.receiveAddress("w"), queryFn: async () => address, staleTime: Infinity, retry: false });
    bridges.push(observer.subscribe(() => undefined));
    await soon();
    expect(p.client.getQueryData(keys.receiveAddress("w"))).toBe("paid");
    p.lock();
    address = "next";
    p.moved();
    p.locks();
    await soon();
    expect(walletGateClosed()).toBe(true);
    expect(p.client.getQueryData(keys.receiveAddress("w"))).toBe("next");
  });

  it("with two locks asked for, one that fails says nothing while the other is under way", async () => {
    const p = await page();
    p.lock();
    const fail = p.engine.fail;
    p.lock();
    p.paid("a");
    fail();
    await soon();
    expect(lockAsked()).toBe(true);
    expect(p.engine.asked).toEqual([]);
    p.locks();
    await soon();
    p.unlock();
    await soon();
    expect(p.bell()).toEqual(["a"]);
    expect(p.toasts).toEqual([]);
  });

  it("events lost while a lock is asked for: the payment waits for the lock's own end", async () => {
    const p = await page();
    p.lock();
    p.paid("a");
    p.event({ kind: "eventsOverflowed" });
    await soon();
    expect(walletGateClosed()).toBe(false);
    expect(p.engine.asked).toEqual([]);
    p.paid("b");
    await p.fails();
    expect(p.bell()).toEqual(["b", "a"]);
    expect([...p.toasts].sort()).toEqual(["a", "b"]);
  });

  it("drops the payments of a wallet removed and of a session closed while a lock is asked for", async () => {
    const p = await page();
    p.lock();
    p.paid("a");
    p.event({ kind: "walletRemoved" });
    await p.fails();
    expect(p.engine.asked).toEqual([]);
    p.lock();
    p.paid("b");
    p.event({ kind: "sessionClosed" });
    await p.fails();
    expect(p.engine.asked).toEqual([]);
  });

  it("is in the bell once when its lookup is refused as locked and the wallet then reads open", async () => {
    const p = await page();
    p.engine.locked = true;
    p.engine.status = async () => ({ ...LOCK, state: "unlocked" });
    p.paid("a");
    await Promise.resolve();
    p.engine.locked = false;
    await soon();
    expect(walletGateClosed()).toBe(false);
    expect(p.engine.asked).toEqual(["a", "a"]);
    expect(p.bell()).toEqual(["a"]);
  });

  it("reads no status for a lock without an answer once the bridge has gone", async () => {
    const p = await page();
    vi.useFakeTimers();
    p.lock();
    bridges.splice(0).forEach((stop) => stop());
    await vi.advanceTimersByTimeAsync(LOCK_ANSWER_MS + 20);
    expect(p.engine.reads).toBe(0);
    expect(lockAsked()).toBe(false);
  });

  it("a lock the engine reports counts while the status still can't be read", async () => {
    const p = await page();
    vi.useFakeTimers();
    p.engine.status = async () => Promise.reject(new Error("unreadable"));
    p.lock();
    p.paid("a");
    await vi.advanceTimersByTimeAsync(LOCK_ANSWER_MS + 20);
    p.locks();
    p.engine.status = async () => ({ ...LOCK, state: "unlocked" });
    p.engine.locked = false;
    await vi.advanceTimersByTimeAsync(5_000);
    expect(p.bell()).toEqual(["a"]);
    expect(p.toasts).toEqual([]);
  });

  it("without an answer in time the status is read: open says it once, and a later answer changes nothing", async () => {
    const p = await page();
    const reads = p.balanceReads();
    vi.useFakeTimers();
    p.lock();
    p.paid("a");
    await vi.advanceTimersByTimeAsync(LOCK_ANSWER_MS - 1);
    expect(p.engine.reads).toBe(0);
    expect(p.engine.asked).toEqual([]);
    await vi.advanceTimersByTimeAsync(20);
    expect(p.engine.reads).toBe(1);
    expect(walletGateClosed()).toBe(false);
    expect(p.bell()).toEqual(["a"]);
    expect(p.toasts).toEqual(["a"]);
    // The gate dropped the wallet's reads, so a page on screen reads them again.
    const after = p.balanceReads();
    expect(after).toBeGreaterThanOrEqual(reads);
    p.engine.answer();
    await vi.advanceTimersByTimeAsync(LOCK_ANSWER_MS);
    expect(p.engine.reads).toBe(1);
    expect(p.balanceReads()).toBe(after);
    expect(p.bell()).toEqual(["a"]);
    expect(p.toasts).toEqual(["a"]);
  });

  it("without an answer in time and the status locked, nothing is shown until the unlock", async () => {
    const p = await page();
    vi.useFakeTimers();
    p.lock();
    p.paid("a");
    p.engine.locked = true;
    await vi.advanceTimersByTimeAsync(LOCK_ANSWER_MS + 20);
    expect(walletGateClosed()).toBe(true);
    expect(lockUnconfirmed()).toBe(false);
    expect(p.engine.asked).toEqual([]);
    p.unlock();
    await vi.advanceTimersByTimeAsync(20);
    expect(p.bell()).toEqual(["a"]);
    expect(p.toasts).toEqual([]);
  });

  it("are in the bell newest first when a lock fails, across wallets and however slowly each is looked up", async () => {
    const p = await page();
    const answers: (() => void)[] = [];
    p.engine.lookup = () => new Promise<void>((done) => answers.push(done));
    p.lock();
    p.paid("a");
    p.event({ kind: "newTransactions", walletId: "v", txids: ["b"], catchUp: false });
    p.paid("c", "d");
    await p.fails();
    expect(p.engine.asked).toEqual(["a"]);
    for (let i = 0; i < 3; i++) {
      answers[i]();
      await soon();
    }
    expect(p.bell()).toEqual(["d", "c", "b", "a"]);
    expect([...p.toasts].sort()).toEqual(["a", "b", "c", "d"]);
  });

  it("keep that order when a new one comes in, or the app locks, partway through", async () => {
    for (const how of ["new", "locks", "asks"] as const) {
      const p = await page();
      const answers: (() => void)[] = [];
      p.engine.lookup = () => new Promise<void>((done) => answers.push(done));
      p.lock();
      p.paid("a");
      p.event({ kind: "newTransactions", walletId: "v", txids: ["b"], catchUp: false });
      p.paid("c");
      await p.fails();
      answers[0]();
      await soon();
      expect(p.bell()).toEqual(["a"]);
      if (how === "asks") p.lock();
      if (how === "locks") p.locks();
      p.paid("d");
      p.engine.lookup = async () => undefined;
      answers[1]();
      await soon();
      if (how === "asks") p.locks();
      if (how !== "new") p.unlock();
      await soon();
      expect(p.bell(), how).toEqual(["d", "c", "b", "a"]);
      bridges.splice(0).forEach((stop) => stop());
      resetWalletGate();
    }
  });

  it("come after the bell's own when a lock has no answer and the wallet is open, however slowly those are read again", async () => {
    const p = await page();
    p.paid("before");
    await soon();
    const answers: (() => void)[] = [];
    p.engine.lookup = () => new Promise<void>((done) => answers.push(done));
    vi.useFakeTimers();
    p.lock();
    p.paid("a");
    p.paid("b");
    await vi.advanceTimersByTimeAsync(LOCK_ANSWER_MS + 20);
    expect(walletGateClosed()).toBe(false);
    p.engine.lookup = async () => undefined;
    expect(p.engine.asked).toEqual(["before", "before"]);
    answers[0]();
    await vi.advanceTimersByTimeAsync(20);
    expect(p.bell()).toEqual(["b", "a", "before"]);
    expect([...p.toasts].sort()).toEqual(["a", "b", "before"]);
  });

  it("stay newer than the bell's own when the app closes only to read its state, whether that says locked or open", async () => {
    for (const [why, state] of [["no answer", "locked"], ["no answer", "unlocked"], ["lost events", "locked"], ["lost events", "unlocked"]] as const) {
      const p = await page();
      p.paid("before");
      await soon();
      vi.useFakeTimers();
      let read: (status: LockStatus) => void = () => undefined;
      p.engine.status = () => new Promise((done) => (read = done));
      p.lock();
      p.paid("a");
      if (why === "lost events") p.event({ kind: "eventsOverflowed" });
      else await vi.advanceTimersByTimeAsync(LOCK_ANSWER_MS);
      expect(walletGateClosed()).toBe(true);
      p.paid("b");
      p.engine.locked = state === "locked";
      read({ ...LOCK, state });
      await vi.advanceTimersByTimeAsync(20);
      expect(walletGateClosed()).toBe(state === "locked");
      if (state === "locked") {
        p.paid("c");
        p.unlock();
      } else {
        if (why === "lost events") p.engine.fail();
        await vi.advanceTimersByTimeAsync(20);
        p.paid("c");
      }
      await vi.advanceTimersByTimeAsync(20);
      expect(p.bell(), `${why}, ${state}`).toEqual(["c", "b", "a", "before"]);
      expect([...p.toasts].sort(), `${why}, ${state}`).toEqual(state === "locked" ? ["before"] : ["a", "b", "before", "c"]);
      vi.useRealTimers();
      bridges.splice(0).forEach((stop) => stop());
      resetWalletGate();
    }
  });

  it("stay newer than the bell's own when the app locks after a failed lock, partway through them", async () => {
    const p = await page();
    p.paid("before");
    await soon();
    const answers: (() => void)[] = [];
    p.engine.lookup = () => new Promise<void>((done) => answers.push(done));
    p.lock();
    p.paid("a");
    p.event({ kind: "newTransactions", walletId: "v", txids: ["b"], catchUp: false });
    p.paid("c");
    await p.fails();
    answers[0]();
    await soon();
    expect(p.bell()).toEqual(["a", "before"]);
    p.engine.lookup = async () => undefined;
    p.locks();
    p.paid("d");
    p.unlock();
    await soon();
    expect(p.bell()).toEqual(["d", "c", "b", "a", "before"]);
    expect(p.toasts).toEqual(["before", "a"]);
  });

  it("one that is never answered holds up none of the others, after a failed lock or an unlock", async () => {
    for (const how of ["fails", "locks"] as const) {
      const p = await page();
      vi.useFakeTimers();
      p.engine.lookup = (txid) => (txid === "a" ? new Promise(() => undefined) : Promise.resolve());
      p.lock();
      p.paid("a");
      p.event({ kind: "newTransactions", walletId: "v", txids: ["b"], catchUp: false });
      if (how === "fails") p.engine.fail();
      else {
        p.locks();
        p.unlock();
      }
      await vi.advanceTimersByTimeAsync(20);
      if (how === "fails") p.paid("c");
      await vi.advanceTimersByTimeAsync(LOOKUP_TIMEOUT_MS);
      if (how === "locks") p.paid("c");
      await vi.advanceTimersByTimeAsync(20);
      expect(p.bell(), how).toEqual(["c", "b"]);
      expect(p.toasts, how).toEqual(how === "fails" ? ["b", "c"] : ["c"]);
      // The next failed lock announces as ever.
      p.lock();
      p.paid("d");
      p.engine.fail();
      await vi.advanceTimersByTimeAsync(20);
      expect(p.bell(), how).toEqual(["d", "c", "b"]);
      expect(p.toasts.at(-1), how).toBe("d");
      vi.useRealTimers();
      bridges.splice(0).forEach((stop) => stop());
      resetWalletGate();
    }
  });

  it.each(["first", "last"])("keeps live payments above the unlock backlog when the live lookup answers %s", async (when) => {
    const p = await page();
    const answers = new Map<string, () => void>();
    p.engine.lookup = (txid) => new Promise<void>((done) => answers.set(txid, done));
    p.locks();
    p.paid("a");
    p.event({ kind: "newTransactions", walletId: "v", txids: ["b"], catchUp: false });
    p.unlock();
    await soon();
    p.paid("c");
    for (const txid of when === "first" ? ["c", "a", "b"] : ["a", "b", "c"]) {
      answers.get(txid)!();
      await soon();
    }
    expect(p.bell()).toEqual(["c", "b", "a"]);
    expect(p.toasts).toEqual(["c"]);
  });

  it("keeps the bell newest first when three failed-lock lookups finish in reverse order", async () => {
    const p = await page();
    vi.useFakeTimers();
    const answers: (() => void)[] = [];
    p.engine.lookup = () => new Promise<void>((done) => answers.push(done));
    p.lock();
    p.paid("a", "b");
    p.event({ kind: "newTransactions", walletId: "v", txids: ["c"], catchUp: false });
    p.paid("d", "e");
    p.engine.fail();
    await vi.advanceTimersByTimeAsync(2 * LOOKUP_TIMEOUT_MS + 20);
    expect(p.engine.asked).toEqual(["b", "a", "c", "e", "d"]);
    for (const answer of answers.reverse()) {
      answer();
      await vi.advanceTimersByTimeAsync(1);
    }
    expect(p.bell()).toEqual(["e", "d", "c", "b", "a"]);
    expect(p.toasts).toEqual(["e", "d", "c", "b", "a"]);
  });

  it("one that is answered late is announced all the same, or in the bell after the unlock when the app locked meanwhile", async () => {
    for (const how of ["open", "locked"] as const) {
      const p = await page();
      vi.useFakeTimers();
      let answer = () => undefined as void;
      p.engine.lookup = (txid) => (txid === "a" ? new Promise<void>((done) => (answer = done)) : Promise.resolve());
      p.lock();
      p.paid("a");
      p.event({ kind: "newTransactions", walletId: "v", txids: ["b"], catchUp: false });
      p.engine.fail();
      await vi.advanceTimersByTimeAsync(LOOKUP_TIMEOUT_MS + 20);
      expect(p.bell(), how).toEqual(["b"]);
      p.engine.lookup = async () => undefined;
      if (how === "locked") p.locks();
      answer();
      await vi.advanceTimersByTimeAsync(20);
      if (how === "locked") {
        expect(p.bell()).toEqual([]);
        p.unlock();
        await vi.advanceTimersByTimeAsync(20);
      }
      expect(p.bell(), how).toEqual(how === "open" ? ["b", "a"] : ["a", "b"]);
      expect(p.toasts, how).toEqual(how === "open" ? ["b", "a"] : ["b"]);
      vi.useRealTimers();
      bridges.splice(0).forEach((stop) => stop());
      resetWalletGate();
    }
  });

  it("keep their order when the engine refuses one while the next lock is under way", async () => {
    const p = await page();
    let refuse = () => undefined as void;
    p.engine.lookup = () => new Promise<void>((_, fail) => (refuse = () => fail(REFUSED)));
    p.lock();
    p.paid("a");
    p.paid("b");
    await p.fails();
    p.lock();
    p.paid("c");
    p.engine.locked = true;
    p.engine.lookup = async () => undefined;
    refuse();
    await soon();
    p.locks();
    p.unlock();
    await soon();
    expect(p.bell()).toEqual(["c", "b", "a"]);
    expect(p.toasts).toEqual([]);
  });

  it("go with their wallet when it is removed while they are looked up", async () => {
    const p = await page();
    const answers: (() => void)[] = [];
    p.engine.lookup = () => new Promise<void>((done) => answers.push(done));
    p.lock();
    p.paid("a");
    p.event({ kind: "newTransactions", walletId: "v", txids: ["b"], catchUp: false });
    p.paid("c");
    await p.fails();
    p.event({ kind: "walletRemoved", walletId: "v" });
    answers[0]();
    await soon();
    answers[1]();
    await soon();
    expect(p.engine.asked).toEqual(["a", "c"]);
    expect(p.bell()).toEqual(["c", "a"]);
  });

  it("wait for the unlock when the app locks while they are looked up after a failed lock, and go with the session", async () => {
    for (const how of ["locks", "asks", "closes"] as const) {
      const p = await page();
      const answers: (() => void)[] = [];
      p.engine.lookup = () => new Promise<void>((done) => answers.push(done));
      p.lock();
      p.paid("a");
      p.event({ kind: "newTransactions", walletId: "v", txids: ["b"], catchUp: false });
      p.paid("c");
      await p.fails();
      if (how === "locks") p.locks();
      if (how === "asks") p.lock();
      if (how === "closes") p.event({ kind: "sessionClosed" });
      answers[0]();
      await soon();
      expect(p.engine.asked).toEqual(["a"]);
      p.engine.lookup = async () => undefined;
      if (how === "asks") p.locks();
      if (how !== "closes") p.unlock();
      await soon();
      expect(p.bell(), how).toEqual(how === "closes" ? [] : ["c", "b", "a"]);
      expect(p.toasts, how).toEqual(how === "asks" ? ["a"] : []);
      bridges.splice(0).forEach((stop) => stop());
      resetWalletGate();
    }
  });

  it("are announced when a restart was asked for and the app stays open, with an answer or without one", async () => {
    for (const how of ["refused", "answered", "silent"] as const) {
      const p = await page();
      vi.useFakeTimers();
      p.engine.restart = how === "refused" ? async () => Promise.reject(new Error("busy")) : how === "answered" ? async () => null : () => new Promise(() => undefined);
      void p.backend.restartToUpdate().catch(() => undefined);
      p.paid("a");
      p.paid("b");
      await vi.advanceTimersByTimeAsync(LOCK_ANSWER_MS + 20);
      expect([lockAsked(), walletGateClosed()], how).toEqual([false, false]);
      expect(p.bell(), how).toEqual(["b", "a"]);
      expect([...p.toasts].sort(), how).toEqual(["a", "b"]);
      vi.useRealTimers();
      bridges.splice(0).forEach((stop) => stop());
      resetWalletGate();
    }
  });

  it("a first passphrase that fails after 15 seconds closes nothing meanwhile; one that never answers ends as a lock without an answer", async () => {
    const p = await page();
    vi.useFakeTimers();
    let fail: () => void = () => undefined;
    const said: string[] = [];
    const set = () => void p.backend.encryptVault("new", "grant").catch(() => said.push("failed"));
    p.engine.encrypt = () => new Promise((_, no) => (fail = () => no({ code: "vault.change_unclear", message: "", data: null })));
    set();
    p.paid("a");
    await vi.advanceTimersByTimeAsync(15_000);
    expect(walletGateClosed()).toBe(false);
    expect(p.engine.reads).toBe(0);
    expect(p.toasts).toEqual([]);
    fail();
    await vi.advanceTimersByTimeAsync(20);
    expect(said).toEqual(["failed"]);
    expect(walletGateClosed()).toBe(false);
    expect(p.engine.reads).toBe(0);
    expect(p.toasts).toEqual(["a"]);
    set();
    p.paid("b");
    await vi.advanceTimersByTimeAsync(ENCRYPT_ANSWER_MS + 20);
    expect(p.engine.reads).toBe(1);
    expect(lockAsked()).toBe(false);
    expect(walletGateClosed()).toBe(false);
    expect(p.bell()).toEqual(["b", "a"]);
    expect(p.toasts).toEqual(["a", "b"]);
  });

  it.each([
    ["fails", () => Promise.reject(new Error("unreadable"))],
    ["never answers", () => new Promise<LockStatus>(() => undefined)],
  ])("without an answer in time and a status read that %s, it stays locked and asks again until one says it is open", async (_, unread) => {
    const p = await page();
    vi.useFakeTimers();
    p.engine.status = unread;
    p.lock();
    p.paid("a");
    await vi.advanceTimersByTimeAsync(LOCK_ANSWER_MS + 20);
    expect(p.engine.reads).toBe(1);
    expect(walletGateClosed()).toBe(true);
    p.paid("b");
    await vi.advanceTimersByTimeAsync(120_000);
    expect(walletGateClosed()).toBe(true);
    expect(p.engine.asked).toEqual([]);
    const reads = p.engine.reads;
    expect(reads).toBeGreaterThan(3);
    p.engine.status = async () => ({ ...LOCK, state: "unlocked" });
    await vi.advanceTimersByTimeAsync(CONFIRM_DEADLINE_MS + CONFIRM_RETRY_MAX_MS);
    expect(p.engine.reads).toBe(reads + 1);
    expect(walletGateClosed()).toBe(false);
    expect(p.bell()).toEqual(["b", "a"]);
    expect([...p.toasts].sort()).toEqual(["a", "b"]);
  });
});
