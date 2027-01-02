// Tools ▸ Repair, by parity ID (the Swift `ToolsViewModelTests`, ported), and the stuck funding
// Repair (E0-04 C9).

import { afterEach, describe, expect, it, vi } from "vitest";
import type { NetworkInfo } from "../api/generated/types";
import { resetWalletGate } from "../api/lockGate";
import { answerPending, pendingDownload, pendingHolds } from "../app/downloadAnswer";
import { device } from "../app/device";
import type { FeePolicy, IdentitySummary, RegistrationQuote, RegistrationStatus, RescanStart, RescanStatus, StuckShieldFunding, StuckTopUpFunding } from "../api/generated/types";
import { feedSync, shownSync } from "../api/syncDisplay";
import { syncPercent } from "../format/sync";
import { caughtUp } from "../fixture/wallet";
import { DEFAULT_PREFS, ui } from "../app/ui";
import { appError, summary, WALLET_A } from "../onboarding/testWorld";
import { fakeVault } from "./testApi";
import { GrantModel } from "./grant";
import { isFund, RepairModel, repairErrorText, RepairText, shieldBlockedText, stuckFundingText } from "./repair";

const reg = (draft: string, waiting: RegistrationStatus["waiting"]): RegistrationStatus => ({
  draft,
  phase: "fundingSent",
  label: "alice",
  temporaryLabel: null,
  identity: null,
  txid: null,
  waiting,
  holdsKey: false,
  running: false,
  fundsCommitted: true,
  contestEndsAt: null,
  failure: null,
  nameFailure: null,
  profileFailure: null,
  invitation: null,
  fromPlatform: false,
  fromShielded: false,
  createdAt: 0,
  updatedAt: 0,
});

const QUOTE: RegistrationQuote = {
  contested: false,
  lockDuffs: 3_000_000,
  feeDuffs: 2_260,
  totalDuffs: 3_002_260,
  remainingCredits: "1000000000",
  writesCredits: "1000000000",
  availableDuffs: 10e8,
  tooManyCoins: false,
  grant: { maxDuffs: 3_002_261, maxCredits: "2000000000" },
  readiness: null,
  platform: null,
};

function setup(lock = {}) {
  const calls: string[] = [];
  const vault = fakeVault(lock);
  let progress: RescanStatus | null = null;
  const api = {
    rescan: vi.fn(async (from: RescanStart) => {
      calls.push(`rescan ${from.kind}`);
      progress = { fromHeight: 0, currentHeight: 250, targetHeight: 1000, startedAt: 0, upgradeWallets: [] };
      return null;
    }),
    rescanProgress: vi.fn(async () => progress),
    cancelRescan: vi.fn(async () => {
      progress = null;
      return true;
    }),
    resetChainData: vi.fn(async () => (calls.push("reset"), null)),
    setBirthHeight: vi.fn(async (_: string, height: number) => {
      if (height > 1_200_000) throw appError("height_out_of_range");
      calls.push(`birth ${height}`);
      return null;
    }),
    dropUnconfirmed: vi.fn(async () => 2),
    listWallets: vi.fn(async () => [summary(WALLET_A, "Savings"), summary("b2".repeat(32), "Spending")]),
    registrations: vi.fn(async () => [reg("r1", "fundingUnknown"), reg("r2", "instantSend")]),
    resolveStuckFunding: vi.fn(async (walletId: string, step: string, grant: string) => {
      calls.push(`resolve ${walletId.slice(0, 2)} ${step} ${grant}`);
      return { txid: "ab".repeat(32) };
    }),
    feePolicy: vi.fn(async () => ({ maxTxFee: 10_000_000 }) as FeePolicy),
    registrationQuote: vi.fn(async () => QUOTE),
    finishAssetLocks: vi.fn(async (walletId: string, grant: string) => {
      calls.push(`finish ${walletId.slice(0, 2)} ${grant}`);
      return { resumed: 2, completed: 1, stillPending: 1, alreadyUsed: 0, byKind: [], unread: [] };
    }),
    creditsStuckTopUpFundings: vi.fn(async (): Promise<StuckTopUpFunding[]> => []),
    stuckShieldFundings: vi.fn(async (): Promise<StuckShieldFunding[]> => []),
    identities: vi.fn(async () => [{ identity: "alice-id", index: 0, mainName: "alice" } as IdentitySummary]),
  };
  const grants = new GrantModel(vault.api);
  return { model: new RepairModel(api, grants, WALLET_A), api, calls, vault, grants };
}

afterEach(() => void vi.restoreAllMocks());

