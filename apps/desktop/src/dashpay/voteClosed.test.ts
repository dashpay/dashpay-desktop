// A username vote takes new contenders only at its start: what the name step, Confirm and a stopped or paid
// registration say once it is closed, or could not be read, whatever pays.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AppError, NameAvailability, RegistrationStatus, UsernameCheck } from "../api/generated/types";
import { claimErrorText } from "./claim";
import { rereadAtClose, voteLeft } from "./instantOffer";
import { availabilityLine, canChoose, closedVoteLine, goneCode, mayHavePaid, nameFailureText, screenModel, startErrorText, type ScreenInputs } from "./registration";

const CLOSED = "The vote on this username is closed. Choose another one.";
const UNCHECKED = "The vote on this username couldn't be checked. Try again.";
const NOTHING_PAID = "The vote on this username is closed. Nothing was paid. Choose another one.";

const NOW = 1_800_000_000;
const check = (contested: boolean): UsernameCheck => ({ valid: true, normalized: "x", contested, rules: [] });
const contest = (joinable: boolean | null, endsAt: number | null = NOW + 86_400): NameAvailability => ({ kind: "contestOpen", endsAt, contenders: 1, joinable });
const amount = (duffs: number) => `${duffs}`;
const error = (code: AppError["code"]): AppError => ({ code, message: "", data: null });

const row = (r: Partial<RegistrationStatus>): RegistrationStatus => ({
  draft: "1",
  phase: "failed",
  identityOnly: false,
  label: "alice",
  temporaryLabel: null,
  identity: null,
  txid: null,
  waiting: null,
  holdsKey: false,
  running: false,
  fundsCommitted: false,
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
const I: ScreenInputs = { contestPending: false, contestEndsAt: null, date: String, amount, discreet: false };
const INVITATION = { linkId: "l", inviter: null, requestFailure: null };

describe("the name step", () => {
  const vote = { duration: "2 weeks", fee: "0.25 DASH" };

  it("a closed vote, or one that is over: no way on, and neither its length nor its fee", () => {
    for (const closed of [contest(false), contest(false, null)]) {
      expect(availabilityLine(check(true), closed, false, undefined, vote)).toEqual({ text: CLOSED, tone: "problem" });
      expect(canChoose(check(true), closed, false)).toBe(false);
      expect(voteLeft("mainnet", closed, NOW)).toBeNull();
    }
  });

  it("a vote that could not be read: no way on until it is", () => {
    const unread: NameAvailability[] = [contest(null, null), { kind: "unknown" }];
    for (const a of unread) {
      expect(availabilityLine(check(true), a, false, undefined, vote), a.kind).toEqual({ text: UNCHECKED, tone: "problem" });
      expect(canChoose(check(true), a, false), a.kind).toBe(false);
    }
  });

  it("an open vote, and the wallet's own: as before", () => {
    expect(availabilityLine(check(true), contest(true), false, undefined, vote)?.text).toBe("Someone else asked for this username. Needs a vote (2 weeks). Fee: about 0.25 DASH.");
    expect(canChoose(check(true), contest(true), false)).toBe(true);
    expect(voteLeft("mainnet", contest(true), NOW)).toBe("1 day");
  });

  it("the wallet's own vote is not someone else's, and asking again costs no fee", () => {
    expect(availabilityLine(check(true), contest(true), false, undefined, vote, "alice")).toEqual({ text: "The network is now voting on @alice.", tone: "vote" });
    expect(availabilityLine(check(true), contest(false), false, undefined, vote, "alice")?.text).toBe(CLOSED);
  });

  it("an ordinary name nobody could look up goes on, as before", () => {
    expect(availabilityLine(check(false), { kind: "unknown" }, false)?.text).toBe("Could not check availability. You can still continue.");
    expect(canChoose(check(false), { kind: "unknown" }, false)).toBe(true);
  });
});

describe("a name nobody new gets, after the name step", () => {
  it("is one whose vote is closed, another's or a blocked one; never one that can be had, or could not be read", () => {
    expect(goneCode(contest(false))).toBe("name.contest_open");
    expect(goneCode({ kind: "taken", owner: "A" })).toBe("name.taken");
    expect(goneCode({ kind: "taken", owner: null }, "A")).toBe("name.taken");
    expect(goneCode({ kind: "taken", owner: "B" }, "A")).toBe("name.taken");
    expect(goneCode({ kind: "locked" })).toBe("name.locked");
    // The identity's own by now: asked for again, it is only answered.
    expect(goneCode({ kind: "taken", owner: "A" }, "A")).toBeNull();
    for (const a of [undefined, contest(true), contest(null), { kind: "unknown" }, { kind: "available", contested: true, votePollMs: 1 }] as const) expect(goneCode(a)).toBeNull();
  });

  it("says why, in the words of a refused start", () => {
    expect(startErrorText(error("name.taken"), amount)).toBe("Username taken. Choose another one.");
    expect(startErrorText(error("name.locked"), amount)).toBe("This username is blocked. Choose another one.");
  });
});

describe("when an open vote is read again", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    vi.setSystemTime(NOW * 1000);
  });
  afterEach(() => vi.useRealTimers());

  const MARGIN = { mainnet: 7 * 86_400 + 3_600, testnet: 45 * 60 + 600 };
  it.each(["mainnet", "testnet"] as const)("on %s, once the engine takes no payment for one any more", (network) => {
    const reread = vi.fn();
    // Open for ten more seconds.
    rereadAtClose(network, "wilma", contest(true, NOW + MARGIN[network] + 10), reread, new Set());
    vi.advanceTimersByTime(10_000);
    expect(reread).not.toHaveBeenCalled();
    vi.advanceTimersByTime(1_000);
    expect(reread).toHaveBeenCalledTimes(1);
    vi.advanceTimersByTime(86_400_000);
    expect(reread).toHaveBeenCalledTimes(1);
  });

  it("not for a vote with no known end, one closed, or one left open for good", () => {
    const reread = vi.fn();
    for (const a of [undefined, contest(true, null), contest(false), contest(null), contest(true, 9_223_372_036_854_775), { kind: "available", contested: true, votePollMs: 5_400_000 } as const])
      expect(rereadAtClose("testnet", "wilma", a, reread, new Set())).toBeUndefined();
    rereadAtClose("testnet", "wilma", contest(true, NOW + MARGIN.testnet + 10), reread, new Set())!();
    vi.runAllTimers();
    expect(reread).not.toHaveBeenCalled();
  });
});

