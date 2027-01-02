// The registration wizard's view model (DP1-09), by parity ID: IOS-066 (choose a username, its
// checklist and availability), IOS-067 (the cost and Confirm), IOS-068 (the progress and result
// screens), and the design's R1–R11.

import { describe, expect, it } from "vitest";
import type { NameAvailability, RegistrationFailure, RegistrationQuote, RegistrationStatus, UsernameCheck } from "../api/generated/types";
import { appError } from "../onboarding/testWorld";
import {
  foundModel,
  availabilityLine,
  canChoose,
  confirmModel,
  isRunning,
  namedModel,
  pendingModel,
  phoneOffer,
  REG_COPY,
  holdsIdentity,
  screenModel,
  platformRefusalText,
  startErrorText,
  type ScreenInputs,
} from "./registration";
import { INSTANT_COPY } from "./instantOffer";
import { PAY_WITH_COPY } from "./payWith";
import { COPY, heldWithBoth, waitLine } from "./status";
import { t } from "../i18n";
import { installDeviceBridge, webDeviceInfo } from "../app/device";

const ANDROID_AGENT = "Mozilla/5.0 (Linux; Android 15; Pixel 9) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0 Mobile Safari/537.36";
const MAC_AGENT = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko)";

const amount = (duffs: number) => `${duffs / 1e8} tDASH`;
const VOTE = "1 hour 30 minutes";

const check = (valid: boolean, contested = false): UsernameCheck => ({ valid, normalized: "x", contested, rules: [] });

const quote = (q: Partial<RegistrationQuote> = {}): RegistrationQuote => ({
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
  ...q,
});

const row = (r: Partial<RegistrationStatus> = {}): RegistrationStatus => ({
  draft: "reg-1",
  phase: "fundingSent",
  label: "alice",
  temporaryLabel: null,
  identity: null,
  txid: "f0".repeat(32),
  waiting: "instantSend",
  holdsKey: true,
  running: true,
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
  ...r,
});

const failure = (code: string, f: Partial<RegistrationFailure> = {}): RegistrationFailure => ({
  phase: "fundingSent",
  code,
  retryable: true,
  needed: null,
  available: null,
  ...f,
});

const I: ScreenInputs = { contestPending: false, contestEndsAt: null, date: (s) => `day ${s}`, amount, discreet: false };
const kinds = (r: RegistrationStatus, i: ScreenInputs = I) => {
  const m = screenModel(r, i);
  return [m.kind, ...m.actions.map((a) => a.kind)];
};

describe("IOS-066 step 1: the checklist and availability (F4, D3, D16)", () => {
  it("says nothing of availability until the label is valid, then Checking… while the typing settles", () => {
    expect(availabilityLine(check(false), undefined, false)).toBeNull();
    expect(availabilityLine(undefined, undefined, true)).toBeNull();
    expect(availabilityLine(check(true), undefined, true)).toEqual({ text: "Checking…", tone: "pending" });
    expect(availabilityLine(check(true), { kind: "available", contested: false, votePollMs: null }, true)).toMatchObject({ tone: "pending" });
  });

  it("each answer has its line; taken, locked and invalid are problems", () => {
    expect(availabilityLine(check(true), { kind: "available", contested: false, votePollMs: null }, false)).toEqual({ text: "Username available", tone: "ok" });
    expect(availabilityLine(check(true), { kind: "taken", owner: null }, false)).toMatchObject({ text: "Username taken", tone: "problem" });
    expect(availabilityLine(check(true), { kind: "locked" }, false)).toMatchObject({ tone: "problem" });
    expect(availabilityLine(check(true), { kind: "invalid", rules: ["minLength"] }, false)).toMatchObject({ tone: "problem" });
    expect(availabilityLine(check(true), { kind: "contestOpen", endsAt: null, contenders: 1, joinable: true }, false)?.text).toMatch(/Someone else asked/);
    expect(availabilityLine(check(true), { kind: "unknown" }, false)).toMatchObject({ text: "Could not check availability. You can still continue.", tone: "neutral" });
  });

  it("a voted name never reads as simply available: its vote, how long and about how much, in the one line", () => {
    const vote = { duration: "2 weeks", fee: "0.25 tDASH" };
    const free: NameAvailability = { kind: "available", contested: true, votePollMs: null };
    expect(availabilityLine(check(true), free, false, undefined, vote)).toEqual({ text: "Needs a vote (2 weeks). Fee: about 0.25 tDASH.", tone: "vote" });
    expect(availabilityLine(check(true), free, false, undefined, { ...vote, fee: null })).toEqual({ text: "Needs a vote (2 weeks).", tone: "vote" });
    expect(availabilityLine(check(true), { kind: "contestOpen", endsAt: null, contenders: 1, joinable: true }, false, undefined, vote)?.text).toBe("Someone else asked for this username. Needs a vote (2 weeks). Fee: about 0.25 tDASH.");
    const untimed = { ...vote, duration: null };
    expect(availabilityLine(check(true), { kind: "contestOpen", endsAt: null, contenders: 1, joinable: true }, false, undefined, untimed)?.text).toBe("Someone else asked for this username. This username goes to a vote. Fee: about 0.25 tDASH.");
    expect(availabilityLine(check(true), { kind: "taken", owner: null }, false, undefined, vote)).toMatchObject({ text: "Username taken", tone: "problem" });
    expect(availabilityLine(check(true), free, true, undefined, vote)).toMatchObject({ tone: "pending" });
  });

  it("D3: Continue on available, an open contest or an unknown answer; never while pending or refused", () => {
    expect(canChoose(check(true), { kind: "available", contested: true, votePollMs: null }, false)).toBe(true);
    expect(canChoose(check(true), { kind: "contestOpen", endsAt: 1, contenders: 2, joinable: true }, false)).toBe(true);
    expect(canChoose(check(true), { kind: "unknown" }, false)).toBe(true);
    expect(canChoose(check(true), { kind: "available", contested: false, votePollMs: null }, true)).toBe(false);
    expect(canChoose(check(true), undefined, false)).toBe(false);
    expect(canChoose(check(false), { kind: "available", contested: false, votePollMs: null }, false)).toBe(false);
    const refusals: NameAvailability[] = [{ kind: "taken", owner: null }, { kind: "locked" }, { kind: "invalid", rules: [] }];
    for (const refused of refusals)
      expect(canChoose(check(true), refused, false), refused.kind).toBe(false);
  });
});

