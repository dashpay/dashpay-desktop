// The CoinJoin view model (U-06): one test per S-row of docs/design/U-06-coinjoin.md, the level
// mapping (D2), Settings ▸ CoinJoin's checks (D11) and the start/stop failure texts (D9).

import { describe, expect, it, vi } from "vitest";
import type { AppError } from "../api/generated/commands";
import type { CoinJoinLimits, CoinJoinPoolMessage, CoinJoinStatus } from "../api/generated/types";
import {
  actionFailureText,
  announcement,
  checkSettings,
  CoinJoinText,
  coinjoinView,
  formOf,
  levelOf,
  lockLine,
  pageFacts,
  poolMessageLine,
  resumeView,
  settingsFailureText,
  START_WINDOW_MS,
  statusLine,
  type ViewInputs,
} from "./model";

const amount = (duffs: number) => `${(duffs / 1e8).toFixed(8)} tDASH`;

function status(patch: Partial<CoinJoinStatus> = {}): CoinJoinStatus {
  return {
    walletId: "w",
    state: "idle",
    stopReason: null,
    unavailable: null,
    balances: { anonymizable: 150_000_000, denominated: 50_000_000, normalizedAnonymized: 25_000_000, fullyMixed: 25_000_000, poolBalance: 50_000_000, mixedBalance: 25_000_000, mixingBalance: 25_000_000, used: true, mixableUnfinished: 25_000_000, coinjoinAccount: 0, coinjoinMovable: 0, heldFromMixing: 0, heldReturnable: 0, coinjoinArrives: 0, plainMixable: 100_000_000 },
    progress: { overallPercent: 42.7, denominatedPercent: 100, partiallyMixedPercent: 60, mixedPercent: 30, averageRounds: 1.5 },
    amountAndRounds: { amount: 100_000_000, rounds: 4, insufficientInputs: false },
    submittedDenominations: [],
    sessions: [],
    status: { kind: "idle" },
    queueSize: 0,
    keysLeft: null,
    ...patch,
  };
}

const view = (s: CoinJoinStatus | undefined, extra: Partial<ViewInputs> = {}) => coinjoinView({ status: s, readFailed: false, amount, masked: null, now: 1_000_000, ...extra });

const LIMITS: CoinJoinLimits = {
  denominations: [],
  minMixingBalance: 162_601,
  collateralAmount: 10_000,
  maxCollateralAmount: 40_000,
  minRounds: 2,
  maxRounds: 16,
  minSessions: 1,
  maxSessions: 10,
  minAmountDash: 2,
  maxAmountDash: 21_000_000,
  minDenoms: 10,
  maxDenoms: 100_000,
  defaults: { enabled: false, multiSession: false, maxSessions: 4, rounds: 4, targetAmountDash: 1000, denomsGoal: 50, denomsHardCap: 300 },
};

const appError = (code: AppError["code"], data: AppError["data"] = null): AppError => ({ code, message: "m", data });

