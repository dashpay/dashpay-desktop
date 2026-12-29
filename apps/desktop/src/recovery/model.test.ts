import { afterEach, describe, expect, it, vi } from "vitest";
import type { FinishReport, LockFinish, RegistrationQuote, UnfinishedLock, UnfinishedTransfers } from "../api/generated/types";
import { appError, WALLET_A } from "../onboarding/testWorld";
import { fakeVault } from "../tools/testApi";
import { onMoveSettled } from "../platform/move";
import type { RecoverQuote } from "../api/generated/types";
import { t } from "../i18n";
import { attentionView, failureStale, lockKey, lockPool, pendingView, restoredPending, onRecoverySettled, RECOVERY_COPY as C, RecoveryModel, resultText, sheetCopy, sheetRows, withoutPendingShields, type RecoveryState } from "./model";

const lock = (n: number, state: UnfinishedLock["state"], origin: UnfinishedLock["origin"] = "restored", duffs = 50_000_000): UnfinishedLock => ({
  txid: String(n).repeat(64),
  vout: 0,
  kind: "shielded",
  duffs,
  origin,
  state,
  remainingCredits: null,
});
/** This device's refused transfer to Shielded with `credits` left (#402). */
const partly = (n: number, state: "recoverable" | "tooSmall", credits: string): UnfinishedLock => ({ ...lock(n, state, "thisDevice"), remainingCredits: credits });
const fundLock = (n: number, state: UnfinishedLock["state"], duffs = 50_000_000): UnfinishedLock => ({ ...lock(n, state, "restored", duffs), kind: "platformAddress" });
const list = (locks: UnfinishedLock[], complete = true, checking = false): UnfinishedTransfers => ({ locks, complete, unread: [], checking });
const IDLE: RecoveryState = { kind: "idle" };
const duffs = (d: number) => `${d} duffs`;
const errorText = (e: unknown) => `error ${(e as { code: string }).code}`;
const attention = (data: UnfinishedTransfers | null | undefined, state: RecoveryState = IDLE, mainnet = false) => attentionView(data, state, duffs, errorText, mainnet);
const pending = (data: UnfinishedTransfers | null | undefined, state: RecoveryState = IDLE, pool: "shielded" | "platform" = "shielded") => pendingView(data, state, pool, errorText);