describe("IOS-067 step 2: the cost (D2, D5)", () => {
  it("the quote's total in Dash", () => {
    expect(confirmModel(quote(), amount)).toEqual({ cost: "0.0300226 tDASH", label: "Total", lines: [], shortfall: null });
  });

  it("a voted name's one line: the vote and what a lost one costs, a new identity's payment or the voting fee alone", () => {
    expect(REG_COPY.confirm.vote(VOTE)).toBe("Goes to a vote for 1 hour 30 minutes. If someone else gets it or it's blocked, the payment isn't returned.");
    expect(REG_COPY.confirm.voteFee(VOTE)).toBe("Goes to a vote for 1 hour 30 minutes. If someone else gets it or it's blocked, the voting fee isn't returned.");
    expect(REG_COPY.confirm.vote(null)).toBe("This username goes to a vote. If someone else gets it or it's blocked, the payment isn't returned.");
    expect(REG_COPY.confirm.voteFee(null)).toBe("This username goes to a vote. If someone else gets it or it's blocked, the voting fee isn't returned.");
  });

  it("a phone's card: the name's price, the network fee and the total, and the contact requests its credit pays for", () => {
    const q = quote({ remainingCredits: "1000000000" });
    expect(phoneOffer(q, "500000")).toEqual({ priceDuffs: q.lockDuffs, feeDuffs: q.feeDuffs, totalDuffs: q.totalDuffs, requests: 2000 });
    expect(phoneOffer(q, undefined)?.requests).toBeNull();
    expect(phoneOffer(q, "0")?.requests).toBeNull();
    expect(phoneOffer(quote({ remainingCredits: "0" }), "500000")?.requests).toBeNull();
  });

  it("a phone's card is for Dash wallet quotes only: Platform and Shielded quotes keep their own lines", () => {
    const platform = { fundingCredits: "2000000000", feeCredits: "41500001", feeReserveCredits: "124500000", debitCredits: "2124500000" };
    expect(phoneOffer(quote({ platform }), "500000")).toBeNull();
    // A Shielded quote whose balance cannot pay has no denomination: it is still not the Dash wallet's.
    expect(phoneOffer(quote({ readiness: { denomination: null, checks: [], readyAt: null, poolNotes: null, poolRequired: 250, change: null } }), "500000")).toBeNull();
  });

  it("D5: a shortfall when what the funding can spend now is below the total, none at exactly the total", () => {
    expect(confirmModel(quote({ availableDuffs: 3_002_259 }), amount).shortfall).toBe("You need at least 0.0300226 tDASH to create this username.");
    expect(confirmModel(quote({ availableDuffs: 3_002_260 }), amount).shortfall).toBeNull();
  });

  it("a payment that needs too many coins says to combine them, and the shortfall goes first", () => {
    expect(confirmModel(quote({ tooManyCoins: true }), amount).shortfall).toBe(t("errors.detail.combineFirst"));
    expect(confirmModel(quote({ tooManyCoins: true, availableDuffs: 3_002_259 }), amount).shortfall).toContain("You need at least");
  });

  it("C-funding F9: from the Platform balance, the most that leaves it (the grant's cap, up to), the identity's funding and the fee bound", () => {
    const platform = { fundingCredits: "2000000000", feeCredits: "41500001", feeReserveCredits: "481500001", debitCredits: "2481500001" };
    const model = confirmModel(quote({ totalDuffs: 0, availableDuffs: 0, platform }), amount);
    expect(model).toEqual({
      cost: "0.02481501 tDASH",
      label: "Total, up to",
      cap: "0.02481501 tDASH",
      lines: ["Up to 0.02481501 tDASH leaves your Platform balance, including a fee of up to 0.00481501 tDASH. Your DashPay balance starts at 0.02 tDASH."],
      shortfall: null,
    });
  });

  it("a voted name from the Platform balance: Details says what the username takes from the DashPay balance and what stays", () => {
    const platform = { fundingCredits: "23000000000", feeCredits: "41500000", feeReserveCredits: "481500000", debitCredits: "23481500000" };
    const lines = (remainingCredits: string) => confirmModel(quote({ contested: true, totalDuffs: 0, availableDuffs: 0, remainingCredits, platform }), amount).lines;
    expect(lines("500000000")).toEqual([
      "Up to 0.234815 tDASH leaves your Platform balance, including a fee of up to 0.004815 tDASH. Your DashPay balance starts at 0.23 tDASH.",
      "The username and profile are paid from 0.23 tDASH. About 0.005 tDASH stays in your DashPay balance for contacts and profile changes.",
    ]);
    expect(lines("0")[1]).toBe("The username and profile are paid from 0.23 tDASH.");
  });
});

