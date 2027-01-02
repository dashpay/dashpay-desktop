// The DashPay status surfaces' view model (DP1-08), by parity ID: IOS-065 (the Join DashPay
// banner states, the intro, the voting info; Android's AND-024 Home banner and AND-069–071 voting).

import { describe, expect, it } from "vitest";
import type { DashPayStatus, IdentitySummary, RegistrationFailure, RegistrationStatus, StartupStatus } from "../api/generated/types";
import { CLAIM_REFUSAL, COPY, FAQ, failureText, furtherVoteCards, homeCard, homeCardPending, JOIN_COPY, heldWithBoth, joinModel, namesState, QUOTE_LABEL, READINESS_FAILED, SHIELDED_NOT_OFFERED, COIN_FEE_DUFFS, roundedCost, shieldedFunds, shortfallOf, stepOf, voteOn, VOTING_INFO, WAITS, type DashElsewhere, type Funds, type StatusInputs } from "./status";
import type { ShieldedCheckName, ShieldedReadiness } from "../api/generated/types";
import { t } from "../i18n";
import { INSTANT_COPY, VOTE_COPY, type InstantInputs } from "./instantOffer";

const amount = (duffs: number) => `${duffs / 1e8} tDASH`;

const inputs = (status: DashPayStatus | undefined, rest: Partial<StatusInputs> = {}): StatusInputs => ({
  status,
  statusError: false,
  main: undefined,
  registration: undefined,
  lock: "unlocked",
  syncPercent: null,
  networkStopped: false,
  date: (secs) => `day ${secs}`,
  amount,
  discreet: false,
  ...rest,
});

const identity = (mainName: string | null, namesUpdating = false, namesCheck: IdentitySummary["namesCheck"] = null) =>
  ({ identity: "A", mainName, namesUpdating, namesCheck }) as IdentitySummary;