describe("a restore's transfers on their way are pending, on their balance", () => {
  it("lists ready, confirming and background-checked restored locks; none of this device's, none that is stuck", () => {
    expect(restoredPending(undefined)).toEqual([]);
    expect(restoredPending(list([lock(1, "ready", "thisDevice"), lock(2, "checking", "thisDevice")]))).toEqual([]);
    for (const state of ["notActive", "reportedUsed", "unsupported", "tooSmall"] as const) expect(restoredPending(list([lock(1, state)]))).toEqual([]);
    expect(restoredPending(list([lock(1, "ready"), lock(2, "confirming")])).map((l) => l.state)).toEqual(["ready", "confirming"]);
    expect(restoredPending(list([lock(1, "checking")], true, true))).toHaveLength(1);
    expect(restoredPending(list([lock(1, "checking")], true, false))).toEqual([]);
  });

  it("lists nothing while the list is incomplete", () => {
    expect(restoredPending(list([lock(1, "ready")], false))).toEqual([]);
    expect(pending(list([lock(1, "ready")], false))).toBeNull();
  });

  it("one ready lock: Finish for it, on its own balance's sheet only", () => {
    expect(pending(list([lock(1, "ready")]))).toEqual({ locks: [lock(1, "ready")], unanswered: [], line: null, actions: ["finish"], lock: lock(1, "ready") });
    expect(pending(list([lock(1, "ready")]), IDLE, "platform")).toBeNull();
    expect(pending(list([fundLock(1, "ready")]), IDLE, "platform")).toMatchObject({ actions: ["finish"], lock: fundLock(1, "ready") });
  });

  it("several ready locks: Finish all and Details", () => {
    expect(pending(list([lock(1, "ready"), lock(2, "ready", "restored", 25_000_000)]))).toMatchObject({ actions: ["finishAll", "details"], lock: null });
  });

  it("checks the network gave no answer for: Check again, and Details where several are", () => {
    expect(pending(list([lock(1, "checking")]))).toMatchObject({ actions: ["checkAgain"], unanswered: [lock(1, "checking")] });
    expect(pending(list([lock(1, "checking"), lock(2, "checking")]))).toMatchObject({ actions: ["checkAgain", "details"] });
    expect(pending(list([lock(1, "ready"), lock(2, "checking")]))).toMatchObject({ actions: ["finish", "details"] });
  });

  it("while the background check runs, or the network confirms: pending, no action", () => {
    expect(pending(list([lock(1, "checking")], true, true))).toMatchObject({ actions: [], lock: null });
    expect(pending(list([lock(1, "confirming")]))).toMatchObject({ actions: [], lock: null });
  });

  it("a finish running says Finishing… with no action; a failure says its error with Retry; a result its line", () => {
    expect(pending(list([lock(1, "ready")]), { kind: "running" })).toMatchObject({ line: { text: "Finishing…", problem: false }, actions: [] });
    const failed: RecoveryState = { kind: "failed", error: appError("platform.unavailable"), retry: { kind: "finish", lock: lock(1, "ready") } };
    expect(pending(list([lock(1, "ready")]), failed)).toMatchObject({ line: { text: "error platform.unavailable", problem: true }, actions: ["retry", "dismiss"] });
    expect(pending(list([]), { kind: "done", text: "fixture: done" })).toMatchObject({ locks: [], line: { text: "fixture: done", problem: false }, actions: ["dismiss"] });
  });

  it("leaves out a lock this install lists as its own pending shield", () => {
    const data = list([lock(1, "ready"), lock(2, "ready")]);
    expect(withoutPendingShields(data, [{ txid: lock(1, "ready").txid }])?.locks.map((l) => l.txid[0])).toEqual(["2"]);
    expect(pending(withoutPendingShields(list([lock(1, "ready")]), [{ txid: lock(1, "ready").txid }]))).toBeNull();
    expect(withoutPendingShields(data, [])).toBe(data);
    expect(withoutPendingShields(data, null)).toBe(data);
  });

  it("the sheet names each kind, and its rows and result lines follow the lock", () => {
    expect(C.sheet.title).toBe("Pending transfers");
    expect(C.sheet.kind).toEqual({ shielded: "Shielded", platformAddress: "Add from Dash wallet" });
    expect(resultText({ kind: "applied" }, errorText, "platformAddress")).toBe("Added to your Platform address");
    expect(resultText({ kind: "applied" }, errorText, "shielded")).toBe("Added to Shielded");
    const results = new Map([[lockKey(fundLock(1, "ready")), { lock: fundLock(1, "ready"), result: { kind: "applied" } as const }]]);
    expect(sheetRows(list([lock(2, "ready")]), results).map((r) => r.lock.kind)).toEqual(["shielded", "platformAddress"]);
  });
});

describe("Home asks for attention only for a restore's transfers that need the user", () => {
  it("never for a transfer on its way", () => {
    expect(attention(undefined)).toBeNull();
    expect(attention(list([lock(1, "ready"), lock(2, "confirming")]))).toBeNull();
    expect(attention(list([lock(1, "checking")], true, true))).toBeNull();
    expect(attention(list([fundLock(1, "ready"), fundLock(2, "ready")]))).toBeNull();
    expect(attention(undefined, { kind: "running" })).toBeNull();
    expect(attention(list([]), { kind: "done", text: "fixture: done" })).toBeNull();
  });

  it("checks the network gave no answer for: one short line and Check again, singular and plural", () => {
    expect(attention(list([lock(1, "checking")]))).toEqual({ kind: "checking", text: "1 transfer couldn't be checked", action: "checkAgain", lock: null });
    expect(attention(list([lock(1, "checking"), lock(2, "checking")]))?.text).toBe("2 transfers couldn't be checked");
  });

  it("a failure: its error and Retry while its lock is listed; dropped once it has left", () => {
    const state: RecoveryState = { kind: "failed", error: appError("platform.unavailable"), retry: { kind: "finish", lock: lock(1, "ready") } };
    expect(attention(list([lock(1, "ready")]), state)).toEqual({ kind: "failed", text: "error platform.unavailable", action: "retry", lock: null });
    expect(failureStale(state, list([]))).toBe(true);
    expect(failureStale(state, list([lock(2, "ready")]))).toBe(true);
    expect(attention(list([]), state)).toBeNull();
    expect(attention(list([]), { ...state, retry: { kind: "all" } })).toMatchObject({ kind: "failed", action: "retry" });
  });
});

