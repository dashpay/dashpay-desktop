// My Profile's view model (DP1-10), by parity ID: IOS-069 (the profile sheet: names, credits and
// the low-credit warnings; Android's AND-078 estimate), IOS-068 (the username request's tallies,
// deadline and temporary name, the contest outcomes; Android's AND-071).

import { describe, expect, it } from "vitest";
import type { ContestStatus, CostTable, DashPayEventInfo, IdentitySummary, PendingTopUp } from "../api/generated/types";
import { creditBalance, creditsModel, estimateText, headerModel, holdsTopUp, outcomeRows, pageModel, PROFILE_COPY, requestModel, stuckAsRead, tallyRows, type CreditsInputs } from "./profile";
import { COPY, homeCard, joinModel, type StatusInputs } from "./status";
import { outcomeText } from "./topup";
import { INSTANT_COPY, registrationOffered, VOTE_COPY, type InstantInputs } from "./instantOffer";

const COSTS: CostTable = {
  protocolVersion: 10,
  contactRequest: "94048500",
  profileUpdate: "120000000",
  contactInfo: "110000000",
  enableDashpayKeys: "61330100",
  creditsPerDuff: 1000,
  topUpFee: "50000000",
  topUpMinDuffs: 50_000,
  platformTopUpReserve: "60424880",
  lowCredits: "1200000000",
  emptyCredits: "61330100",
};

const alice = (patch: Partial<IdentitySummary> = {}): IdentitySummary => ({
  identity: "AliceId",
  index: 0,
  names: ["alice"],
  mainName: "alice",
  namesUpdating: false,
  namesCheck: null,
  isMain: true,
  balance: "184500000000",
  balanceAsOf: 0,
  balanceStale: false,
  hasDashpayKeys: true,
  profile: { displayName: "Alice Liddell", publicMessage: "Down the rabbit hole", avatarUrl: null, avatarHash: null, avatarFingerprint: null, updatedAt: null },
  unverified: false,
  creditLevel: "ok",
  ...patch,
});

const amount = (duffs: number) => `${duffs / 1e8} tDASH`;

const credits = (rest: Partial<CreditsInputs> = {}): CreditsInputs => ({ costs: COSTS, pending: [], stuck: [], toppingUp: false, unseen: false, answeredUnknown: new Set(), amount, figure: amount, masked: "***", discreet: false, ...rest });

const statusInputs = (rest: Partial<StatusInputs>): StatusInputs => ({
  status: { kind: "ready", main: "AliceId" },
  statusError: false,
  main: alice(),
  registration: undefined,
  lock: "unlocked",
  syncPercent: null,
  networkStopped: false,
  date: (secs) => `day ${secs}`,
  amount,
  discreet: false,
  ...rest,
});

const lock = (patch: Partial<PendingTopUp> = {}): PendingTopUp => ({ txid: "aa", identity: "AliceId", identityIndex: 0, duffs: 5_000_000, proved: false, consumptionUnknown: false, ...patch });