describe("coinjoinView", () => {
  it("S1 loading: no status yet, nothing on Home", () => {
    expect(view(undefined)).toMatchObject({ state: "loading", action: null, onHome: false, percent: null });
  });

  it("S2 readFailed: Try again, also over a cached status", () => {
    const v = view(status({ state: "mixing" }), { readFailed: true, readError: new Error("boom") });
    expect(v).toMatchObject({ state: "readFailed", title: CoinJoinText.readFailed, action: { kind: "retry" }, onHome: false });
  });

  it("S3 stopping: a disabled Stop and a spinner", () => {
    expect(view(status({ state: "stopping" }))).toMatchObject({ state: "stopping", action: { kind: "stop", disabled: true }, busy: true, onHome: true, line: null });
  });

  // D16: a start this window saw, read stopped with these marks at `since`; the view is read at `now`.
  const T = 1_000_000;
  const marks = { balances: status().balances, total: 300_000_000 };
  const seen = { marks, since: T };
  const at = (ms: number) => ({ start: seen, total: 300_000_000, now: T + ms });

  it("S4 starting: mixing whose first step has not run", () => {
    expect(view(status({ state: "mixing" }), at(0))).toMatchObject({
      state: "starting",
      title: CoinJoinText.starting,
      action: { kind: "stop", disabled: false },
      busy: true,
      onHome: true,
    });
    // The first read of the mixer running, before the window's start is recorded.
    expect(view(status({ state: "mixing" }), { ...at(0), start: { marks } }).state).toBe("starting");
  });

  it("S4 ends with the first step: idle after a funding step is Mixing (D16, review Sol r1 #1)", () => {
    const b = status().balances;
    // The step made denominations and reported nothing; the engine then waits a block, still idle.
    const funded = status({ state: "mixing", balances: { ...b, anonymizable: b.anonymizable - 1_000, denominated: b.denominated + 40_000_000 } });
    expect(view(funded, { ...at(6_000), total: 299_999_000 })).toMatchObject({ state: "mixing", title: CoinJoinText.mixing, line: null, busy: false, action: { kind: "stop" } });
    // A collateral step from change below the smallest denomination moves none of the four
    // balances: its fee moves the wallet's total.
    expect(view(status({ state: "mixing" }), { ...at(6_000), total: 299_999_000 })).toMatchObject({ state: "mixing", line: null });
    // A window that never read the mixer stopped cannot tell: the mixer runs.
    expect(view(status({ state: "mixing" }))).toMatchObject({ state: "mixing", line: null });
  });

  it("S4 is bounded: nothing moving past the window is Mixing, waiting for the next step (D16, review Sol r2 #1)", () => {
    // Stop and Start in the block of the last funding step: the engine waits for a block, idle,
    // and nothing moves.
    expect(view(status({ state: "mixing" }), at(START_WINDOW_MS - 1)).state).toBe("starting");
    expect(view(status({ state: "mixing" }), at(START_WINDOW_MS))).toMatchObject({
      state: "mixing",
      title: CoinJoinText.mixing,
      line: CoinJoinText.nextStep,
      busy: false,
      action: { kind: "stop" },
    });
    expect(CoinJoinText.nextStep).toBe("Waiting for the next mixing step");
  });

  it("S4 with the balance read late: no marks, only the window (D16, review Sol r2 P3)", () => {
    // Started before the wallet's balance was read: the balance arriving is not mixer activity.
    const late = { start: { marks: { balances: marks.balances }, since: T }, total: 300_000_000 };
    expect(view(status({ state: "mixing" }), { ...late, now: T + 5_000 }).state).toBe("starting");
    expect(view(status({ state: "mixing" }), { ...late, now: T + START_WINDOW_MS })).toMatchObject({ state: "mixing", line: CoinJoinText.nextStep });
    // The status balances still tell a later step.
    const b = marks.balances;
    const stepped = status({ state: "mixing", balances: { ...b, denominated: b.denominated + 40_000_000 } });
    expect(view(stepped, { ...late, now: T + START_WINDOW_MS })).toMatchObject({ state: "mixing", line: null });
  });

  it("S5 paused: a waiting code shows Paused with Core's line (D4)", () => {
    for (const kind of ["syncInProgress", "noMasternodes", "notEnoughFunds", "unconfirmedDenominated", "walletLocked"] as const) {
      const v = view(status({ state: "mixing", status: { kind } }));
      expect(v, kind).toMatchObject({ state: "paused", title: CoinJoinText.paused, line: statusLine({ kind }), onHome: true, busy: false });
    }
    expect(view(status({ state: "mixing", status: { kind: "noMasternodes" } })).line).toBe("Looking for a masternode to mix with…");
  });

  it("S6 finished: running at 100 %, also while it waits for new coins", () => {
    const full = { ...status().progress, overallPercent: 100 };
    const mixedAll = { ...status().balances, fullyMixed: 100_000_000 };
    expect(view(status({ state: "mixing", status: { kind: "mixingInProgress" }, progress: full, balances: mixedAll }))).toMatchObject({
      state: "finished",
      title: CoinJoinText.fullyMixed,
      percent: 100,
      action: { kind: "stop" },
    });
    expect(view(status({ state: "mixing", status: { kind: "notEnoughFunds" }, progress: full, balances: mixedAll })).state).toBe("finished");
    // Above the target the engine's step does nothing and reports idle: not "Starting…" (review r1 #1).
    expect(view(status({ state: "mixing", status: { kind: "idle" }, progress: full, balances: mixedAll }))).toMatchObject({ state: "finished", busy: false, line: null });
  });

  it("S7 mixing: the percent is the mixed amount of the target, floored, beside Core's line", () => {
    const v = view(status({ state: "mixing", status: { kind: "waitingInQueue" } }));
    expect(v).toMatchObject({ state: "mixing", title: CoinJoinText.mixing, percent: 25, line: "Waiting for other people to mix with." });
    expect(v.mixed).toBe("0.25000000 tDASH of 1.00000000 tDASH");
  });

  describe("the percent and the amount agree (dash-qt's completion only says whether mixing has begun)", () => {
    const at = (fullyMixed: number, overallPercent: number, target = 116_901_169) =>
      view(
        status({
          state: "mixing",
          status: { kind: "mixingInProgress" },
          balances: { ...status().balances, fullyMixed },
          amountAndRounds: { amount: target, rounds: 4, insufficientInputs: false },
          progress: { ...status().progress, overallPercent },
        }),
      );

    it("nothing fully mixed reads 0 %, though partly mixed coins move dash-qt's completion to 14 %", () => {
      expect(at(0, 14.3)).toMatchObject({ percent: 0, mixed: "0.00000000 tDASH of 1.16901169 tDASH", progressed: true, state: "mixing" });
    });

    it("partly mixed: the share of the target that is fully mixed, floored", () => {
      expect(at(58_450_584, 71)).toMatchObject({ percent: 49, mixed: "0.58450584 tDASH of 1.16901169 tDASH" });
      expect(at(58_450_585, 71).percent).toBe(50);
    });

    it("dash-qt's completion at 100 before the last of the target is mixed is not Fully Mixed yet", () => {
      expect(at(116_820_000, 100)).toMatchObject({ percent: 99, state: "mixing", title: CoinJoinText.mixing });
    });

    it("fully mixed reads 100 %, and above a lowered target too", () => {
      expect(at(116_901_169, 100)).toMatchObject({ percent: 100, state: "finished", mixed: "1.16901169 tDASH of 1.16901169 tDASH" });
      expect(at(300_000_000, 100)).toMatchObject({ percent: 100, mixed: "1.16901169 tDASH of 1.16901169 tDASH" });
    });

    it("a zero target reads 0 %", () => {
      expect(at(0, 0, 0).percent).toBe(0);
    });
  });

  it("D3: a target lowered below the mixed balance shows the target as mixed (review Sol r1 #2)", () => {
    // 10 DASH mixed, the target lowered to 2: the engine's amount is the target, its percent 100.
    const lowered = status({
      state: "mixing",
      balances: { ...status().balances, fullyMixed: 1_000_000_000 },
      amountAndRounds: { amount: 200_000_000, rounds: 4, insufficientInputs: false },
      progress: { ...status().progress, overallPercent: 100 },
    });
    expect(view(lowered)).toMatchObject({ state: "finished", mixed: "2.00000000 tDASH of 2.00000000 tDASH" });
    expect(view({ ...lowered, state: "idle" }).mixed).toBe("2.00000000 tDASH of 2.00000000 tDASH");
    expect(view(lowered).percent).toBe(100);
  });

  it("masks the amounts in discreet mode", () => {
    expect(view(status(), { masked: "*** tDASH" }).mixed).toBe("*** tDASH of *** tDASH");
  });

  it("S8 disabled: Open Settings, not on Home", () => {
    expect(view(status({ unavailable: { kind: "disabled" } }))).toMatchObject({ state: "disabled", action: { kind: "settings" }, onHome: false });
  });

  it("S9 watchOnly: no button", () => {
    expect(view(status({ unavailable: { kind: "watchOnly" } }))).toMatchObject({ state: "watchOnly", title: CoinJoinText.watchOnly, action: null, onHome: false });
  });

  it("S10 locked and S11 error: on Home with Dismiss and Start (D1)", () => {
    expect(view(status({ stopReason: "vaultLocked" }))).toMatchObject({
      state: "locked",
      line: CoinJoinText.stoppedLocked,
      action: { kind: "start", disabled: false },
      onHome: true,
      dismissable: true,
    });
    expect(view(status({ stopReason: "sessionClosed" }))).toMatchObject({ state: "error", line: CoinJoinText.stoppedSession, dismissable: true });
    expect(view(status({ stopReason: "walletUnloaded" }))).toMatchObject({ state: "error", line: CoinJoinText.stoppedWallet });
    // Start is offered only when the engine would take it.
    expect(view(status({ stopReason: "vaultLocked", unavailable: { kind: "insufficientFunds", minDuffs: 162_601 } })).action).toMatchObject({ disabled: true });
  });

  it("S12 tooLittle: the minimum and a disabled Start", () => {
    const v = view(status({ unavailable: { kind: "insufficientFunds", minDuffs: 162_601 } }));
    expect(v).toMatchObject({ state: "tooLittle", line: "You need at least 0.00162601 tDASH to mix.", action: { kind: "start", disabled: true }, onHome: false });
  });

  it("S13 done and S14 off; a stop asked for or by Settings is not news", () => {
    expect(view(status({ progress: { ...status().progress, overallPercent: 100 }, balances: { ...status().balances, fullyMixed: 100_000_000 } }))).toMatchObject({ state: "done", title: CoinJoinText.fullyMixed, onHome: false });
    const fresh = { ...status().progress, overallPercent: 0, denominatedPercent: 0, partiallyMixedPercent: 0, mixedPercent: 0, averageRounds: 0 };
    for (const stopReason of [null, "disabled"] as const)
      expect(view(status({ stopReason, progress: fresh })), String(stopReason)).toMatchObject({ state: "off", title: CoinJoinText.notStarted, action: { kind: "start" }, onHome: false });
  });

  it("#1683: idle with mixing progress (after a restart or a Settings turn-off) says Mixing stopped, as Home does", () => {
    for (const stopReason of [null, "disabled"] as const)
      expect(view(status({ stopReason })), String(stopReason)).toMatchObject({ state: "off", title: CoinJoinText.stopped, line: null, action: { kind: "start" }, onHome: false });
  });

  it("0.1.x row 25: after the user's own Stop the title is Mixing stopped, with no line, not on Home, Start offered", () => {
    const v = view(status({ stopReason: "userRequested" }));
    expect(v).toMatchObject({ state: "off", title: CoinJoinText.stopped, line: null, action: { kind: "start", disabled: false }, onHome: false, dismissable: false });
  });
});