const row = (r: Partial<RegistrationStatus> = {}): RegistrationStatus => ({
  draft: "reg-1",
  phase: "fundingSent",
  label: "alice",
  temporaryLabel: null,
  identity: null,
  txid: null,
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

const NOTHING_ELSEWHERE: DashElsewhere = { arriving: 0, held: null };
/** No other balance, every read in. */
const NO_OTHERS = [{ shielded: "no", platform: "no" }, NOTHING_ELSEWHERE, true] as const;
const REGISTERING: DashPayStatus = { kind: "registering", draft: "reg-1" };
const startup = (s: StartupStatus): DashPayStatus => ({ kind: "startupIncomplete", startup: s });

describe("IOS-065 / AND-024 Home card: one per banner state", () => {
  it("D2: no card while the status is unread, or for a named or still-updating identity", () => {
    expect(homeCard(inputs(undefined))).toBeNull();
    expect(homeCard(inputs({ kind: "ready", main: "A" }, { main: identity("alice") }))).toBeNull();
    expect(homeCard(inputs({ kind: "ready", main: "A" }, { main: identity(null, true) }))).toBeNull();
    // The identity unread: its names are not known yet.
    expect(homeCard(inputs({ kind: "ready", main: "A" }))).toBeNull();
  });

  it("S2: a failed status read offers Try again and outranks a cached status", () => {
    const c = homeCard(inputs(undefined, { statusError: true }))!;
    expect(c).toMatchObject({ state: "error", tone: "problem", title: COPY.error.title, action: { kind: "retry", disabled: false } });
    expect(homeCard(inputs({ kind: "noIdentity", reason: null }, { statusError: true }))!.state).toBe("error");
    // D24: nor does the Join page offer Create username on a cached answer.
    expect(joinModel(inputs({ kind: "noIdentity", reason: null }, { statusError: true }), 100, 100, ...NO_OTHERS)).toMatchObject({ kind: "card", card: { state: "error" } });
  });

  it("S3–S6: every StartupStatus has its card", () => {
    const states: Record<StartupStatus, string> = {
      notRun: "notStarted",
      starting: "looking",
      waitingForNetwork: "waitsForNetwork",
      ready: "looking",
      noIdentity: "looking",
      partialNoIdentity: "lookFailed",
      discoveryFailed: "lookFailed",
      partialAccountsPending: "lookFailed",
      seedBindingUnverified: "lookFailed",
      identityScanIncomplete: "lookFailed",
      identityUnsettled: "unlockToLook",
    };
    for (const [s, state] of Object.entries(states)) expect(homeCard(inputs(startup(s as StartupStatus)))!.state, s).toBe(state);
    expect(homeCard(inputs(startup("starting")))!.busy).toBe(true);
    expect(homeCard(inputs(startup("discoveryFailed")))!.tone).toBe("problem");
    // The engine looks again by itself where Platform left the start unanswered (DASHPAY §3.2).
    const lines = (s: StartupStatus, networkStopped = false) => homeCard(inputs(startup(s), { networkStopped }));
    const waits = { state: "waitsForNetwork", tone: "quiet", busy: false, title: COPY.looking.title, lines: ["Waiting for the Dash network"] };
    for (const stopped of [false, true]) expect(lines("waitingForNetwork", stopped)).toMatchObject(waits);
    for (const s of ["discoveryFailed", "identityScanIncomplete", "partialNoIdentity"] as const) {
      expect(lines(s), s).toMatchObject({ title: COPY.lookFailed.title, lines: ["DashPay Desktop looks again shortly."] });
      expect(lines(s, true), s).toMatchObject(waits);
    }
    for (const stopped of [false, true]) {
      expect(lines("partialAccountsPending", stopped)).toMatchObject({ state: "lookFailed", lines: [COPY.lookFailed.message] });
      expect(lines("seedBindingUnverified", stopped)).toMatchObject({ state: "lookFailed", lines: [COPY.unverified.message] });
    }
    // A seed that does not match the identity's keys is not fixed by a restart.
    expect(homeCard(inputs(startup("seedBindingUnverified")))).toMatchObject({ title: COPY.unverified.title, lines: [COPY.unverified.message] });
  });

  it("S5: Unlock only while mixing-only (fully locked, the lock screen covers the shell)", () => {
    expect(homeCard(inputs(startup("identityUnsettled"), { lock: "unlockedMixingOnly" }))!.action).toMatchObject({ kind: "unlock" });
    expect(homeCard(inputs(startup("identityUnsettled"), { lock: "unlocked" }))!.action).toBeNull();
    expect(homeCard(inputs(startup("identityUnsettled"), { lock: "unlocked", deviceUnlocked: true }))!.action).toMatchObject({ kind: "unlock", label: "Enter passphrase" });
  });

  it("S7–S9: Join, Join held until synced (with the percentage), watch-only", () => {
    expect(homeCard(inputs({ kind: "noIdentity", reason: null }))).toMatchObject({
      state: "join",
      title: COPY.join.title,
      lines: [COPY.join.message],
      action: { kind: "join", disabled: false },
    });
    const waiting = homeCard(inputs({ kind: "noIdentity", reason: "waitingForSync" }, { syncPercent: 42.25 }))!;
    expect(waiting).toMatchObject({
      state: "joinWaiting",
      note: "Available after sync finishes · 42%",
      noteLabel: "Available after sync finishes · 42% — Show sync progress",
      action: { kind: "join", disabled: false },
    });
    expect(homeCard(inputs({ kind: "noIdentity", reason: "waitingForSync" }))).toMatchObject({
      note: COPY.joinWaiting.note,
      noteLabel: COPY.joinWaiting.openSync,
      action: { kind: "join", disabled: false },
    });
    expect(homeCard(inputs({ kind: "noIdentity", reason: "watchOnly" }))).toMatchObject({ state: "watchOnly", action: null });
  });

  it("S10: a registration whose row is unread or another draft's says only that a username is being created", () => {
    expect(homeCard(inputs(REGISTERING))).toMatchObject({ state: "registering", tone: "pending", busy: true, step: null });
    expect(homeCard(inputs(REGISTERING, { registration: row({ draft: "reg-2" }) }))!.state).toBe("registering");
  });

  it("S11: a running registration shows its username, its step and what it waits for", () => {
    const c = homeCard(inputs(REGISTERING, { registration: row() }))!;
    expect(c).toMatchObject({
      state: "creating",
      tone: "pending",
      title: "Creating – @alice",
      step: { n: 1, text: "Processing payment" },
      lines: ["Waiting for the network to confirm the payment."],
      busy: true,
      action: null,
    });
    expect(homeCard(inputs(REGISTERING, { registration: row({ phase: "nameRequested", waiting: null }) }))).toMatchObject({
      step: { n: 3 },
      lines: [],
    });
  });

  it("S12: waiting for an unlock offers the missing credential", () => {
    const r = row({ phase: "keysPrepared", waiting: "unlock" });
    expect(homeCard(inputs(REGISTERING, { registration: r, lock: "unlockedMixingOnly" }))).toMatchObject({
      state: "creatingUnlock",
      lines: ["Unlock the wallet to continue."],
      action: { kind: "unlock" },
    });
    expect(homeCard(inputs(REGISTERING, { registration: r, lock: "unlocked", deviceUnlocked: true }))).toMatchObject({
      state: "creatingUnlock",
      lines: ["Enter your wallet passphrase."],
      action: { kind: "unlock", label: "Enter passphrase" },
    });
    expect(homeCard(inputs(REGISTERING, { registration: r }))!.action).toBeNull();
  });

  it("D21, D26: an idle row waiting for a proof or the network (after a relaunch) is paused, not running", () => {
    for (const waiting of ["chainLock", "network"] as const) {
      expect(homeCard(inputs(REGISTERING, { registration: row({ waiting, holdsKey: false, running: false }) }))).toMatchObject({
        state: "creatingPaused",
        lines: ["Registration paused", "Waiting for your approval to continue."],
        action: { kind: "continue" },
      });
    }
    // A run on an unlocked vault holds no key of its own and still runs (review r2 H1).
    for (const waiting of ["instantSend", "chainLock", "network", null] as const) {
      expect(homeCard(inputs(REGISTERING, { registration: row({ waiting, holdsKey: false, running: true }) }))!.state).toBe("creating");
    }
    // An idle row held for sync or the DashPay start shows progress until the hold lifts.
    expect(homeCard(inputs(REGISTERING, { registration: row({ waiting: "sync", holdsKey: false, running: false }) }))!.state).toBe("creating");
  });

  it("shows the network unit and masks the held amount on a paused registration", () => {
    const display = { chain: "test" as const, masked: () => "••••" };
    const why = (reason: RegistrationFailure) => {
      const registration = row({ phase: "failed", waiting: null, failure: reason });
      return homeCard(inputs(REGISTERING, { registration, discreet: true, display }))!.lines[1];
    };
    expect(why(failure("registration.coins_locked"))).toContain("1,000 or 4,000 tDASH");
    const short = failure("registration.funding_insufficient", { needed: "3002260", available: "1000000", held: "50000", heldReason: "unavailable" });
    expect(why(short)).toBe("Not enough Dash to pay for the username: 0.0300226 tDASH needed. Another •••• isn't available yet. Try again later.");
  });

  it("S13: a failure or an authorization wait pauses it, with Continue into the Join page", () => {
    const failed = row({ phase: "failed", waiting: null, failure: failure("registration.funding_insufficient", { needed: "3002260", available: "1000000" }) });
    expect(homeCard(inputs(REGISTERING, { registration: failed }))).toMatchObject({
      state: "creatingPaused",
      tone: "problem",
      step: { n: 1 },
      lines: [COPY.paused, "Not enough Dash to pay for the username: 0.0300226 tDASH needed, 0.01 tDASH available."],
      action: { kind: "continue" },
    });
    // Discreet mode leaves out what the wallet holds.
    expect(homeCard(inputs(REGISTERING, { registration: failed, discreet: true }))!.lines[1]).toBe(
      "Not enough Dash to pay for the username: 0.0300226 tDASH needed.",
    );
    expect(homeCard(inputs(REGISTERING, { registration: row({ waiting: "authorize" }) }))).toMatchObject({
      state: "creatingPaused",
      lines: [COPY.paused, "Waiting for your approval to continue."],
    });
  });

  it("S14: funds of unknown state, or a flow that needs finishing, send the user to Tools ▸ Repair", () => {
    for (const [waiting, what] of [
      ["fundingUnknown", COPY.repair.unknown],
      ["needsFinish", COPY.repair.finish],
    ] as const)
      expect(homeCard(inputs(REGISTERING, { registration: row({ waiting }) })), waiting).toMatchObject({
        state: "creatingRepair",
        tone: "problem",
        lines: [what, COPY.repair.message],
        action: { kind: "repair" },
      });
  });

  it("#685: a held Platform payment offers Continue and Move to Dash wallet", () => {
    const held = row({ waiting: "paymentHeld", running: false, fundsCommitted: true, fromPlatform: true });
    expect(homeCard(inputs(REGISTERING, { registration: held }))).toMatchObject({
      state: "creatingHeld",
      tone: "problem",
      step: { n: 1 },
      lines: [heldWithBoth()],
      action: { kind: "continue", label: "Continue" },
      secondary: { kind: "moveToCore", label: "Move to Dash wallet" },
    });
    // The line beside both names both; the plain wait line names neither (MG).
    expect(heldWithBoth()).toContain("Continue");
    expect(heldWithBoth()).toContain("Move to Dash wallet");
    expect(WAITS.paymentHeld).not.toContain("Continue");
    expect(WAITS.paymentHeld).not.toContain("Move to Dash wallet");
    // Unknown is still a running wait, with no way out offered.
    expect(homeCard(inputs(REGISTERING, { registration: row({ waiting: "paymentUnknown", running: true, fromPlatform: true }) }))).toMatchObject({ state: "creating", secondary: null });
  });

  it("S15 / AND-069–070: a contested username's vote, its end or a notice, and the temporary name", () => {
    const contest = (endsAt: number | null): DashPayStatus => ({ kind: "contestPending", identity: "A", label: "alice", endsAt, votePollMs: null, others: [] });
    expect(homeCard(inputs(contest(1_900_000_000), { main: identity("alice007") }))).toMatchObject({
      state: "voting",
      tone: "pending",
      title: "Voting – @alice",
      lines: [COPY.voting.deciding, "Results on day 1900000000.", "Until then you are @alice007."],
      action: { kind: "votingInfo" },
    });
    // No end known; the temporary name only from a live read.
    expect(homeCard(inputs(contest(null), { main: identity(null, true) }))!.lines).toEqual([COPY.voting.deciding, COPY.voting.notify]);
    expect(homeCard(inputs(contest(null)))!.lines).toEqual([COPY.voting.deciding, COPY.voting.notify]);
  });

  it("a vote Platform left open for good says that it ended, never a date", () => {
    const LEFT_OPEN = 9_223_372_036_854_775;
    const date = (secs: number) => new Date(secs * 1000).toLocaleDateString("en-US");
    const left: DashPayStatus = { kind: "contestPending", identity: "A", label: "alice", endsAt: LEFT_OPEN, votePollMs: null, others: [{ label: "bob", endsAt: LEFT_OPEN }] };
    const i = { ...inputs(left, { main: identity("alice007") }), date };
    expect(homeCard(i)!.lines).toEqual(["Voting has ended without a result."]);
    expect(furtherVoteCards(i)[0].lines).toEqual(["Voting has ended without a result."]);
  });

  it("several votes: a card of its own for each further one, with when it is decided", () => {
    const votes = (others: { label: string; endsAt: number | null }[]): DashPayStatus => ({ kind: "contestPending", identity: "A", label: "alice", endsAt: 5, votePollMs: null, others });
    const two = [{ label: "bob", endsAt: 9 }, { label: "carol", endsAt: null }];
    expect(homeCard(inputs(votes(two)))!.title).toBe("Voting – @alice");
    expect(furtherVoteCards(inputs(votes(two)))).toMatchObject([
      { state: "voting", title: "Voting – @bob", lines: ["Results on day 9."], action: null },
      { state: "voting", title: "Voting – @carol", lines: [COPY.voting.notify], action: null },
    ]);
    expect(furtherVoteCards(inputs(votes([])))).toEqual([]);
    expect(furtherVoteCards(inputs(votes(two), { statusError: true }))).toEqual([]);
    expect(furtherVoteCards(inputs({ kind: "ready", main: "A" }))).toEqual([]);
    expect(voteOn(votes(two), "B0B")).toEqual(two[0]);
    expect(voteOn(votes(two), "dave")).toBeUndefined();
  });

  it("S17 (BL-153 D12): an identity without a username is asked to choose one", () => {
    expect(homeCard(inputs({ kind: "ready", main: "A" }, { main: identity(null) }))).toMatchObject({
      state: "noUsername",
      title: COPY.noUsername.title,
      action: { kind: "chooseName", label: COPY.noUsername.action },
    });
  });

  it("D23: only names the engine has fetched say there is none; pending or failed ones ask for nothing", () => {
    expect(namesState(undefined)).toBe("updating");
    expect(namesState(identity("alice", false, "pending"))).toBe("named");
    expect(namesState(identity(null, true))).toBe("updating");
    expect(namesState(identity(null, false, "pending"))).toBe("updating");
    expect(namesState(identity(null, false, "failed"))).toBe("unknown");
    expect(namesState(identity(null))).toBe("none");
    for (const check of ["pending", "failed"] as const) {
      expect(homeCard(inputs({ kind: "ready", main: "A" }, { main: identity(null, false, check) })), check).toBeNull();
      expect(joinModel(inputs({ kind: "ready", main: "A" }, { main: identity(null, false, check) }), null, null, ...NO_OTHERS), check).toEqual({
        kind: "joined",
        username: null,
      });
    }
  });
});

describe("D4 steps and D5 failure copy", () => {
  it("counts Android's three steps; a failure counts as the phase it stopped in", () => {
    expect(stepOf("draft", null).n).toBe(1);
    expect(stepOf("fundingSent", null).n).toBe(1);
    expect(stepOf("proofWaiting", null)).toEqual({ n: 2, text: "Creating your account" });
    expect(stepOf("identityRegistered", null).n).toBe(3);
    expect(stepOf("failed", failure("x", { phase: "proofWaiting" })).n).toBe(2);
    expect(stepOf("failed", null).n).toBe(3);
  });

  it("DP5-03 D10: a claim checks, then creates the identity; nothing is paid", () => {
    expect(stepOf("draft", null, true)).toEqual({ n: 1, text: "Checking the invitation" });
    expect(stepOf("keysPrepared", null, true)).toEqual({ n: 2, text: "Creating your account" });
    expect(stepOf("identityRegistered", null, true)).toEqual({ n: 3, text: "Registering username" });
    expect(stepOf("failed", failure("x", { phase: "keysPrepared" }), true).n).toBe(2);
    expect(stepOf("draft", null).text).toBe("Processing payment");
  });

  it("says why it stopped, with the amounts where the code carries them", () => {
    expect(failureText(failure("registration.funding_insufficient"), amount)).toBe("Not enough Dash to pay for the username.");
    expect(failureText(failure("registration.islock_timeout"), amount)).toBe("The network did not confirm the payment in time.");
    expect(failureText(failure("platform.timeout"), amount)).toBe("The Dash network did not answer.");
    expect(failureText(failure("rescan_interrupted"), amount)).toBe("The last check was interrupted. Finish it in Repair ▸ Rescan before sending.");
    // Credits are not Dash: no amounts for them.
    expect(failureText(failure("platform.insufficient_credits", { needed: "5", available: "1" }), amount)).toBe("The DashPay balance does not cover the username.");
    expect(failureText(failure("platform.grant_exceeded"), amount)).toBe("The fee went above what you approved.");
    expect(failureText(failure("name.invalid"), amount)).toBe("It stopped with name.invalid.");
    // C-funding F10: a paid failure from the Platform balance; another source's has no copy yet.
    expect(failureText(failure("registration.refunded", { retryable: false }), amount, false, true)).toBe(
      "The username couldn't be created. A fee and a penalty were taken from your Platform balance; the rest is untouched.",
    );
    expect(failureText(failure("registration.refunded", { retryable: false }), amount)).toBe("It stopped with registration.refunded.");
    // F12: a Shielded payment's coins spent with no identity: no refund is claimed.
    expect(failureText(failure("registration.payment_consumed", { retryable: false }), amount, false, false, true)).toBe(t("dashpay.failure.consumedShielded"));
    // A run stopped by a changed Platform plan has its own line, not the code or Confirm's.
    const changed = failureText(failure("registration.quote_changed", { retryable: false }), amount, false, true);
    expect(changed).toBe(
      "The username wasn't paid for. If you moved Dash to your Dash wallet for it, it's there now, less the move's fee. Review the fee and confirm to try again.",
    );
    expect(changed).not.toBe(t("dashpay.registration.startError.quoteChanged"));
    expect(changed).not.toContain("registration.quote_changed");
    // DP5-03 (Opus r1 L1): a claim's refusals, on the Join page's failed row too.
    expect(failureText(failure("invitation.already_has_identity"), amount)).toBe(CLAIM_REFUSAL.hasIdentity);
    expect(failureText(failure("invitation.claimed"), amount)).toBe(`${CLAIM_REFUSAL.claimed.title}. ${CLAIM_REFUSAL.claimed.text}`);
    expect(failureText(failure("invitation.expired"), amount)).toBe(`${CLAIM_REFUSAL.expired.title}. ${CLAIM_REFUSAL.expired.text}`);
    expect(failureText(failure("invitation.invalid"), amount)).toBe(CLAIM_REFUSAL.invalid);
  });
});

describe("IOS-065 Join page readiness (J1–J7)", () => {
  const noIdentity = (reason: "waitingForSync" | null = null): DashPayStatus => ({ kind: "noIdentity", reason });

  it("D6: the quote's label is valid and not contested (20 characters, a digit 2–9)", () => {
    expect(QUOTE_LABEL).toHaveLength(20);
    expect(QUOTE_LABEL).toMatch(/[2-9]/);
    expect(roundedCost(3_002_260)).toBe(3_100_000);
    expect(roundedCost(3_100_000 - COIN_FEE_DUFFS)).toBe(3_100_000);
    expect(roundedCost(3_100_000)).toBe(3_200_000);
  });

  it("J1: no fee line (the fee screen shows it), and a shortfall only when what the funding can spend does not cover it (D18, DP1-09 D5)", () => {
    expect(joinModel(inputs(noIdentity()), 3_002_260, 10e8, ...NO_OTHERS)).toEqual({
      kind: "join",
      shortfall: null,
      waiting: false,
      open: null,
    });
    expect(joinModel(inputs(noIdentity()), 3_002_260, 3_002_259, ...NO_OTHERS)).toMatchObject({ shortfall: { kind: "add" } });
    // Exactly enough is enough.
    expect(joinModel(inputs(noIdentity()), 3_002_260, 3_002_260, ...NO_OTHERS)).toMatchObject({ shortfall: null });
  });

  it("a shortfall says what to add, how much more once the wallet holds some, that what is arriving will do, or where the Dash is", () => {
    const said = (available: number, elsewhere: Partial<DashElsewhere> = {}, discreet = false) => shortfallOf(inputs(noIdentity(), { discreet }), 3_002_260, available, { arriving: 0, held: null, ...elsewhere });
    expect(said(0)).toEqual({ kind: "add", text: "Add about 0.031 tDASH to create a username." });
    expect(said(1_500_000)).toEqual({ kind: "add", text: "Add about 0.016 tDASH more to create a username." });
    // What it asks for is always enough.
    for (const have of [0, 1, 2_260, 2_261, 2_408, 1_500_000, 2_902_260, 3_002_259]) expect(have + roundedCost(3_002_260 - have), `${have}`).toBeGreaterThanOrEqual(3_002_260 + COIN_FEE_DUFFS);
    const arriving = { kind: "arriving", text: "Your Dash is arriving. You can create a username once it confirms." };
    expect(said(0, { arriving: 3_100_000 })).toEqual(arriving);
    expect(said(1_500_000, { arriving: 1_600_000 })).toEqual(arriving);
    // What is arriving counts toward what is missing.
    expect(said(0, { arriving: 1_000_000 })).toEqual({ kind: "add", text: "Add about 0.021 tDASH more to create a username." });
    expect(said(500_000, { arriving: 1_000_000 }).text).toBe("Add about 0.016 tDASH more to create a username.");
    const held = { duffs: 5_000_000, text: "0.05 locked" };
    expect(said(0, { held })).toEqual({ kind: "held", text: "Your Dash can’t be used for this yet: 0.05 locked." });
    expect(said(0, { held: { ...held, duffs: 2_000_000 } }).kind).toBe("add");
    expect(said(0, { held, arriving: 3_100_000 })).toEqual(arriving);
    // Discreet mode: the price, and the same words whatever the wallet holds.
    for (const have of [0, 1_500_000]) expect(said(have, {}, true).text).toBe("You need about 0.031 tDASH to create a username.");
    expect(said(0, { arriving: 3_100_000 }, true)).toEqual(arriving);
  });

  it("C-funding F16: no shortfall while the Shielded or the Platform balance can pay, or is unread", () => {
    const ready = (checks: Partial<Record<ShieldedCheckName, boolean>> = {}, denomination: string | null = "3000000000"): ShieldedReadiness => ({
      denomination,
      checks: (["poolActive", "featureOn", "denomination", "balance", "noUnsettledSpend", "synced", "rested", "poolSize"] as const).map((check) => ({ check, ready: checks[check] ?? true })),
      readyAt: null,
      poolNotes: null,
      poolRequired: 250,
      change: null,
    });
    const short = (r: ShieldedReadiness | null, platform: Funds = "no") => {
      const m = joinModel(inputs(noIdentity()), 3_002_260, 1_000_000, { shielded: shieldedFunds(r), platform }, NOTHING_ELSEWHERE, true);
      return m.kind === "join" ? m.shortfall?.text ?? null : m.kind;
    };
    const more = JOIN_COPY.shortfallMore("0.021 tDASH");
    // Enough in Shielded, even while it rests: the privacy step says when it can pay.
    expect(short(ready())).toBeNull();
    expect(short(ready({ rested: false }))).toBeNull();
    expect(short(null)).toBeNull();
    expect(short(ready({ balance: false }))).toBe(more);
    for (const platform of ["yes", "unread", "unknown"] as const) expect(short(ready({ balance: false }), platform)).toBeNull();
    // Not scanned yet, or a spend still being checked: it may have enough.
    expect(short(ready({ balance: false, synced: false }))).toBeNull();
    expect(short(ready({ balance: false, noUnsettledSpend: false }))).toBeNull();
    // A network without Shielded registrations: not a balance that can pay.
    expect(short(ready({ poolActive: false }))).toBe(more);
    expect(short(ready({}, null))).toBe(more);
    expect(short(SHIELDED_NOT_OFFERED)).toBe(more);
    // A quote that failed says nothing of the balance: no Dash is asked for.
    expect(short(READINESS_FAILED)).toBeNull();
  });

  it("the button waits only for a first read that decides what it is", () => {
    const open = (cost: number | null, available: number | null, others: { shielded: Funds; platform: Funds }, read = true, coins: "read" | "unread" = "read") => {
      const m = joinModel(inputs(noIdentity()), cost, available, others, coins === "read" ? NOTHING_ELSEWHERE : undefined, read);
      return m.kind === "join" ? m.open : m.kind;
    };
    const none = { shielded: "no", platform: "no" } as const;
    expect(open(null, null, none, false)).toBe("reading");
    expect(open(null, null, none, true)).toBeNull();
    expect(open(3_002_260, 0, { ...none, platform: "unread" })).toBe("reading");
    expect(open(3_002_260, 0, { ...none, shielded: "unread" })).toBe("reading");
    // The Dash wallet has enough: nothing else decides.
    expect(open(3_002_260, 10e8, { shielded: "unread", platform: "unread" })).toBeNull();
    expect(open(3_002_260, 0, { shielded: "unread", platform: "yes" })).toBeNull();
    expect(open(3_002_260, 0, { shielded: "unknown", platform: "unread" })).toBe("unknown");
    expect(open(3_002_260, 0, { ...none, platform: "unknown" })).toBe("unknown");
    expect(open(3_002_260, 0, none)).toBeNull();
    // A move to finish: said, unless Platform may still pay; that read decides first.
    expect(open(3_002_260, 0, { shielded: "finish", platform: "unknown" })).toBe("unknown");
    expect(open(3_002_260, 0, { shielded: "finish", platform: "unread" })).toBe("reading");
    expect(joinModel(inputs(noIdentity()), 3_002_260, 0, { shielded: "finish", platform: "no" }, NOTHING_ELSEWHERE, true)).toMatchObject({ shortfall: { kind: "finish" }, open: null });
    // The coins say whether there is Dash to add at all, once no other balance may pay.
    expect(open(3_002_260, 0, none, true, "unread")).toBe("reading");
    expect(open(3_002_260, 0, { ...none, platform: "unknown" }, true, "unread")).toBe("unknown");
    expect(open(3_002_260, 10e8, none, true, "unread")).toBeNull();
  });

  it("J2: Create username waits for sync, with no shortfall from a partial balance; J7: an unread or failed quote says only that votes cost more", () => {
    expect(joinModel(inputs(noIdentity("waitingForSync")), 3_002_260, 10e8, ...NO_OTHERS)).toMatchObject({ waiting: true });
    expect(joinModel(inputs(noIdentity("waitingForSync")), 3_002_260, 0, ...NO_OTHERS)).toMatchObject({ waiting: true, shortfall: null });
    expect(joinModel(inputs(noIdentity()), null, 10e8, ...NO_OTHERS)).toEqual({ kind: "join", shortfall: null, waiting: false, open: null });
    // The status unread: the intro, its button held.
    expect(joinModel(inputs(undefined), null, null, ...NO_OTHERS)).toEqual({ kind: "join", shortfall: null, waiting: true, open: null });
  });

  it("J3 watch-only; J4–J6 the Home card for the state (J6 a failed read); joined", () => {
    expect(joinModel(inputs({ kind: "noIdentity", reason: "watchOnly" }), null, null, ...NO_OTHERS)).toEqual({ kind: "watchOnly" });
    expect(joinModel(inputs(REGISTERING, { registration: row() }), null, null, ...NO_OTHERS)).toMatchObject({ kind: "card", card: { state: "creating" } });
    expect(joinModel(inputs(undefined, { statusError: true }), null, null, ...NO_OTHERS)).toMatchObject({ kind: "card", card: { state: "error" } });
    expect(joinModel(inputs({ kind: "ready", main: "A" }, { main: identity("alice") }), null, null, ...NO_OTHERS)).toEqual({ kind: "joined", username: "alice" });
    expect(joinModel(inputs({ kind: "ready", main: "A" }, { main: identity(null, true) }), null, null, ...NO_OTHERS)).toEqual({ kind: "joined", username: null });
    expect(JOIN_COPY.joined(null)).toBe("You have joined DashPay.");
  });
});

describe("AND-071 / IOS-134 voting info and IOS-129 FAQ", () => {
  it("states the voting rule the network applies and avoids the mobile 'passphrase' (D10)", () => {
    expect(VOTING_INFO.items[0].text).toContain("2–9 or 20 or more characters");
    const text = JSON.stringify([VOTING_INFO, FAQ]);
    expect(text).not.toMatch(/passphrase/i);
    expect(new Set(FAQ.items.map((i) => i.question)).size).toBe(FAQ.items.length);
  });
});

describe("the voting card's instant username (D4 reversed)", () => {
  const CONTEST: DashPayStatus = { kind: "contestPending", identity: "A", label: "alice", endsAt: 1_900_000_000, votePollMs: null, others: [] };
  const named = (mainName: string | null, balance: string | null = "5000000000") =>
    ({ identity: "A", mainName, names: mainName ? [mainName] : [], namesUpdating: false, namesCheck: null, balance }) as IdentitySummary;
  const on: InstantInputs = { offered: true, nameCredits: "2000000000", asked: null };
  const base = [COPY.voting.deciding, "Results on day 1900000000."];

  it("hides a cached temporary name when current ownership is unconfirmed", () => {
    const instant = { ...on, asked: { label: "alice2", outcome: null, recorded: true } };
    expect(homeCard(inputs(CONTEST, { main: named("alice2"), instant }))).toMatchObject({ lines: base });
  });

  it("still offered once Platform left the vote open for good, with no word of waiting for it", () => {
    const left = { ...CONTEST, endsAt: 9_223_372_036_854_775 };
    expect(homeCard(inputs(left, { main: named(null), instant: on }))).toMatchObject({ lines: ["Voting has ended without a result."], action: { kind: "instantName" } });
    const failed = { ...on, asked: { label: "alice2", outcome: "failed" as const, recorded: true } };
    expect(homeCard(inputs(left, { main: named(null), instant: failed }))!.lines).toEqual(["Voting has ended without a result.", "The instant username “alice2” could not be registered."]);
  });

  it("no temporary name: the hint and Create instant username, voting info beside it", () => {
    expect(homeCard(inputs(CONTEST, { main: named(null), instant: on }))).toMatchObject({
      state: "voting",
      lines: [...base, VOTE_COPY.instantHint("alice")],
      action: { kind: "instantName", label: "Create instant username" },
      secondary: { kind: "votingInfo" },
    });
  });

  it("credits short of a name: the short line and Top up", () => {
    expect(homeCard(inputs(CONTEST, { main: named(null, "100"), instant: on }))).toMatchObject({
      lines: [...base, "Your DashPay balance cannot cover an instant username."],
      action: { kind: "buyCredits", label: "Top up" },
      secondary: { kind: "votingInfo" },
    });
  });

  it("hidden where registration is not offered, and while the names are unread or a temporary name is held", () => {
    const quiet = { action: { kind: "votingInfo" }, secondary: null };
    expect(homeCard(inputs(CONTEST, { main: named(null), instant: { ...on, offered: false } }))).toMatchObject(quiet);
    expect(homeCard(inputs(CONTEST, { main: named(null) }))).toMatchObject(quiet);
    expect(homeCard(inputs(CONTEST, { main: identity(null, true), instant: on }))).toMatchObject(quiet);
    expect(homeCard(inputs(CONTEST, { main: named("alice007"), instant: on }))).toMatchObject({ ...quiet, lines: [...base, "Until then you are @alice007."] });
  });

  it("the registration's temporary name: success once read, its failure with Try again, nothing until a read says", () => {
    const asked = (outcome: "owned" | "failed" | null): InstantInputs => ({ ...on, asked: { label: "alice2", outcome } });
    expect(homeCard(inputs(CONTEST, { main: named("alice2"), instant: asked("owned") }))).toMatchObject({
      lines: [...base, INSTANT_COPY.success("alice2", "alice")],
      action: { kind: "votingInfo" },
    });
    // Another main name picked meanwhile is the one the identity goes by.
    expect(homeCard(inputs(CONTEST, { main: named("wonderland"), instant: asked("owned") }))!.lines).toEqual([...base, "Until then you are @wonderland."]);
    expect(homeCard(inputs(CONTEST, { main: named(null), instant: asked("failed") }))).toMatchObject({
      tone: "problem",
      lines: [...base, INSTANT_COPY.failure("alice2")],
      action: { kind: "instantRetry", label: "Try again" },
      secondary: { kind: "votingInfo" },
      retryLabel: "alice2",
    });
    expect(homeCard(inputs(CONTEST, { main: named(null), instant: asked(null) }))).toMatchObject({ lines: base, action: { kind: "votingInfo" }, secondary: null });
    // Failed with credits short of the name: Top up, as for a new one, not Try again.
    expect(homeCard(inputs(CONTEST, { main: named(null, "100"), instant: asked("failed") }))).toMatchObject({
      tone: "problem",
      lines: [...base, INSTANT_COPY.failure("alice2"), "Your DashPay balance cannot cover an instant username."],
      action: { kind: "buyCredits", label: "Top up" },
      secondary: { kind: "votingInfo" },
    });
  });

  it("while the registrations are not read: neither Create nor Try again", () => {
    const quiet = { lines: base, action: { kind: "votingInfo" }, secondary: null };
    expect(homeCard(inputs(CONTEST, { main: named(null), instant: { ...on, asked: undefined } }))).toMatchObject(quiet);
  });

  it("the Join page shows the same card", () => {
    expect(joinModel(inputs(CONTEST, { main: named(null), instant: on }), null, null, ...NO_OTHERS)).toMatchObject({ kind: "card", card: { action: { kind: "instantName" } } });
  });
});

describe("Home's DashPay row still being found", () => {
  const READY: DashPayStatus = { kind: "ready", main: "A" };
  const summary = (over: Partial<IdentitySummary> = {}) =>
    ({ identity: "A", mainName: "alice", names: ["alice"], namesUpdating: false, namesCheck: null, balance: "5000000000", ...over }) as IdentitySummary;

  it("is pending while the status or a ready identity's summary or names are unread", () => {
    expect(homeCardPending(inputs(undefined))).toBe(true);
    expect(homeCardPending(inputs({ kind: "startupIncomplete", startup: "starting" }))).toBe(true);
    expect(homeCardPending(inputs(READY, { mainUnread: true }))).toBe(true);
    expect(homeCardPending(inputs(READY, { main: summary({ mainName: null, names: [], namesUpdating: true }) }))).toBe(true);
    expect(homeCardPending(inputs(READY, { main: summary({ mainName: null, names: [], namesCheck: "pending" }) }))).toBe(true);
    expect(homeCardPending(inputs({ kind: "startupIncomplete", startup: "ready" }))).toBe(true);
    expect(homeCardPending(inputs({ kind: "startupIncomplete", startup: "noIdentity" }))).toBe(true);
  });

  it("waits for why an identity has no username, and says it alone: never first that one can be registered", () => {
    const nameless = summary({ mainName: null, names: [] });
    const unread = inputs(READY, { main: nameless, closedVote: null, closedVoteUnread: true });
    expect(homeCardPending(unread)).toBe(true);
    expect(homeCard(unread)).toBeNull();
    expect(joinModel(unread, null, null, ...NO_OTHERS)).toEqual({ kind: "join", shortfall: null, waiting: true, open: null });
    const read = { ...unread, closedVoteUnread: false };
    expect(homeCardPending(read)).toBe(false);
    expect(homeCard(read)).toMatchObject({ state: "noUsername", lines: [COPY.noUsername.message] });
    expect(homeCard({ ...read, closedVote: "The vote closed." })).toMatchObject({ state: "noUsername", lines: ["The vote closed."] });
    // An identity with a username has no such wait.
    expect(homeCardPending(inputs(READY, { main: summary(), closedVoteUnread: true }))).toBe(false);
  });

  it("is not pending once there is an answer: a card, nothing to show, or a failure", () => {
    expect(homeCardPending(inputs(undefined, { statusError: true }))).toBe(false);
    expect(homeCardPending(inputs(READY, { main: summary() }))).toBe(false);
    expect(homeCardPending(inputs(READY, { main: summary({ mainName: null, names: [] }) }))).toBe(false);
    expect(homeCardPending(inputs(READY, { mainUnread: false }))).toBe(false);
    expect(homeCardPending(inputs({ kind: "noIdentity", reason: null }))).toBe(false);
    expect(homeCardPending(inputs({ kind: "startupIncomplete", startup: "discoveryFailed" }))).toBe(false);
    expect(homeCardPending(inputs(READY, { main: summary({ mainName: null, names: [], namesCheck: "failed" }) }))).toBe(false);
    expect(homeCardPending(inputs(READY, { main: summary({ namesUpdating: true }) }))).toBe(false);
    expect(homeCardPending(inputs(READY, { mainFailed: true }))).toBe(false);
    expect(homeCardPending(inputs({ kind: "registering", draft: "reg-1" }))).toBe(false);
    expect(homeCardPending(inputs({ kind: "contestPending", identity: "A", label: "alice", endsAt: null, votePollMs: null, others: [] }))).toBe(false);
    expect(homeCardPending(inputs({ kind: "startupIncomplete", startup: "identityUnsettled" }))).toBe(false);
    expect(homeCardPending(inputs({ kind: "startupIncomplete", startup: "waitingForNetwork" }))).toBe(false);
    expect(homeCardPending(inputs({ kind: "startupIncomplete", startup: "notRun" }))).toBe(false);
    expect(homeCardPending(inputs(READY, { statusError: true, mainUnread: true }))).toBe(false);
  });
});

describe("a wallet whose keys are not on this device", () => {
  const paused = inputs({ kind: "registering", draft: "reg-1" } as DashPayStatus, { registration: row({ running: false, waiting: null, failure: failure("platform.unavailable") }) });
  it("holds what its keys must sign, and says so", () => {
    expect(homeCard(paused)?.action).toMatchObject({ kind: "continue", disabled: false });
    const held = homeCard({ ...paused, keyless: true });
    expect(held?.action).toMatchObject({ kind: "continue", disabled: true });
    expect(held?.lines.at(-1)).toBe(t("home.keysFirst"));
    const both = homeCard({ ...paused, registration: row({ running: false, waiting: "paymentHeld" }), keyless: true });
    expect([both?.action?.disabled, both?.secondary?.disabled]).toEqual([true, true]);
  });
  it("leaves the rest of its cards as they are", () => {
    for (const i of [inputs(undefined, { statusError: true }), inputs({ kind: "noIdentity", reason: "watchOnly" } as DashPayStatus)]) expect(homeCard({ ...i, keyless: true })).toEqual(homeCard(i));
  });
});