describe("C-funding F20: Confirm from the Shielded balance", () => {
  const readiness = (change: string | null) => ({ denomination: "3000000000", checks: [], readyAt: null, poolNotes: null, poolRequired: 250, change });
  // The denomination 0.03, the names and the profile 0.007, the fee 0.003: 0.02 left.
  const shielded = (change: string | null, remainingCredits = "2000000000") =>
    quote({ totalDuffs: 0, availableDuffs: 0, remainingCredits, writesCredits: "700000000", grant: { maxDuffs: 0, maxCredits: "3000000000" }, readiness: readiness(change) });

  it("the denomination is the total; under it the fee, the start and what stays, and the change returning to this wallet's Shielded balance", () => {
    expect(confirmModel(shielded("7000000000"), amount)).toEqual({
      cost: "0.03 tDASH",
      label: "Total",
      lines: [
        "Network fee: about 0.003 tDASH.",
        "The username and profile are paid from 0.027 tDASH. About 0.02 tDASH stays in your DashPay balance for contacts and profile changes.",
        "0.07 tDASH returns to your Shielded balance after the next sync.",
      ],
      shortfall: null,
    });
  });

  it("no change line at zero change; the whole balance says so", () => {
    expect(confirmModel(shielded("0"), amount, 5_000_000).lines).toHaveLength(2);
    expect(confirmModel(shielded("0"), amount, 3_000_000).lines[2]).toBe("This uses your whole Shielded balance.");
  });

  it("a quote nothing can pay has no total: never 0", () => {
    const q = { ...shielded(null), readiness: { ...readiness(null), denomination: null } };
    expect(confirmModel(q, amount)).toEqual({ cost: null, label: "Total", lines: [], shortfall: null });
  });

  it("discreet mode tells nothing of the Shielded balance: no change line, no whole-balance line", () => {
    expect(confirmModel(shielded("7000000000"), amount, 10_000_000, true).lines).toHaveLength(2);
    expect(confirmModel(shielded("0"), amount, 3_000_000, true).lines).toHaveLength(2);
  });

  it("drops the credits-left clause at or below zero", () => {
    expect(confirmModel(shielded("0", "0"), amount).lines[1]).toBe("The username and profile are paid from 0.007 tDASH.");
  });
});