describe("a masternode's message (poolMessageLine)", () => {
  const all: CoinJoinPoolMessage[] = [
    "alreadyHave", "denom", "entriesFull", "existingTx", "fees", "invalidCollateral", "invalidInput", "invalidScript", "invalidTx", "maximum", "mnList", "mode",
    "nonStandardPubkey", "notAMasternode", "queueFull", "recent", "session", "missingTx", "version", "noError", "success", "entriesAdded", "sizeMismatch",
  ];
  const line = (message: CoinJoinPoolMessage) => view(status({ state: "mixing", status: { kind: "masternode", message } })).line;

  it("says nothing when all is well: no error, success, entries added", () => {
    for (const m of ["noError", "success", "entriesAdded"] as const) {
      expect(poolMessageLine(m), m).toBeNull();
      expect(line(m), m).toBeNull();
      expect(statusLine({ kind: "masternode", message: m }), m).toBeNull();
    }
  });

  it("says a real problem in plain words, with what mixing does about it", () => {
    expect(line("queueFull")).toBe("A masternode was busy. Trying another.");
    expect(line("recent")).toBe("A masternode was busy. Trying another.");
    expect(line("entriesFull")).toBe("A masternode was busy. Trying another.");
    expect(line("denom")).toBe("No mixing round matched. Still looking.");
    expect(line("session")).toBe("A mixing round ended early. Trying again.");
    expect(line("version")).toBe("A masternode won't mix with this version. If this keeps happening, update DashPay Desktop.");
    for (const m of ["nonStandardPubkey", "notAMasternode", "invalidCollateral", "fees", "mnList"] as const)
      expect(line(m), m).toBe("A masternode turned down this step. Trying again.");
  });

  it("never shows Core's protocol text or a Masternode: prefix", () => {
    for (const m of all) {
      const text = poolMessageLine(m);
      if (text === null) continue;
      expect(text, m).not.toMatch(/^Masternode:|!|Unknown response|Session not complete|No errors detected/);
    }
  });

  it("a paused mixer keeps its waiting line", () => {
    expect(view(status({ state: "mixing", status: { kind: "noMasternodes" } })).line).toBe("Looking for a masternode to mix with…");
  });
});