describe("Repair (QT-117, QT-148, IOS-034, IOS-113)", () => {
  it("QT117_rescanWithProgressAndCancel", async () => {
    const { model, calls } = setup();
    await model.rescan({ kind: "genesis" });
    expect(calls).toEqual(["rescan genesis"]);
    expect(model.progressText).toBe("Rescanning… 250 / 1000");
    expect(model.progressFraction).toBe(0.25);
    await model.cancelRescan();
    expect(model.rescanning).toBe(false);
  });

  it("resets the displayed sync percentage once when a rescan starts", async () => {
    const { model, api } = setup();
    const reading = (height: number) => ({
      ...caughtUp(),
      caughtUp: false,
      phases: [{ phase: "filterHeaders" as const, currentHeight: height, targetHeight: 100, done: false }],
    });
    feedSync(api, reading(80));
    api.rescan.mockRejectedValueOnce(appError("rescan_in_progress"));
    await model.rescan({ kind: "genesis" });
    feedSync(api, reading(60));
    expect(syncPercent(shownSync(api)!)).toBe(80);
    await model.rescan({ kind: "genesis" });
    feedSync(api, reading(20));
    expect(syncPercent(shownSync(api)!)).toBe(20);
    await model.refresh();
    feedSync(api, reading(10));
    expect(syncPercent(shownSync(api)!)).toBe(20);
  });

  it("QT117_rescanWhileRescanningSaysWalletIsRescanning", async () => {
    const { model, api } = setup();
    api.rescan.mockRejectedValueOnce(appError("rescan_in_progress"));
    await model.rescan({ kind: "walletBirth" });
    expect(model.state).toEqual({ kind: "failed", text: "Rescan unavailable: Wallet is currently rescanning. Abort existing rescan or wait." });
  });

  it("says Remove Unconfirmed refused while the wallet catches up after a fork can be tried once it has", async () => {
    const { model, api } = setup();
    api.dropUnconfirmed.mockRejectedValueOnce(appError("rescan_in_progress"));
    model.ask("dropUnconfirmed");
    await model.confirm();
    expect(model.state).toEqual({
      kind: "failed",
      text: "The wallet is catching up. Try again once it's done.",
    });
  });

  it("keeps Rescan's own text when a rescan is refused while one runs", () => {
    expect(repairErrorText(appError("rescan_in_progress"))).toBe("Rescan unavailable: Wallet is currently rescanning. Abort existing rescan or wait.");
    expect(repairErrorText(appError("rescan_in_progress"), "resetChainData")).toBe("Rescan unavailable: Wallet is currently rescanning. Abort existing rescan or wait.");
  });

  it("QT148_resetChainDataAsksFirst", async () => {
    const { model, calls } = setup();
    model.ask("resetChainData");
    expect(model.state).toEqual({ kind: "confirming", what: "resetChainData" });
    model.dismiss();
    expect(calls).toEqual([]);
    model.ask("resetChainData");
    await model.confirm();
    expect(calls).toEqual(["reset"]);
    expect(model.state).toEqual({ kind: "done", text: RepairText.resetDone });
  });

  it("QT148_aFailedResetReportsTheEngineCode", async () => {
    const { model, api } = setup();
    api.resetChainData.mockRejectedValueOnce(appError("spv_running"));
    model.ask("resetChainData");
    await model.confirm();
    expect(model.state).toEqual({ kind: "failed", text: "Stop syncing first." });
  });

  it("a reset while mixing is refused as a network switch is", async () => {
    const { model, api } = setup();
    api.resetChainData.mockRejectedValueOnce(
      appError("app.network_busy", { kind: "networkBusy", flows: [], stalled: false, mixing: true, broadcast: false, draining: false }),
    );
    model.ask("resetChainData");
    await model.confirm();
    expect(model.state).toEqual({ kind: "failed", text: "CoinJoin is mixing. Stop mixing first, then try again." });
  });

  it("a reset while a signed round's inputs are held says to wait", async () => {
    const { model, api } = setup();
    api.resetChainData.mockRejectedValueOnce(appError("coinjoin.inputs_held"));
    model.ask("resetChainData");
    await model.confirm();
    expect(model.state).toEqual({
      kind: "failed",
      text: "A mixing round is still settling. Try again in up to an hour.",
    });
  });

  it("a phone's answer goes with the reset and with an earlier start; a closed question changes nothing", async () => {
    const { api, grants } = setup();
    resetWalletGate(false);
    vi.spyOn(device, "info", "get").mockReturnValue({ ...device.info, mobile: true });
    vi.spyOn(device, "metered").mockResolvedValue(true);
    const asks = { ...api, activeNetwork: async () => ({ kind: "mainnet" }) as NetworkInfo, answerWifi: vi.fn(), listWallets: async () => [{ walletId: WALLET_A, birthHeight: 2_000_000 }], now: () => new Date("2026-12-21T00:00:00Z") };
    const model = new RepairModel(asks as never, grants, WALLET_A);
    const answered = async (run: Promise<void>, answer: "now" | "wait" | null) => {
      await vi.waitFor(() => expect(pendingDownload()).not.toBeNull());
      answerPending(answer);
      await run;
    };
    model.ask("resetChainData");
    await answered(model.confirm(), null);
    expect([model.state, api.resetChainData.mock.calls]).toEqual([{ kind: "idle" }, []]);
    model.ask("resetChainData");
    await answered(model.confirm(), "wait");
    expect(api.resetChainData).toHaveBeenLastCalledWith("wait");
    await answered(model.setBirthHeight("1000"), "now");
    expect(api.setBirthHeight).toHaveBeenLastCalledWith(WALLET_A, 1000, "downloadNow");
    await model.setBirthHeight("2000001");
    expect(api.setBirthHeight, "a later start downloads nothing").toHaveBeenLastCalledWith(WALLET_A, 2_000_001, null);

    // A rescan of what is stored downloads nothing.
    const rescans = async (m: RepairModel, from: Parameters<RepairModel["rescan"]>[0]) => {
      await m.rescan(from);
      expect(api.rescan).toHaveBeenLastCalledWith(from, null);
      await m.cancelRescan();
    };
    await rescans(model, { kind: "walletBirth" });
    await rescans(model, { kind: "height", height: 2_000_000 });
    // One from before that begins the filters anew: all up to the tip, however little is missing.
    const asksFor = async (m: RepairModel, from: Parameters<RepairModel["rescan"]>[0], answer: "now" | "wait" | null) => {
      const run = m.rescan(from);
      await vi.waitFor(() => expect(pendingDownload()).not.toBeNull());
      const bytes = pendingDownload()!;
      expect(pendingHolds()).toBe(true);
      answerPending(answer);
      await run;
      return Math.round(bytes / 1e6);
    };
    api.rescan.mockClear();
    expect(await asksFor(model, { kind: "genesis" }, null)).toBe(1_763);
    expect(api.rescan).not.toHaveBeenCalled();
    expect(await asksFor(model, { kind: "height", height: 1_900_000 }, "wait")).toBe(471);
    expect(api.rescan).toHaveBeenLastCalledWith({ kind: "height", height: 1_900_000 }, "wait");
    await model.cancelRescan();
    // Kept filters stay: only what is missing.
    const keeps = new RepairModel({ ...asks, uiSettings: async () => ({ retainBlockFilters: true }) } as never, grants, WALLET_A);
    await rescans(keeps, { kind: "height", height: 1_900_000 });
    expect(await asksFor(keeps, { kind: "genesis" }, null)).toBe(1_360);
    // A wallet older than the stored chain: its own start is before that. One whose start isn't known says nothing.
    const wallets = async () => [{ walletId: WALLET_A, birthHeight: 2_000_000 }, { walletId: "b2".repeat(32), birthHeight: null }];
    const gap = new RepairModel({ ...asks, listWallets: wallets, historyGap: async () => ({ startHeight: 2_300_000, walletIds: [WALLET_A] }) } as never, grants, WALLET_A);
    expect(await asksFor(gap, { kind: "walletBirth" }, "now")).toBe(403);
    expect(api.rescan).toHaveBeenLastCalledWith({ kind: "walletBirth" }, "downloadNow");
    // Where the stored chain begins can't be said: asked, for the most it may be.
    for (const listWallets of [async () => Promise.reject(new Error("no")), async () => [{ walletId: WALLET_A, birthHeight: null }]]) {
      const unknown = new RepairModel({ ...asks, listWallets } as never, grants, WALLET_A);
      expect(await asksFor(unknown, { kind: "walletBirth" }, null)).toBe(1_763);
      expect(await asksFor(unknown, { kind: "height", height: 1_900_000 }, null)).toBe(471);
    }
  });

  it("a reset says the sync waits where a phone's download waits for Wi-Fi", async () => {
    const { api, grants } = setup();
    const syncWait = async () => ({ number: 3, waits: true, paused: false, waitsLater: false });
    const model = new RepairModel({ ...api, syncWait }, grants, WALLET_A);
    model.ask("resetChainData");
    await model.confirm();
    expect(model.state).toEqual({ kind: "done", text: "The chain data was deleted. It syncs again on Wi-Fi." });
  });

  it("QT117_rescanFromATypedHeightNeedsAWholeNumber", async () => {
    const { model, api } = setup();
    await model.rescanFrom("12.5");
    expect(model.state).toEqual({ kind: "failed", text: RepairText.birthHeightInvalid });
    expect(api.rescan).not.toHaveBeenCalled();
    await model.rescanFrom(" 900000 ");
    expect(api.rescan).toHaveBeenCalledExactlyOnceWith({ kind: "height", height: 900_000 }, null);
  });

  it("IOS034_dropUnconfirmedCountsAndSchedulesRescan", async () => {
    const { model, api } = setup();
    model.ask("dropUnconfirmed");
    await model.confirm();
    expect(model.state).toEqual({ kind: "done", text: "2 transactions were removed; a rescan was scheduled." });
    expect(api.dropUnconfirmed).toHaveBeenCalledExactlyOnceWith(WALLET_A);
    expect(RepairText.dropped(1)).toBe("1 transaction was removed; a rescan was scheduled.");
    expect(RepairText.dropUnconfirmedQuestion).toBe(
      "Abandon unconfirmed transactions that aren't locked yet, and rescan? Locked transactions, and those they or a pending Platform transfer depend on, are kept. A masternode registration or key change it abandons ends. An abandoned payment may still confirm: before paying again, make sure it can't, or you could pay twice.",
    );
  });

  it("a Remove Unconfirmed refused while a saved transaction doesn't read says what to do (#611)", async () => {
    const { model, api } = setup();
    api.dropUnconfirmed.mockRejectedValueOnce(appError("tx_action_refused", { kind: "txAction", refusal: "recordUnreadable", walletId: WALLET_A }, "engine text"));
    model.ask("dropUnconfirmed");
    await model.confirm();
    expect(model.state).toEqual({
      kind: "failed",
      text: "DashPay Desktop can't read one of the transaction records in Savings, so Abandon and Remove unconfirmed transactions are unavailable in every wallet until it's fixed. To fix it, you'll remove Savings and restore it from its recovery phrase. First make sure you have that phrase and your own copies of any masternode keys or shared-masternode standbys you added, because the phrase doesn't restore them. Then, in Settings ▸ Wallet, remove Savings and restore it with Add wallet and its phrase. Its coins come back once it syncs. Wait until it has finished syncing before you use Abandon or Remove unconfirmed transactions in any wallet.",
    });
  });

  it("IOS113_birthHeightAboveTipIsRefused", async () => {
    const { model, calls } = setup();
    await model.setBirthHeight("abc");
    expect(model.state).toEqual({ kind: "failed", text: RepairText.birthHeightInvalid });
    await model.setBirthHeight("-1");
    expect(model.state).toEqual({ kind: "failed", text: RepairText.birthHeightInvalid });
    await model.setBirthHeight("2000000");
    expect(model.state).toEqual({ kind: "failed", text: "The height is above the current chain tip." });
    await model.setBirthHeight(" 900000 ");
    expect(model.state).toEqual({ kind: "done", text: RepairText.birthHeightSaved(900_000) });
    expect(calls).toEqual(["birth 900000"]);
  });
});