describe("refused transfers to Shielded (#402)", () => {
  it("a recover's note takes the line's place, its Recover kept; any other result does not", () => {
    const one = partly(1, "recoverable", "300000000000");
    expect(attention(list([one]), { kind: "done", text: "fixture: may have gone", recover: true })).toMatchObject({ text: "fixture: may have gone", action: "recover" });
    expect(attention(list([one]), { kind: "done", text: "fixture: 2 resumed" })).toMatchObject({ text: "300000000 duffs left on a refused transfer" });
  });

  it("one recoverable transfer, this device's or restored: what is left and Recover", () => {
    const one = partly(1, "recoverable", "300000000000");
    expect(attention(list([one]))).toEqual({ kind: "recoverable", text: "300000000 duffs left on a refused transfer", action: "recover", lock: one });
  });

  it("counts only the rows at or above the fee; a below-fee row stays on the sheet", () => {
    const rows = [partly(1, "recoverable", "300000000000"), partly(2, "recoverable", "100000000000"), partly(3, "tooSmall", "40000000")];
    expect(attention(list(rows))).toEqual({ kind: "recoverable", text: "2 refused transfers have 400000000 duffs left", action: "details", lock: null });
    expect(attention(list([rows[0], rows[2]]))).toMatchObject({ action: "recover", lock: rows[0] });
    expect(sheetRows(list([rows[0], rows[2]]), new Map()).map((r) => r.lock.state)).toEqual(["recoverable", "tooSmall"]);
    expect(restoredPending(list(rows))).toEqual([]);
  });

  it("on mainnet offers no Recover: Details lists what is left", () => {
    const one = partly(1, "recoverable", "30000000000");
    expect(attention(list([one]), IDLE, true)).toEqual({ kind: "recoverable", text: "30000000 duffs left on a refused transfer", action: "details", lock: null });
    expect(C.sheet.testNetworksOnly).toBe("Test networks only");
  });

  it("nothing when every refused transfer is below the fee", () => {
    expect(attention(list([partly(3, "tooSmall", "40000000")]))).toBeNull();
  });

  it("names its states and lines in MG's words", () => {
    expect(C.sheet.state.recoverable).toBe("Can be recovered");
    expect(C.recover).toBe("Recover");
    expect(C.recoverConfirm.title).toBe("Recover leftover value");
    expect(C.recoverConfirm.body("0.3 DASH")).toBe("Move the 0.3 DASH left on this transfer to your Platform balance? Platform's fee comes out of this amount.");
    expect([C.recoverConfirm.confirm, C.recoverConfirm.cancel]).toEqual(["Recover", "Cancel"]);
    expect(C.sheet.recoverTooSmall("0.0004 DASH")).toBe("The 0.0004 DASH left on this transfer is less than Platform's fee for moving it, so it can't be recovered.");
    expect(C.sheet.recoverFailed).toBe("DashPay Desktop couldn't recover this value. It's still listed here, and you can try again.");
  });
});

describe("the details sheet's lines: only refused transfers need any", () => {
  const ready = lock(1, "ready");
  const refused = partly(2, "recoverable", "30000000000");
  const small = partly(3, "tooSmall", "40000000");
  const RECOVER_INTRO = "Platform refused these transfers to Shielded after charging a penalty. Recover moves what's left of each to your Platform balance, minus Platform's fee.";
  const RECOVER_OFF = "Platform refused these transfers to Shielded after charging a penalty. What's left is still yours.";
  const RECOVER_FOOTER = "Recovering pays only Platform's fee, taken from what's left.";
  const texts = (c: ReturnType<typeof sheetCopy>) => [c.intros.map((l) => l.text), c.footers.map((l) => l.text)];

  it("transfers on their way: no lines", () => {
    expect(texts(sheetCopy([ready], false))).toEqual([[], []]);
  });

  it("refused rows: the recover intro and footer", () => {
    expect(texts(sheetCopy([refused, small], false))).toEqual([[RECOVER_INTRO], [RECOVER_FOOTER]]);
    expect(texts(sheetCopy([refused, ready], false))).toEqual([[RECOVER_INTRO], [RECOVER_FOOTER]]);
  });

  it("refused rows on mainnet: the off intro and no recover footer", () => {
    expect(texts(sheetCopy([refused], true))).toEqual([[RECOVER_OFF], []]);
  });

  it("refused rows disabled in Settings on testnet: settings-aware intro and no recover footer", () => {
    expect(texts(sheetCopy([refused], true, false))).toEqual([["Disabled in Settings for this network."], []]);
  });

  it("a refused row says what is left of its full value", () => {
    expect(t("onboarding.unfinished.sheet.rowLeft", { left: "0.30", amount: "0.50" })).toBe("0.30 left of 0.50");
  });
});