describe("resumeView (Home's Mixing tile and its info sheet)", () => {
  const inputs = { lock: "unlocked" as const, syncing: false, amount, masked: null };

  it("offers Resume mixing once mixing has stopped, with nothing in the way", () => {
    for (const stopReason of ["userRequested", "vaultLocked", "sessionClosed", "walletUnloaded", null] as const)
      expect(resumeView(status({ stopReason }), inputs), String(stopReason)).toEqual({ kind: "resume", short: null, reason: null });
    expect(resumeView(status(), { ...inputs, lock: "unlockedMixingOnly" })?.kind).toBe("resume");
    expect(resumeView(status(), { ...inputs, lock: "unencrypted" })?.kind).toBe("resume");
  });

  it("offers nothing while the mixer runs or winds down, or before the status is read", () => {
    expect(resumeView(status({ state: "mixing" }), inputs)).toBeNull();
    expect(resumeView(status({ state: "stopping" }), inputs)).toBeNull();
    expect(resumeView(undefined, inputs)).toBeNull();
  });

  it("locked: Unlock to resume, and why", () => {
    expect(resumeView(status(), { ...inputs, lock: "locked" })).toEqual({ kind: "unlock", short: null, reason: "Unlock the wallet to resume mixing." });
  });

  it("syncing: Resume mixing, saying the mixer waits for the sync", () => {
    expect(resumeView(status(), { ...inputs, syncing: true })).toEqual({
      kind: "resume",
      short: null,
      reason: "Mixing resumes once the wallet has synced.",
    });
  });

  it("not enough to mix: the minimum, no button", () => {
    expect(resumeView(status({ unavailable: { kind: "insufficientFunds", minDuffs: 162_601 } }), inputs)).toEqual({
      kind: "tooLittle",
      short: "Not enough to mix",
      reason: "You need at least 0.00162601 tDASH to mix.",
    });
    // The lock does not help: the funds are the reason.
    expect(resumeView(status({ unavailable: { kind: "insufficientFunds", minDuffs: 162_601 } }), { ...inputs, lock: "locked" })?.kind).toBe("tooLittle");
  });

  it("coins still held from an earlier round and nothing else to mix: Return to Core on the CoinJoin page first", () => {
    const held = { ...status().balances, heldFromMixing: 20_000_200, heldReturnable: 20_000_200, plainMixable: 0, mixableUnfinished: 0 };
    const expected = {
      kind: "held",
      short: "Coins still held",
      reason: "0.20000200 tDASH is held from an earlier round. Return it to your wallet on the CoinJoin page, then resume.",
    };
    expect(resumeView(status({ balances: held }), inputs)).toEqual(expected);
    // The engine counts held denominations as unfinished too: up to the held amount, they may all be held.
    expect(resumeView(status({ balances: { ...held, mixableUnfinished: 10_000_100 } }), inputs)).toEqual(expected);
    // Discreet mode masks the held amount.
    expect(resumeView(status({ balances: held }), { ...inputs, masked: "*** tDASH" })?.reason).toMatch(/^\*\*\* tDASH is held/);
    // Held coins beside coins mixing can use: it resumes with those, and the held ones wait.
    expect(resumeView(status({ balances: { ...held, plainMixable: 100_000_000 } }), inputs)?.kind).toBe("resume");
    expect(resumeView(status({ balances: { ...held, mixableUnfinished: 30_000_000 } }), inputs)?.kind).toBe("resume");
    // A held coin too small to return is not named: the CoinJoin page offers no way to return it.
    expect(resumeView(status({ balances: { ...held, heldFromMixing: 20_000, heldReturnable: 0 } }), inputs)?.kind).toBe("resume");
    expect(resumeView(status({ balances: { ...held, heldFromMixing: 20_010_200 } }), inputs)).toEqual(expected);
    // Too little in the wallet comes first: returning held coins to Core does not add to it.
    expect(resumeView(status({ balances: held, unavailable: { kind: "insufficientFunds", minDuffs: 162_601 } }), inputs)?.kind).toBe("tooLittle");
  });

  it("turned off in Settings: Open Settings; watch-only: why, no button", () => {
    expect(resumeView(status({ unavailable: { kind: "disabled" } }), inputs)).toEqual({ kind: "settings", short: CoinJoinText.disabledTitle, reason: CoinJoinText.disabled });
    expect(resumeView(status({ unavailable: { kind: "watchOnly" } }), inputs)).toEqual({ kind: "watchOnly", short: CoinJoinText.watchOnly, reason: CoinJoinText.watchOnly });
  });

  it("a refused start says why (D9), for each refusal the engine has", () => {
    expect(actionFailureText(appError("coinjoin.vault_locked"), amount)).toBe("Unlock the wallet and try again.");
    expect(actionFailureText(appError("coinjoin.move_running"), amount)).toBe(CoinJoinText.moveRunning);
    expect(actionFailureText(appError("coinjoin.insufficient_funds"), amount)).toBe("You don't have enough Dash to mix.");
  });
});