describe("IOS-068 the progress and result screens (R1–R11)", () => {
  it("R1: a running row: its step and wait, busy, Let me know when it's done", () => {
    const m = screenModel(row(), I);
    expect(m).toMatchObject({ kind: "progress", busy: true, step: { n: 1 } });
    expect(m.lines).toEqual(["Waiting for the network to confirm the payment.", REG_COPY.progress.close]);
    expect(m.actions).toEqual([{ kind: "home", label: "Let me know when it's done" }]);
    expect(isRunning(row())).toBe(true);
  });

  it("R2, R3: an idle row waits for Continue's grant or the full unlock (D12)", () => {
    expect(kinds(row({ waiting: "authorize", holdsKey: false }))).toEqual(["paused", "continue"]);
    expect(kinds(row({ waiting: "unlock", holdsKey: false }))).toEqual(["unlock", "unlock"]);
    expect(isRunning(row({ waiting: "authorize" }))).toBe(false);
    expect(isRunning(row({ waiting: "unlock" }))).toBe(false);
  });

  it("#685: a held Platform payment's screen offers Continue, then Move to Dash wallet", () => {
    const m = screenModel(row({ waiting: "paymentHeld", running: false, fundsCommitted: true, fromPlatform: true }), I);
    expect(m).toMatchObject({ kind: "held", busy: false, step: { n: 1 } });
    expect(m.lines).toEqual([heldWithBoth()]);
    expect(m.actions).toEqual([
      { kind: "continue", label: "Continue" },
      { kind: "moveToCore", label: "Move to Dash wallet" },
    ]);
  });

  it("F12: a Shielded payment no run checks (after a relaunch) is paused, Continue; a run's is progress", () => {
    const idle = row({ waiting: "paymentUnknown", running: false, fundsCommitted: true, fromShielded: true });
    const m = screenModel(idle, I);
    expect(m).toMatchObject({ kind: "paused", busy: false });
    expect(m.lines).toEqual([waitLine(idle)]);
    expect(waitLine(idle)).toMatch(/Choose Continue to check it/);
    expect(m.actions).toEqual([{ kind: "continue", label: "Continue" }]);
    expect(isRunning(idle)).toBe(false);
    const running = { ...idle, running: true };
    expect(kinds(running)).toEqual(["progress", "home"]);
    expect(waitLine(running)).toBe("Checking whether the payment from your Shielded balance went through.");
    expect(isRunning(running)).toBe(true);
    // A Platform payment's unknown outcome is unchanged.
    expect(kinds({ ...idle, fromShielded: false, fromPlatform: true })[0]).toBe("progress");
  });

  it("D21, D26: an idle row waiting for a proof (after a relaunch) is paused, Continue", () => {
    expect(kinds(row({ waiting: "chainLock", running: false }))).toEqual(["paused", "continue"]);
    expect(isRunning(row({ waiting: "chainLock", running: false }))).toBe(false);
    // A run is progress and polled whether or not it holds a key of its own (review r2 H1).
    for (const holdsKey of [true, false]) {
      expect(kinds(row({ waiting: "chainLock", holdsKey }))[0]).toBe("progress");
      expect(isRunning(row({ waiting: "instantSend", holdsKey }))).toBe(true);
    }
    expect(kinds(row({ phase: "nameRequested", waiting: null, holdsKey: false }))[0]).toBe("progress");
  });

  it("D23: a draft started here and not read yet is busy, never the Join page", () => {
    expect(pendingModel()).toMatchObject({ kind: "progress", busy: true, step: null, actions: [{ kind: "home" }] });
    // A failed read is not busy forever (review r2 L2).
    expect(pendingModel(true)).toMatchObject({ busy: false, lines: [REG_COPY.progress.readFailed], actions: [{ kind: "home" }] });
  });

  it("R4, R5: funds waiting for a decision say they are safe and point to Repair", () => {
    const unknown = screenModel(row({ waiting: "fundingUnknown" }), I);
    expect([unknown.kind, ...unknown.actions.map((a) => a.kind)]).toEqual(["repair", "repair"]);
    expect(unknown.lines).toEqual([COPY.repair.unknown, REG_COPY.recovery]);
    const finish = screenModel(row({ waiting: "needsFinish" }), I);
    expect([finish.kind, ...finish.actions.map((a) => a.kind)]).toEqual(["repair", "finish", "repair"]);
    expect(finish.lines).toContain(REG_COPY.recovery);
    // A failed row whose funding is unknown is that first.
    expect(kinds(row({ phase: "failed", waiting: "fundingUnknown", failure: failure("registration.islock_timeout", { retryable: false }) }))[0]).toBe("repair");
  });

  it("R6: retryable: Continue; Choose another username only while nothing is committed (D7)", () => {
    const funded = screenModel(row({ phase: "failed", waiting: null, failure: failure("platform.unavailable") }), I);
    expect([funded.kind, ...funded.actions.map((a) => a.kind)]).toEqual(["retry", "continue"]);
    expect(funded.lines).toContain(REG_COPY.recovery);
    const unfunded = row({ phase: "failed", waiting: null, fundsCommitted: false, failure: failure("registration.funding_insufficient", { needed: "3002260", available: "1000000" }) });
    expect(kinds(unfunded)).toEqual(["retry", "continue", "another"]);
    expect(screenModel(unfunded, I).lines).toContain("Not enough Dash to pay for the username: 0.0300226 tDASH needed, 0.01 tDASH available.");
    expect(screenModel(unfunded, { ...I, discreet: true }).lines.join(" ")).not.toContain("0.01 tDASH");
  });

  it("on a phone, a funded row's short recovery line stands only beside Open Repair; a retry without it keeps the way to finish", () => {
    installDeviceBridge({ info: webDeviceInfo(ANDROID_AGENT, "") });
    try {
      const full = t("dashpay.registration.recovery");
      expect(full).toContain("Tools ▸ Repair");
      const states = {
        fundingUnknown: screenModel(row({ waiting: "fundingUnknown" }), I),
        needsFinish: screenModel(row({ waiting: "needsFinish" }), I),
        stopped: screenModel(row({ phase: "failed", waiting: null, failure: failure("registration.islock_timeout", { retryable: false }) }), I),
        retry: screenModel(row({ phase: "failed", waiting: null, failure: failure("platform.unavailable") }), I),
      };
      for (const [name, model] of Object.entries(states)) {
        const repair = model.actions.some((a) => a.kind === "repair");
        expect(repair, name).toBe(name !== "retry");
        expect(model.lines, name).toContain(repair ? "Your funds are safe." : full);
        expect(model.lines, name).not.toContain(repair ? full : "Your funds are safe.");
      }
    } finally {
      installDeviceBridge({ info: webDeviceInfo(MAC_AGENT, "") });
    }
  });

  it("R7, R8: failed for good: another username if nothing is committed, else the recovery copy and Repair", () => {
    // The wallet's own identity was found: it is shown, and no new one is offered.
    expect(foundModel("alice")).toMatchObject({ lines: ["Your username is @alice.", "It was created in another app or before this wallet was restored."], actions: [{ kind: "profile" }] });
    expect(foundModel(null).lines).toHaveLength(1);
    expect(kinds(row({ phase: "failed", waiting: null, fundsCommitted: false, failure: failure("registration.identity_found", { retryable: false }) }))).toEqual(["found", "profile"]);
    expect(kinds(row({ phase: "failed", waiting: null, fundsCommitted: false, failure: failure("registration.unsupported", { retryable: false }) }))).toEqual([
      "failed",
      "another",
    ]);
    const stopped = screenModel(row({ phase: "failed", waiting: null, failure: failure("registration.islock_timeout", { retryable: false }) }), I);
    expect([stopped.kind, ...stopped.actions.map((a) => a.kind)]).toEqual(["stopped", "repair", "another"]);
    expect(stopped.lines).toContain(REG_COPY.recovery);
  });

  it("C-funding F10: a paid failure from the Platform balance says what was kept, and offers a new registration", () => {
    const refunded = screenModel(row({ phase: "failed", waiting: null, fundsCommitted: false, fromPlatform: true, failure: failure("registration.refunded", { retryable: false }) }), I);
    expect([refunded.kind, refunded.title, ...refunded.actions.map((a) => `${a.kind}:${a.label}`)]).toEqual(["failed", "Registration failed", "another:Start a new registration"]);
    expect(refunded.lines).toEqual(["The username couldn't be created. A fee and a penalty were taken from your Platform balance; the rest is untouched."]);
    // Another failure keeps its label.
    const failed = screenModel(row({ phase: "failed", waiting: null, fundsCommitted: false, fromPlatform: true, failure: failure("platform.timeout", { retryable: false }) }), I);
    expect(failed.actions.map((a) => `${a.kind}:${a.label}`)).toEqual(["another:Choose another username"]);
  });

  it("C-funding F12: a Shielded payment whose coins were spent with no identity claims no refund and offers a new registration", () => {
    const consumed = screenModel(row({ phase: "failed", waiting: null, fundsCommitted: false, fromShielded: true, failure: failure("registration.payment_consumed", { retryable: false }) }), I);
    expect([consumed.kind, consumed.title, ...consumed.actions.map((a) => `${a.kind}:${a.label}`)]).toEqual(["failed", "Registration failed", "another:Start a new registration"]);
    expect(consumed.lines).toEqual([t("dashpay.failure.consumedShielded")]);
    expect(consumed.lines[0]).toMatch(/another device using this recovery phrase spent them/);
    expect(consumed.lines.join(" ")).not.toContain("registration.payment_consumed");
  });

  it("C-funding F12: Shielded funds another device registered with show that identity, and offer no second one", () => {
    const elsewhere = row({ phase: "failed", waiting: null, fundsCommitted: false, fromShielded: true, failure: failure("registration.registered_elsewhere", { retryable: false }) });
    expect(screenModel(elsewhere, { ...I, mainName: "alice" })).toMatchObject({
      kind: "found",
      title: "You already have a DashPay identity",
      lines: ["Your username is @alice.", t("dashpay.failure.registeredElsewhere")],
      actions: [{ kind: "profile" }],
    });
    expect(kinds(elsewhere)).toEqual(["found", "profile"]);
    expect(screenModel(elsewhere, { ...I, hasIdentity: false })).toMatchObject({
      kind: "failed",
      title: "Registration failed",
      lines: [t("dashpay.failure.registeredElsewhereMissing")],
      actions: [{ kind: "findIdentity", label: "Find my identities" }, { kind: "wallet", label: "Go to wallet" }],
    });
  });

  it("C-funding F12: an identity whose summary is unread or can't be read is not said to be missing", () => {
    const none = { main: undefined, mainUnread: false, mainFailed: false };
    expect(holdsIdentity(none)).toBe(false);
    expect(holdsIdentity({ main: undefined })).toBe(false);
    expect(holdsIdentity({ ...none, mainUnread: true })).toBe(true);
    expect(holdsIdentity({ ...none, mainFailed: true })).toBe(true);
  });

  it("F22: a Platform run stopped by a changed plan says so in its own words and goes back to Confirm", () => {
    const changed = screenModel(row({ phase: "failed", waiting: null, fundsCommitted: false, fromPlatform: true, failure: failure("registration.quote_changed", { retryable: false }) }), I);
    expect([changed.kind, changed.title, ...changed.actions.map((a) => `${a.kind}:${a.label}`)]).toEqual(["failed", "Registration failed", "reconfirm:Review the fee"]);
    expect(changed.lines).toEqual(["The username wasn't paid for. If you moved Dash to your Dash wallet for it, it's there now, less the move's fee. Review the fee and confirm to try again."]);
    expect(changed.lines).not.toContain(t("dashpay.registration.startError.quoteChanged"));
    expect(changed.lines.join(" ")).not.toContain("registration.quote_changed");
  });

  it("R9, R10, R11: done greets the name; a refused name keeps the identity; a contested one shows the vote", () => {
    const done = screenModel(row({ phase: "done", waiting: null, identity: "A" }), I);
    expect(done).toMatchObject({
      kind: "done",
      title: "Welcome to DashPay, @alice",
      lines: [],
      step: null,
      busy: false,
      actions: [{ kind: "wallet", label: "Go to wallet" }],
    });
    const taken = screenModel(row({ phase: "done", waiting: null, identity: "A", nameFailure: "name.taken" }), I);
    expect(taken).toMatchObject({ kind: "nameFailed", title: "Your account is ready", lines: ["@alice could not be registered. Username was taken by another user."] });
    expect(taken.actions.map((a) => a.kind)).toEqual(["another"]);
    expect(kinds(row({ phase: "done", waiting: null }), { ...I, contestPending: true, contestEndsAt: 7 })).toEqual(["voting", "done", "votingInfo"]);
    expect(screenModel(row({ phase: "contested", waiting: null, contestEndsAt: 9 }), I).lines).toEqual([REG_COPY.voting.message("alice"), "Results on day 9."]);
    expect(isRunning(row({ phase: "done", waiting: null }))).toBe(false);
  });

  it("D6: a name from credits ends registered or with its contest", () => {
    expect(namedModel("bob", { kind: "registered" }, I.date)).toMatchObject({ kind: "done", title: "Welcome to DashPay, @bob" });
    expect(namedModel("bob", { kind: "contestStarted", endsAt: 5 }, I.date)).toMatchObject({ kind: "voting", lines: [REG_COPY.voting.message("bob"), "Results on day 5."] });
    expect(namedModel("bob", { kind: "contestStarted", endsAt: null }, I.date).lines[1]).toBe(COPY.voting.notify);
  });
});