describe("Stuck funding (E0-04 C9, U-05 D12)", () => {
  it("a failed registrations read is said, not hidden", async () => {
    const { model, api } = setup();
    api.registrations.mockRejectedValueOnce(appError("platform.unavailable"));
    await model.refresh();
    expect(model.stuck).toEqual([]);
    expect(model.stuckUnreadable).toBe(true);
    await model.refresh();
    expect(model.stuckUnreadable).toBe(false);
  });

  it("lists only registrations whose funding is unknown", async () => {
    const { model } = setup();
    await model.refresh();
    expect(model.stuck.map((r) => r.draft)).toEqual(["r1"]);
  });

  it("sends all coins to yourself under a fee-capped spend grant", async () => {
    const { model, calls, vault } = setup({ encrypted: false });
    await model.refresh();
    await model.resolveStuck(model.stuck[0]);
    expect(vault.calls.authorize[0]).toMatchObject({ purpose: { kind: "spend", maxDuffs: 10_000_000 }, walletId: WALLET_A });
    expect(calls).toEqual([`resolve a1 registration/r1/funding grant-1`]);
    expect(model.state).toMatchObject({ kind: "done" });
  });

  it("an orphan funding step (its row gone) is resolved by the step registrations names (Sol r1 P1)", async () => {
    const { model, api, calls } = setup({ encrypted: false });
    // registration.rs reports an orphan with the step itself as its draft and no label.
    api.registrations.mockResolvedValueOnce([{ ...reg("registration/7/funding", "fundingUnknown"), phase: "keysPrepared", label: "" }]);
    await model.refresh();
    expect(model.stuck.map((r) => r.draft)).toEqual(["registration/7/funding"]);
    await model.resolveStuck(model.stuck[0]);
    expect(calls).toEqual([`resolve a1 registration/7/funding grant-1`]);
    expect(model.state).toMatchObject({ kind: "done" });
  });

  it("a refusal names why, and the unspent grant is revoked", async () => {
    const { model, api, vault } = setup({ encrypted: false });
    api.resolveStuckFunding.mockRejectedValueOnce(appError("stuck_funding", { kind: "stuckFunding", refusal: { kind: "callRunning" }, retryLater: true }));
    await model.resolveStuck(reg("r1", "fundingUnknown"));
    expect(model.state).toEqual({ kind: "failed", text: "The funding is still being sent. Try again later." });
    expect(vault.calls.revoked).toEqual(["grant-1"]);
    expect(stuckFundingText({ kind: "spendUnsettled", txid: "ab" }, true)).toBe(
      "Transaction ab, which this transfer depends on, isn't final on the network yet. Try again once it is.",
    );
    expect(stuckFundingText({ kind: "lockInputsSpent", txid: "cd" }, false)).toBe("These coins were already spent. If the payment (cd) went through, use Finish transfers.");
    expect(stuckFundingText({ kind: "lockCoinsUncounted", txid: "cd" }, true)).toBe("The wallet doesn't count one or more of these coins yet. Restart DashPay Desktop, then try again.");
    expect(stuckFundingText({ kind: "spendAbandonable", txid: "ab" }, true)).toBe(
      "Transaction ab, which this transfer depends on, isn't confirmed yet. Try again once it is. If it never confirms, abandon it in Activity.",
    );
    expect(shieldBlockedText({ reason: "spendAbandonable", retryLater: true })).toBe(
      "Repair can't send these coins back yet: An earlier payment from this wallet isn't confirmed yet. If it never confirms, abandon it in Activity. Check again later.",
    );
    expect(shieldBlockedText({ reason: "coinsUncounted", retryLater: true })).toBe(
      "Repair can't send these coins back yet: The wallet doesn't count one or more of them yet. Restart DashPay Desktop so that it does. Check again later.",
    );
    expect(stuckFundingText({ kind: "lockAbandoned", txid: "cd" }, true)).toBe(
      "DashPay Desktop abandoned the payment for this transfer, so it no longer counts it or sends it again. Its coins come back once DashPay Desktop has checked that they haven't been spent elsewhere. Then try again. If the payment had already reached the network, it can still confirm. If it does, nothing is sent back, and you can finish the transfer from Tools ▸ Repair ▸ Finish transfers.",
    );
  });

  it("IOS113_C9: Resolve asks first; Cancel sends nothing, OK sends", async () => {
    const { model, calls } = setup({ encrypted: false });
    await model.refresh();
    model.ask("resolveStuck", model.stuck[0]);
    expect(model.state).toMatchObject({ kind: "confirming", what: "resolveStuck" });
    model.dismiss();
    expect(calls).toEqual([]);
    model.ask("resolveStuck", model.stuck[0]);
    await model.confirm();
    expect(calls).toEqual([`resolve a1 registration/r1/funding grant-1`]);
    expect(model.state).toMatchObject({ kind: "done" });
  });

  describe("while one runs", () => {
    const step = "registration/r1/funding";
    const running = { kind: "working", step, text: "Sending…" };
    const sent = { kind: "done", text: RepairText.resolved("ab".repeat(32)) };
    /** r1's Repair, pressed on an open page and not answered yet. */
    async function pressed() {
      const all = setup({ encrypted: false });
      let answer!: (e?: unknown) => void;
      all.api.resolveStuckFunding.mockImplementationOnce(() => new Promise((ok, no) => (answer = (e) => (e ? no(e) : ok({ txid: "ab".repeat(32) })))));
      const leave = all.model.open();
      await all.model.refresh();
      const over = all.model.resolveStuck(all.model.stuck[0]);
      await vi.waitFor(() => expect(all.api.resolveStuckFunding).toHaveBeenCalledOnce());
      const page = (wallet = WALLET_A, network = "") => new RepairModel(all.api, all.grants, wallet, undefined, network);
      return { ...all, answer: async (e?: unknown) => (answer(e), await over), leave, page };
    }

    it("names the step and what it does, and keeps its row", async () => {
      const { model, api, answer } = await pressed();
      expect(model.state).toEqual(running);
      api.registrations.mockResolvedValue([]);
      await model.refresh();
      expect(model.stuck.map((r) => r.draft)).toEqual(["r1"]);
      await answer();
      expect(model.state).toEqual(sent);
      expect(model.stuck).toEqual([]);
    });

    it("a stop says that it stops", async () => {
      const { model, api } = setup({ encrypted: false });
      api.resolveStuckFunding.mockImplementationOnce(async () => {
        expect(model.state).toEqual({ kind: "working", step: "shield/0/funding", text: "Stopping…" });
        return { txid: "ab".repeat(32) };
      });
      await model.resolveStuck({ step: "shield/0/funding", state: "maybeSent", repair: null, blocked: { reason: "ownLockUnconfirmed", retryLater: true } });
      expect(api.resolveStuckFunding).toHaveBeenCalledOnce();
    });

    it("the page that is opened again goes on with it and says what came of it", async () => {
      const { model, api, leave, page, answer } = await pressed();
      leave();
      const back = page();
      back.open();
      expect(back.state).toEqual(running);
      expect(back.busy).toBe(true);
      await back.resolveStuck(model.stuck[0]);
      expect(api.resolveStuckFunding).toHaveBeenCalledOnce();
      await answer();
      expect(back.state).toEqual(sent);
      expect(model.state).toEqual(running);
      const later = page();
      later.open();
      expect(later.state).toEqual({ kind: "idle" });
    });

    it("an answer nobody saw waits for the page, and is said once", async () => {
      const { leave, page, answer } = await pressed();
      leave();
      await answer(appError("no_peers"));
      const back = page();
      const seen = vi.fn();
      const close = back.open(seen);
      await vi.waitFor(() => expect(back.state).toEqual({ kind: "failed", text: repairErrorText(appError("no_peers")) }));
      expect(seen).toHaveBeenCalledOnce();
      close();
      expect(back.state).toEqual({ kind: "idle" });
      back.open(seen);
      expect([back.state, seen.mock.calls.length]).toEqual([{ kind: "idle" }, 1]);
      const later = page();
      later.open();
      expect(later.state).toEqual({ kind: "idle" });
    });

    it("a page left as the approval came still gets the answer later", async () => {
      const { model, api, grants } = setup({ encrypted: false });
      const leave = model.open();
      vi.spyOn(grants, "withGrant").mockImplementationOnce(async (_purpose, _wallet, run) => {
        leave();
        return { value: await run({ id: "grant-1" } as never) };
      });
      await model.resolveStuck(reg("r1", "fundingUnknown"));
      const back = new RepairModel(api, grants, WALLET_A);
      back.open();
      await vi.waitFor(() => expect(back.state).toEqual(sent));
    });

    it("another wallet, and the same one on another network, hear nothing of it", async () => {
      const { leave, page, answer } = await pressed();
      leave();
      const others = [page("b2".repeat(32)), page(WALLET_A, "mainnet")];
      others.forEach((m) => m.open());
      expect(others.map((m) => m.state)).toEqual([{ kind: "idle" }, { kind: "idle" }]);
      await answer();
      others.forEach((m) => m.open());
      expect(others.map((m) => m.state)).toEqual([{ kind: "idle" }, { kind: "idle" }]);
      const own = page();
      own.open();
      await vi.waitFor(() => expect(own.state).toEqual(sent));
    });

    it("an answer isn't said once its payment has gone on: its row says how it stands", async () => {
      const { api, leave, page, answer } = await pressed();
      leave();
      await answer(appError("no_peers"));
      api.registrations.mockResolvedValue([reg("r1", "instantSend")]);
      const back = page();
      const seen = vi.fn();
      back.open(seen);
      await vi.waitFor(() => expect(api.stuckShieldFundings).toHaveBeenCalledTimes(2));
      const later = page();
      later.open(seen);
      await new Promise((done) => setTimeout(done, 20));
      expect([back.state, later.state]).toEqual([{ kind: "idle" }, { kind: "idle" }]);
      expect(seen).not.toHaveBeenCalled();
    });

    it.each([
      ["while its coins are checked", { repair: null, blocked: { reason: "coinsChecked", retryLater: true } }, true],
      ["not once they can go back", { repair: { mixed: false, inputs: 1, totalDuffs: 100_000, feeDuffs: 340 }, blocked: null }, false],
      ["not once the payment went through", null, false],
    ] as const)("a stop nobody saw is said %s", async (_when, now, said) => {
      const { model, api, grants } = setup({ encrypted: false });
      const shield = "shield/0/funding";
      const leave = model.open();
      api.resolveStuckFunding.mockImplementationOnce(async () => {
        leave();
        throw appError("stuck_funding", { kind: "stuckFunding", refusal: { kind: "lockAbandoned", txid: "cd" }, retryLater: true });
      });
      await model.resolveStuck({ step: shield, state: "maybeSent", repair: null, blocked: { reason: "ownLockUnconfirmed", retryLater: true } });
      api.stuckShieldFundings.mockResolvedValue(now ? [{ step: shield, state: "maybeSent", ...now }] : []);
      const back = new RepairModel(api, grants, WALLET_A);
      const seen = vi.fn();
      back.open(seen);
      await vi.waitFor(() => expect(api.stuckShieldFundings).toHaveBeenCalled());
      await new Promise((done) => setTimeout(done, 20));
      expect(back.state).toEqual(said ? { kind: "done", text: RepairText.stopped(false), stopped: true } : { kind: "idle" });
      expect(seen).toHaveBeenCalledTimes(said ? 1 : 0);
    });

    it.each([
      ["says what came of it meanwhile", "fundingUnknown", { kind: "failed", text: repairErrorText(appError("no_peers")) }],
      ["is free where its payment has gone on", "instantSend", { kind: "idle" }],
    ] as const)("the same page, opened again, %s", async (_what, waiting, state) => {
      const { model, api, leave, answer } = await pressed();
      leave();
      await answer(appError("no_peers"));
      expect(model.state).toEqual(running);
      api.registrations.mockResolvedValue([reg("r1", waiting)]);
      model.open();
      await vi.waitFor(() => expect(model.state).toEqual(state));
      expect(model.busy).toBe(false);
    });

    /** An open page that still reads the stuck payments to say an answer nobody saw. */
    async function reading() {
      const all = await pressed();
      all.leave();
      await all.answer();
      let read!: () => void;
      all.api.registrations.mockImplementationOnce(() => new Promise((ok) => (read = () => ok([]))));
      const back = all.page();
      const seen = vi.fn();
      const close = back.open(seen);
      return { ...all, back, close, seen, read: async () => (read(), await new Promise((done) => setTimeout(done, 20))) };
    }

    it("an answer closes no question that was opened meanwhile, and is said after it", async () => {
      const { back, seen, read } = await reading();
      back.ask("resetChainData");
      await read();
      expect(back.state).toMatchObject({ kind: "confirming", what: "resetChainData" });
      expect(seen).not.toHaveBeenCalled();
      back.dismiss();
      await vi.waitFor(() => expect(back.state).toEqual(sent));
      expect(seen).toHaveBeenCalledOnce();
    });

    it("an answer leaves a reset running that was started meanwhile, and is said at the next opening", async () => {
      const { api, back, close, seen, read } = await reading();
      let reset!: () => void;
      api.resetChainData.mockImplementationOnce(() => new Promise((ok) => (reset = () => ok(null))));
      back.ask("resetChainData");
      const over = back.confirm();
      await vi.waitFor(() => expect(api.resetChainData).toHaveBeenCalledOnce());
      await read();
      expect([back.state, back.busy]).toEqual([{ kind: "working" }, true]);
      reset();
      await over;
      expect(back.state).toEqual({ kind: "done", text: RepairText.resetDone });
      expect(seen).not.toHaveBeenCalled();
      close();
      back.open(seen);
      await vi.waitFor(() => expect(back.state).toEqual(sent));
      expect(seen).toHaveBeenCalledOnce();
    });

    it.each([
      ["isn't said where its own list shows it went on, though another list can't be read", false],
      ["is said where its own list can't be read either", true],
    ])("a stop nobody saw %s", async (_what, unread) => {
      const { model, api, grants } = setup({ encrypted: false });
      const leave = model.open();
      api.resolveStuckFunding.mockImplementationOnce(async () => {
        leave();
        throw appError("stuck_funding", { kind: "stuckFunding", refusal: { kind: "lockAbandoned", txid: "cd" }, retryLater: true });
      });
      await model.resolveStuck({ step: "shield/0/funding", state: "maybeSent", repair: null, blocked: { reason: "ownLockUnconfirmed", retryLater: true } });
      api.registrations.mockRejectedValue(appError("platform.unavailable"));
      if (unread) api.stuckShieldFundings.mockRejectedValue(appError("platform.unavailable"));
      const back = new RepairModel(api, grants, WALLET_A);
      back.open();
      await vi.waitFor(() => expect(api.stuckShieldFundings).toHaveBeenCalled());
      await new Promise((done) => setTimeout(done, 20));
      expect(back.state.kind).toBe(unread ? "done" : "idle");
    });

    it("a page closed again before it could say the answer leaves it for the next", async () => {
      const { leave, page, answer } = await pressed();
      leave();
      await answer();
      page().open()();
      const back = page();
      back.open();
      await vi.waitFor(() => expect(back.state).toEqual(sent));
    });
  });

  it("DP110_D16: lists a stuck top-up by its identity's name, asks with the top-up's copy and resolves its step", async () => {
    const { model, api, calls } = setup({ encrypted: false });
    const step = "topup/0-1/funding";
    api.creditsStuckTopUpFundings.mockResolvedValue([{ step, identityIndex: 0, identity: "alice-id", state: "maybeSent", workedOn: null, running: false }]);
    await model.refresh();
    expect(model.stuckTopUps.map((t) => [t.funding.step, RepairText.topUp(t.name)])).toEqual([[step, "A top-up of @alice's DashPay balance"]]);
    ui.set({ prefs: { ...DEFAULT_PREFS, language: "ar-XB" } });
    try {
      expect(RepairText.topUp("alice")).toContain("\u2068@alice\u2069");
    } finally {
      ui.set({ prefs: DEFAULT_PREFS });
    }
    model.ask("resolveStuck", model.stuckTopUps[0].funding);
    expect(model.state).toMatchObject({ kind: "confirming", what: "resolveStuck", target: { step } });
    api.creditsStuckTopUpFundings.mockResolvedValue([]);
    await model.confirm();
    expect(calls).toEqual([`resolve a1 ${step} grant-1`]);
    expect(model.state).toEqual({ kind: "done", text: RepairText.resolvedTopUp("ab".repeat(32)) });
    expect(model.stuckTopUps).toEqual([]);
  });

  it("a top-up that is still being prepared is none to repair", async () => {
    const { model, api } = setup();
    const step = { step: "topup/0-1/funding", identityIndex: 0, identity: "alice-id", state: "maybeSent" as const, workedOn: null, running: true };
    api.creditsStuckTopUpFundings.mockResolvedValue([step]);
    await model.refresh();
    expect(model.stuckTopUps).toEqual([]);
    api.creditsStuckTopUpFundings.mockResolvedValue([{ ...step, running: false }]);
    await model.refresh();
    expect(model.stuckTopUps.map((t) => t.funding.step)).toEqual([step.step]);
  });

  it("DP110_D16: a failed stuck top-up read lists none, says so, and leaves the registrations", async () => {
    const { model, api } = setup();
    api.creditsStuckTopUpFundings.mockRejectedValueOnce(appError("platform.unavailable"));
    await model.refresh();
    expect([model.stuckTopUps, model.stuckTopUpsUnreadable]).toEqual([[], true]);
    expect(model.stuck.map((r) => r.draft)).toEqual(["r1"]);
    expect(api.identities).not.toHaveBeenCalled();
    await model.refresh();
    expect(model.stuckTopUpsUnreadable).toBe(false);
  });

  it("lists a stuck move into Shielded with Repair's price, asks with its fee and pays at most that fee", async () => {
    const { model, api, calls, vault } = setup({ encrypted: false });
    const step = "shield/0/funding";
    const stuck: StuckShieldFunding = { step, state: "maybeSent", repair: { mixed: true, inputs: 2, totalDuffs: 110_001_100, feeDuffs: 340 }, blocked: null };
    api.stuckShieldFundings.mockResolvedValue([stuck]);
    await model.refresh();
    expect(model.stuckShields).toEqual([stuck]);
    model.ask("resolveStuck", model.stuckShields[0]);
    expect(model.state).toMatchObject({ kind: "confirming", what: "resolveStuck", target: { step } });
    expect(calls).toEqual([]);
    api.stuckShieldFundings.mockResolvedValue([]);
    await model.confirm();
    expect(vault.calls.authorize[0]).toMatchObject({ purpose: { kind: "spend", maxDuffs: 340 }, walletId: WALLET_A });
    expect(api.feePolicy).not.toHaveBeenCalled();
    expect(calls).toEqual([`resolve a1 ${step} grant-1`]);
    expect(model.state).toEqual({ kind: "done", text: RepairText.resolvedShield("ab".repeat(32)) });
    expect(model.stuckShields).toEqual([]);
  });

  it("settles a stuck move to Platform as a move into Shielded, and names nothing of Shielded", async () => {
    const { model, api, calls, vault } = setup({ encrypted: false });
    const step = "paddr/0/funding";
    const stuck: StuckShieldFunding = { step, state: "maybeSent", repair: { mixed: false, inputs: 2, totalDuffs: 110_001_100, feeDuffs: 340 }, blocked: null };
    api.stuckShieldFundings.mockResolvedValue([stuck]);
    await model.refresh();
    expect(model.stuckShields.map(isFund)).toEqual([true]);
    model.ask("resolveStuck", model.stuckShields[0]);
    api.stuckShieldFundings.mockResolvedValue([]);
    await model.confirm();
    expect(vault.calls.authorize[0]).toMatchObject({ purpose: { kind: "spend", maxDuffs: 340 }, walletId: WALLET_A });
    expect(calls).toEqual([`resolve a1 ${step} grant-1`]);
    expect(model.state).toEqual({ kind: "done", text: `The coins were sent back to your wallet (transaction ${"ab".repeat(32)}).` });
  });

  it("a stuck move Repair refuses now is listed with why, and is never asked", async () => {
    const { model, api, calls } = setup({ encrypted: false });
    const blocked = { reason: "spendUnsettled", retryLater: true } as const;
    api.stuckShieldFundings.mockResolvedValue([{ step: "shield/1/funding", state: "maybeSent", repair: null, blocked }]);
    await model.refresh();
    expect(model.stuckShields).toHaveLength(1);
    model.ask("resolveStuck", model.stuckShields[0]);
    expect(model.state).toEqual({ kind: "idle" });
    await model.resolveStuck(model.stuckShields[0]);
    expect(calls).toEqual([]);
    expect(shieldBlockedText(blocked)).toBe(
      "Repair can't send these coins back yet: An earlier payment from this wallet is not confirmed yet. Check again later.",
    );
  });

  it("a stuck move whose own payment is in no block is stopped, with nothing paid", async () => {
    const { model, api, vault, calls } = setup({ encrypted: false });
    const step = "paddr/0/funding";
    const blocked = { reason: "ownLockUnconfirmed", retryLater: true } as const;
    api.stuckShieldFundings.mockResolvedValue([{ step, state: "maybeSent", repair: null, blocked }]);
    await model.refresh();
    model.ask("resolveStuck", model.stuckShields[0]);
    expect(model.state).toMatchObject({ kind: "confirming", what: "resolveStuck" });
    const refused = (kind: string) => ({ code: "stuck_funding", message: "", retryable: false, data: { kind: "stuckFunding", refusal: { kind, txid: "ab".repeat(32) }, retryLater: true } });
    api.resolveStuckFunding.mockRejectedValueOnce(refused("lockAbandoned"));
    await model.confirm();
    // Less than any fee: should the coins be back already, no payment fits it.
    expect(vault.calls.authorize[0]).toMatchObject({ purpose: { kind: "spend", maxDuffs: 1 } });
    expect(model.state.kind).toBe("done");
    expect(model.state).toMatchObject({ text: expect.stringContaining("Its coins come back once") });
    expect(model.state).toMatchObject({ text: expect.stringContaining("Finish transfers.") });

    // A payment to someone is not one Finish transfers finishes.
    api.resolveStuckFunding.mockRejectedValueOnce(refused("lockAbandoned"));
    await model.resolveStuck({ step: "shield/pay-ab/funding", state: "maybeSent", repair: null, blocked });
    expect(model.state).toMatchObject({ kind: "done", text: expect.stringContaining("Even if it does, the recipient isn't paid until you finish it: on Home, open Shielded and choose Resume.") });
    expect(model.state).not.toMatchObject({ text: expect.stringContaining("Finish transfers") });
    // Refused so where no stop was asked, it is a refusal as before.
    api.resolveStuckFunding.mockRejectedValueOnce(refused("lockAbandoned"));
    await model.resolveStuck({ step: "topup/0-0/funding", identityIndex: 0, identity: null, state: "maybeSent", workedOn: null, running: false });
    expect(model.state.kind).toBe("failed");

    api.resolveStuckFunding.mockRejectedValueOnce(refused("spendUnsettled"));
    await model.resolveStuck(model.stuckShields[0]);
    expect(model.state.kind).toBe("failed");
    expect(calls).toEqual([]);
  });

  it("a stuck move Repair can never settle says so, and that moves into Shielded stay paused", () => {
    const text = shieldBlockedText({ reason: "noKnownLock", retryLater: false });
    expect(text).toBe(
      "Repair can't send these coins back: No payment of this move is known, so nothing shows which coins to send back. New moves into Shielded stay paused while this move is open.",
    );
    expect(text).not.toMatch(/\byet\b|registration/);
  });

  it("where this build cannot send from Shielded, a sent-back or unsettleable move names no move into Shielded again", async () => {
    expect(shieldBlockedText({ reason: "noKnownLock", retryLater: false }, true)).toBe(
      "Repair can't send these coins back: No payment of this move is known, so nothing shows which coins to send back.",
    );
    const retry = { reason: "spendUnsettled", retryLater: true } as const;
    expect(shieldBlockedText(retry, true)).toBe(shieldBlockedText(retry));
    expect(RepairText.resolvedShield("ab".repeat(32), true)).toBe(`The coins were sent back to your wallet (transaction ${"ab".repeat(32)}).`);
    expect(RepairText.stuckShieldsHint(true)).toBe(
      "These moves' payments may not have reached the network. Repair settles each by paying yourself; you confirm the coins and fee first.",
    );
    expect(RepairText.stuckShieldsHint()).toBe(
      "These moves' payments may not have reached the network, so no new move into Shielded can start. Repair settles each by paying yourself; you confirm the coins and fee first.",
    );
    expect(RepairText.shieldRepair(true, 2, "1.1 DASH", "0.0000034 DASH", true)).toBe(
      "Repair sends the move's 2 mixed coins (1.1 DASH) back to your wallet's main balance, at a network fee of 0.0000034 DASH.",
    );
    expect(RepairText.shieldRepair(false, 1, "1.1 DASH", "0.0000034 DASH", true)).toBe(
      "Repair sends one coin (1.1 DASH) back to your wallet, at a network fee of 0.0000034 DASH.",
    );
    for (const [mixed, n] of [[true, 1], [true, 2], [false, 1], [false, 2]] as const) {
      const on = RepairText.shieldRepair(mixed, n, "1.1 DASH", "0.0000034 DASH");
      expect(on).toMatch(/ You can move Dash into Shielded again once that payment is confirmed\.$/);
      expect(RepairText.shieldRepair(mixed, n, "1.1 DASH", "0.0000034 DASH", true)).toBe(on.replace(" You can move Dash into Shielded again once that payment is confirmed.", ""));
    }

    const { api, vault } = setup({ encrypted: false });
    let spendsOff = false;
    const model = new RepairModel(api, new GrantModel(vault.api), WALLET_A, () => spendsOff);
    const stuck: StuckShieldFunding = { step: "shield/0/funding", state: "maybeSent", repair: { mixed: true, inputs: 2, totalDuffs: 110_001_100, feeDuffs: 340 }, blocked: null };
    api.stuckShieldFundings.mockResolvedValue([stuck]);
    await model.refresh();
    model.ask("resolveStuck", model.stuckShields[0]);
    api.stuckShieldFundings.mockResolvedValue([]);
    spendsOff = true;
    await model.confirm();
    expect(model.state).toEqual({ kind: "done", text: RepairText.resolvedShield("ab".repeat(32), true) });
  });

  it("a failed read of the stuck moves into Shielded is said, not hidden", async () => {
    const { model, api } = setup();
    api.stuckShieldFundings.mockRejectedValueOnce(appError("platform.unavailable"));
    await model.refresh();
    expect([model.stuckShields, model.stuckShieldsUnreadable]).toEqual([[], true]);
    await model.refresh();
    expect(model.stuckShieldsUnreadable).toBe(false);
  });

  it("names a stuck move and what Repair does about it", () => {
    expect(RepairText.shield(true)).toBe("A move of mixed coins into Shielded may have been sent");
    expect(RepairText.shield(false)).toBe("A move into Shielded may have been sent");
    expect(RepairText.shieldRepair(true, 2, "1.1 DASH", "0.0000034 DASH")).toBe(
      "Repair sends the move's 2 mixed coins (1.1 DASH) back to your wallet's main balance, at a network fee of 0.0000034 DASH. You can move Dash into Shielded again once that payment is confirmed.",
    );
    expect(RepairText.resolveStuckShieldQuestion(true, 1, "1 DASH", "0.000002 DASH")).toBe(
      "Send the move's mixed coin (1 DASH) back to your wallet's main balance? You pay a network fee of 0.000002 DASH. Whether the move's payment reached the network is settled either way.",
    );
  });

  it("a stuck shield from the main balance says how many coins Repair sends back", () => {
    expect(RepairText.shieldRepair(false, 4, "2 DASH", "0.000006 DASH")).toBe(
      "Repair sends 4 coins (2 DASH) back to your wallet, at a network fee of 0.000006 DASH. You can move Dash into Shielded again once that payment is confirmed.",
    );
    expect(RepairText.resolveStuckShieldQuestion(false, 4, "2 DASH", "0.000006 DASH")).toBe(
      "Send 4 coins (2 DASH) back to your wallet? You pay a network fee of 0.000006 DASH. Whether the move's payment reached the network is settled either way.",
    );
    expect(RepairText.shieldRepair(false, 1, "1 DASH", "0.000002 DASH")).toMatch(/^Repair sends one coin \(1 DASH\)/);
  });

  it("a cancelled passphrase sends nothing", async () => {
    const { model, grants, calls } = setup({ encrypted: true });
    const running = model.resolveStuck(reg("r1", "fundingUnknown"));
    await vi.waitFor(() => expect(grants.pending).not.toBeNull());
    expect(model.busy).toBe(true);
    grants.cancel();
    await running;
    expect(calls).toEqual([]);
    expect(model.state).toEqual({ kind: "idle" });
  });

  it("DP109_D10: Finish transfers asks for a platformOp grant of one duff and the quote's credits, and reports", async () => {
    const { model, calls, vault } = setup({ encrypted: false });
    await model.finishTransfers();
    expect(vault.calls.authorize[0]).toMatchObject({ purpose: { kind: "platformOp", maxDuffs: 1, maxCredits: "2000000000" }, walletId: WALLET_A });
    expect(calls).toEqual(["finish a1 grant-1"]);
    expect(model.state).toEqual({ kind: "done", text: "2 resumed, 1 completed, 1 still pending." });
  });
});