describe("levels (D2)", () => {
  it("maps rounds to Intermediate, Advanced or Custom", () => {
    expect(levelOf(4)).toBe("intermediate");
    expect(levelOf(8)).toBe("advanced");
    expect(levelOf(6)).toBe("custom");
    expect(CoinJoinText.custom(6)).toBe("Custom: 6 rounds");
  });
});

describe("checkSettings (D11)", () => {
  const current = LIMITS.defaults;
  it("takes the form within the engine's ranges", () => {
    expect(checkSettings({ ...formOf(current), rounds: "8", targetAmountDash: "2,500" }, current, LIMITS)).toEqual({ ok: { ...current, rounds: 8, targetAmountDash: 2500 } });
  });

  it("names the first field out of range", () => {
    expect(checkSettings({ ...formOf(current), rounds: "1" }, current, LIMITS)).toEqual({ field: "rounds", text: "Mixing rounds must be a whole number from 2 to 16." });
    expect(checkSettings({ ...formOf(current), targetAmountDash: "1.5" }, current, LIMITS)).toMatchObject({ field: "targetAmountDash" });
    expect(checkSettings({ ...formOf(current), maxSessions: "" }, current, LIMITS)).toMatchObject({ field: "maxSessions" });
    // A comma only as a thousands separator.
    expect(checkSettings({ ...formOf(current), targetAmountDash: "2,5,00" }, current, LIMITS)).toMatchObject({ field: "targetAmountDash" });
    expect(checkSettings({ ...formOf(current), denomsHardCap: "100001" }, current, LIMITS)).toEqual({
      field: "denomsHardCap",
      text: "Maximum must be a whole number from 10 to 100,000.",
    });
  });

  it("shows range bounds the form accepts, whatever the system's number format", () => {
    const Real = Intl.NumberFormat;
    const german = vi.spyOn(Intl, "NumberFormat").mockImplementation(function (locale?: string | string[], options?: Intl.NumberFormatOptions) {
      return new Real(locale ?? "de-DE", options);
    } as typeof Intl.NumberFormat);
    const realToLocale = Number.prototype.toLocaleString;
    const germanNumbers = vi.spyOn(Number.prototype, "toLocaleString").mockImplementation(function (this: number, locale?: Intl.LocalesArgument, options?: Intl.NumberFormatOptions) {
      return realToLocale.call(this, locale ?? "de-DE", options);
    });
    try {
      const wrong = checkSettings({ ...formOf(current), denomsHardCap: "5" }, current, LIMITS);
      expect(wrong).toEqual({ field: "denomsHardCap", text: "Maximum must be a whole number from 10 to 100,000." });
      const [, low, high] = /from (\S+) to (\S+)\.$/.exec("text" in wrong ? wrong.text : "")!;
      expect(checkSettings({ ...formOf(current), denomsHardCap: high }, current, LIMITS)).toMatchObject({ ok: { denomsHardCap: 100000 } });
      expect(checkSettings({ ...formOf(current), denomsHardCap: low }, current, LIMITS)).toMatchObject({ field: "denomsGoal" });
    } finally {
      german.mockRestore();
      germanNumbers.mockRestore();
    }
  });

  it("refuses a target above the maximum", () => {
    expect(checkSettings({ ...formOf(current), denomsGoal: "400" }, current, LIMITS)).toEqual({ field: "denomsGoal", text: "Target can't be above Maximum." });
  });
});