describe("an answer that came after the vote closed, and still says open", () => {
  it("is read again once, and never again for the wallet's own, which stays open to it", () => {
    const reread = vi.fn();
    const late = new Set<string>();
    const own = contest(true, NOW + 60);
    for (let i = 0; i < 5; i++) expect(rereadAtClose("testnet", "wilma", { ...own }, reread, late, NOW * 1000)).toBeUndefined();
    expect(reread).toHaveBeenCalledTimes(1);
    // Another vote on the name, and another name's vote that ends with the first.
    rereadAtClose("testnet", "wilma", contest(true, NOW + 61), reread, late, NOW * 1000);
    expect(reread).toHaveBeenCalledTimes(2);
    rereadAtClose("testnet", "betty", contest(true, NOW + 60), reread, late, NOW * 1000);
    expect(reread).toHaveBeenCalledTimes(3);
  });
});

describe("a refusal for the closed vote", () => {
  it("says nothing of money on Confirm, whatever pays", () => {
    const e = error("name.contest_open");
    for (const fromPlatform of [false, true]) expect(startErrorText(e, amount, false, fromPlatform)).toBe(CLOSED);
    expect(claimErrorText(e, amount)).toBe(CLOSED);
    expect(startErrorText(error("platform.unavailable"), amount)).toBe("Could not reach the Dash network. Try again.");
  });

  it("a registration that waited says why it stopped, with nothing paid, and offers another username", () => {
    const why = {
      "name.contest_open": NOTHING_PAID,
      "name.taken": "This username was taken. Nothing was paid.",
      "name.locked": "This username is blocked. Nothing was paid.",
    };
    for (const paidFrom of [{}, { fromPlatform: true }, { fromShielded: true }, { invitation: INVITATION }])
      for (const [code, text] of Object.entries(why)) {
        const failure = { phase: "keysPrepared" as const, code, retryable: false, needed: null, available: null };
        const m = screenModel(row({ ...paidFrom, failure }), I);
        expect(m).toMatchObject({ kind: "failed", lines: [text] });
        expect(m.actions).toEqual([{ kind: "another", label: "Choose another username" }]);
      }
  });
});