describe("the page (IOS-069)", () => {
  it("P1–P6: loading, the status card, no profile, the identity's page", () => {
    expect(pageModel(statusInputs({ status: undefined, main: undefined })).kind).toBe("loading");
    expect(pageModel(statusInputs({ main: undefined })).kind).toBe("loading");
    expect(pageModel(statusInputs({ statusError: true }))).toMatchObject({ kind: "card", noProfile: false, card: { state: "error" } });
    expect(pageModel(statusInputs({ status: { kind: "noIdentity", reason: null }, main: undefined }))).toMatchObject({ kind: "card", noProfile: true, card: { state: "join" } });
    expect(pageModel(statusInputs({ status: { kind: "startupIncomplete", startup: "starting" }, main: undefined }))).toMatchObject({ kind: "card", noProfile: false });
    expect(pageModel(statusInputs({ status: { kind: "registering", draft: "reg-1" }, main: undefined }))).toMatchObject({ kind: "card", noProfile: true });
    expect(pageModel(statusInputs({}))).toMatchObject({ kind: "ready", contests: [] });
    expect(pageModel(statusInputs({ status: { kind: "contestPending", identity: "AliceId", label: "al", endsAt: 9, votePollMs: null, others: [{ label: "bob", endsAt: null }] } }))).toMatchObject({
      kind: "ready",
      contests: [{ label: "al", endsAt: 9 }, { label: "bob", endsAt: null }],
    });
  });

  it("D4: the header's display name, @name, message and initials; the names states", () => {
    expect(headerModel(alice())).toEqual({ title: "Alice Liddell", username: "@alice", names: "named", message: "Down the rabbit hole", initials: "AL", shareable: true });
    expect(headerModel(alice({ profile: null }))).toMatchObject({ title: "alice", message: null, initials: "A" });
    expect(headerModel(alice({ profile: null, mainName: null, names: [] }))).toMatchObject({ title: PROFILE_COPY.noUsername, username: PROFILE_COPY.noUsername, initials: "?" });
    expect(headerModel(alice({ profile: null, mainName: null, names: [] }), "al").username).toBe("@al · Pending");
    expect(headerModel(alice({ mainName: null, namesCheck: "failed" })).username).toBe(PROFILE_COPY.notLoaded);
    expect(headerModel(alice({ mainName: null, namesUpdating: true })).username).toBe(PROFILE_COPY.updating);
    // A name being refreshed or rechecked has no link yet (`platform.unavailable`), so no Share.
    expect(headerModel(alice({ namesUpdating: true }))).toMatchObject({ names: "named", shareable: false });
    expect(headerModel(alice({ namesCheck: "pending" }))).toMatchObject({ names: "named", shareable: false });
    expect(headerModel(alice({ mainName: null, names: [] })).shareable).toBe(false);
  });
});