describe("unfinished transfers sheet", () => {
  it("lists the restored locks and keeps the ones applied in this session", () => {
    const a = lock(1, "ready");
    const results = new Map([[lockKey(a), { lock: a, result: { kind: "applied" } as LockFinish }]]);
    const rows = sheetRows(list([lock(2, "checking"), lock(3, "ready", "thisDevice"), lock(4, "confirming")]), results);
    expect(rows.map((r) => r.lock.txid[0])).toEqual(["2", "4", "1"]);
    expect(rows[2].result).toEqual({ kind: "applied" });
  });

  it("keeps a lock the network reported already added, with its line", () => {
    const a = lock(1, "checking");
    const results = new Map([[lockKey(a), { lock: a, result: { kind: "reportedUsed" } as LockFinish }]]);
    const rows = sheetRows(list([lock(2, "checking")]), results);
    expect(rows.map((r) => r.lock.txid[0])).toEqual(["2", "1"]);
    expect(rows[1].result).toEqual({ kind: "reportedUsed" });
  });

  it("says what each finish came to", () => {
    expect(resultText({ kind: "applied" }, errorText)).toBe("Added to Shielded");
    expect(resultText({ kind: "checking" }, errorText)).toBe(
      "This transfer may already be finished. Choose Check again to confirm it. If its amount wasn't added yet, Check again tries to add it. If it still shows Checking, try again later.",
    );
    expect(resultText({ kind: "reportedUsed" }, errorText)).toBe("The network says this was already added. There's nothing left to finish.");
    expect(resultText({ kind: "proofWaiting" }, errorText)).toBe("Waiting for the network to confirm");
    expect(resultText({ kind: "notApplied", error: "platform.unavailable" }, errorText)).toBe("error platform.unavailable");
  });
});

const QUOTE = { grant: { maxCredits: "2000000000" } } as unknown as RegistrationQuote;

function setup(finish: (txid: string, n: number) => LockFinish | Error = () => ({ kind: "applied" }), lockStatus: Parameters<typeof fakeVault>[0] = { encrypted: false }) {
  const vault = fakeVault(lockStatus);
  const calls: string[] = [];
  const api = {
    ...vault.api,
    registrationQuote: vi.fn(async () => QUOTE),
    finishAssetLocks: vi.fn(async (_: string, grant: string): Promise<FinishReport> => {
      calls.push(`all ${grant}`);
      return { resumed: 2, completed: 1, stillPending: 1, alreadyUsed: 1, byKind: [], unread: [] };
    }),
    finishTransfer: vi.fn(async (_: string, kind: string, txid: string, vout: number, grant: string) => {
      calls.push(`finish ${kind} ${txid[0]}:${vout} ${grant}`);
      const got = finish(txid, calls.length);
      if (got instanceof Error) throw got;
      return got;
    }),
    recoverTransferQuote: vi.fn(async (): Promise<RecoverQuote> => ({ kind: "finished" })),
    recoverTransfer: vi.fn(async (): Promise<LockFinish> => ({ kind: "applied" })),
  };
  return { model: new RecoveryModel(api, WALLET_A), api, calls, vault };
}

function recoverSetup(quote: RecoverQuote | Error, recovered: LockFinish | Error | ReturnType<typeof appError> = { kind: "applied" }) {
  const base = setup();
  const api = {
    ...base.api,
    recoverTransferQuote: vi.fn(async (_: string, txid: string, vout: number) => {
      base.calls.push(`quote ${txid[0]}:${vout}`);
      if (quote instanceof Error) throw quote;
      return quote;
    }),
    recoverTransfer: vi.fn(async (_: string, txid: string, vout: number, grant: string) => {
      base.calls.push(`recover ${txid[0]}:${vout} ${grant}`);
      if (recovered instanceof Error || "code" in recovered) throw recovered;
      return recovered;
    }),
  };
  return { ...base, api, model: new RecoveryModel(api, WALLET_A) };
}