describe("whether the last thing pressed may have paid", () => {
  const of = (code: AppError["code"], registersName: boolean) => mayHavePaid(error(code), registersName);
  it("is ruled out only by an error known to come before a payment", () => {
    for (const registersName of [false, true]) {
      expect(mayHavePaid(null, registersName)).toBe(false);
      for (const code of ["name.contest_open", "name.taken", "name.locked", "platform.insufficient_credits", "platform.grant_exceeded", "signer.no_secret", "registration.quote_changed", "registration.not_synced", "vault.locked", "invitation.expired"] as const) expect(of(code, registersName), code).toBe(false);
      // The outcome is unknown, or an earlier payment is.
      for (const code of ["platform.broadcast_unknown", "platform.will_be_sent", "platform.proof_invalid", "internal", "sdk", "registration.in_progress", "registration.funding_unknown_recent", "registration.payment_consumed"] as const) expect(of(code, registersName), code).toBe(true);
      for (const e of [new Error("lost"), "lost", undefined]) expect(mayHavePaid(e, registersName)).toBe(true);
    }
  });

  it("a network that did not answer: before a start pays, but maybe after a name was sent", () => {
    for (const code of ["platform.unavailable", "platform.timeout", "platform.context_unavailable"] as const) {
      expect(of(code, false), code).toBe(false);
      expect(of(code, true), code).toBe(true);
    }
  });
});

describe("a registration whose answer did not verify", () => {
  it("says so in words, not with a code, and can go on", () => {
    for (const code of ["platform.proof_invalid", "platform.trust_mismatch"]) {
      const m = screenModel(row({ phase: "keysPrepared", failure: { phase: "keysPrepared", code, retryable: true, needed: null, available: null } }), I);
      expect(m).toMatchObject({ kind: "retry", lines: ["Registration paused", "This could not be verified with the network."] });
    }
  });
});

describe("a vote that closed after the payment", () => {
  const lines = (r: Partial<RegistrationStatus>) => screenModel(row({ phase: "done", identity: "A", nameFailure: "name.contest_open", fundsCommitted: true, ...r }), I).lines[0];
  const late = "@alice could not be registered. The vote closed before your request arrived.";

  it("says where the user's payment is", () => {
    for (const paid of [{ txid: "f0" }, { fromPlatform: true }, { fromShielded: true }])
      expect(lines(paid)).toBe(`${late} Your payment, less fees, went to your DashPay balance.`);
  });

  it("an invitation's is not the user's payment", () => {
    expect(lines({ invitation: INVITATION })).toBe(`${late} What the invitation paid, less fees, went to your DashPay balance.`);
  });

  it("the identity's card still says it once the page was left, until it has a name", () => {
    const paid = row({ phase: "done", identity: "A", nameFailure: "name.contest_open", fundsCommitted: true, fromShielded: true });
    const text = `${late} Your payment, less fees, went to your DashPay balance.`;
    expect(closedVoteLine([paid], "A")).toBe(text);
    expect(closedVoteLine([paid], "B")).toBeNull();
    expect(closedVoteLine(undefined, "A")).toBeNull();
    expect(closedVoteLine([{ ...paid, nameFailure: "name.taken" }], "A")).toBeNull();
    expect(closedVoteLine([{ ...paid, fromShielded: false }], "A")).toBeNull();
    // A later attempt at another name for it, whatever became of that one.
    const next = { ...paid, draft: "2", label: "bob", temporaryLabel: "bob-77", fromShielded: false, nameFailure: null };
    expect(closedVoteLine([paid, next], "A")).toBeNull();
    expect(closedVoteLine([paid, { ...next, nameFailure: "name.contest_open" }], "A")).toBeNull();
    expect(closedVoteLine([paid, { ...next, identity: "B" }], "A")).toBe(text);
  });

  it("a payment that was never sent is none: its row says so, and no card does", () => {
    // The wallet refused to send the lock and forgot it; the vote closed before another was made.
    const failure = { phase: "keysPrepared" as const, code: "name.contest_open", retryable: false, needed: null, available: null };
    const unsent = row({ phase: "keysPrepared", identity: null, txid: null, fundsCommitted: false, failure });
    const m = screenModel(unsent, I);
    expect(m).toMatchObject({ kind: "failed", lines: [NOTHING_PAID] });
    expect(m.actions.map((a) => a.kind)).toEqual(["another"]);
    expect(closedVoteLine([unsent], null)).toBeNull();
    // Nor does it hide the line of an identity that was paid for.
    const paid = row({ phase: "done", identity: "A", nameFailure: "name.contest_open", fundsCommitted: true, txid: "f0" });
    expect(closedVoteLine([paid, unsent], "A")).toBe(`${late} Your payment, less fees, went to your DashPay balance.`);
  });

  it("claims no payment where there was none: a name for an identity the wallet had", () => {
    expect(lines({ temporaryLabel: "alice2", fundsCommitted: false })).toBe(late);
    expect(nameFailureText("name.contest_open")).toBe("The vote closed before your request arrived.");
  });
});