describe("credits (IOS-069, AND-078)", () => {
  it("D6: the balance in Dash and Android's action estimate", () => {
    expect(estimateText("184500000000", COSTS)).toBe("≈ 1,961 contact requests · 1,537 profile updates");
    const m = creditsModel(alice(), credits());
    expect(m).toMatchObject({ level: "ok", figure: "1.845 tDASH", updating: false, warning: null, topUp: { disabled: false, primary: false } });
    expect(m.estimate).toBe("≈ 1,961 contact requests · 1,537 profile updates");
  });

  it("C-18: the balance's figure is its own form, the whole amount; pending rows keep the short one", () => {
    const short = (duffs: number) => `${(duffs / 1e8).toFixed(2)} tDASH`;
    const exact = (duffs: number) => `${(duffs / 1e8).toFixed(8).replace(/0+$/, "")} tDASH`;
    const m = creditsModel(alice({ balance: "184512345678" }), credits({ amount: short, figure: exact, pending: [lock({ duffs: 5_123_456 })] }));
    expect(m.figure).toBe("1.84512345 tDASH");
    expect(m.pending[0].title).toBe(PROFILE_COPY.pending.title("0.05 tDASH"));
  });

  it("#1772: a count of one reads singular", () => {
    expect(estimateText("120000000", COSTS)).toBe("≈ 1 contact request · 1 profile update");
    expect(estimateText("0", COSTS)).toBe("≈ 0 contact requests · 0 profile updates");
    expect(estimateText("120000000", { ...COSTS, contactRequest: "0" })).toBe("≈ — contact requests · 1 profile update");
  });

  it("C2, C3 (D8): the low and empty warnings make Top up the primary action", () => {
    expect(creditsModel(alice({ creditLevel: "low", balance: "1000000000" }), credits())).toMatchObject({ warning: PROFILE_COPY.credits.low, topUp: { primary: true } });
    expect(creditsModel(alice({ creditLevel: "empty", balance: "4000000" }), credits())).toMatchObject({ warning: PROFILE_COPY.credits.empty, topUp: { primary: true } });
  });

  it("without the wallet's keys Top up is off and says why", () => {
    expect(creditsModel(alice(), credits({ keyless: true })).topUp).toMatchObject({ disabled: true, reason: "Add this wallet's keys first." });
  });

  it("C4, C5 (D9): an unknown balance, a stale one", () => {
    expect(creditsModel(alice({ balance: null, creditLevel: null, balanceStale: true }), credits())).toMatchObject({ level: "unknown", figure: null, estimate: null, updating: false });
    expect(creditsModel(alice({ balanceStale: true }), credits()).updating).toBe(true);
  });

  it("a known balance before the cost table is read shows its credits (review m3)", () => {
    expect(creditsModel(alice({ balance: "1845000000" }), credits({ costs: undefined }))).toMatchObject({ figure: "0.01845 tDASH", estimate: null });
    expect(creditsModel(alice(), credits({ costs: undefined, discreet: true })).figure).toBe("***");
  });

  it("D30: the top-up sheet's balance before the cost table is read shows its credits; only Discreet Mode masks", () => {
    const amount = (duffs: number) => `${duffs} duffs`;
    const applied = { txid: "aa", state: { kind: "applied", creditsAdded: "4950000000", balance: "189450000000" } } as const;
    const balance = (costs: CostTable | undefined, discreet: boolean) => (c: string) => creditBalance(c, costs, discreet, amount, "***");
    expect(outcomeText(applied, balance(undefined, false)).text).toBe("+4950000. Your balance is 189450000 duffs.");
    expect(outcomeText(applied, balance(undefined, true)).text).toBe("+4950000. Your balance is ***.");
    expect(outcomeText(applied, balance(COSTS, false)).text).toBe("+4950000. Your balance is 189450000 duffs.");
    expect(outcomeText(applied, balance(COSTS, true)).text).toBe("+4950000. Your balance is ***.");
  });

  it("C8 (D7): discreet mode masks the figure and the estimate", () => {
    const m = creditsModel(alice(), credits({ discreet: true }));
    expect(m.figure).toBe("***");
    expect(m.estimate).toBe("≈ *** contact requests · *** profile updates");
  });

  it("C6 (D15): pending rows by their state; Top up waits for them", () => {
    const pending = [
      lock(),
      lock({ txid: "bb", proved: true }),
      lock({ txid: "cc", proved: true, consumptionUnknown: true }),
      lock({ txid: "dd", identity: "Other", identityIndex: 1 }),
      lock({ txid: "ee", proved: true }),
    ];
    // "Credits arrived" only where Platform said the lock was used: the row's flag, or a call's
    // answer this session before the library marked the lock final.
    const m = creditsModel(alice(), credits({ pending, answeredUnknown: new Set(["ee", "aa"]) }));
    expect(m.pending.map((p) => [p.txid, p.line, p.arrived])).toEqual([
      ["aa", PROFILE_COPY.pending.unproved, false],
      ["bb", PROFILE_COPY.pending.proved, false],
      ["cc", PROFILE_COPY.pending.unknown, true],
      ["ee", PROFILE_COPY.pending.unknown, true],
    ]);
    // Proved unused since, the answer is out of date.
    const later = creditsModel(alice(), credits({ pending: [lock({ txid: "ee", proved: true, provedUnused: true })], answeredUnknown: new Set(["ee"]) }));
    expect(later.pending.map((p) => [p.line, p.arrived])).toEqual([[PROFILE_COPY.pending.proved, false]]);
    expect(m.pending[0].title).toBe("Top-up of 0.05 tDASH pending");
    expect(m.topUp).toEqual({ disabled: true, reason: PROFILE_COPY.credits.pendingFirst, primary: false });
  });

  it("C7 (D16): a stuck funding of the identity routes to Repair and holds Top up", () => {
    const m = creditsModel(alice(), credits({ stuck: [{ step: "topup/0-1/funding", identityIndex: 0, identity: null, state: "willBeSent", workedOn: null, running: false }] }));
    expect(m.stuck).toEqual([{ step: "topup/0-1/funding", title: PROFILE_COPY.stuck.willBeSent, text: PROFILE_COPY.stuck.text }]);
    expect(m.topUp).toMatchObject({ disabled: true, reason: PROFILE_COPY.stuck.willBeSent });
    expect(creditsModel(alice(), credits({ stuck: [{ step: "topup/1-1/funding", identityIndex: 1, identity: "Other", state: "maybeSent", workedOn: null, running: false }] })).stuck).toEqual([]);
  });

  it("a top-up that still runs says once that it waits, and holds Top up as before", () => {
    const step = { step: "topup/0-1/funding", identityIndex: 0, identity: null, state: "willBeSent" as const, workedOn: "aa", running: true };
    const m = creditsModel(alice(), credits({ pending: [lock()], stuck: [step] }));
    expect(m.pending.map((p) => p.line)).toEqual([PROFILE_COPY.pending.unproved]);
    expect(m.stuck).toEqual([]);
    expect(m.topUp).toMatchObject({ disabled: true, reason: PROFILE_COPY.stuck.willBeSent });
  });

  it("a step keeps its line where its top-up runs no more, or its lock doesn't show as waiting", () => {
    const step = { step: "topup/0-1/funding", identityIndex: 0, identity: null, state: "willBeSent" as const, workedOn: "aa", running: true };
    const lines = (pending: PendingTopUp[], workedOn: string | null) => creditsModel(alice(), credits({ pending, stuck: [{ ...step, workedOn, running: workedOn !== null }] })).stuck.map((s) => s.step);
    expect(lines([lock()], null), "it runs no more").toEqual([step.step]);
    expect(lines([], "aa"), "its lock isn't listed").toEqual([step.step]);
    expect(lines([lock({ txid: "bb" })], "aa"), "another lock is").toEqual([step.step]);
    expect(lines([lock({ proved: true })], "aa"), "it waits no more").toEqual([step.step]);
    expect(lines([lock({ identity: "Other", identityIndex: 1 })], "aa"), "another identity's").toEqual([step.step]);
  });

  it("a top-up that is still being prepared claims no outcome, and holds Top up as one that runs", () => {
    const step = { step: "topup/0-1/funding", identityIndex: 0, identity: null, state: "maybeSent" as const, workedOn: null, running: true };
    const m = creditsModel(alice(), credits({ stuck: [step] }));
    expect(m.stuck).toEqual([]);
    expect(m.topUp).toMatchObject({ disabled: true, reason: PROFILE_COPY.credits.toppingUp });
    expect(holdsTopUp(alice(), [], [step])).toBe(true);
    const ended = creditsModel(alice(), credits({ stuck: [{ ...step, running: false }] }));
    expect(ended.stuck.map((s) => s.title)).toEqual([PROFILE_COPY.stuck.maybeSent]);
    expect(ended.topUp.reason).toBe(PROFILE_COPY.stuck.maybeSent);
  });

  it("a list that could not be read again counts no top-up as still running", () => {
    const step = { step: "topup/0-1/funding", identityIndex: 0, identity: null, state: "willBeSent" as const, workedOn: "aa", running: true };
    expect(stuckAsRead({ data: [step], isError: false })).toEqual([step]);
    expect(stuckAsRead({ data: [step], isError: true })).toEqual([{ ...step, workedOn: null, running: false }]);
    expect(stuckAsRead({ data: undefined, isError: true })).toEqual([]);
  });

  it("D8: a pending or stuck top-up of the identity, not another's, holds Top up (Home's Top up too)", () => {
    const stuck = { step: "topup/0-1/funding", identityIndex: 0, identity: null, state: "maybeSent" as const, workedOn: null, running: false };
    expect(holdsTopUp(alice(), [], [])).toBe(false);
    expect(holdsTopUp(alice(), [lock()], [])).toBe(true);
    expect(holdsTopUp(alice(), [], [stuck])).toBe(true);
    expect(holdsTopUp(alice(), [lock({ identity: "Other", identityIndex: 1 })], [{ ...stuck, identityIndex: 1 }])).toBe(false);
  });

  it("D14: a running top-up holds Top up; an unseen result is offered", () => {
    expect(creditsModel(alice(), credits({ toppingUp: true })).topUp).toMatchObject({ disabled: true, reason: PROFILE_COPY.credits.toppingUp });
    expect(creditsModel(alice(), credits({ unseen: true })).unseen).toBe(true);
  });
});