describe("texts", () => {
  it("D9: a failed start says why", () => {
    expect(actionFailureText(appError("coinjoin.vault_locked"), amount)).toBe(CoinJoinText.vaultLocked);
    expect(actionFailureText(appError("coinjoin.disabled"), amount)).toBe(CoinJoinText.disabled);
    expect(actionFailureText(appError("coinjoin.watch_only"), amount)).toBe(CoinJoinText.watchOnly);
    expect(actionFailureText(appError("coinjoin.insufficient_funds", { kind: "limit", duffs: 162_601 }), amount)).toBe(
      "You need at least 0.00162601 tDASH to mix.",
    );
  });

  it("D11: a refused setting says it was not saved", () => {
    expect(settingsFailureText({ code: "invalid_argument", message: "rounds = 1 is outside 2..=16", data: null })).toBe(
      "Not saved: This isn't accepted. Check it and try again.",
    );
  });

  it("announces the state, and a stop's reason, not the moving status line", () => {
    expect(announcement(view(status({ state: "mixing", status: { kind: "signing" } })))).toBe(CoinJoinText.mixing);
    expect(announcement(view(status({ stopReason: "vaultLocked" })))).toBe(`${CoinJoinText.stopped}. ${CoinJoinText.stoppedLocked}`);
    expect(announcement(view(status({ unavailable: { kind: "insufficientFunds", minDuffs: 162_601 } })))).toContain("You need at least");
  });

  it("the lock line follows the vault", () => {
    expect(lockLine("unlockedMixingOnly")).toBe(CoinJoinText.mixingOnly);
    expect(lockLine("unlocked")).toBeNull();
    expect(lockLine("unencrypted")).toBeNull();
  });
});