describe("RecoveryModel", () => {
  it("says it is preparing once a Finish's call has been pending for a second", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    try {
      const { model, api } = setup();
      let finished: ((f: LockFinish) => void) | null = null;
      api.finishTransfer.mockImplementation(() => new Promise<LockFinish>((resolve) => (finished = resolve)));
      const going = model.finish(lock(1, "ready"));
      await vi.advanceTimersByTimeAsync(0);
      expect(model.running).toBe(true);
      await vi.advanceTimersByTimeAsync(999);
      expect(model.preparing.shown).toBe(false);
      await vi.advanceTimersByTimeAsync(1);
      expect(model.preparing.shown).toBe(true);
      finished!({ kind: "applied" });
      await going;
      expect([model.state.kind, model.preparing.shown]).toEqual(["idle", false]);
    } finally {
      vi.useRealTimers();
    }
  });

  afterEach(() => vi.restoreAllMocks());

  it("Finish asks for a platformOp grant of one duff and no credits, and records the result", async () => {
    const { model, calls, vault } = setup();
    const settled = vi.fn();
    const stop = onRecoverySettled(settled);
    await model.finish(lock(1, "ready"));
    stop();
    expect(vault.calls.authorize[0]).toMatchObject({ purpose: { kind: "platformOp", maxDuffs: 1, maxCredits: "0" }, walletId: WALLET_A });
    expect(calls).toEqual(["finish shielded 1:0 grant-1"]);
    expect(model.state).toEqual({ kind: "idle" });
    expect(model.results.get(lockKey(lock(1, "ready")))?.result).toEqual({ kind: "applied" });
    await Promise.resolve();
    expect(settled).toHaveBeenCalledTimes(1);
  });

  it("Finish all is Repair's Finish transfers with its grant, and reports the result", async () => {
    const { model, calls, vault } = setup();
    await model.finishAll();
    expect(vault.calls.authorize[0]).toMatchObject({ purpose: { kind: "platformOp", maxDuffs: 1, maxCredits: "2000000000" } });
    expect(calls).toEqual(["all grant-1"]);
    expect(model.state).toEqual({ kind: "done", text: "2 resumed, 1 completed, 1 still pending, 1 already used." });
    model.dismiss();
    expect(model.state).toEqual({ kind: "idle" });
  });

  it("a finish that touched an Add from Dash wallet lock reads the Platform side again; a Shielded one does not", async () => {
    const moved = vi.fn();
    const stop = onMoveSettled(moved);
    const { model, calls } = setup();
    await model.finish(lock(1, "ready"));
    await Promise.resolve();
    expect(moved).not.toHaveBeenCalled();
    await model.finish(fundLock(2, "ready"));
    await Promise.resolve();
    expect(calls[1]).toBe("finish platformAddress 2:0 grant-2");
    expect(moved).toHaveBeenCalledTimes(1);
    await model.checkAgain([fundLock(3, "checking")]);
    await Promise.resolve();
    expect(moved).toHaveBeenCalledTimes(2);
    stop();
  });

  it("Finish all reads the Platform side again when the report has an Add from Dash wallet part", async () => {
    const moved = vi.fn();
    const stop = onMoveSettled(moved);
    const { model, api } = setup();
    await model.finishAll();
    await Promise.resolve();
    expect(moved).not.toHaveBeenCalled();
    api.finishAssetLocks.mockResolvedValueOnce({ resumed: 2, completed: 2, stillPending: 0, alreadyUsed: 0, byKind: [{ kind: "shielded", resumed: 1, completed: 1, stillPending: 0 }, { kind: "platformAddress", resumed: 1, completed: 1, stillPending: 0 }], unread: [] });
    await model.finishAll();
    await Promise.resolve();
    expect(moved).toHaveBeenCalledTimes(1);
    expect(model.state).toEqual({ kind: "done", text: "2 resumed, 2 completed, 0 still pending. Shielded: 1 completed. Add from Dash wallet: 1 completed." });
    stop();
  });

  it("a Finish Platform proved says nothing: the lock leaves the list and the balance shows it", async () => {
    for (const l of [lock(1, "ready"), fundLock(2, "ready")]) {
      const { model } = setup();
      await model.finish(l);
      expect(model.state).toEqual({ kind: "idle" });
      expect(model.results.get(lockKey(l))?.result).toEqual({ kind: "applied" });
      expect(pending(list([]), model.state, lockPool(l.kind))).toBeNull();
    }
    const { model } = setup(() => ({ kind: "checking" }));
    await model.finish(lock(1, "ready"));
    expect(model.state).toEqual({ kind: "idle" });
  });

  it("a single Finish or Check again the network answers already added leaves that line on the card", async () => {
    const reported = "The network says this was already added. There's nothing left to finish.";
    for (const run of [(m: RecoveryModel) => m.checkAgain([lock(1, "checking")]), (m: RecoveryModel) => m.finish(lock(1, "ready"))]) {
      const { model } = setup(() => ({ kind: "reportedUsed" }));
      await run(model);
      expect(model.state).toEqual({ kind: "done", text: reported });
      expect(pending(list([]), model.state)).toMatchObject({ line: { text: reported, problem: false } });
    }
    const { model } = setup((txid) => (txid[0] === "1" ? { kind: "reportedUsed" } : { kind: "checking" }));
    await model.checkAgain([lock(1, "checking"), lock(2, "checking")]);
    expect(model.state).toEqual({ kind: "idle" });
  });

  it("a notApplied lock fails the card, stops the rest, and Retry runs it again", async () => {
    let n = 0;
    const { model, calls } = setup(() => (++n === 1 ? { kind: "notApplied", error: "platform.unavailable" } : { kind: "applied" }));
    await model.checkAgain([lock(1, "checking"), lock(2, "checking")]);
    expect(model.state).toMatchObject({ kind: "failed", error: { code: "platform.unavailable" } });
    expect(calls).toHaveLength(1);
    await model.retry();
    expect(calls).toHaveLength(3);
    expect(model.state).toEqual({ kind: "idle" });
  });

  it("settle drops a failure once its lock is gone, and Dismiss clears one", async () => {
    const { model } = setup(() => ({ kind: "notApplied", error: "platform.unavailable" }));
    await model.finish(lock(1, "ready"));
    model.settle(list([lock(1, "ready")]));
    expect(model.state.kind).toBe("failed");
    model.settle(list([]));
    expect(model.state).toEqual({ kind: "idle" });
    await model.finish(lock(1, "ready"));
    model.dismiss();
    expect(model.state).toEqual({ kind: "idle" });
  });

  it("a thrown error fails the card and Retry repeats Finish all", async () => {
    const { model, api, calls } = setup();
    api.finishAssetLocks.mockRejectedValueOnce(appError("platform.unavailable"));
    await model.finishAll();
    expect(model.state).toMatchObject({ kind: "failed", error: { code: "platform.unavailable" } });
    await model.retry();
    expect(calls).toHaveLength(1);
    expect(model.state.kind).toBe("done");
  });

  it("a cancelled passphrase ends quietly", async () => {
    const { model, calls, api } = setup(undefined, { encrypted: true, state: "locked" });
    const running = model.finish(lock(1, "ready"));
    await vi.waitFor(() => expect(model.grants.pending).not.toBeNull());
    model.grants.cancel();
    await running;
    expect(model.state).toEqual({ kind: "idle" });
    expect(calls).toEqual([]);
    expect(api.finishTransfer).not.toHaveBeenCalled();
  });
});