describe("the Home card's credits states (S19, S20, D8)", () => {
  it("a named identity with low or empty credits has a Top up card; Join keeps saying joined", () => {
    const low = homeCard(statusInputs({ main: alice({ creditLevel: "low" }) }));
    expect(low).toMatchObject({
      state: "lowCredits",
      title: "Your DashPay balance is low",
      lines: ["Top up your username's DashPay balance to keep editing your profile and adding contacts."],
      action: { kind: "buyCredits", label: "Top up" },
    });
    expect(homeCard(statusInputs({ main: alice({ creditLevel: "empty" }) }))).toMatchObject({ state: "emptyCredits", title: "Your DashPay balance is fully depleted" });
    expect(PROFILE_COPY.credits.title).toBe("DashPay balance");
    expect(PROFILE_COPY.credits.tooltip).toBe("Your DashPay balance pays for your username, profile and contacts.");
    expect(homeCard(statusInputs({}))).toBeNull();
    // Names not known yet: no card (DP1-08 D23).
    expect(homeCard(statusInputs({ main: alice({ creditLevel: "low", mainName: null, namesUpdating: true }) }))).toBeNull();
    expect(joinModel(statusInputs({ main: alice({ creditLevel: "low" }) }), null, null, { shielded: "no", platform: "no" }, undefined, true)).toEqual({ kind: "joined", username: "alice" });
  });
});