describe("R11 with an instant username beside the vote (D4 reversed)", () => {
  const contested = row({ phase: "contested", waiting: null, identity: "A", temporaryLabel: "alice2", contestEndsAt: 9 });

  it("registered: iOS's success line", () => {
    const m = screenModel(contested, { ...I, temporary: "owned" });
    expect(m.lines).toEqual([REG_COPY.voting.message("alice"), "Results on day 9.", INSTANT_COPY.success("alice2", "alice")]);
    expect(m.actions.map((a) => a.kind)).toEqual(["done", "votingInfo"]);
  });

  it("refused: its failure line, Try again first", () => {
    const m = screenModel(contested, { ...I, temporary: "failed" });
    expect(m.lines.at(-1)).toBe(INSTANT_COPY.failure("alice2"));
    expect(m.actions.map((a) => a.kind)).toEqual(["instantRetry", "done", "votingInfo"]);
    expect(m.actions[0].label).toBe("Try again");
    // A done row whose contest is open says the same.
    expect(screenModel({ ...contested, phase: "done" }, { ...I, contestPending: true, temporary: "failed" }).actions[0].kind).toBe("instantRetry");
  });

  it("not known yet, or none asked: neither line", () => {
    expect(screenModel(contested, { ...I, temporary: null }).lines).toHaveLength(2);
    expect(screenModel({ ...contested, temporaryLabel: null }, { ...I, temporary: "failed" }).lines).toHaveLength(2);
  });

  it("D13: an instant username from credits while a vote runs says iOS's success line", () => {
    expect(namedModel("alice2", { kind: "registered" }, I.date, "alice").lines.at(-1)).toBe(INSTANT_COPY.success("alice2", "alice"));
    expect(namedModel("alice2", { kind: "registered" }, I.date).lines.join(" ")).not.toContain("reachable");
  });
});