describe("pageFacts (the CoinJoin page's status)", () => {
  const notStarted = status({ amountAndRounds: { amount: 100_000_000_000, rounds: 4, insufficientInputs: false }, progress: { overallPercent: 0, denominatedPercent: 0, partiallyMixedPercent: 0, mixedPercent: 0, averageRounds: 0 }, balances: { ...status().balances, fullyMixed: 0 } });

  it("shows no target and no bar before a run: the default target is not the user's", () => {
    const v = view(notStarted);
    expect(v.mixed).toBe("0.00000000 tDASH of 1000.00000000 tDASH");
    const page = pageFacts(v, amount(0));
    expect(page).toMatchObject({ state: "off", percent: null, mixed: "0.00000000 tDASH mixed" });
    expect(page.action).toEqual(v.action);
  });

  it("keeps the progress toward the target while a run is going", () => {
    const mixing = view(status({ state: "mixing", status: { kind: "mixingInProgress" } }));
    expect(pageFacts(mixing, amount(25_000_000))).toBe(mixing);
  });

  it("keeps the progress once mixing has made some, after a stop by the user, a lock or an error", () => {
    const stopped = view(status({ stopReason: "userRequested" }));
    expect(pageFacts(stopped, amount(25_000_000))).toBe(stopped);
    expect(pageFacts(stopped, amount(25_000_000))).toMatchObject({ percent: 25, mixed: "0.25000000 tDASH of 1.00000000 tDASH" });
    const locked = view(status({ stopReason: "vaultLocked" }));
    expect(pageFacts(locked, amount(25_000_000))).toMatchObject({ state: "locked", percent: 25 });
  });

  it("keeps the progress when only partly mixed coins show it: 0 % of the target, not the mixed balance alone", () => {
    const partly = view(status({ stopReason: "userRequested", balances: { ...status().balances, fullyMixed: 0 }, progress: { ...status().progress, overallPercent: 14 } }));
    expect(partly).toMatchObject({ title: CoinJoinText.stopped, percent: 0 });
    expect(pageFacts(partly, amount(0))).toBe(partly);
  });

  it("says nothing while there is no status", () => {
    expect(pageFacts(view(undefined), null)).toMatchObject({ state: "loading", mixed: null });
  });
});