describe("RecoveryModel recover (#402)", () => {
  const one = partly(1, "recoverable", "300000000000");
  const READY: RecoverQuote = { kind: "ready", credits: "29000000000", feeCredits: "56000000" };

  it("reads Platform first, asks to confirm the fresh amount, then recovers under a grant of exactly those credits", async () => {
    const { model, calls, vault } = recoverSetup(READY);
    await model.askRecover(one, duffs);
    expect(model.asking).toEqual({ lock: one, credits: "29000000000" });
    expect(calls).toEqual(["quote 1:0"]);
    expect(vault.calls.authorize).toEqual([]);
    await model.confirmRecover();
    expect(vault.calls.authorize[0]).toMatchObject({ purpose: { kind: "platformOp", maxDuffs: 1, maxCredits: "29000000000" }, walletId: WALLET_A });
    expect(calls).toEqual(["quote 1:0", "recover 1:0 grant-1"]);
    expect(model.asking).toBeNull();
    expect(model.results.get(lockKey(one))).toEqual({ lock: one, result: { kind: "applied" }, recovered: true });
    expect(model.state).toEqual({ kind: "idle" });
  });

  it("Cancel recovers nothing", async () => {
    const { model, calls, api } = recoverSetup(READY);
    await model.askRecover(one, duffs);
    model.cancelRecover();
    expect(model.asking).toBeNull();
    expect(api.recoverTransfer).not.toHaveBeenCalled();
    expect(calls).toEqual(["quote 1:0"]);
  });

  it("a value now below the fee is never offered: the row says so", async () => {
    const { model, api } = recoverSetup({ kind: "tooSmall", credits: "40000000", feeCredits: "56000000" });
    await model.askRecover(one, duffs);
    expect(model.asking).toBeNull();
    expect(model.notes.get(lockKey(one))).toEqual({ kind: "tooSmall", credits: "40000000" });
    expect(model.state).toEqual({ kind: "done", text: C.sheet.recoverTooSmall("40000 duffs"), recover: true });
    expect(api.recoverTransfer).not.toHaveBeenCalled();
  });

  it("a definite refusal says couldn't recover; one that may have gone through says so; mainnet says test networks only", async () => {
    const cases: [RecoverQuote | Error, LockFinish | ReturnType<typeof appError> | undefined, string, string][] = [
      [new Error("down"), undefined, "failed", C.sheet.recoverFailed],
      [{ kind: "notApplied", error: "platform.unavailable" }, undefined, "failed", C.sheet.recoverFailed],
      [READY, appError("platform.grant_invalid"), "failed", C.sheet.recoverFailed],
      [READY, { kind: "notApplied", error: "platform.unavailable" }, "failed", C.sheet.recoverFailed],
      [READY, { kind: "checking" }, "checking", C.sheet.recoverChecking],
      [{ kind: "notApplied", error: "platform.feature_off" }, undefined, "off", C.sheet.recoverOff],
      [READY, { kind: "notApplied", error: "platform.feature_off" }, "off", C.sheet.recoverOff],
    ];
    for (const [quote, recovered, note, text] of cases) {
      const { model } = recoverSetup(quote, recovered);
      await model.askRecover(one, duffs);
      if (model.asking) await model.confirmRecover();
      expect(model.notes.get(lockKey(one))).toEqual({ kind: note });
      expect(model.results.has(lockKey(one))).toBe(false);
      expect(model.state).toEqual({ kind: "done", text, recover: true });
    }
    expect(C.sheet.recoverChecking).toBe("DashPay Desktop can't tell yet whether the recovery went through. Trying again is safe: the same amount can't be recovered twice.");
    expect(C.sheet.recoverOff).toBe("This version can recover what's left of a refused transfer on test networks only.");
  });

  it.each([
    { kind: "notApplied", error: "credits.below_minimum" } as const,
    appError("credits.below_minimum"),
  ])("a remainder that falls below the fee after the quote says it is too small", async (reply) => {
    const { model } = recoverSetup(READY, reply);
    await model.askRecover(one, duffs);
    await model.confirmRecover();
    expect(model.state).toEqual({ kind: "done", text: "The value left on this transfer is too small to recover.", recover: true });
  });

  it("a lock already recovered or used up elsewhere reads the list again, and claims no result", async () => {
    const { model, api } = recoverSetup({ kind: "finished" });
    const settled = vi.fn();
    const stop = onRecoverySettled(settled);
    await model.askRecover(one, duffs);
    stop();
    await Promise.resolve();
    expect(settled).toHaveBeenCalledTimes(1);
    expect(model.state).toEqual({ kind: "done", text: "This transfer was already recovered or used up.", recover: true });
    expect(model.results.has(lockKey(one))).toBe(false);
    expect(model.asking).toBeNull();
    expect(api.recoverTransfer).not.toHaveBeenCalled();
  });
});