describe("refusals of a start", () => {
  it("shows the network unit and masks the held amount when a start fails", () => {
    const display = { chain: "test" as const, masked: () => "••••" };
    const text = (e: unknown) => startErrorText(e, amount, true, false, false, display);
    expect(text(appError("registration.coins_locked"))).toContain("1,000 or 4,000 tDASH");
    const short = appError("registration.funding_insufficient", { kind: "duffs", needed: 3_002_260, available: 1_000_000, held: 50_000, heldReason: "unavailable" });
    expect(text(short)).toBe("Not enough Dash to pay for the username: 0.0300226 tDASH needed. Another •••• isn't available yet. Try again later.");
  });

  it("say the amounts unless discreet, and the m4 copy for a recent unknown funding", () => {
    const short = appError("registration.funding_insufficient", { kind: "duffs", needed: 3_002_260, available: 1_000_000 });
    expect(startErrorText(short, amount)).toBe("Not enough Dash to pay for the username: 0.0300226 tDASH needed, 0.01 tDASH available.");
    expect(startErrorText(short, amount, true)).toBe("Not enough Dash to pay for the username: 0.0300226 tDASH needed.");
    expect(startErrorText(appError("registration.funding_unknown_recent", { kind: "draftWait", draft: "d", waitSecs: 600 }), amount)).toBe(
      "The earlier registration's payment may still go through. Try again in 10 minutes.",
    );
    expect(startErrorText(appError("registration.funding_unknown_recent", { kind: "draftWait", draft: "d", waitSecs: 25 * 3600 }), amount)).toBe(
      "The earlier registration's payment may still go through. Try again in 25 hours.",
    );
    expect(startErrorText(appError("registration.funding_unknown_recent", { kind: "draftWait", draft: "d", waitSecs: null }), amount)).toMatch(/can't yet tell/);
    expect(startErrorText(appError("name.taken"), amount)).toBe("Username taken. Choose another one.");
    expect(startErrorText(appError("registration.identity_found"), amount)).toBe("This wallet already has a DashPay identity, created in another app or before it was restored.");
    expect(startErrorText(appError("registration.identity_out_of_reach"), amount)).toMatch(/can't be opened here.*you'll pay again\.$/);
    expect(kinds(row({ phase: "failed", waiting: null, fundsCommitted: false, failure: failure("registration.identity_out_of_reach", { retryable: true }) }))).toEqual(["retry", "continue", "another"]);
    const claim = row({ phase: "failed", waiting: null, fundsCommitted: false, invitation: { linkId: "l1", inviter: null, requestFailure: null }, failure: failure("registration.identity_out_of_reach", { retryable: true }) });
    expect(screenModel(claim, I).lines.join(" ")).toMatch(/use the invitation to create a new one\./);
    expect(startErrorText(appError("registration.registered_elsewhere"), amount)).toBe(t("dashpay.failure.registeredElsewhereMissing"));
    expect(startErrorText(appError("registration.identity_unchecked"), amount)).toBe("Couldn't check whether this wallet already has a DashPay identity. Try again.");
    expect(startErrorText(new Error("boom"), amount)).toBe("Something went wrong.");
  });

  it("a request whose vote was left open for good is not said to have begun", () => {
    const m = screenModel(row({ phase: "contested", waiting: null, contestEndsAt: 9_223_372_036_854_775 }), I);
    expect(m).toMatchObject({ kind: "voting", title: expect.stringMatching(/^Voting – @/) });
    expect(m.lines).toContain("Voting has ended without a result.");
    // Nor that it still runs, beside a temporary name.
    for (const outcome of ["owned", "failed"] as const) {
      const r = row({ phase: "contested", waiting: null, temporaryLabel: "alice2", contestEndsAt: 9_223_372_036_854_775 });
      expect(screenModel(r, { ...I, temporary: outcome }).lines.join(" "), outcome).not.toMatch(/until then|if you win|during the vote/i);
      expect(screenModel({ ...r, contestEndsAt: 5 }, { ...I, temporary: outcome }).lines.join(" "), outcome).toMatch(/until then|during the vote/i);
    }
  });

  it("claim nothing of money: an earlier press, before a restart too, may have paid", () => {
    const refusals = [
      "registration.coins_locked", "registration.not_synced", "registration.quote_changed", "registration.shielded_not_ready", "registration.funding_unknown_recent",
      "registration.already_has_username", "registration.identity_found", "registration.identity_out_of_reach", "registration.identity_unchecked", "registration.in_progress",
      "platform.grant_exceeded", "platform.insufficient_credits", "platform.unavailable", "name.taken", "name.locked", "name.contest_open",
    ] as const;
    for (const code of refusals)
      for (const fromPlatform of [false, true])
        for (const identityOnly of [false, true]) expect(startErrorText(appError(code), amount, false, fromPlatform, identityOnly), code).not.toMatch(/nothing (was|has been) (paid|spent)/i);
    expect(foundModel("alice").lines.join(" ")).not.toMatch(/paid/);
  });

  it("from the Platform balance, its own refusals say what the balance lacks or what holds it", () => {
    const short = appError("platform.insufficient_credits", { kind: "credits", needed: "2124500000", available: "1" });
    expect(startErrorText(short, amount, false, true)).toBe("You need at least 0.021245 tDASH to create this username.");
    expect(startErrorText(short, amount)).toBe("The DashPay balance does not cover this username.");
    expect(startErrorText(appError("credits.move_pending", { kind: "artifact", artifact: "m" }), amount, false, true)).toBe(PAY_WITH_COPY.movePending);
    expect(startErrorText(appError("platform.feature_off", { kind: "feature", feature: "platform_registration" }), amount, false, true)).toBe(PAY_WITH_COPY.notOffered);
    expect(startErrorText(appError("registration.quote_changed"), amount, false, true)).toBe("The fee changed. Review it and confirm again.");
    expect(startErrorText(appError("name.taken"), amount, false, true)).toBe("Username taken. Choose another one.");
    expect(platformRefusalText(appError("platform.unavailable"), amount)).toBeNull();
  });
});

describe("REG_COPY.finished", () => {
  const report = { resumed: 3, completed: 2, stillPending: 1, alreadyUsed: 0, byKind: [], unread: [] };

  it("names the already-used count only when there is one", () => {
    expect(REG_COPY.finished(report)).toBe("3 resumed, 2 completed, 1 still pending.");
    expect(REG_COPY.finished({ ...report, alreadyUsed: 1 })).toBe("3 resumed, 2 completed, 1 still pending, 1 already used.");
    expect(REG_COPY.finished({ ...report, unread: ["shielded"] })).toBe("3 resumed, 2 completed, 1 still pending. Shielded transfers couldn't be checked; try again.");
  });

  it("a Shielded-only report reads as before; one with an Add from Dash wallet row names each kind", () => {
    const shielded = { kind: "shielded" as const, resumed: 3, completed: 2, stillPending: 1 };
    expect(REG_COPY.finished({ ...report, byKind: [shielded] })).toBe("3 resumed, 2 completed, 1 still pending.");
    const fund = { kind: "platformAddress" as const, resumed: 1, completed: 1, stillPending: 0 };
    expect(REG_COPY.finished({ ...report, resumed: 1, completed: 1, stillPending: 0, byKind: [fund] })).toBe("1 resumed, 1 completed, 0 still pending. Add from Dash wallet: 1 completed.");
    expect(REG_COPY.finished({ ...report, byKind: [shielded, { ...fund, completed: 0, stillPending: 1 }] })).toBe(
      "3 resumed, 2 completed, 1 still pending. Shielded: 2 completed, 1 still pending. Add from Dash wallet: 0 completed, 1 still pending.",
    );
  });
});