const contest = (patch: Partial<ContestStatus> = {}): ContestStatus => ({
  label: "al",
  state: { kind: "open" },
  endsAt: 1_900_000_000,
  contenders: [
    { identity: "AliceId", votes: 12, isSelf: true },
    { identity: "M", votes: 4, isSelf: false },
    { identity: "N", votes: 3, isSelf: false },
  ],
  lockVotes: 2,
  abstainVotes: null,
  temporaryName: null,
  ...patch,
});

/** The voting card's inputs for `wallet`, through the Join page's gate. */
const KEYED_MAINNET = { watchOnly: false, network: "mainnet" };
const WATCH_ONLY = { watchOnly: true, network: "mainnet" };
const gated = (wallet: { watchOnly: boolean }): InstantInputs => ({ offered: registrationOffered(wallet), nameCredits: "2000000000", asked: null });
const ON = gated(KEYED_MAINNET);
const OFF = gated(WATCH_ONLY);

describe("the request card (IOS-068, AND-071)", () => {
  const date = (secs: number) => `day ${secs}`;
  it("D11: the tally; unknown counts read —", () => {
    expect(tallyRows(contest())).toEqual([
      { label: "Votes for you", value: "12" },
      { label: "Other requests", value: "2, 7 votes" },
      { label: "Votes to block", value: "2" },
      { label: "Abstained", value: "—" },
    ]);
    expect(tallyRows(contest({ contenders: [{ identity: "M", votes: null, isSelf: false }] }))[1].value).toBe("1, — votes");
    expect(tallyRows(contest({ contenders: [{ identity: "M", votes: 1, isSelf: false }] }))[1].value).toBe("1, 1 vote");
  });

  it("R1, R2: open, the end or a notice, and the temporary name or an instant one (D13)", () => {
    const open = requestModel("al", 5, contest({ temporaryName: "al2025" }), false, alice({ mainName: "al2025", names: ["al2025"] }), date, ON);
    expect(open).toMatchObject({ state: "open", title: "Voting – @al", temporary: "al2025", instant: false, readFailed: false });
    expect(open.lines).toEqual([COPY.voting.deciding, "Results on day 1900000000.", "Until then you are @al2025."]);
    const noEnd = requestModel("al", null, undefined, false, alice({ mainName: null, names: [] }), date, ON);
    expect(noEnd).toMatchObject({ tally: null, temporary: null, instant: true });
    expect(noEnd.lines).toEqual([COPY.voting.deciding, COPY.voting.notify]);
    expect(requestModel("al", 9_223_372_036_854_775, undefined, false, alice({ mainName: null, names: [] }), date).lines).toEqual(["Voting has ended without a result."]);
    // The contest reads the last temporary name registered, also one from an earlier vote: the main name goes first.
    const other = requestModel("al", 5, contest({ temporaryName: "al2025" }), false, alice({ names: ["al2025", "alice"] }), date, ON);
    expect(other).toMatchObject({ temporary: "alice", instant: false });
    expect(other.lines.at(-1)).toBe("Until then you are @alice.");
    expect(requestModel("al", null, undefined, false, alice(), date, ON)).toMatchObject({ temporary: "alice", instant: false });
    // No main name read: the temporary one; none while the names are being read, as the main one may be another.
    expect(requestModel("al", 5, contest({ temporaryName: "al2025" }), false, alice({ mainName: null, names: [] }), date, ON)).toMatchObject({ temporary: "al2025" });
    expect(requestModel("al", 5, contest({ temporaryName: "al2025" }), false, alice({ namesUpdating: true }), date, ON)).toMatchObject({ temporary: null, instant: false });
  });

  it("R3–R5: the result read before the status moved", () => {
    expect(requestModel("al", 5, contest({ state: { kind: "won" } }), false, alice(), date)).toMatchObject({ state: "won", title: "@al is yours" });
    expect(requestModel("al", 5, contest({ state: { kind: "lost", winner: "M" } }), false, alice(), date)).toMatchObject({ state: "lost", title: "@al went to another user" });
    expect(requestModel("al", 5, contest({ state: { kind: "lost", winner: null } }), false, alice(), date).title).toBe("Voting on @al ended with no winner");
    expect(requestModel("al", 5, contest({ state: { kind: "locked" } }), false, alice(), date)).toMatchObject({ state: "locked", title: "@al was blocked" });
  });

  it("D4 reversed: the instant offer's gate, Top up when credits fall short, and a temporary name that failed", () => {
    const none = alice({ mainName: null, names: [] });
    expect(requestModel("al", 5, undefined, false, none, date, OFF)).toMatchObject({ instant: false, short: false, failed: null });
    expect(requestModel("al", 5, undefined, false, none, date)).toMatchObject({ instant: false });
    const short = requestModel("al", 5, undefined, false, alice({ mainName: null, names: [], balance: "5" }), date, ON);
    expect(short).toMatchObject({ instant: false, short: true });
    expect(short.lines.at(-1)).toBe("Your DashPay balance cannot cover an instant username.");
    const failed = requestModel("al", 5, undefined, false, none, date, { ...ON, asked: { label: "al2", outcome: "failed" } });
    expect(failed).toMatchObject({ instant: false, failed: "al2" });
    expect(failed.lines.at(-1)).toBe(INSTANT_COPY.failure("al2"));
    const failedShort = requestModel("al", 5, undefined, false, alice({ mainName: null, names: [], balance: "5" }), date, { ...ON, asked: { label: "al2", outcome: "failed" } });
    expect(failedShort).toMatchObject({ instant: false, short: true, failed: null });
    expect(failedShort.lines.slice(-2)).toEqual([INSTANT_COPY.failure("al2"), "Your DashPay balance cannot cover an instant username."]);
    // Registrations not read yet: nothing offered.
    expect(requestModel("al", 5, undefined, false, none, date, { ...ON, asked: undefined })).toMatchObject({ instant: false, short: false, failed: null });
    const owned = requestModel("al", 5, contest({ temporaryName: "al2" }), false, alice({ mainName: "al2", names: ["al2"] }), date, { ...ON, asked: { label: "al2", outcome: "owned" } });
    expect(owned.lines.at(-1)).toBe(INSTANT_COPY.success("al2", "al"));
  });

  it("gate (a): a watch-only wallet hides the offer, the card action and the won line; a keyed mainnet wallet shows them", () => {
    const none = alice({ mainName: null, names: [] });
    const card = (instant: InstantInputs) =>
      homeCard(statusInputs({ status: { kind: "contestPending", identity: "AliceId", label: "al", endsAt: 5, votePollMs: null, others: [] }, main: none, instant }));
    const won = (instant: InstantInputs) => requestModel("al", 5, contest({ state: { kind: "won" }, temporaryName: "al2" }), false, alice({ mainName: "al", names: ["al", "al2"] }), date, instant).lines;

    expect(requestModel("al", 5, undefined, false, none, date, ON).instant).toBe(true);
    expect(card(ON)).toMatchObject({ action: { kind: "instantName" }, secondary: { kind: "votingInfo" } });
    expect(won(ON)).toEqual([VOTE_COPY.wonMain("al", "al2")]);

    expect(requestModel("al", 5, undefined, false, none, date, OFF).instant).toBe(false);
    expect(card(OFF)).toMatchObject({ action: { kind: "votingInfo" }, secondary: null });
    expect(won(OFF)).toEqual([PROFILE_COPY.request.won.text]);
  });

  it("vote won: the main name switches, said only on the engine's proved result, never a tally", () => {
    const wonWith = (main: Partial<IdentitySummary>) =>
      requestModel("al", 5, contest({ state: { kind: "won" }, temporaryName: "al2" }), false, alice({ names: ["al", "al2"], ...main }), date, ON).lines;
    expect(wonWith({ mainName: "al" })).toEqual(["“al” is now your main username. Your instant username “al2” stays yours too."]);
    // The user picked the instant name or another one: it stays the main one.
    for (const mainName of ["al2", "alice", null]) expect(wonWith({ mainName })).toEqual([PROFILE_COPY.request.won.text]);
    expect(wonWith({ mainName: "al", namesUpdating: true })).toEqual([PROFILE_COPY.request.won.text]);
    // An open contest whose tally leads says nothing of winning.
    const leading = requestModel("al", 5, contest({ temporaryName: "al2", contenders: [{ identity: "AliceId", votes: 99, isSelf: true }] }), false, alice(), date, ON);
    expect(leading.state).toBe("open");
    expect(leading.lines.join(" ")).not.toContain("now your main username");
    // Without a temporary name, or where registration is not offered, the plain line.
    expect(requestModel("al", 5, contest({ state: { kind: "won" } }), false, alice({ mainName: "al" }), date, ON).lines).toEqual([PROFILE_COPY.request.won.text]);
    expect(requestModel("al", 5, contest({ state: { kind: "won" }, temporaryName: "al2" }), false, alice({ mainName: "al" }), date, OFF).lines).toEqual([
      PROFILE_COPY.request.won.text,
    ]);
    // Lost: the instant name stays main; no prompt and no won line.
    expect(requestModel("al", 5, contest({ state: { kind: "lost", winner: "M" }, temporaryName: "al2" }), false, alice(), date, ON).lines).toEqual([]);
  });

  it("hides a cached temporary name in the request after a contradictory ownership read", () => {
    const instant = { ...ON, asked: { label: "al2", outcome: null, recorded: true } };
    const main = alice({ mainName: "al2", names: ["al2"] });
    const open = requestModel("al", 5, contest({ temporaryName: "al2" }), false, main, date, instant);
    expect(open.temporary).toBeNull();
    const won = requestModel("al", 5, contest({ state: { kind: "won" }, temporaryName: "al2" }), false, { ...main, mainName: "al" }, date, instant);
    expect(won.lines).toEqual([PROFILE_COPY.request.won.text]);
  });

  it("R6: a failed read keeps the status's card and says so; another label's read is not used", () => {
    expect(requestModel("al", 5, undefined, true, alice(), date)).toMatchObject({ state: "open", readFailed: true, tally: null });
    expect(requestModel("bob", 5, contest(), false, alice(), date)).toMatchObject({ title: "Voting – @bob", tally: null });
  });
});

describe("outcome rows (IOS-068, D12)", () => {
  const ev = (id: number, kind: DashPayEventInfo["kind"], at: number, reference = "al"): DashPayEventInfo => ({ id, kind, contact: null, reference, at, readAt: null });
  it("the newest three contest outcomes, from both halves of the page", () => {
    const page = {
      pending: [],
      new: [ev(9, "contestWon", 90, "zed"), ev(8, "paymentReceived", 80)],
      earlier: [ev(7, "contestLocked", 70, "bad"), ev(6, "contestLost", 60), ev(5, "contestWon", 50, "old")],
      nextCursor: null,
    };
    expect(outcomeRows(page)).toEqual([
      { id: 9, text: "@zed — yours", at: 90 },
      { id: 7, text: "@bad — blocked", at: 70 },
      { id: 6, text: "@al — went to another user", at: 60 },
    ]);
    expect(outcomeRows(undefined)).toEqual([]);
  });
});
